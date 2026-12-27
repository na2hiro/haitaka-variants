//! Shogitter's side-effect group on standard shogi geometry.
use super::move_effects::home;
use super::*;

const COIN_ID: PieceId = PieceId(14);
const STANDARD_PIECES: &[PieceDef] = SHO_PIECES.split_at(COIN_ID.0 as usize).0;
const COIN_PIECES: &[PieceDef] = &{
    let mut pieces = [const { piece!("bn", &[], &[], None, 8, false, 0, 0) }; 15];
    let mut i = 0;
    while i < STANDARD_PIECES.len() {
        let p = &STANDARD_PIECES[i];
        pieces[i] = PieceDef {
            id: p.id,
            steps: p.steps,
            rays: p.rays,
            promotion: p.promotion,
            base: p.base,
            royal: p.royal,
            dead_ranks: p.dead_ranks,
            value: p.value,
        };
        i += 1;
    }
    pieces
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum NifuLoser {
    Black,
    White,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SideEffectState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nifu_loser: Option<NifuLoser>,
}

impl PositionState for SideEffectState {
    fn hash_bytes(&self, add: &mut impl FnMut(u8)) {
        if let Some(loser) = self.nifu_loser {
            add(loser as u8);
        }
    }
}

macro_rules! side_effect_rule {
    ($rule:ident, $id:literal, $name:literal, [$($effect:ident),+], $nifu:ident, $state:ty) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $rule;

        impl CaptureRoyalRule for $rule {
            type Geometry = Rect<9, 9>;
            type State = $state;
            type Hands = Hands<8>;
            type Placement = ClassicalPiece;
            const ID: u32 = $id;
            const PIECES: &'static [PieceDef] = if Self::ID == 23 { COIN_PIECES } else { STANDARD_PIECES };
            const INVENTORY: &'static [usize] = if Self::ID == 23 {
                &[18, 4, 4, 4, 2, 2, 4, 2, 1]
            } else {
                &[18, 4, 4, 4, 2, 2, 4, 2]
            };
            const INVENTORY_MULTIPLIER: usize = 1;
            const PROMOTION_RANKS: usize = 3;
            const TRACK_KINDS: bool = true;
            const PREPARE_EFFECT_MASKS: bool = true;
            const PREPARE_SANDWICH_RAYS: bool = $id == 42;
            const CACHE_ROYALS: bool = true;
            const ALLOW_DEAD_BOARD_PIECES: bool = true;
            const ALLOW_NO_ROYALS: bool = matches!(Self::ID, 77 | 78 | 42);
            const NEUTRAL_PIECE: Option<PieceId> = if Self::ID == 23 { Some(COIN_ID) } else { None };

            fn atoms() -> Option<&'static atoms::Atoms<Self::Geometry>> {
                static ATOMS: std::sync::OnceLock<atoms::Atoms<Rect<9, 9>>> = std::sync::OnceLock::new();
                Some(ATOMS.get_or_init(atoms::Atoms::build::<Self>))
            }

            fn capture_return(id: PieceId) -> Option<PieceId> {
                (Some(id) != Self::NEUTRAL_PIECE).then(|| PieceId(Self::PIECES[id.0 as usize].base as u16))
            }

            fn file_limit(id: PieceId) -> usize {
                usize::from(id == PieceId(0) && Self::ID != 18)
            }

            fn initial() -> Vec<ClassicalPiece> {
                initial::<Self>()
            }
        }

        impl ClassicalRule for $rule {
            const NAME: &'static str = $name;
            const FORCED: bool = false;
            const CHECK: bool = false;
            const STALEMATE: bool = false;
            const ONLY_KINGS: bool = false;
            const LION: bool = false;
            const UCHIFU: Option<PieceId> = None;
            const MOVE_EFFECTS: &'static [MoveEffect] = &[$(MoveEffect::$effect),+];
            const EFFECT_NIFU: EffectNifu = EffectNifu::$nifu;
            const ALLOW_DEAD_DROPS: bool = Self::ID == 73;

            fn effect_loser(state: &Self::State) -> Option<u8> {
                LossState::loser(state)
            }

            fn set_effect_loser(state: &mut Self::State, loser: Option<u8>) {
                LossState::set_loser(state, loser);
            }

            fn promotion_options(id: PieceId, from_rank: usize, to_rank: usize, _: bool) -> (bool, bool) {
                let def = &Self::PIECES[id.0 as usize];
                let can = def.promotion.is_some()
                    && (from_rank < Self::PROMOTION_RANKS || to_rank < Self::PROMOTION_RANKS);
                (can, can && !Self::ALLOW_DEAD_DROPS && to_rank < def.dead_ranks)
            }

            fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
                None
            }
        }
    };
}

trait LossState {
    fn loser(&self) -> Option<u8> {
        None
    }
    fn set_loser(&mut self, loser: Option<u8>) {
        debug_assert!(loser.is_none());
    }
}
impl LossState for ClassicalState {}
impl LossState for SideEffectState {
    fn loser(&self) -> Option<u8> {
        self.nifu_loser.map(|loser| loser as u8)
    }
    fn set_loser(&mut self, loser: Option<u8>) {
        self.nifu_loser = loser.map(|side| {
            if side == 0 {
                NifuLoser::Black
            } else {
                NifuLoser::White
            }
        });
    }
}

fn initial<R: CaptureRoyalRule<Placement = ClassicalPiece>>() -> Vec<ClassicalPiece> {
    let mut pieces = Vec::with_capacity(41);
    for color in 0..2 {
        for (id, def) in STANDARD_PIECES[..8].iter().enumerate() {
            let (files, rank) = home(PieceId(id as u16), color);
            for &file in files {
                // Gravity starts both pairs of sliders in files one and two.
                let file = if R::ID == 18 && matches!(id, 4 | 5) {
                    usize::from((id == 4) == (color == 0))
                } else {
                    file
                };
                pieces.push(ClassicalPiece::make(
                    [file as u16 + 1, rank as u16 + 1],
                    def.id,
                    color,
                    None,
                ));
            }
        }
    }
    if R::NEUTRAL_PIECE.is_some() {
        pieces.push(ClassicalPiece::make([5, 5], "bn", 9, None));
    }
    pieces
}

side_effect_rule!(Gravity, 18, "gravity", [Gravity], None, ClassicalState);
side_effect_rule!(Coin, 23, "coin", [Coin], Destination, ClassicalState);
side_effect_rule!(Kiruke, 36, "kiruke", [Kiruke], Destination, ClassicalState);
side_effect_rule!(Reversi, 42, "reversi", [Reversi], Penalty, SideEffectState);
side_effect_rule!(
    AntiKiruke,
    69,
    "anti-kiruke",
    [AntiKiruke],
    Destination,
    ClassicalState
);
side_effect_rule!(
    DondenGaeshi,
    73,
    "donden-gaeshi",
    [Donden],
    Whole,
    ClassicalState
);
side_effect_rule!(
    Underwater,
    77,
    "underwater",
    [Underwater],
    Destination,
    ClassicalState
);
side_effect_rule!(Nuclear, 78, "nuclear", [Nuclear], Penalty, SideEffectState);
side_effect_rule!(Epoxy, 106, "epoxy", [Epoxy], Whole, ClassicalState);
side_effect_rule!(Atomic, 139, "atomic", [Atomic], Destination, ClassicalState);

#[cfg(test)]
mod tests;
