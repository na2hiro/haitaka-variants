//! Stage-4 rules, sharing board geometry, completed-turn search and JSON v3.
use super::path::{LionState, Path, Prefix};
use super::search::SearchGame;
use super::*;
use serde::{Deserializer, Serializer};
#[cfg(feature = "classical-nnue")]
pub mod nnue;

#[cfg(any(feature = "shogi-3d", feature = "minishogi-3d"))]
mod three_dimensional;
#[cfg(any(feature = "shogi-3d", feature = "minishogi-3d"))]
pub use three_dimensional::*;

mod move_effects;
pub use move_effects::{EffectNifu, MoveEffect};
#[cfg(feature = "side-effect-rules")]
mod side_effect_rules;
#[cfg(feature = "side-effect-rules")]
pub use side_effect_rules::*;

#[cfg(feature = "checker-shogi")]
mod checker;
#[cfg(feature = "checker-shogi")]
use checker::CheckerPath;
#[cfg(feature = "checker-shogi")]
type TurnPath = CheckerPath;
#[cfg(not(feature = "checker-shogi"))]
type TurnPath = Path;

pub const PROTOCOL: &str = "haitaka-json-v3";
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassicalState {}
impl PositionState for ClassicalState {
    fn hash_bytes(&self, _add: &mut impl FnMut(u8)) {}
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClassicalPiece {
    pub at: [u16; 2],
    pub piece: String,
    pub color: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}
impl Placement for ClassicalPiece {
    fn at(&self) -> [u16; 2] {
        self.at
    }
    fn piece(&self) -> &str {
        &self.piece
    }
    fn color(&self) -> u8 {
        self.color
    }
    fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }
    fn make(at: [u16; 2], piece: &str, color: u8, origin: Option<&str>) -> Self {
        Self {
            at,
            piece: piece.into(),
            color,
            origin: origin.map(str::to_string),
        }
    }
}
struct Meta {
    origin: Option<&'static str>,
    capture_return: Option<PieceId>,
    file_limit: usize,
    limits: &'static [(isize, isize, usize)],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freeze {
    None,
    Any,
    SameKind,
}

pub trait ClassicalRule:
    CaptureRoyalRule<Placement = ClassicalPiece> + Copy + Ord + 'static
{
    const NAME: &'static str;
    const FORCED: bool;
    const CHECK: bool;
    const CHECKMATE: bool = Self::CHECK;
    const STALEMATE: bool;
    /// The side to move loses when it has no legal move at all, in or out of
    /// check. Shogi-family default; a rule whose stalemate is not a loss opts out.
    const NO_MOVE_LOSES: bool = true;
    /// Search has no move for the side to move, which therefore loses. Wider
    /// than `NO_MOVE_LOSES` where legal steps remain but no turn can end.
    const STUCK_LOSES: bool = Self::NO_MOVE_LOSES;
    const ONLY_KINGS: bool;
    const LION: bool;
    const LION_CAPTURE_RULES: bool = Self::LION;
    const FOXON_LION_CAPTURES: bool = false;
    const NO_RECAPTURE: bool = false;
    /// These rules detect check with fixed steps and unlimited rays.
    const UNRESTRICTED_CHECK_ATTACKS: bool = false;
    /// The atom table and continuation already emit strictly increasing moves.
    const SORTED_MOVES: bool = false;
    const UCHIFU: Option<PieceId>;
    const INITIAL_SIDE: u8 = 0;
    const TRY: bool = false;
    const FORCE_CAPTURE: bool = false;
    /// Judge decided endgames with `Position::mop_up`. Without drops the
    /// pieces run out and a side far ahead would otherwise shuffle forever.
    /// Not Kaku (103): its bishops never change square colour, so a lead in
    /// pieces does not decide the game. At 100 ms mop-up cost its NNUE 23 Elo
    /// against handcrafted without mop-up (+117 against +140).
    const MOP_UP: bool = !<Self::Hands as Reserve>::ENABLED && Self::ID != 103;
    /// Effects execute in declaration order within each move phase. They use
    /// standard 9×9 shogi piece IDs, atoms and tracked piece bitboards.
    const MOVE_EFFECTS: &'static [MoveEffect] = &[];
    const EFFECT_NIFU: EffectNifu = EffectNifu::Destination;
    const ALLOW_DEAD_DROPS: bool = false;
    fn effect_loser(_state: &Self::State) -> Option<u8> {
        None
    }
    fn set_effect_loser(_state: &mut Self::State, _loser: Option<u8>) {}
    const FREEZE: Freeze = Freeze::None;
    const RENSA: bool = false;
    /// Drops go only to squares that a friendly piece reaches.
    const SEEN_DROPS: bool = false;
    const CHECKER: bool = false;
    const ROYAL_CAPTURE_PRIORITY: bool = false;
    const BITBOARD_MOVEGEN: bool = false;
    const CANNONS: bool = false;
    const XIANGQI: bool = false;
    const HASAMI: bool = false;
    const CHESS_HYBRID: bool = false;
    const GO_HYBRID: bool = false;
    const KOKOSE: bool = false;
    const ALL_IN: bool = false;
    /// Numbered king-moving pieces that capture in a ring; see `numbers`.
    const NUMBERS: Option<&'static numbers::NumberTables<<Self::Geometry as BoardGeometry>::Bits>> =
        None;
    /// A move names a piece; its landing square is uniformly random.
    const RANDOM_DESTINATION: bool = false;

    fn forbidden_return(_state: &Self::State) -> Option<[[u16; 2]; 2]> {
        None
    }

    fn set_forbidden_return(_state: &mut Self::State, _mv: Option<[[u16; 2]; 2]>) {}

    fn chess_state(_state: &Self::State) -> &ChessState {
        unreachable!("rule has no chess state")
    }

    fn chess_state_mut(_state: &mut Self::State) -> &mut ChessState {
        unreachable!("rule has no chess state")
    }
    const HASAMI_TENBIN: bool = false;
    const TURN_SCHEDULE: &'static [u8] = &[];
    const DISTINCT_MOVERS: bool = false;
    const SPECIAL: Special = Special::None;

    fn initial_state() -> Self::State {
        Default::default()
    }

    fn special(_state: &Self::State) -> &SpecialState {
        unreachable!("rule has no special state")
    }

    fn special_mut(_state: &mut Self::State) -> &mut SpecialState {
        unreachable!("rule has no special state")
    }

    fn mirror_board(_state: &Self::State) -> <Self::Geometry as BoardGeometry>::Bits {
        unreachable!("rule has no Alice worlds")
    }

    fn cannon_modes(piece: PieceId) -> Option<(bool, bool)> {
        (Self::CANNONS && piece.0 >= 14).then_some((
            matches!(piece.0, 14 | 16 | 18..=21),
            matches!(piece.0, 15 | 17..=21),
        ))
    }

    fn xiangqi_steps() -> Option<&'static xiangqi::XiangqiSteps<Self::Geometry>> {
        None
    }

    fn xiangqi_restricted(_piece: PieceId, _color: u8, _to: usize) -> bool {
        true
    }

    fn turn_phase(_state: &Self::State) -> usize {
        0
    }

    fn spent_squares(_state: &Self::State) -> [Option<[u16; 2]>; 2] {
        [None; 2]
    }

    fn advance_turn(_state: &mut Self::State, side: u8, _to: [u16; 2]) -> u8 {
        side ^ 1
    }

    const SETUP_PLIES: u8 = 0;
    const SETUP_RANKS: usize = 0;
    const SQUEEZE: bool = false;
    const TIMED_PLIES: u8 = if Self::SQUEEZE {
        shogitter::SECOND_SQUEEZE
    } else {
        Self::SETUP_PLIES
    };

    fn initial_hands() -> [BTreeMap<String, u16>; 2] {
        Default::default()
    }

    fn squeeze_mask(_border: usize) -> <Self::Geometry as BoardGeometry>::Bits {
        <Self::Geometry as BoardGeometry>::Bits::EMPTY.complement()
    }
    /// Canonical physical reserve consumed when either face is dropped.
    fn drop_hand(id: PieceId) -> PieceId {
        id
    }
    fn droppable(id: PieceId) -> bool {
        Self::origin(id).is_none() && Self::capture_return(id) == Some(id)
    }
    /// A promotion flag describes the resulting face change, including a reverse flip.
    fn promotion_options(
        id: PieceId,
        from_rank: usize,
        to_rank: usize,
        _captured: bool,
    ) -> (bool, bool) {
        let def = &Self::PIECES[id.0 as usize];
        let can = def.promotion.is_some()
            && (from_rank < Self::PROMOTION_RANKS || to_rank < Self::PROMOTION_RANKS);
        (can, can && (Self::FORCED || to_rank < def.dead_ranks))
    }

    fn continuation(id: PieceId, delta: (isize, isize)) -> Option<&'static [(isize, isize)]>;
    /// Whether `continuation` ever answers for this piece. The others skip
    /// quiet targets in tactical generation.
    fn continues(_id: PieceId) -> bool {
        Self::LION
    }
    /// Landing squares and exchanges for the `qrecap`, `qsee` and `see`
    /// options. Needs plain captures on the squares of a move's path.
    const EXCHANGES: bool = Self::OPEN_REACH || Self::LION;
    /// Late move reductions of the `search-lmr` experiment. A move to an
    /// empty square is not quiet under a try win or forced captures.
    const REDUCE_QUIET_MOVES: bool = Self::CHECK
        && matches!(Self::SPECIAL, Special::None)
        && !Self::LION
        && !Self::TRY
        && !Self::FORCE_CAPTURE;
    /// Late move reductions also leave alone the turns of royals and of
    /// `continues` pieces, and any turn under the lion-trade restriction; and
    /// a `continues` piece within two squares of a royal counts as a check.
    const CAREFUL_LIONS: bool = false;
}
/// `CaptureRoyalRule::atoms` for a concrete geometry, built once per rule.
macro_rules! atom_tables {
    ($w:literal, $h:literal) => {
        atom_tables!(
            $w,
            $h,
            <Self as ClassicalRule>::CHECK
                || <Self as ClassicalRule>::CHECKMATE
                || <Self as ClassicalRule>::STALEMATE
        );
    };
    ($w:literal, $h:literal, $track:expr) => {
        const TRACK_KINDS: bool = $track;
        fn atoms() -> Option<&'static crate::extended::atoms::Atoms<Self::Geometry>> {
            static ATOMS: std::sync::OnceLock<crate::extended::atoms::Atoms<Rect<$w, $h>>> =
                std::sync::OnceLock::new();
            Some(ATOMS.get_or_init(crate::extended::atoms::Atoms::build::<Self>))
        }
    };
}
macro_rules! classical_rule {
    ($name:ident,$size:literal,$state:ty,$hands:ty,$id:literal,$label:literal,$dan:literal,$forced:literal,$check:literal,$stale:literal,$kings:literal,$lion:literal,$uchi:expr,$pieces:ident,$meta:ident,$inventory:ident,$initial:ident,$follow:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $name;
        impl CaptureRoyalRule for $name {
            type Geometry = Rect<$size, $size>;
            atom_tables!($size, $size);
            const CACHE_ROYALS: bool = true;
            const OPEN_REACH: bool = true;
            type State = $state;
            type Hands = $hands;
            type Placement = ClassicalPiece;
            const ID: u32 = $id;
            const PIECES: &'static [PieceDef] = $pieces;
            const INVENTORY: &'static [usize] = $inventory;
            const PROMOTION_RANKS: usize = $dan;
            fn origin(id: PieceId) -> Option<&'static str> {
                $meta[id.0 as usize].origin
            }
            fn capture_return(id: PieceId) -> Option<PieceId> {
                $meta[id.0 as usize].capture_return
            }
            fn file_limit(id: PieceId) -> usize {
                $meta[id.0 as usize].file_limit
            }
            fn ray_limit(id: PieceId, dx: isize, dy: isize) -> Option<usize> {
                $meta[id.0 as usize]
                    .limits
                    .iter()
                    .find_map(|&(x, y, n)| (x == dx && y == dy).then_some(n))
            }
            fn initial() -> Vec<ClassicalPiece> {
                $initial
                    .iter()
                    .map(|&(at, id, color)| {
                        ClassicalPiece::make(
                            at,
                            $pieces[id as usize].id,
                            color,
                            Self::origin(PieceId(id)),
                        )
                    })
                    .collect()
            }
        }
        impl ClassicalRule for $name {
            const NAME: &'static str = $label;
            const FORCED: bool = $forced;
            const CHECK: bool = $check;
            const STALEMATE: bool = $stale;
            const ONLY_KINGS: bool = $kings;
            const LION: bool = $lion;
            const BITBOARD_MOVEGEN: bool = true;
            const UCHIFU: Option<PieceId> = $uchi;
            fn continuation(
                id: PieceId,
                delta: (isize, isize),
            ) -> Option<&'static [(isize, isize)]> {
                $follow(id, delta)
            }
        }
    };
}
const LION_STEPS: &[(isize, isize)] = &[
    (-2, -2),
    (-2, -1),
    (-2, 0),
    (-2, 1),
    (-2, 2),
    (-1, -2),
    (-1, -1),
    (-1, 0),
    (-1, 1),
    (-1, 2),
    (0, -2),
    (0, -1),
    (0, 1),
    (0, 2),
    (1, -2),
    (1, -1),
    (1, 0),
    (1, 1),
    (1, 2),
    (2, -2),
    (2, -1),
    (2, 0),
    (2, 1),
    (2, 2),
];

mod special;
#[cfg(all(
    test,
    any(
        feature = "alice",
        feature = "speed",
        feature = "tokoyo",
        feature = "hanno",
        feature = "duck"
    )
))]
mod special_tests;
pub use special::*;
include!("classical/defs.rs");
#[cfg(feature = "shoshogi")]
include!("classical/sho.rs");
#[cfg(feature = "additional-rules")]
mod additional;
#[cfg(test)]
mod mop_up_tests;
#[cfg(feature = "additional-rules")]
pub use additional::*;
#[cfg(feature = "chushogi")]
pub mod chu;
#[cfg(any(
    feature = "narazu",
    feature = "nifu-ari",
    feature = "sho-kyo-left",
    feature = "sho-kyo-right",
    feature = "nakodo",
    feature = "queen-king",
    feature = "torazu-gin",
    feature = "ai-torazu-gin",
    feature = "zarikani",
    feature = "zarikani-tonbo",
    feature = "semai",
    feature = "semmai",
    feature = "hiroi",
    feature = "dobutsu",
    feature = "toruichi",
    feature = "hisha",
    feature = "kaku",
    feature = "seireigi",
    feature = "kyo-left",
    feature = "kyo-right",
    feature = "totsugeki",
    feature = "ai-happokei",
    feature = "happokei",
    feature = "patrol",
    feature = "lortap",
    feature = "shishio",
    feature = "hono-shishi",
    feature = "nigyoku"
))]
mod ordinary;
#[cfg(all(test, feature = "shoshogi"))]
mod sho_tests;
#[cfg(feature = "shoshogi")]
pub mod sho_v1;
#[cfg(any(
    feature = "narazu",
    feature = "nifu-ari",
    feature = "sho-kyo-left",
    feature = "sho-kyo-right",
    feature = "nakodo",
    feature = "queen-king",
    feature = "torazu-gin",
    feature = "ai-torazu-gin",
    feature = "zarikani",
    feature = "zarikani-tonbo",
    feature = "semai",
    feature = "semmai",
    feature = "hiroi",
    feature = "dobutsu",
    feature = "toruichi",
    feature = "hisha",
    feature = "kaku",
    feature = "seireigi",
    feature = "kyo-left",
    feature = "kyo-right",
    feature = "totsugeki",
    feature = "ai-happokei",
    feature = "happokei",
    feature = "patrol",
    feature = "lortap",
    feature = "shishio",
    feature = "hono-shishi",
    feature = "nigyoku"
))]
use ordinary::*;
#[cfg(any(
    feature = "kyoto",
    feature = "kinkei-mai",
    feature = "microshogi",
    feature = "kyoto-minishogi"
))]
mod small_flip;
#[cfg(any(
    feature = "kyoto",
    feature = "kinkei-mai",
    feature = "microshogi",
    feature = "kyoto-minishogi"
))]
use small_flip::*;
mod hasami;
mod hybrid;
#[cfg(any(
    feature = "kanashibari",
    feature = "madrasi",
    feature = "cylinder",
    feature = "reflect",
    feature = "donut",
    feature = "diamond",
    feature = "rensa",
    feature = "checker-shogi",
))]
pub mod movement;
pub use hybrid::{ChessPromotion, ChessState, ShogiVsChess, ShogiVsGo};
#[cfg(any(feature = "random-shogi", feature = "gorimuchu"))]
mod compact;
#[cfg(any(feature = "random-shogi", feature = "gorimuchu"))]
mod compact_net;
#[cfg(feature = "gorimuchu")]
pub mod fog;
mod multi_turn;
mod numbers;
mod piece_control;
#[cfg(feature = "random-shogi")]
pub mod random;
mod shogitter;
mod xiangqi;

fn standard_initial(height: u16, checker: bool) -> Vec<ClassicalPiece> {
    const BACK_RANK: [&str; 9] = ["ab", "ac", "ad", "ae", "ah", "ae", "ad", "ac", "ab"];
    let back = if height == 11 { 2 } else { 1 };
    let mut pieces = Vec::with_capacity(40);
    for (i, piece) in BACK_RANK.into_iter().enumerate() {
        let x = i as u16 + 1;
        for color in [1, 0] {
            let mut place = |rank, piece| {
                let y = if color == 1 { rank } else { height + 1 - rank };
                pieces.push(ClassicalPiece::make([x, y], piece, color, None));
            };
            place(back, piece);
            place(back + 2, "aa");
            if !checker && (x == 2 || x == 8) {
                place(back + 1, if (x == 2) == (color == 1) { "af" } else { "ag" });
            }
        }
    }
    pieces
}

/// Only unpromoted, rule-local reserve IDs can appear in a drop command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DropId<R: ClassicalRule> {
    id: PieceId,
    rule: PhantomData<R>,
}
impl<R: ClassicalRule> Serialize for DropId<R> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(R::PIECES[self.id.0 as usize].id)
    }
}
impl<'de, R: ClassicalRule> Deserialize<'de> for DropId<R> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let id = R::PIECES
            .iter()
            .enumerate()
            .find(|(i, p)| p.id == s && R::droppable(PieceId(*i as u16)))
            .map(|(i, _)| PieceId(i as u16))
            .ok_or_else(|| serde::de::Error::custom("unknown or non-droppable piece ID"))?;
        Ok(Self {
            id,
            rule: PhantomData,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields,
    bound = ""
)]
pub enum ClassicalMove<R: ClassicalRule> {
    Move {
        schema_version: u8,
        from: [u16; 2],
        path: TurnPath,
        promotion: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        promote_to: Option<ChessPromotion>,
    },
    Drop {
        schema_version: u8,
        piece: DropId<R>,
        to: [u16; 2],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<u8>,
    },
    MirrorDrop {
        schema_version: u8,
        piece: DropId<R>,
        to: [u16; 2],
    },
    Pass {
        schema_version: u8,
    },
    Designate {
        schema_version: u8,
        at: [u16; 2],
    },
}
impl<R: ClassicalRule> ClassicalMove<R> {
    pub fn board(from: [u16; 2], path: Path, promotion: bool) -> Self {
        #[cfg(feature = "checker-shogi")]
        let path = TurnPath::from_steps(&path).unwrap();
        Self::board_turn(from, path, promotion)
    }
    fn board_turn(from: [u16; 2], path: TurnPath, promotion: bool) -> Self {
        Self::Move {
            schema_version: 3,
            from,
            path,
            promotion,
            promote_to: None,
        }
    }
    fn chess_promotion(from: [u16; 2], to: [u16; 2], choice: ChessPromotion) -> Self {
        let mut mv = Self::board(from, Path::one(to), true);
        if let Self::Move { promote_to, .. } = &mut mv {
            *promote_to = Some(choice);
        }
        mv
    }
    pub fn drop(id: PieceId, to: [u16; 2]) -> Self {
        Self::drop_with_color(id, to, None)
    }
    fn drop_with_color(id: PieceId, to: [u16; 2], color: Option<u8>) -> Self {
        Self::Drop {
            schema_version: 3,
            piece: DropId {
                id,
                rule: PhantomData,
            },
            to,
            color,
        }
    }
    fn drop_color(self, default: u8) -> u8 {
        match self {
            Self::Drop {
                color: Some(color), ..
            } => color,
            _ => default,
        }
    }
    fn version(self) -> u8 {
        match self {
            Self::Move { schema_version, .. }
            | Self::Drop { schema_version, .. }
            | Self::MirrorDrop { schema_version, .. }
            | Self::Pass { schema_version }
            | Self::Designate { schema_version, .. } => schema_version,
        }
    }
    fn destination(self) -> [u16; 2] {
        match self {
            Self::Move { path, .. } => *path.last().unwrap(),
            Self::Drop { to, .. }
            | Self::MirrorDrop { to, .. }
            | Self::Designate { at: to, .. } => to,
            Self::Pass { .. } => unreachable!("pass has no destination"),
        }
    }

    fn promotes(self) -> bool {
        matches!(
            self,
            Self::Move {
                promotion: true,
                ..
            }
        )
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, bound = "")]
pub struct History<R: ClassicalRule> {
    pub initial: WirePosition<R::State, ClassicalPiece>,
    pub moves: Vec<ClassicalMove<R>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, bound = "")]
pub struct Request<R: ClassicalRule> {
    pub schema_version: u8,
    pub rule_id: u32,
    pub position: WirePosition<R::State, ClassicalPiece>,
    pub history: Option<History<R>>,
    pub pending: Option<Pending>,
}

#[cfg(not(feature = "checker-shogi"))]
pub type Pending = Prefix;

#[cfg(feature = "checker-shogi")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pending {
    Lion(Prefix),
    Checker(CheckerPrefix),
}

#[cfg(feature = "checker-shogi")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckerPrefix {
    pub from: [u16; 2],
    pub path: CheckerPath,
}

#[cfg(feature = "checker-shogi")]
impl Pending {
    fn lion(self) -> Option<Prefix> {
        match self {
            Self::Lion(prefix) => Some(prefix),
            Self::Checker(_) => None,
        }
    }

    fn squares(&self) -> ([u16; 2], &[[u16; 2]]) {
        match self {
            Self::Lion(p) => (p.from, core::slice::from_ref(&p.via)),
            Self::Checker(p) => (p.from, &p.path),
        }
    }
}

fn pending_squares(pending: &Pending) -> ([u16; 2], &[[u16; 2]]) {
    #[cfg(feature = "checker-shogi")]
    return pending.squares();
    #[cfg(not(feature = "checker-shogi"))]
    return (pending.from, core::slice::from_ref(&pending.via));
}

fn fold_pending(pending: Pending, mut hash: u64) -> u64 {
    let (from, path) = pending_squares(&pending);
    for n in from.into_iter().chain(path.iter().flatten().copied()) {
        hash = hash.rotate_left(7) ^ u64::from(n).wrapping_mul(0x9e3779b97f4a7c15);
    }
    hash
}
thread_local! {
    /// Lets matches compare searches with and without `Position::mop_up`.
    static MOP_UP_OFF: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}
/// Turn the decided-endgame score off (or back on) for searches on this
/// thread. For experiments only; it is on by default.
pub fn set_mop_up_enabled(enabled: bool) {
    MOP_UP_OFF.with(|c| c.set(!enabled));
}
#[cfg(test)]
thread_local! {
    static IN_ESCAPE: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}
/// Reusable validation state of one move generation call.
struct Scratch<R: CaptureRoyalRule> {
    /// A copy of the generating position, restored after each candidate.
    board: Option<Position<R>>,
    /// The royal source square and `classical_royal_map` result.
    royal_map: Option<(usize, <R::Geometry as BoardGeometry>::Bits)>,
    targets: Vec<usize>,
    has_nifu: Option<bool>,
    /// Epoxy membership is shared by all destinations from the current source.
    epoxy_group: Option<<R::Geometry as BoardGeometry>::Bits>,
}
/// Whether the side to move has a royal attacked, ignoring capture support,
/// and its pin candidates.
type Safety<R> = Option<(
    bool,
    <<R as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits,
)>;
const fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
/// Static shape of every ray direction in a rule's piece set.
trait RayShape {
    /// Every ray is orthogonal or diagonal.
    const LINE_RAYS: bool;
    /// Every ray advances one lattice step along its line.
    const PRIMITIVE_RAYS: bool;
}
const fn ray_shape(pieces: &[PieceDef]) -> (bool, bool) {
    let (mut line, mut primitive) = (true, true);
    let mut i = 0;
    while i < pieces.len() {
        let rays = pieces[i].rays;
        let mut j = 0;
        while j < rays.len() {
            let (x, y) = (rays[j].0.unsigned_abs(), rays[j].1.unsigned_abs());
            line &= x == 0 || y == 0 || x == y;
            primitive &= gcd(x, y) == 1;
            j += 1;
        }
        i += 1;
    }
    (line, primitive)
}
impl<R: CaptureRoyalRule> RayShape for R {
    const LINE_RAYS: bool = ray_shape(R::PIECES).0;
    const PRIMITIVE_RAYS: bool = ray_shape(R::PIECES).1;
}
fn lion<R: ClassicalRule>(c: Cell) -> bool {
    matches!(R::PIECES[c.piece.0 as usize].id, "bl" | "dh")
}
impl<R: ClassicalRule> Position<R> {
    /// The score of a decided endgame for every evaluator, as in Heian:
    /// handcrafted material and mobility plus `mop_up`. `None` when the rule
    /// has drops or the endgame is not decided; callers then use their own
    /// evaluation (handcrafted or NNUE).
    pub fn decided_evaluate(&self) -> Option<i32> {
        let enabled = R::MOP_UP && !MOP_UP_OFF.with(|c| c.get());
        let bonus = enabled.then(|| self.mop_up()).flatten()?;
        Some((self.evaluate() + bonus).clamp(-MATE + 1000, MATE - 1000))
    }
    /// Decided endgames, after Heian's mop-up (haitaka 49cce17): when the
    /// weaker side has at most `MAX_WEAK` non-royal pieces and the stronger side has
    /// more (two more, unless the weaker side has royals only), return a bonus
    /// for the stronger side, plus rewards for driving each weaker royal to
    /// the edge and bringing the stronger royals and pieces next to it.
    /// Side to move's view; `None` when the endgame is not decided.
    pub fn mop_up(&self) -> Option<i32> {
        const DECIDED: i32 = 1000;
        const EDGE: i32 = 10;
        const ROYAL_NEAR: i32 = 15;
        const PIECE_NEAR: i32 = 4;
        // Heian uses 2. Shoshogi's stepping pieces stall with more left:
        // 8 cut capped self-play games 30 -> 16 of 128 and scored +103 Elo
        // against no mop-up (2: +72); counting a second royal did worse.
        const MAX_WEAK: i32 = 8;
        let pieces = |c: u8| self.occupied[c as usize].count() as i32 - self.royals(c) as i32;
        let us = self.side;
        let (ours, theirs) = (pieces(us), pieces(us ^ 1));
        let (strong, weak_count, strong_count) = if ours > theirs {
            (us, theirs, ours)
        } else if theirs > ours {
            (us ^ 1, ours, theirs)
        } else {
            return None;
        };
        if weak_count > MAX_WEAK || (weak_count > 0 && strong_count < weak_count + 2) {
            return None;
        }
        let (w, h) = (R::Geometry::WIDTH as i32, R::Geometry::HEIGHT as i32);
        let far = w.max(h) - 1;
        let xy = |i: usize| {
            let (x, y) = R::Geometry::coordinates(i).unwrap();
            (x as i32, y as i32)
        };
        let chebyshev =
            |(ax, ay): (i32, i32), (bx, by): (i32, i32)| (ax - bx).abs().max((ay - by).abs());
        let mut weak_royals = Vec::with_capacity(2);
        let mut strong_royals = Vec::with_capacity(2);
        let mut strong_pieces = Vec::with_capacity(8);
        for (i, cell) in self.cells.iter().enumerate() {
            let Some(c) = cell else { continue };
            let royal = Self::def(*c).royal;
            match (c.color == strong, royal) {
                (false, true) => weak_royals.push(xy(i)),
                (true, true) => strong_royals.push(xy(i)),
                (true, false) => strong_pieces.push(xy(i)),
                (false, false) => {}
            }
        }
        let mut bonus = DECIDED;
        for &weak in &weak_royals {
            // Twice the Manhattan distance from the centre: 0 there, w + h - 2 in a corner.
            bonus += EDGE * ((2 * weak.0 - (w - 1)).abs() + (2 * weak.1 - (h - 1)).abs());
            if let Some(d) = strong_royals.iter().map(|&s| chebyshev(s, weak)).min() {
                bonus += ROYAL_NEAR * (far - d);
            }
        }
        for &p in &strong_pieces {
            if let Some(d) = weak_royals.iter().map(|&k| chebyshev(p, k)).min() {
                bonus += PIECE_NEAR * (far - d);
            }
        }
        Some(if strong == us { bonus } else { -bonus })
    }
    /// Movement tables, when per-piece bitboards are kept as well.
    #[inline]
    fn tracked(&self) -> Option<&'static crate::extended::atoms::Atoms<R::Geometry>> {
        if self.kinds.is_empty() {
            None
        } else {
            R::atoms()
        }
    }
    /// The squares of `color`'s pieces that `test` accepts.
    fn squares_where(
        &self,
        color: u8,
        test: impl Fn(PieceId) -> bool,
    ) -> <R::Geometry as BoardGeometry>::Bits {
        let mut left = self.occupied[color as usize];
        let mut found = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        while let Some(at) = left.pop_first() {
            if self.cells[at].is_some_and(|c| test(c.piece)) {
                found.insert(at);
            }
        }
        found
    }
    /// An enemy `continues` piece within two squares of `color`'s royals,
    /// wherever its path is blocked.
    fn lion_near_royal(&self, color: u8) -> bool {
        let royal = |c: &Cell| Self::def(*c).royal;
        let mut royals = [(0, 0); 8];
        let mut count = 0;
        let mut own = self.occupied[color as usize];
        while let Some(at) = own.pop_first() {
            if self.cells[at].as_ref().is_some_and(royal) && count < royals.len() {
                royals[count] = R::Geometry::coordinates(at).unwrap();
                count += 1;
            }
        }
        let mut enemies = self.occupied[(color ^ 1) as usize];
        while let Some(at) = enemies.pop_first() {
            if R::continues(self.cells[at].unwrap().piece) {
                let (x, y) = R::Geometry::coordinates(at).unwrap();
                if royals[..count]
                    .iter()
                    .any(|&(u, v)| x.abs_diff(u).max(y.abs_diff(v)) <= 2)
                {
                    return true;
                }
            }
        }
        false
    }
    fn protected_classical_lion(&self, target: usize, capturing: u8, remove: usize) -> bool {
        if R::TOPOLOGY == atoms::Topology::Flat
            && R::layered_attacks().is_none()
            && let Some(atoms) = R::atoms()
        {
            // Lift `remove` off without copying the position.
            let occupied = self.occupied[0].union(self.occupied[1]).without(remove);
            let mut defenders = self.occupied[(capturing ^ 1) as usize].without(remove);
            let mut protected = false;
            while let Some(from) = defenders.pop_first() {
                let c = self.cells[from].unwrap();
                let square = <R::Geometry as BoardGeometry>::Bits::EMPTY.with(target);
                if atoms.attacks_within(c.piece, c.color, from, occupied, square)
                    != <R::Geometry as BoardGeometry>::Bits::EMPTY
                {
                    protected = true;
                    break;
                }
            }
            #[cfg(test)]
            assert_eq!(
                protected,
                self.protected_classical_lion_walk(target, capturing, remove)
            );
            return protected;
        }
        self.protected_classical_lion_walk(target, capturing, remove)
    }
    fn protected_classical_lion_walk(&self, target: usize, capturing: u8, remove: usize) -> bool {
        let mut p = self.clone();
        p.set_cell_scratch(remove, None);
        p.cells.iter().enumerate().any(|(i, c)| {
            c.is_some_and(|c| {
                c.color != capturing && p.geometric_targets(i, c, true).contains(&target)
            })
        })
    }
    fn classical_capture_allowed(
        &self,
        original: &Self,
        from: usize,
        to: usize,
        first: Option<(usize, Option<Cell>)>,
    ) -> bool {
        let Some(victim) = self.cells[to] else {
            return true;
        };
        let mover = self.cells[from].unwrap();
        if R::SPECIAL == Special::Hanno && mover.piece == PieceId(14) {
            return victim.color == mover.color && victim.piece != mover.piece;
        }
        if self.continuing_speed()
            || victim.color == mover.color
            || !self.capture_allowed_at(from, to)
        {
            return false;
        }
        // The king may recapture when the ordinary king-safety test passes.
        if R::NO_RECAPTURE
            && !Self::def(mover).royal
            && self.state.last_destination() == Some(Self::at(to))
        {
            return false;
        }
        if R::FOXON_LION_CAPTURES && lion::<R>(mover) && lion::<R>(victim) {
            let behind = if victim.color == 0 { 1 } else { -1 };
            let pawn = |cell: Cell| Self::def(cell).id == "aa";
            if let Some((_, first_victim)) = first {
                // The pawn behind the lion may have been removed by hop one.
                let behind_to = R::Geometry::offset(to, 0, behind);
                return !behind_to.is_some_and(|at| self.cells[at].is_some_and(pawn))
                    && !first_victim.is_some_and(|cell| {
                        pawn(cell)
                            && R::Geometry::offset(from, 0, if cell.color == 0 { -1 } else { 1 })
                                == Some(to)
                    });
            }
            let (x, y) = R::Geometry::coordinates(from).unwrap();
            let (u, v) = R::Geometry::coordinates(to).unwrap();
            return x.abs_diff(u).max(y.abs_diff(v)) == 1
                || !R::Geometry::offset(to, 0, behind)
                    .is_some_and(|at| self.cells[at].is_some_and(pawn));
        }
        if !R::LION_CAPTURE_RULES || !lion::<R>(victim) {
            return true;
        }
        if !lion::<R>(mover) {
            return !self.state.senjishi();
        }
        let source = first.map_or(from, |(source, _)| source);
        let (x, y) = R::Geometry::coordinates(source).unwrap();
        let (u, v) = R::Geometry::coordinates(to).unwrap();
        if x.abs_diff(u).max(y.abs_diff(v)) == 1 {
            return true;
        }
        if let Some((_, Some(first_victim))) = first {
            if !matches!(Self::def(first_victim).id, "aa" | "cq") {
                return true;
            }
            // A captured pawn or go-between still counts if it defended the lion itself.
            if original
                .geometric_targets(from, first_victim, true)
                .contains(&to)
            {
                return false;
            }
        }
        !self.protected_classical_lion(to, mover.color, from)
    }
    fn classical_hop(&mut self, from: usize, to: usize) {
        self.classical_hop_with::<true>(from, to);
    }
    /// With `KEY` false, `key` goes stale: for a scratch copy only.
    fn classical_hop_with<const KEY: bool>(&mut self, from: usize, to: usize) {
        self.classical_hop_capture::<KEY>(from, to, to);
    }

    fn classical_hop_capture<const KEY: bool>(
        &mut self,
        from: usize,
        to: usize,
        capture_at: usize,
    ) {
        let mover = self.cells[from].unwrap();
        let victim = self.cells[capture_at];
        if R::LION_CAPTURE_RULES {
            self.state
                .set_senjishi(victim.is_some_and(lion::<R>) && !lion::<R>(mover));
        }
        if R::Hands::ENABLED {
            if let Some(victim) = victim {
                if let Some(id) = R::captured_reserve(victim.piece, victim.color) {
                    let owner = if R::SPECIAL == Special::Hanno && victim.color == mover.color {
                        mover.color ^ 1
                    } else {
                        mover.color
                    };
                    self.classical_add_reserve::<KEY>(owner, id);
                }
            }
        }
        if KEY {
            if capture_at != to {
                self.set_cell(capture_at, None);
            }
            self.set_cell(from, None);
            self.set_cell(to, Some(mover));
        } else {
            self.set_cell_scratch(from, None);
            self.set_cell_scratch(to, Some(mover));
        }
    }
    fn classical_add_reserve<const KEY: bool>(&mut self, owner: u8, id: PieceId) {
        let old = self.hands.count(owner, id);
        let count = if R::UNLIMITED_RESERVE == Some(id) {
            if owner == 1 {
                return;
            }
            old.saturating_add(1)
        } else {
            old.checked_add(1).expect("validated inventory")
        };
        if KEY {
            self.set_hand(owner, id, count);
        } else {
            self.hands.set(owner, id, count);
        }
    }

    fn classical_apply(&self, mv: ClassicalMove<R>) -> Self {
        let mut next = self.clone();
        next.classical_play(mv);
        next
    }
    /// Apply `mv` to this position in place.
    fn classical_play(&mut self, mv: ClassicalMove<R>) {
        if !R::MOVE_EFFECTS.is_empty() {
            let legal = self.play_with_effects::<true>(mv, None);
            debug_assert!(legal);
            return;
        }
        if R::NO_RECAPTURE {
            let to = match mv {
                ClassicalMove::Move { path, .. } => *path.last().unwrap(),
                ClassicalMove::Drop { to, .. } => to,
                _ => unreachable!(),
            };
            self.state.set_last_destination(to);
        }
        if R::ALL_IN {
            let reverse = match mv {
                ClassicalMove::Move {
                    from,
                    path,
                    promotion: false,
                    ..
                } if self.cells[Self::idx(path[0])].is_none() => Some([path[0], from]),
                _ => None,
            };
            R::set_forbidden_return(&mut self.state, reverse);
        }
        let speed_capture = R::SPECIAL == Special::Speed
            && matches!(mv,
            ClassicalMove::Move { path, .. } if self.cells[Self::idx(path[0])].is_some());
        let next = self;
        match mv {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                promote_to,
                ..
            } => {
                let mut from = Self::idx(from);
                let destination = Self::idx(path[0]);
                if R::GO_HYBRID && next.side == 1 {
                    next.go_capture(Some(from), destination);
                }
                if R::HASAMI {
                    let mut victims = next.hasami_victims(from, Self::idx(path[0]));
                    while let Some(at) = victims.pop_first() {
                        next.set_cell(at, None);
                    }
                }
                for &to in path.iter() {
                    let to = Self::idx(to);
                    #[cfg(feature = "checker-shogi")]
                    if R::CHECKER
                        && let Some(victim) = next.checker_victim(from, to)
                    {
                        next.classical_hop_capture::<true>(from, to, victim);
                        from = to;
                        continue;
                    }
                    if R::CHESS_HYBRID {
                        next.chess_play_board(from, to);
                    } else {
                        next.special_before_hop(from, to);
                        next.classical_hop(from, to);
                    }
                    from = to;
                }
                if promotion {
                    let mut c = next.cells[from].unwrap();
                    c.piece = Self::promoted_piece(c, promote_to);
                    next.set_cell(from, Some(c));
                }
            }
            ClassicalMove::Drop { piece, to, .. } | ClassicalMove::MirrorDrop { piece, to, .. } => {
                let side = mv.drop_color(next.active_color());
                let stone = R::UNLIMITED_RESERVE == Some(piece.id);
                if !stone || side == 0 {
                    let hand = R::drop_hand(piece.id);
                    next.set_hand(side, hand, next.hands.count(side, hand) - 1);
                }
                if R::CHESS_HYBRID {
                    R::chess_state_mut(&mut next.state).en_passant = None;
                }
                if R::GO_HYBRID && side == 1 {
                    next.go_capture(None, Self::idx(to));
                }
                if R::SETUP_RANKS == 1
                    && next.in_setup()
                    && let Some(other) = Self::other_major(piece.id)
                {
                    next.set_hand(side, other, next.hands.count(side, other) - 1);
                }
                next.set_cell(
                    Self::idx(to),
                    Some(Cell {
                        piece: piece.id,
                        color: if stone { 1 } else { side },
                    }),
                );
                if matches!(mv, ClassicalMove::MirrorDrop { .. }) {
                    next.set_mirror(Self::idx(to));
                }
            }
            ClassicalMove::Pass { .. } => {}
            ClassicalMove::Designate { at, .. } => next.nominate(at),
        }
        if R::TIMED_PLIES != 0 {
            next.advance_ply();
        }
        next.side = if R::SPECIAL != Special::None {
            next.special_next_side(mv, speed_capture)
        } else if R::TURN_SCHEDULE.is_empty() {
            next.side ^ 1
        } else {
            R::advance_turn(&mut next.state, next.side, mv.destination())
        };
    }
    fn promoted_piece(cell: Cell, choice: Option<ChessPromotion>) -> PieceId {
        if R::CHESS_HYBRID
            && let Some(choice) = choice
        {
            return choice.piece();
        }
        Self::def(cell).promotion.unwrap()
    }

    fn classical_capture_outcome(&self) -> Outcome {
        if R::SPECIAL == Special::Tokoyo {
            self.tokoyo_outcome()
        } else if R::NUMBERS.is_some() {
            self.number_outcome()
        } else if R::HASAMI {
            for color in 0..2 {
                if self.occupied[color].count() <= 4 {
                    return Outcome::win(color as u8 ^ 1);
                }
            }
            Outcome::ONGOING
        } else if self.in_setup() {
            Outcome::ONGOING
        } else if R::SQUEEZE && self.royals(0) == 0 && self.royals(1) == 0 {
            Outcome::DRAW
        } else {
            self.effect_capture_outcome()
        }
    }
    fn classical_file_allowed(&self, to: usize) -> bool {
        if let Some(atoms) = self.tracked() {
            let c = self.cells[to].unwrap();
            let limit = atoms.file_limit[c.piece.0 as usize];
            let allowed = limit == 0 || {
                atoms.file_count(&self.kinds, c.piece, c.color, R::file_index(to)) <= limit
            };
            #[cfg(test)]
            assert_eq!(allowed, self.classical_file_allowed_walk(to));
            return allowed;
        }
        self.classical_file_allowed_walk(to)
    }
    fn classical_file_allowed_walk(&self, to: usize) -> bool {
        let c = self.cells[to].unwrap();
        let limit = R::file_limit(c.piece);
        if limit == 0 {
            return true;
        }
        if R::DIAGONAL_FILES {
            return self.diagonal_count(to, c.color, c.piece, None) <= limit;
        }
        let start = to / R::LOCAL_RANKS * R::LOCAL_RANKS;
        self.cells[start..start + R::LOCAL_RANKS]
            .iter()
            .flatten()
            .filter(|v| v.color == c.color && Self::def(**v).id == Self::def(c).id)
            .count()
            <= limit
    }
    /// Match geometric_targets(from, c, false) for one destination, without
    /// allocating all destinations. This is geometry, not move/check legality.
    fn classical_attacks_square(&self, from: usize, c: Cell, to: usize) -> bool {
        if from == to
            || self.suppressed_knight(from, c)
            || self.cells[to].is_some_and(|v| v.color == c.color)
        {
            return false;
        }
        if let Some(layered) = R::layered_attacks() {
            return layered.reaches(
                c.piece,
                c.color,
                from,
                to,
                self.occupied[0].union(self.occupied[1]),
            );
        }
        if let Some(atoms) = R::atoms() {
            if R::XIANGQI || R::cannon_modes(c.piece).is_some() {
                return self.classical_destinations(from, c).contains(to);
            }
            let hit = atoms
                .attacks(
                    c.piece,
                    c.color,
                    from,
                    self.occupied[0].union(self.occupied[1]),
                )
                .contains(to);
            #[cfg(test)]
            assert_eq!(hit, self.classical_attacks_square_walk(from, c, to));
            return hit;
        }
        self.classical_attacks_square_walk(from, c, to)
    }
    fn classical_attacks_square_walk(&self, from: usize, c: Cell, to: usize) -> bool {
        let sign = if c.color == 0 { 1 } else { -1 };
        let def = Self::def(c);
        let (fx, fy) = R::Geometry::coordinates(from).unwrap();
        let (tx, ty) = R::Geometry::coordinates(to).unwrap();
        let (x, y) = (
            (tx as isize - fx as isize) * sign,
            (ty as isize - fy as isize) * sign,
        );
        if (R::WRAP_ROYAL_FILES
            && def.royal
            && def.steps.iter().any(|&(dx, dy)| {
                R::step_destination(c.piece, from, dx * sign, dy * sign) == Some(to)
            }))
            || def.steps.contains(&(x, y))
        {
            return true;
        }
        for &(dx, dy) in def.rays {
            let distance = if <R as RayShape>::LINE_RAYS && <R as RayShape>::PRIMITIVE_RAYS {
                // Unit rays: no division by a runtime direction.
                let distance = x.abs().max(y.abs());
                if x != dx * distance || y != dy * distance {
                    continue;
                }
                distance
            } else if dx != 0 {
                if x % dx != 0 {
                    continue;
                }
                x / dx
            } else {
                if x != 0 || dy == 0 || y % dy != 0 {
                    continue;
                }
                y / dy
            };
            if distance <= 0 || x != dx * distance || y != dy * distance {
                continue;
            }
            if R::ray_limit(c.piece, dx, dy).is_some_and(|limit| distance as usize > limit) {
                continue;
            }
            let mut at = from;
            let mut blocked = false;
            for _ in 1..distance {
                at = R::Geometry::offset(at, dx * sign, dy * sign).unwrap();
                if self.cells[at].is_some() {
                    blocked = true;
                    break;
                }
            }
            if !blocked {
                return true;
            }
        }
        false
    }
    /// Same answer as core `attacked`, including rule capture restrictions,
    /// without allocating every enemy destination list.
    fn classical_attacked_direct(&self, color: u8) -> bool {
        self.classical_attacked_by::<true>(color)
    }
    /// With `SUPPORT` false, capture-support conditions are ignored: then a
    /// royal can be attacked only where this reports an attack.
    fn classical_attacked_by<const SUPPORT: bool>(&self, color: u8) -> bool {
        if let Some(layered) = R::layered_attacks() {
            let own = self.occupied[color as usize];
            let occupied = own.union(self.occupied[(color ^ 1) as usize]);
            return layered
                .royal_safety::<false>(color, &self.kinds, occupied, own)
                .0;
        }
        if R::CANNONS {
            // Adding or removing a screen can create a cannon attack.
            return self.classical_attacked_by_walk::<SUPPORT>(color);
        }
        let Some(atoms) = self.tracked() else {
            return self.classical_attacked_by_walk::<SUPPORT>(color);
        };
        let occupied = self.occupied[0].union(self.occupied[1]);
        let mut attacked = false;
        'royals: for (id, def) in R::PIECES.iter().enumerate() {
            if !def.royal {
                continue;
            }
            let mut royals = self.kinds[id * 2 + color as usize];
            while let Some(to) = royals.first() {
                royals = royals.without(to);
                if R::UNRESTRICTED_CHECK_ATTACKS {
                    let attacked_here = if R::PREPARE_STEP_SOURCES {
                        atoms.any_unrestricted_attacker::<true>(
                            &self.kinds,
                            &self.cells,
                            color,
                            to,
                            occupied,
                        )
                    } else {
                        atoms.any_unrestricted_attacker::<false>(
                            &self.kinds,
                            &self.cells,
                            color,
                            to,
                            occupied,
                        )
                    };
                    if attacked_here {
                        attacked = true;
                        break 'royals;
                    }
                    continue;
                }
                if R::TOPOLOGY != atoms::Topology::Flat {
                    if atoms.topology_attacked(&self.kinds, color ^ 1, to, occupied) {
                        return true;
                    }
                    continue;
                }
                let mut attackers = atoms.attackers(&self.kinds, color, to, occupied);
                while let Some(from) = attackers.first() {
                    attackers = attackers.without(from);
                    let c = self.cells[from].unwrap();
                    if self.suppressed_knight(from, c) {
                        continue;
                    }
                    if R::RENSA
                        && atoms.attackers(&self.kinds, color, from, occupied)
                            == <R::Geometry as BoardGeometry>::Bits::EMPTY
                    {
                        continue;
                    }
                    if if SUPPORT {
                        self.capture_allowed_at(from, to)
                    } else {
                        R::capture_allowed(c.piece, PieceId(id as u16), color)
                    } {
                        attacked = true;
                        break 'royals;
                    }
                }
            }
        }
        #[cfg(test)]
        if R::TOPOLOGY == atoms::Topology::Flat && !R::RENSA {
            assert_eq!(attacked, self.classical_attacked_by_walk::<SUPPORT>(color));
        }
        attacked
    }
    fn classical_attacked_by_walk<const SUPPORT: bool>(&self, color: u8) -> bool {
        let mut royals = self.occupied[color as usize];
        while let Some(to) = royals.first() {
            royals = royals.without(to);
            if !Self::def(self.cells[to].unwrap()).royal {
                continue;
            }
            let mut enemies = self.occupied[(color ^ 1) as usize];
            while let Some(from) = enemies.first() {
                enemies = enemies.without(from);
                let c = self.cells[from].unwrap();
                if self.classical_attacks_square(from, c, to)
                    && if SUPPORT {
                        self.capture_allowed_at(from, to)
                    } else {
                        R::capture_allowed(c.piece, self.cells[to].unwrap().piece, color)
                    }
                {
                    return true;
                }
            }
        }
        false
    }
    fn classical_attacked(&self, color: u8) -> bool {
        if R::NUMBERS.is_some() {
            return self.number_threatened(color);
        }
        if R::SPECIAL != Special::None {
            return self.special_threatened(color);
        }
        if R::NEUTRAL_PIECE.is_some() || R::MOVE_EFFECTS.contains(&MoveEffect::Epoxy) {
            return self.effect_attacked(color);
        }
        #[cfg(feature = "checker-shogi")]
        if R::CHECKER {
            return self.checker_attacked(color);
        }
        let attacked = self.classical_attacked_direct(color);
        #[cfg(test)]
        if R::TOPOLOGY == atoms::Topology::Flat
            && !R::RENSA
            && !R::CHECKER
            && !R::SQUEEZE
            && !R::CANNONS
        {
            assert_eq!(attacked, self.attacked(color));
        }
        attacked
    }
    /// Whether `color`'s royals are attacked in this position, reached from
    /// `before` by `mv`. If no royal was attacked before, ignoring capture
    /// support, a non-royal move can only add an attack by vacating a ray
    /// square of an enemy slider, and a drop can only block. `royal_map`, when
    /// given, holds every such enemy attack with the moving royal lifted off
    /// the board. Other royal moves or placements take the full query, as
    /// do mapped royal destinations under capture-support rules.
    fn classical_checked_after(
        &self,
        before: &Self,
        mv: ClassicalMove<R>,
        color: u8,
        safety: Safety<R>,
        royal_map: Option<<R::Geometry as BoardGeometry>::Bits>,
    ) -> bool {
        if R::LOCAL_RANKS != R::Geometry::HEIGHT {
            return self.classical_attacked(color);
        }
        let fast = (|| {
            let (in_check, pins) = safety?;
            if in_check {
                return None;
            }
            match mv {
                ClassicalMove::Drop { to, .. } => {
                    let placed = self.cells[Self::idx(to)].unwrap();
                    (!Self::def(placed).royal).then_some(false)
                }
                ClassicalMove::Move { from, path, .. } => {
                    let from = Self::idx(from);
                    let to = Self::index(*path.last().unwrap()).unwrap();
                    if Self::def(before.cells[from].unwrap()).royal
                        || Self::def(self.cells[to].unwrap()).royal
                    {
                        // Other royals can only be uncovered through the source;
                        // a slider behind the moved royal attacked it unless the
                        // rule forbids that capture, so this is rarely reached.
                        return royal_map.and_then(|map| {
                            if !map.contains(to) {
                                Some(
                                    before.royals(color) > 1
                                        && self.classical_discovered(color, from),
                                )
                            } else {
                                (R::CAPTURE_SUPPORT == 0).then_some(true)
                            }
                        });
                    }
                    // Squares that lost a piece: the source and any captured
                    // intermediate square. Own ones matter only if pinned.
                    let mut attacked = false;
                    for at in core::iter::once(from).chain(path.iter().map(|&at| Self::idx(at))) {
                        let Some(old) = before.cells[at] else {
                            continue;
                        };
                        attacked |= self.cells[at].is_none()
                            && (old.color != color || pins.contains(at))
                            && self.classical_discovered(color, at);
                    }
                    Some(attacked)
                }
                _ => unreachable!(),
            }
        })();
        let attacked = fast.unwrap_or_else(|| self.classical_attacked(color));
        #[cfg(test)]
        if !R::SQUEEZE && !R::CANNONS {
            assert_eq!(attacked, self.attacked(color));
        }
        attacked
    }
    /// `color`'s non-royal pieces that are the only piece on an enemy ray
    /// before one of `color`'s royals. Only these can uncover an attack.
    fn classical_pin_candidates(&self, color: u8) -> <R::Geometry as BoardGeometry>::Bits {
        let Some(atoms) = R::atoms() else {
            return self.classical_pin_candidates_walk(color);
        };
        let own = self.occupied[color as usize];
        let mut royals = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        let mut rest = own;
        while let Some(at) = rest.first() {
            rest = rest.without(at);
            if Self::def(self.cells[at].unwrap()).royal {
                royals.insert(at);
            }
        }
        let pins = atoms.pin_candidates(
            self.occupied[(color ^ 1) as usize],
            own,
            royals,
            |at| self.cells[at].unwrap().piece,
            color ^ 1,
        );
        #[cfg(test)]
        assert_eq!(pins, self.classical_pin_candidates_walk(color));
        pins
    }
    fn classical_pin_candidates_walk(&self, color: u8) -> <R::Geometry as BoardGeometry>::Bits {
        let mut pins = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        let mut enemies = self.occupied[(color ^ 1) as usize];
        while let Some(from) = enemies.first() {
            enemies = enemies.without(from);
            let c = self.cells[from].unwrap();
            let sign = if c.color == 0 { 1 } else { -1 };
            for &(dx, dy) in Self::def(c).rays {
                let limit = R::ray_limit(c.piece, dx, dy).unwrap_or(usize::MAX);
                let (mut at, mut first) = (from, None);
                for _ in 0..limit {
                    let Some(next) = R::Geometry::offset(at, dx * sign, dy * sign) else {
                        break;
                    };
                    at = next;
                    let Some(v) = self.cells[at] else {
                        continue;
                    };
                    if v.color != color {
                        break;
                    }
                    let royal = Self::def(v).royal;
                    match first {
                        None if !royal => first = Some(at),
                        Some(pinned) if royal => {
                            pins.insert(pinned);
                            break;
                        }
                        _ => break,
                    }
                }
            }
        }
        pins
    }
    /// Whether an enemy slider attacks one of `color`'s royals through the
    /// now-empty square `vacated`. Every ray square lies on the segment from
    /// the slider to the royal, so only pieces beyond `vacated` on the
    /// royal-to-`vacated` line can have gained an attack.
    fn classical_discovered(&self, color: u8, vacated: usize) -> bool {
        let (fx, fy) = R::Geometry::coordinates(vacated).unwrap();
        let mut royals = self.occupied[color as usize];
        while let Some(king) = royals.first() {
            royals = royals.without(king);
            if !Self::def(self.cells[king].unwrap()).royal {
                continue;
            }
            let (kx, ky) = R::Geometry::coordinates(king).unwrap();
            let (wx, wy) = (fx as isize - kx as isize, fy as isize - ky as isize);
            if <R as RayShape>::LINE_RAYS && wx != 0 && wy != 0 && wx.abs() != wy.abs() {
                continue;
            }
            let g = gcd(wx.unsigned_abs(), wy.unsigned_abs()) as isize;
            let (ux, uy) = (wx / g, wy / g);
            let mut at = vacated;
            while let Some(next) = R::Geometry::offset(at, ux, uy) {
                at = next;
                let Some(c) = self.cells[at] else {
                    continue;
                };
                if c.color != color
                    && !Self::def(c).rays.is_empty()
                    && self.classical_attacks_square(at, c, king)
                    && self.capture_allowed_at(at, king)
                {
                    return true;
                }
                // With unit-step rays, this piece blocks everything beyond it.
                if <R as RayShape>::PRIMITIVE_RAYS {
                    break;
                }
            }
        }
        false
    }
    #[cfg(test)]
    fn classical_acceptable(
        &self,
        mv: ClassicalMove<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        self.classical_acceptable_known(
            mv,
            None,
            &mut Scratch {
                board: None,
                royal_map: None,
                targets: Vec::new(),
                has_nifu: None,
                epoxy_group: None,
            },
            stop,
        )
    }
    /// `safety` is this position's own-royal attack state and pin candidates, when known.
    fn classical_acceptable_known(
        &self,
        mv: ClassicalMove<R>,
        safety: Safety<R>,
        scratch: &mut Scratch<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        if !R::MOVE_EFFECTS.is_empty() {
            return Some(self.effect_move_legal(mv, scratch));
        }
        if R::KOKOSE || R::ALL_IN {
            return self.control_move_legal(mv, safety, scratch, stop);
        }
        if R::XIANGQI {
            let ClassicalMove::Move { from, path, .. } = mv else {
                return Some(false);
            };
            return Some(self.xiangqi_no_facing(Self::idx(from), Self::idx(path[0])));
        }
        if self.in_setup() {
            let ClassicalMove::Drop { piece, to, .. } = mv else {
                return Some(false);
            };
            let to = Self::idx(to);
            return Some(
                self.setup_drop_allowed(piece.id, to)
                    && self.classical_simple_file(None, to, piece.id),
            );
        }
        if self.shrinks_next() {
            return self.classical_acceptable_at_shrink(mv, stop);
        }
        if matches!(R::SPECIAL, Special::Speed | Special::Hanno) {
            return self.special_check_legal(mv, scratch, stop);
        }
        if R::SPECIAL == Special::Alice {
            let (piece, to, mirror) = match mv {
                ClassicalMove::Move {
                    from,
                    path,
                    promotion,
                    ..
                } => {
                    if promotion {
                        return Some(true);
                    }
                    let from = Self::idx(from);
                    (self.cells[from].unwrap().piece, path[0], !self.mirror(from))
                }
                ClassicalMove::Drop { piece, to, .. } => (piece.id, to, false),
                ClassicalMove::MirrorDrop { piece, to, .. } => (piece.id, to, true),
                _ => unreachable!(),
            };
            return Some(self.alice_file_allowed(piece, Self::idx(to), mirror));
        }
        if R::CHESS_HYBRID
            && let ClassicalMove::Move { from, path, .. } = mv
        {
            let (from, to) = (Self::idx(from), Self::idx(path[0]));
            if self.en_passant_victim(from, to).is_some() || self.castle_rook(from, to).is_some() {
                return self.classical_acceptable_copy(mv, stop);
            }
        }
        if R::GO_HYBRID && self.side == 0 && !self.go_legal_shogi_action(mv) {
            return Some(false);
        }
        // Callers poll `stop` per piece; candidates are cheap to validate.
        // For check-free rules, legal generation has already validated every
        // hop/capture. Own file counts change only at the mover's start/end.
        // Keep the copied validation path for check and pawn-drop-mate rules.
        if !R::CHECK
            && !matches!(mv, ClassicalMove::Drop { piece, .. } if Some(piece.id) == R::UCHIFU)
        {
            let (piece, color, to, previous) = match mv {
                ClassicalMove::Move {
                    from,
                    path,
                    promotion,
                    ..
                } => {
                    let from = Self::idx(from);
                    let c = self.cells[from].unwrap();
                    let piece = if promotion {
                        Self::def(c).promotion.unwrap()
                    } else {
                        c.piece
                    };
                    (
                        piece,
                        c.color,
                        Self::index(*path.last().unwrap()).unwrap(),
                        Some((from, c.piece)),
                    )
                }
                ClassicalMove::Drop { piece, to, .. } => (piece.id, self.side, Self::idx(to), None),
                _ => unreachable!(),
            };
            let limit = R::file_limit(piece);
            let legal = if limit == 0 {
                true
            } else if R::BITBOARD_MOVEGEN {
                let from = previous
                    .filter(|&(_, old)| old == piece)
                    .map(|(from, _)| from);
                self.classical_simple_file(from, to, piece)
            } else {
                let file = to / R::LOCAL_RANKS;
                let start = file * R::LOCAL_RANKS;
                let mut count = self.cells[start..start + R::LOCAL_RANKS]
                    .iter()
                    .flatten()
                    .filter(|c| c.color == color && c.piece == piece)
                    .count();
                if previous.is_some_and(|(from, old)| old == piece && from / R::LOCAL_RANKS == file)
                {
                    count -= 1;
                }
                count + 1 <= limit
            };
            #[cfg(test)]
            assert_eq!(
                self.classical_acceptable_copy(mv, &mut || false),
                Some(legal)
            );
            return Some(legal);
        }
        let legal = match self.classical_simple_legal(mv, safety) {
            Some(legal) => legal,
            None => self.classical_acceptable_checked(mv, safety, scratch, stop)?,
        };
        #[cfg(test)]
        // Pawn-drop-mate escapes recurse into move generation. Comparing
        // inside them too would grow exponentially with the recursion.
        if !IN_ESCAPE.with(|f| f.get()) {
            assert_eq!(
                Some(legal),
                self.classical_acceptable_copy(mv, &mut || false)
            );
        }
        Some(legal)
    }
    /// When no royal is attacked, an unpinned single-hop move or a drop
    /// cannot expose a royal. Check rank and file restrictions on the
    /// original board and leave other candidates to the scratch board.
    fn classical_simple_legal(&self, mv: ClassicalMove<R>, safety: Safety<R>) -> Option<bool> {
        let (in_check, pins) = safety?;
        if in_check {
            return None;
        }
        let (from, to, piece) = match mv {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                promote_to,
                ..
            } if path.len() == 1 => {
                let from = Self::idx(from);
                let mover = self.cells[from].unwrap();
                let def = Self::def(mover);
                if pins.contains(from) || def.royal {
                    return None;
                }
                let piece = if promotion {
                    Self::promoted_piece(mover, promote_to)
                } else {
                    mover.piece
                };
                (Some(from), Self::idx(path[0]), piece)
            }
            ClassicalMove::Drop { piece, to, .. } if Some(piece.id) != R::UCHIFU => {
                (None, Self::idx(to), piece.id)
            }
            _ => return None,
        };
        let def = &R::PIECES[piece.0 as usize];
        if def.royal {
            return None;
        }
        if !R::ALLOW_DEAD_BOARD_PIECES
            && !R::DIAGONAL_FILES
            && self.dead_destination(
                to,
                Cell {
                    piece,
                    color: self.side,
                },
            )
        {
            return Some(false);
        }
        Some(self.classical_simple_file(from, to, piece))
    }

    fn classical_simple_file(&self, from: Option<usize>, to: usize, piece: PieceId) -> bool {
        let Some(atoms) = self.tracked() else {
            return self.classical_simple_file_walk(from, to, piece);
        };
        let limit = atoms.file_limit[piece.0 as usize];
        let legal = limit == 0 || {
            let file = R::file_index(to);
            let mut count = atoms.file_count(&self.kinds, piece, self.side, file);
            if let Some(from) = from
                && R::file_index(from) == file
                && Self::def(self.cells[from].unwrap()).id == R::PIECES[piece.0 as usize].id
            {
                count -= 1;
            }
            count < limit
        };
        #[cfg(test)]
        assert_eq!(legal, self.classical_simple_file_walk(from, to, piece));
        legal
    }

    fn classical_simple_file_walk(&self, from: Option<usize>, to: usize, piece: PieceId) -> bool {
        let def = &R::PIECES[piece.0 as usize];
        let limit = R::file_limit(piece);
        if limit == 0 {
            return true;
        }
        if R::DIAGONAL_FILES {
            return self.diagonal_count(to, self.side, piece, from) < limit;
        }
        let start = to / R::LOCAL_RANKS * R::LOCAL_RANKS;
        let count = self.cells[start..start + R::LOCAL_RANKS]
            .iter()
            .enumerate()
            .filter(|(offset, cell)| {
                from != Some(start + offset)
                    && cell
                        .is_some_and(|cell| cell.color == self.side && Self::def(cell).id == def.id)
            })
            .count();
        count < limit
    }
    /// Validate a complete transition. Chess can move or remove a second
    /// piece, beyond the source and destination handled by the scratch path.
    fn classical_acceptable_copy(
        &self,
        mv: ClassicalMove<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        let next = self.classical_apply(mv);
        let to = match mv {
            ClassicalMove::Move { path, .. } => Self::index(*path.last().unwrap()).unwrap(),
            ClassicalMove::Drop { to, .. } => Self::idx(to),
            _ => unreachable!(),
        };
        let placed = next.cells[to].unwrap();
        if (!R::ALLOW_DEAD_BOARD_PIECES && !R::DIAGONAL_FILES && self.dead_destination(to, placed))
            || !next.classical_file_allowed(to)
            || (R::CHECK
                && if R::SQUEEZE || R::CANNONS {
                    next.classical_attacked(self.side)
                } else {
                    next.attacked(self.side)
                })
        {
            return Some(false);
        }
        if let ClassicalMove::Drop { piece, .. } = mv {
            if Some(piece.id) == R::UCHIFU
                && next.classical_attacked(next.side)
                && !next.classical_has_check_escape(stop)?
            {
                return Some(false);
            }
        }
        Some(true)
    }
    /// Undo `classical_place`: copy back every square `mv` wrote.
    fn classical_unplace(&mut self, before: &Self, mv: ClassicalMove<R>) {
        match mv {
            ClassicalMove::Move { from, path, .. } => {
                for at in core::iter::once(from).chain(path.iter().copied()) {
                    let at = Self::idx(at);
                    self.set_cell_scratch(at, before.cells[at]);
                }
            }
            ClassicalMove::Drop { to, .. } => {
                let at = Self::idx(to);
                self.set_cell_scratch(at, before.cells[at]);
            }
            _ => unreachable!(),
        }
    }
    /// Write only `mv`'s board cells into `self`, a cell-for-cell copy of
    /// `before`; reserves, rule state and side are left as they were.
    fn classical_place(&mut self, before: &Self, mv: ClassicalMove<R>) {
        match mv {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                promote_to,
                ..
            } => {
                let mut from = Self::idx(from);
                let mut mover = before.cells[from].unwrap();
                for &to in path.iter() {
                    let to = Self::idx(to);
                    self.set_cell_scratch(from, None);
                    self.set_cell_scratch(to, Some(mover));
                    from = to;
                }
                if promotion {
                    mover.piece = Self::promoted_piece(mover, promote_to);
                    self.set_cell_scratch(from, Some(mover));
                }
            }
            ClassicalMove::Drop { piece, to, .. } => self.set_cell_scratch(
                Self::idx(to),
                Some(Cell {
                    piece: piece.id,
                    color: mv.drop_color(before.active_color()),
                }),
            ),
            _ => unreachable!(),
        }
    }
    /// Every square `color ^ 1` attacks once `from`'s royal is lifted off
    /// the board, counting only attackers allowed to capture `royal`.
    /// `self` is a scratch copy and is restored before returning.
    fn classical_royal_map(
        &mut self,
        from: usize,
        royal: Cell,
        targets: &mut Vec<usize>,
    ) -> <R::Geometry as BoardGeometry>::Bits {
        let mut map = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        self.set_cell_scratch(from, None);
        let mut enemies = self.occupied[(royal.color ^ 1) as usize];
        while let Some(at) = enemies.first() {
            enemies = enemies.without(at);
            let c = self.cells[at].unwrap();
            if self.suppressed_knight(at, c)
                || !R::capture_allowed(c.piece, royal.piece, royal.color)
            {
                continue;
            }
            targets.clear();
            self.geometric_targets_into(at, c, true, targets);
            for &to in targets.iter() {
                map.insert(to);
            }
        }
        self.set_cell_scratch(from, Some(royal));
        map
    }
    /// Not in check, a royal move whose intermediate squares were empty
    /// leaves the board as `royal_map` sees it, apart from the destination
    /// itself, for attacks on the moved royal.
    fn classical_royal_map_applies(
        &self,
        mv: ClassicalMove<R>,
        safety: Safety<R>,
    ) -> Option<usize> {
        let ClassicalMove::Move {
            from,
            path,
            promotion: false,
            ..
        } = mv
        else {
            return None;
        };
        let from = Self::idx(from);
        (R::CACHE_ROYALS
            && R::LOCAL_RANKS == R::Geometry::HEIGHT
            && safety.is_some_and(|(in_check, _)| !in_check)
            && Self::def(self.cells[from].unwrap()).royal
            && path[..path.len() - 1]
                .iter()
                .all(|&at| self.cells[Self::idx(at)].is_none()))
        .then_some(from)
    }
    fn classical_acceptable_checked(
        &self,
        mv: ClassicalMove<R>,
        safety: Safety<R>,
        scratch: &mut Scratch<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        // Validate on a reusable board copy instead of a fresh position.
        let Scratch {
            board,
            royal_map,
            targets,
            ..
        } = scratch;
        let next = board.get_or_insert_with(|| self.clone());
        let map = if R::CHECK
            && let Some(from) = self.classical_royal_map_applies(mv, safety)
        {
            if royal_map.is_none_or(|(at, _)| at != from) {
                *royal_map = Some((
                    from,
                    next.classical_royal_map(from, self.cells[from].unwrap(), targets),
                ));
            }
            royal_map.map(|(_, map)| map)
        } else {
            None
        };
        next.classical_place(self, mv);
        let to = match mv {
            ClassicalMove::Move { path, .. } => Self::index(*path.last().unwrap()).unwrap(),
            ClassicalMove::Drop { to, .. } => Self::idx(to),
            _ => unreachable!(),
        };
        let placed = next.cells[to].unwrap();
        let mut legal = !((!R::ALLOW_DEAD_BOARD_PIECES
            && !R::DIAGONAL_FILES
            && next.dead_destination(to, placed))
            || !next.classical_file_allowed(to)
            || (R::CHECK && next.classical_checked_after(self, mv, self.side, safety, map)));
        let uchifu_check = legal
            && matches!(mv, ClassicalMove::Drop { piece, .. } if Some(piece.id) == R::UCHIFU)
            && next.classical_attacked(self.side ^ 1);
        next.classical_unplace(self, mv);
        if uchifu_check && !self.classical_apply(mv).classical_has_check_escape(stop)? {
            legal = false;
        }
        #[cfg(test)]
        assert!(next.cells == self.cells && next.occupied == self.occupied);
        Some(legal)
    }
    fn classical_has_check_escape(&self, stop: &mut dyn FnMut() -> bool) -> Option<bool> {
        #[cfg(test)]
        {
            let outer = IN_ESCAPE.with(|f| f.replace(true));
            let escape = self.classical_has_check_escape_inner(stop);
            IN_ESCAPE.with(|f| f.set(outer));
            escape
        }
        #[cfg(not(test))]
        self.classical_has_check_escape_inner(stop)
    }
    fn classical_has_check_escape_inner(&self, stop: &mut dyn FnMut() -> bool) -> Option<bool> {
        if R::ALL_IN {
            let survives = |mv| {
                !matches!(mv, ClassicalMove::Move { path, .. }
                if self.cells[Self::idx(path[0])].is_some_and(|c| c.color == self.side && Self::def(c).royal))
            };
            return Some(
                !self
                    .classical_moves_where::<false>(1, Some(&survives), None, stop)?
                    .is_empty(),
            );
        }
        if R::CHECK {
            return Some(!self.classical_moves(1, stop)?.is_empty());
        }
        // Test the escape before legality: validating a pawn drop can itself
        // search escapes, so validating every move first grows exponentially.
        let escapes = |mv| !self.classical_apply(mv).classical_attacked(self.side);
        Some(
            !self
                .classical_moves_where::<false>(1, Some(&escapes), None, stop)?
                .is_empty(),
        )
    }
    // Toruichi deliberately uses core's pseudo-capture test: a pinned non-royal
    // still creates an obligation. In check there is no capture obligation.
    fn classical_requires_capture(&self, safety: Safety<R>, targets: &mut Vec<usize>) -> bool {
        let in_check = match safety {
            Some((in_check, _)) if R::CAPTURE_SUPPORT == 0 => in_check,
            _ => self.classical_attacked(self.side),
        };
        if in_check {
            return false;
        }
        let mut royal_targets = Vec::new();
        let mut sources = self.occupied[self.side as usize];
        while let Some(from) = sources.first() {
            sources = sources.without(from);
            let c = self.cells[from].unwrap();
            targets.clear();
            self.geometric_targets_into(from, c, false, targets);
            for &to in targets.iter() {
                if self.cells[to].is_some() {
                    if !Self::def(c).royal {
                        return true;
                    }
                    royal_targets.push(to);
                }
            }
        }
        royal_targets.into_iter().any(|target| {
            let mut enemies = self.occupied[(self.side ^ 1) as usize];
            while let Some(from) = enemies.first() {
                enemies = enemies.without(from);
                targets.clear();
                self.geometric_targets_into(from, self.cells[from].unwrap(), true, targets);
                if targets.contains(&target) {
                    return false;
                }
            }
            true
        })
    }
    #[cfg(test)]
    fn classical_is_capture(&self, mv: ClassicalMove<R>) -> bool {
        matches!(mv, ClassicalMove::Move { path, .. } if self.cells[Self::idx(path[0])].is_some())
    }
    fn classical_append(
        &self,
        out: &mut Vec<ClassicalMove<R>>,
        mv: ClassicalMove<R>,
        limit: usize,
        keep: Option<&dyn Fn(ClassicalMove<R>) -> bool>,
        safety: Safety<R>,
        scratch: &mut Scratch<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        if keep.is_some_and(|keep| !keep(mv)) {
            return Some(false);
        }
        if self.classical_acceptable_known(mv, safety, scratch, stop)? {
            out.push(mv);
        }
        Some(out.len() >= limit)
    }
    fn native_attack_union(&self, color: u8) -> <R::Geometry as BoardGeometry>::Bits {
        let atoms = R::atoms().unwrap();
        let mut squares = self.occupied[color as usize];
        let mut targets = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        while let Some(from) = squares.pop_first() {
            targets = targets.union(self.geometric_attacks(atoms, from, self.cells[from].unwrap()));
        }
        targets
    }

    fn rensa_targets(
        from: usize,
        friends: <R::Geometry as BoardGeometry>::Bits,
        direct: &[<R::Geometry as BoardGeometry>::Bits],
    ) -> <R::Geometry as BoardGeometry>::Bits {
        let mut seen = <R::Geometry as BoardGeometry>::Bits::EMPTY.with(from);
        let mut next = direct[from].intersection(friends).without(from);
        let mut targets = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        while let Some(at) = next.pop_first() {
            seen.insert(at);
            targets = targets.union(direct[at]);
            next = next
                .union(direct[at].intersection(friends))
                .intersection(seen.complement());
        }
        targets.intersection(friends.complement())
    }

    pub fn classical_moves(
        &self,
        limit: usize,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<ClassicalMove<R>>> {
        self.classical_moves_where::<false>(limit, None, None, stop)
    }
    /// Legal moves that also satisfy `keep`, which is tested first.
    /// With `TACTICAL`, `keep` must reject every move that neither captures
    /// material nor promotes; such candidates are then not even built, and
    /// drops are skipped. With `R::OPEN_REACH`, `onto` limits single steps and
    /// slides to these squares; pieces that `continue` are not limited.
    fn classical_moves_where<const TACTICAL: bool>(
        &self,
        limit: usize,
        keep: Option<&dyn Fn(ClassicalMove<R>) -> bool>,
        onto: Option<<R::Geometry as BoardGeometry>::Bits>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<ClassicalMove<R>>> {
        const { assert!(R::BITBOARD_MOVEGEN || !R::OPEN_REACH) };
        if self.classical_capture_outcome() != Outcome::ONGOING || limit == 0 {
            return Some(vec![]);
        }
        if R::NUMBERS.is_some() {
            let mut out = self.number_moves::<TACTICAL>();
            out.retain(|&mv| keep.is_none_or(|keep| keep(mv)));
            out.truncate(limit);
            return Some(out);
        }
        if self.mandatory_special() {
            return if TACTICAL {
                Some(vec![])
            } else {
                self.special_actions(limit, keep, stop)
            };
        }
        let speed_continues = self.continuing_speed();
        if TACTICAL && speed_continues {
            return Some(vec![]);
        }
        let lion_continues = self.continuing_tokoyo();
        let mut out = Vec::with_capacity(limit.min(64));
        #[cfg(feature = "checker-shogi")]
        if R::CHECKER {
            let must_capture = self.checker_captures(&mut out, limit, keep, stop)?;
            if must_capture || out.len() >= limit {
                out.sort_unstable();
                out.dedup();
                return Some(out);
            }
        }
        let safety = if R::KOKOSE || R::ALL_IN {
            self.control_safety(self.active_color())
        } else if let Some(layered) = R::layered_attacks() {
            let color = self.side;
            let own = self.occupied[color as usize];
            let occupied = own.union(self.occupied[(color ^ 1) as usize]);
            Some(layered.royal_safety::<true>(color, &self.kinds, occupied, own))
        } else {
            (R::CHECK
                && R::SPECIAL == Special::None
                && !R::CANNONS
                && !self.in_setup()
                && !self.shrinks_next())
            .then(|| {
                let in_check = self.classical_attacked_by::<false>(self.side);
                let pins = if in_check {
                    <R::Geometry as BoardGeometry>::Bits::EMPTY
                } else {
                    self.classical_pin_candidates(self.side)
                };
                (in_check, pins)
            })
        };
        let mut scratch = Scratch {
            board: None,
            royal_map: None,
            targets: Vec::new(),
            has_nifu: None,
            epoxy_group: None,
        };
        let color = self.active_color();
        let friends = self.occupied[color as usize];
        let occupied = friends.union(self.occupied[(color ^ 1) as usize]);
        let mut pieces = if self.in_setup() {
            <R::Geometry as BoardGeometry>::Bits::EMPTY
        } else if R::ALL_IN {
            occupied
        } else if R::FREEZE == Freeze::Any {
            friends.intersection(self.native_attack_union(self.side ^ 1).complement())
        } else {
            friends
        };
        if R::SPECIAL != Special::None {
            pieces = self.special_sources(pieces);
        }
        if let Some(onto) = onto
            && R::OPEN_REACH
        {
            pieces = R::atoms()
                .unwrap()
                .sources(color, onto)
                .union(self.squares_where(color, |piece| R::continues(piece)))
                .intersection(pieces);
        }
        if R::DISTINCT_MOVERS {
            for at in R::spent_squares(&self.state).into_iter().flatten() {
                pieces.remove(Self::idx(at));
            }
        }
        let mut direct = [<R::Geometry as BoardGeometry>::Bits::EMPTY; 81];
        let mut drop_mask = occupied.complement();
        let go_atari = if TACTICAL && R::GO_HYBRID && self.side == 1 {
            self.go_atari_targets(drop_mask)
        } else {
            <R::Geometry as BoardGeometry>::Bits::EMPTY
        };
        if TACTICAL && R::GO_HYBRID {
            drop_mask = go_atari;
        }
        if R::SQUEEZE {
            drop_mask = drop_mask.intersection(R::squeeze_mask(self.border()));
        }
        if R::RENSA || R::SEEN_DROPS {
            let atoms = R::atoms().unwrap();
            let mut squares = friends;
            let mut support = <R::Geometry as BoardGeometry>::Bits::EMPTY;
            while let Some(from) = squares.pop_first() {
                direct[from] = self.geometric_attacks(atoms, from, self.cells[from].unwrap());
                support = support.union(direct[from]);
            }
            drop_mask = drop_mask.intersection(support);
        }
        let mut targets = Vec::with_capacity(32);
        let must_capture =
            R::FORCE_CAPTURE && self.classical_requires_capture(safety, &mut targets);
        let hasami_landings =
            (TACTICAL && R::HASAMI && !R::HASAMI_TENBIN).then(|| self.hasami_capture_landings());
        let mut mid_buffer: Option<Self> = None;
        while let Some(from) = pieces.first() {
            if stop() {
                return None;
            }
            pieces = pieces.without(from);
            let c = self.cells[from].unwrap();
            if self.suppressed_knight(from, c) {
                continue;
            }
            if R::FREEZE == Freeze::SameKind
                && R::atoms().unwrap().attacked_by_kind(
                    &self.kinds,
                    c.piece,
                    c.color,
                    from,
                    occupied,
                )
            {
                continue;
            }
            let sign = if c.color == 0 { 1 } else { -1 };
            let (a, b) = R::Geometry::coordinates(from).unwrap();
            let only_captures = TACTICAL
                && !R::HASAMI
                && !R::continues(c.piece)
                && Self::def(c).promotion.is_none();
            let mut reach = <R::Geometry as BoardGeometry>::Bits::EMPTY;
            if let Some(layered) = R::layered_attacks() {
                let enemies = self.occupied[(c.color ^ 1) as usize];
                let promotion = layered.promotion[c.color as usize];
                let allowed = if only_captures {
                    enemies
                } else if TACTICAL && !promotion.contains(from) {
                    enemies.union(promotion)
                } else {
                    friends.complement()
                };
                reach = layered.attacks(
                    c.piece,
                    c.color,
                    from,
                    occupied,
                    allowed.intersection(friends.complement()),
                );
            } else if TACTICAL && R::OPEN_REACH && !R::continues(c.piece) {
                let promotion = R::atoms().unwrap().promotion_zone(c.color);
                let mut allowed = self.occupied[(c.color ^ 1) as usize];
                if !only_captures {
                    allowed = if promotion.contains(from) {
                        friends.complement()
                    } else {
                        allowed.union(promotion.intersection(friends.complement()))
                    };
                }
                if let Some(onto) = onto {
                    allowed = allowed.intersection(onto);
                }
                reach = R::atoms()
                    .unwrap()
                    .attacks_within(c.piece, c.color, from, occupied, allowed);
            } else if R::BITBOARD_MOVEGEN {
                reach = if R::RENSA {
                    Self::rensa_targets(from, friends, &direct)
                } else if R::SPECIAL == Special::Alice {
                    self.alice_destinations(from, c)
                        .intersection(friends.complement())
                } else if R::SPECIAL == Special::Hanno && c.piece == PieceId(14) {
                    self.classical_destinations(from, c)
                        .intersection(self.occupied[(self.side ^ 1) as usize].complement())
                } else {
                    self.classical_destinations(from, c)
                        .intersection(if R::CHECKER || R::HASAMI {
                            occupied.complement()
                        } else {
                            self.occupied[c.color as usize].complement()
                        })
                };
                if R::CHESS_HYBRID {
                    reach = self.chess_destinations::<TACTICAL>(from, c, reach);
                }
                if speed_continues {
                    reach = reach.intersection(occupied.complement());
                } else if lion_continues {
                    reach = reach.intersection(self.tokoyo_lion_reach(from));
                }
                if only_captures {
                    reach = reach.intersection(occupied.union(go_atari));
                } else if TACTICAL
                    && (R::SPECIAL != Special::None
                        || R::LION && !R::continues(c.piece)
                        || R::KOKOSE
                        || R::ALL_IN
                        || R::GO_HYBRID
                        || R::CHESS_HYBRID && c.piece != hybrid::CHESS_PAWN)
                {
                    let promotion = R::atoms().unwrap().promotion_zone(c.color);
                    if !promotion.contains(from) {
                        reach = reach.intersection(occupied.union(promotion).union(go_atari));
                    }
                }
                if let Some(landings) = hasami_landings {
                    reach = reach.intersection(landings);
                }
            } else {
                targets.clear();
                if !R::MOVE_EFFECTS.is_empty() {
                    scratch.epoxy_group =
                        matches!(R::MOVE_EFFECTS, [MoveEffect::Epoxy]).then(|| self.epoxied(from));
                    self.effect_targets::<TACTICAL>(from, c, scratch.epoxy_group, &mut targets);
                } else {
                    self.geometric_targets_into(from, c, false, &mut targets);
                }
                if only_captures {
                    targets.retain(|&to| self.cells[to].is_some());
                }
            }
            let mut ordered = targets.iter().copied();
            // `stop` is polled once per piece; node counts cannot change mid-generation.
            while let Some(to) = if R::BITBOARD_MOVEGEN {
                reach.pop_first()
            } else {
                ordered.next()
            } {
                if (must_capture && self.cells[to].is_none())
                    || (R::MOVE_EFFECTS.is_empty()
                        && !self.classical_capture_allowed(self, from, to, None))
                {
                    continue;
                }
                let (x, y) = R::Geometry::coordinates(to).unwrap();
                let follow = R::continuation(
                    c.piece,
                    (
                        (x as isize - a as isize) * sign,
                        (y as isize - b as isize) * sign,
                    ),
                );
                if R::CHESS_HYBRID
                    && c.piece == hybrid::CHESS_PAWN
                    && self.relative_rank(to, c.color) == 0
                {
                    for choice in ChessPromotion::ALL {
                        if self.classical_append(
                            &mut out,
                            ClassicalMove::chess_promotion(Self::at(from), Self::at(to), choice),
                            limit,
                            keep,
                            safety,
                            &mut scratch,
                            stop,
                        )? {
                            return Some(out);
                        }
                    }
                    continue;
                }
                let (can, must) = if R::CHESS_HYBRID && c.piece == hybrid::CHESS_PAWN {
                    (false, false)
                } else if R::DIAGONAL_FILES || R::SQUEEZE {
                    let def = Self::def(c);
                    let can = def.promotion.is_some()
                        && (self.promotion_rank(from, c.color) < R::PROMOTION_RANKS
                            || self.promotion_rank(to, c.color) < R::PROMOTION_RANKS);
                    // Naname enforces forced promotion only in the diagonal
                    // promotion zone. Drops still require a viable destination.
                    (
                        can,
                        (!R::DIAGONAL_FILES || can) && self.dead_destination(to, c),
                    )
                } else {
                    R::promotion_options(
                        c.piece,
                        self.relative_rank(from, c.color),
                        self.relative_rank(to, c.color),
                        self.cells[to].is_some(),
                    )
                };
                let (can, must) = if speed_continues {
                    (false, must)
                } else {
                    (can, must)
                };
                let quiet = TACTICAL
                    && !R::HASAMI
                    && self.cells[to].is_none_or(|v| Self::def(v).value == 0)
                    && !go_atari.contains(to)
                    && !(R::CHESS_HYBRID && self.en_passant_victim(from, to).is_some());
                if !must
                    && !quiet
                    && self.classical_append(
                        &mut out,
                        ClassicalMove::board(Self::at(from), Path::one(Self::at(to)), false),
                        limit,
                        keep,
                        safety,
                        &mut scratch,
                        stop,
                    )?
                {
                    return Some(out);
                }
                if can
                    && follow.is_none()
                    && self.classical_append(
                        &mut out,
                        ClassicalMove::board(Self::at(from), Path::one(Self::at(to)), true),
                        limit,
                        keep,
                        safety,
                        &mut scratch,
                        stop,
                    )?
                {
                    return Some(out);
                }
                if let Some(follow) = follow {
                    let victim = self.cells[to];
                    // One scratch copy per call: hop, inspect, then restore.
                    let mid = mid_buffer.get_or_insert_with(|| self.clone());
                    mid.classical_hop_with::<false>(from, to);
                    let ended = mid.capture_outcome() != Outcome::ONGOING;
                    // Destinations in index order keep `out` nearly sorted.
                    let mut ends = [0usize; 32];
                    assert!(follow.len() <= ends.len(), "lion continuation too long");
                    let mut count = 0;
                    if !ended {
                        for &(dx, dy) in follow {
                            let Some(end) = R::Geometry::offset(to, dx * sign, dy * sign) else {
                                continue;
                            };
                            if mid.classical_capture_allowed(self, to, end, Some((from, victim))) {
                                ends[count] = end;
                                count += 1;
                            }
                        }
                    }
                    mid.set_cell_scratch(from, self.cells[from]);
                    mid.set_cell_scratch(to, self.cells[to]);
                    mid.hands.clone_from(&self.hands);
                    mid.state.clone_from(&self.state);
                    #[cfg(test)]
                    assert!(
                        mid.cells == self.cells
                            && mid.kinds == self.kinds
                            && mid.hands == self.hands
                    );
                    if ended {
                        continue;
                    }
                    ends[..count].sort_unstable();
                    for &end in &ends[..count] {
                        if stop() {
                            return None;
                        }
                        if self.classical_append(
                            &mut out,
                            ClassicalMove::board(
                                Self::at(from),
                                Path::two(Self::at(to), Self::at(end)),
                                false,
                            ),
                            limit,
                            keep,
                            safety,
                            &mut scratch,
                            stop,
                        )? {
                            return Some(out);
                        }
                    }
                }
            }
        }
        if !TACTICAL && (lion_continues || speed_continues && !self.special_threatened(self.side)) {
            let pass = ClassicalMove::Pass { schema_version: 3 };
            if keep.is_none_or(|test| test(pass)) {
                out.push(pass);
                if out.len() == limit {
                    return Some(out);
                }
            }
        }
        if R::Hands::ENABLED
            && !must_capture
            && (!TACTICAL
                || R::GO_HYBRID && go_atari != <R::Geometry as BoardGeometry>::Bits::EMPTY)
            && !speed_continues
            && !lion_continues
        {
            scratch.epoxy_group = None;
            for mirror in [false, true]
                .into_iter()
                .take(if R::SPECIAL == Special::Alice { 2 } else { 1 })
            {
                for drop_color in [color, color ^ 1]
                    .into_iter()
                    .take(if R::ALL_IN { 2 } else { 1 })
                {
                    for id in 0..R::PIECES.len() {
                        let id = PieceId(id as u16);
                        if !R::droppable(id)
                            || R::NEUTRAL_PIECE == Some(id) && R::SPECIAL == Special::Duck
                            || self.hands.count(drop_color, R::drop_hand(id)) == 0
                        {
                            continue;
                        }
                        if R::PIECES[id.0 as usize].royal && R::SETUP_PLIES != 0 && !self.in_setup()
                        {
                            continue;
                        }
                        if stop() {
                            return None;
                        }
                        let mut empty = drop_mask;
                        while let Some(to) = empty.first() {
                            empty = empty.without(to);
                            if !R::ALLOW_DEAD_DROPS
                                && self.dead_destination(
                                    to,
                                    Cell {
                                        piece: id,
                                        color: drop_color,
                                    },
                                )
                            {
                                continue;
                            }
                            let to = Self::at(to);
                            let mv = if mirror {
                                ClassicalMove::MirrorDrop {
                                    schema_version: 3,
                                    piece: DropId {
                                        id,
                                        rule: PhantomData,
                                    },
                                    to,
                                }
                            } else {
                                ClassicalMove::drop_with_color(
                                    id,
                                    to,
                                    (R::ALL_IN && drop_color != color).then_some(drop_color),
                                )
                            };
                            if self.classical_append(
                                &mut out,
                                mv,
                                limit,
                                keep,
                                safety,
                                &mut scratch,
                                stop,
                            )? {
                                return Some(out);
                            }
                        }
                    }
                }
            }
        }
        if R::SORTED_MOVES || !R::MOVE_EFFECTS.is_empty() {
            debug_assert!(out.windows(2).all(|pair| pair[0] < pair[1]));
        } else {
            // Equal moves are identical, so an unstable sort gives the same list.
            out.sort_unstable();
            out.dedup();
        }
        Some(out)
    }
}
#[derive(Clone)]
pub struct ClassicalGame<R: ClassicalRule> {
    pub history: Vec<Position<R>>,
    pub played: Vec<ClassicalMove<R>>,
    pending: Option<Pending>,
    pending_ply: usize,
    spare: Spare<Position<R>>,
    /// `contexts[i]` folds the search keys of `history[..=i]`.
    contexts: Vec<u64>,
    /// How often each position key occurs in `history`; `NUMBERS` rules only.
    repeats: numbers::KeyCounts,
}
const CONTEXT_SEED: u64 = 0x6a09e667f3bcc909;
#[inline]
fn fold_context(h: u64, key: u64) -> u64 {
    h.rotate_left(7) ^ key.wrapping_mul(0x9e3779b97f4a7c15)
}
/// Popped positions whose allocations later pushes reuse; never cloned.
struct Spare<T>(Vec<T>);
impl<T> Clone for Spare<T> {
    fn clone(&self) -> Self {
        Self(Vec::new())
    }
}
impl<R: ClassicalRule> ClassicalGame<R> {
    pub fn parse(json: &str) -> Result<Self, String> {
        let req: Request<R> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if req.schema_version != 3 || req.rule_id != R::ID {
            return Err("unsupported schemaVersion or ruleId".into());
        }
        let current = Position::<R>::from_wire(&req.position)?;
        let game = if let Some(h) = req.history {
            let mut g = Self::root(Position::from_wire(&h.initial)?);
            for mv in h.moves {
                g.replay(mv)?;
            }
            g
        } else {
            Self::root(current.clone())
        };
        if game.current() != &current {
            return Err("history must end at position including reserves and rule state".into());
        }
        game.with_pending(req.pending)
    }
    /// The same game with a turn already begun on the board: a first hop
    /// that some legal move continues.
    fn with_pending(mut self, pending: Option<Pending>) -> Result<Self, String> {
        let game = &mut self;
        game.pending_ply = game.played.len();
        game.pending = pending;
        let lion = game.pending;
        #[cfg(feature = "checker-shogi")]
        let lion = lion.and_then(Pending::lion);
        if let Some(p) = lion {
            if !R::LION {
                return Err("this rule has no multi-step pending moves".into());
            }
            let from = Position::<R>::index(p.from)?;
            let via = Position::<R>::index(p.via)?;
            let c = game.current().cells[from].ok_or("pending source is empty")?;
            let (a, b) = R::Geometry::coordinates(from).unwrap();
            let (x, y) = R::Geometry::coordinates(via).unwrap();
            let sign = if c.color == 0 { 1 } else { -1 };
            if R::continuation(
                c.piece,
                (
                    (x as isize - a as isize) * sign,
                    (y as isize - b as isize) * sign,
                ),
            )
            .is_none()
                || game.moves().is_empty()
            {
                return Err("invalid pending path".into());
            }
            if game
                .current()
                .classical_apply(ClassicalMove::board(p.from, Path::one(p.via), false))
                .capture_outcome()
                != Outcome::ONGOING
            {
                return Err("pending path already ended the game".into());
            }
        }
        #[cfg(feature = "checker-shogi")]
        if matches!(game.pending, Some(Pending::Checker(_)))
            && (!R::CHECKER || game.moves().is_empty())
        {
            return Err("invalid pending capture chain".into());
        }
        Ok(self)
    }
    pub fn start() -> Self {
        let position = Position::<R>::from_wire(&WirePosition {
            side_to_move: R::INITIAL_SIDE,
            pieces: R::initial(),
            hands: R::initial_hands(),
            state: R::initial_state(),
        })
        .expect("valid starting position");
        Self::root(position)
    }

    /// Search a live game with a fixed node budget, retaining its repetition history.
    pub fn search(
        &mut self,
        max_depth: u8,
        timeout_ms: u32,
        node_budget: u32,
    ) -> Result<SearchResult<ClassicalMove<R>>, String> {
        #[cfg(feature = "random-shogi")]
        if R::RANDOM_DESTINATION {
            return random::search(
                self,
                &random::Handcrafted,
                max_depth,
                timeout_ms,
                node_budget,
            );
        }
        search::search_position(self, max_depth, timeout_ms, node_budget, None)
    }

    pub fn root(position: Position<R>) -> Self {
        Self {
            played: vec![],
            pending: None,
            pending_ply: 0,
            contexts: vec![fold_context(CONTEXT_SEED, position.search_key())],
            repeats: numbers::KeyCounts::new(R::NUMBERS.is_some(), position.key),
            spare: Spare(Vec::new()),
            history: vec![position],
        }
    }
    pub fn current(&self) -> &Position<R> {
        self.history.last().unwrap()
    }
    fn pending(&self) -> Option<Pending> {
        if self.played.len() == self.pending_ply {
            self.pending
        } else {
            None
        }
    }
    fn prefix_allowed(&self, mv: ClassicalMove<R>) -> bool {
        self.pending().is_none_or(|pending| {
            let (source, prefix) = pending_squares(&pending);
            matches!(mv, ClassicalMove::Move { from, path, .. }
                if from == source && path.starts_with(prefix)
                && (!R::CHECKER || path.len() > prefix.len()))
        })
    }
    fn paths(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<ClassicalMove<R>>> {
        if self.pending().is_none() {
            return self.current().classical_moves(limit, stop);
        }
        let mut moves = self.current().classical_moves(usize::MAX, stop)?;
        moves.retain(|&m| self.prefix_allowed(m));
        moves.truncate(limit);
        Some(moves)
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(&Request::<R> {
            schema_version: 3,
            rule_id: R::ID,
            position: self.current().to_wire(),
            history: Some(History {
                initial: self.history[0].to_wire(),
                moves: self.played.clone(),
            }),
            pending: self.pending(),
        })
        .unwrap()
    }
    fn basic_outcome(&self) -> Outcome {
        let p = self.current();
        let captured = p.classical_capture_outcome();
        if captured != Outcome::ONGOING {
            return captured;
        }
        if R::NUMBERS.is_some() {
            return self.number_history_outcome();
        }
        if R::TRY {
            if let Some(ClassicalMove::Move { path, .. }) = self.played.last() {
                let to = Position::<R>::index(*path.last().unwrap()).unwrap();
                let previous = p.side ^ 1;
                if p.cells[to].is_some_and(|c| {
                    c.color == previous
                        && Position::<R>::def(c).royal
                        && p.relative_rank(to, previous) == 0
                }) && !p.classical_attacked(previous)
                {
                    return Outcome::win(previous);
                }
            }
        }
        if R::ONLY_KINGS
            && p.cells
                .iter()
                .flatten()
                .all(|c| Position::<R>::def(*c).royal)
        {
            return Outcome::DRAW;
        }
        // Shogitter stamps a repetition hash only when the speed turn is finalized.
        if p.continuing_speed()
            || p.continuing_tokoyo()
            || (R::SPECIAL == Special::Duck && p.mandatory_special())
        {
            return Outcome::ONGOING;
        }
        let matches_position = |i: usize, q: &Position<R>| {
            q.key == p.key
                && (i + 1 == self.history.len()
                    || if R::NO_RECAPTURE || R::SQUEEZE || R::CHESS_HYBRID || R::ALL_IN {
                        // Shogitter repeats on board, hands and side even
                        // when the last destination is different.
                        q.side == p.side
                            && q.cells == p.cells
                            && q.hands == p.hands
                            && (!R::SQUEEZE || q.border() == p.border())
                    } else if !R::TURN_SCHEDULE.is_empty() {
                        // The reference repeats on the previous schedule slot,
                        // board and reserves. Spent squares still affect the TT key.
                        R::turn_phase(&q.state) == R::turn_phase(&p.state)
                            && q.cells == p.cells
                            && q.hands == p.hands
                    } else {
                        q == p
                    })
        };
        let first = if R::XIANGQI || R::HASAMI || !R::TURN_SCHEDULE.is_empty() {
            // Only the same schedule slot can repeat. Skip the current position,
            // which is known to match, and stop as soon as we find the fourth.
            let interval = R::TURN_SCHEDULE.len().max(2);
            let latest = self.history.len() - 1;
            let Some(first) = (0..=latest)
                .rev()
                .step_by(interval)
                .skip(1)
                .filter(|&i| matches_position(i, &self.history[i]))
                .nth(2)
            else {
                return Outcome::ONGOING;
            };
            first
        } else {
            let mut matches = self
                .history
                .iter()
                .enumerate()
                .filter(|&(i, q)| matches_position(i, q))
                .map(|(i, _)| i);
            let first = matches.next().unwrap();
            if matches.count() < 3 {
                return Outcome::ONGOING;
            }
            first
        };
        if R::HASAMI
            || matches!(R::SPECIAL, Special::Duck | Special::Tokoyo)
            || !R::TURN_SCHEDULE.is_empty()
        {
            return Outcome::DRAW;
        }
        for victim in [p.side, p.side ^ 1] {
            if self.history[first + 1..]
                .iter()
                .filter(|q| q.side == victim && !q.continuing_speed())
                .all(|q| q.repetition_check(victim))
            {
                return Outcome::win(victim);
            }
        }
        Outcome::DRAW
    }
    fn outcome_cancel(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        if stop() {
            return None;
        }
        let current = self.current();
        if (R::KOKOSE || R::ALL_IN) && current.classical_capture_outcome() == Outcome::ONGOING {
            let victim = current.active_color();
            if current.classical_attacked(victim) && !current.classical_has_check_escape(stop)? {
                return Some(Outcome::win(victim ^ 1));
            }
        }
        let outcome = self.basic_outcome();
        if outcome != Outcome::ONGOING {
            return Some(outcome);
        }
        if R::KOKOSE || R::ALL_IN || current.in_setup() {
            return Some(outcome);
        }
        if (R::STALEMATE || (R::CHECKMATE && current.classical_attacked(current.side)))
            && (!R::ROYAL_CAPTURE_PRIORITY || !current.classical_attacked(current.side ^ 1))
            && (if R::CHECK {
                self.paths(1, stop)?.is_empty()
            } else {
                !self.current().classical_has_check_escape(stop)?
            })
        {
            return Some(Outcome::win(self.current().side ^ 1));
        }
        Some(outcome)
    }
    pub fn outcome(&self) -> Outcome {
        let outcome = self.outcome_cancel(&mut || false).unwrap();
        // Search scores a node without moves as lost (SearchGame::NO_MOVE_LOSES);
        // the game result agrees, so matches and datagen do not stop "ongoing".
        if R::NO_MOVE_LOSES
            && outcome == Outcome::ONGOING
            && self.pending.is_none()
            && self.paths(1, &mut || false).unwrap().is_empty()
        {
            return Outcome::win(self.current().side ^ 1);
        }
        outcome
    }
    pub fn moves(&self) -> Vec<ClassicalMove<R>> {
        let outcome = if R::KOKOSE || R::ALL_IN {
            self.outcome_cancel(&mut || false).unwrap()
        } else if (R::WRAP_ROYAL_FILES && R::CHECKMATE && !R::CHECK)
            || (R::ROYAL_CAPTURE_PRIORITY && R::CHECKMATE)
        {
            // Footwork allows leaving the king in check but still ends at mate.
            self.outcome()
        } else {
            self.basic_outcome()
        };
        if outcome != Outcome::ONGOING {
            vec![]
        } else {
            self.paths(usize::MAX, &mut || false).unwrap()
        }
    }
    /// Whether the side to move can capture anything (under forced captures,
    /// every legal move is then a capture).
    pub fn can_capture(&self) -> bool {
        self.moves()
            .into_iter()
            .any(|m| SearchGame::capture_value(self, m) != 0)
    }
    pub fn play(&mut self, mut mv: ClassicalMove<R>) -> Result<(), String> {
        if R::ALL_IN
            && let ClassicalMove::Drop { color, .. } = &mut mv
            && *color == Some(self.current().side)
        {
            *color = None;
        }
        let legal = mv.version() == 3
            && if R::BITBOARD_MOVEGEN {
                self.prefix_allowed(mv)
                    && self.outcome() == Outcome::ONGOING
                    && !self
                        .current()
                        .classical_moves_where::<false>(
                            1,
                            Some(&|candidate| candidate == mv),
                            None,
                            &mut || false,
                        )
                        .unwrap()
                        .is_empty()
            } else {
                self.moves().contains(&mv)
            };
        if !legal {
            return Err("illegal completed move or unsupported schemaVersion".into());
        }
        self.push(mv);
        Ok(())
    }
    /// A move already played on Shogitter. Where a king may be left in check,
    /// Shogitter goes on after some mates, such as a double check with one
    /// capturable checker, so a mated side may still have moved.
    fn replay(&mut self, mv: ClassicalMove<R>) -> Result<(), String> {
        self.play(mv).or_else(|error| {
            if mv.version() == 3
                && self.basic_outcome() == Outcome::ONGOING
                && self.paths(usize::MAX, &mut || false).unwrap().contains(&mv)
            {
                self.push(mv);
                Ok(())
            } else {
                Err(error)
            }
        })
    }
    fn push(&mut self, mv: ClassicalMove<R>) {
        let mut next = match self.spare.0.pop() {
            Some(mut next) => {
                next.clone_from(self.current());
                next
            }
            None => self.current().clone(),
        };
        if let (Some(end), ClassicalMove::Move { from, .. }) = (Self::speed_turn_end(mv), mv) {
            // A whole speed turn: the quiet steps only move the piece.
            next.classical_play(ClassicalMove::board(from, Path::one(end), false));
            next.classical_play(ClassicalMove::Pass { schema_version: 3 });
        } else {
            next.classical_play(mv);
        }
        if self.contexts.len() == self.history.len() {
            let last = *self.contexts.last().unwrap();
            self.contexts.push(fold_context(last, next.search_key()));
        }
        if R::NUMBERS.is_some() {
            self.repeats.add(next.key);
        }
        self.history.push(next);
        self.played.push(mv);
    }
    fn pop(&mut self) {
        if let Some(p) = self.history.pop() {
            if R::NUMBERS.is_some() {
                self.repeats.remove(p.key);
            }
            self.spare.0.push(p);
        }
        if self.contexts.len() > self.history.len() {
            self.contexts.truncate(self.history.len());
        }
        self.played.pop();
    }
    pub fn position_hash(&self) -> u64 {
        let mut h = self.current().hash();
        if let Some(p) = self.pending() {
            h = fold_pending(p, h);
        }
        h
    }
    /// The search table key: the whole history, so repetition outcomes
    /// never leak between paths, plus any pending multi-step prefix.
    fn context_key(&self) -> u64 {
        let context = if self.contexts.len() == self.history.len() {
            *self.contexts.last().unwrap()
        } else {
            // `history` is public; recompute if it was changed directly.
            self.history
                .iter()
                .fold(CONTEXT_SEED, |h, p| fold_context(h, p.search_key()))
        };
        let mut current = self.current().search_key();
        if let Some(p) = self.pending() {
            current = fold_pending(p, current);
        }
        context ^ current.rotate_left(13)
    }
    /// Multi-action turns of otherwise plain rules, where two actions that
    /// touch disjoint squares can be played in either order with one result.
    const REORDERS_TURN: bool = !R::TURN_SCHEDULE.is_empty()
        && !R::CHECK
        && !R::LION
        && !R::CHECKER
        && !R::HASAMI
        && !R::RENSA
        && !R::SQUEEZE
        && !R::TRY
        && !R::FORCE_CAPTURE
        && !R::CANNONS
        && !R::XIANGQI
        && R::MOVE_EFFECTS.is_empty()
        && matches!(R::FREEZE, Freeze::None)
        && R::UCHIFU.is_none()
        && R::SETUP_PLIES == 0
        && matches!(R::SPECIAL, Special::None)
        && R::NUMBERS.is_none()
        && !R::KOKOSE
        && !R::ALL_IN
        && !R::CHESS_HYBRID
        && !R::GO_HYBRID
        && !R::HASAMI_TENBIN;
    /// The previous action, when it was played by the side to move in this
    /// turn and the rule allows reordering.
    fn previous_action(&self) -> Option<ClassicalMove<R>> {
        if !Self::REORDERS_TURN || self.pending().is_some() {
            return None;
        }
        let n = self.history.len();
        if n < 2 || self.played.len() + 1 != n || self.history[n - 2].side != self.current().side {
            return None;
        }
        self.played.last().copied()
    }
    fn action_order(mv: ClassicalMove<R>) -> u32 {
        let squares = R::Geometry::SQUARES as u32;
        match mv {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                ..
            } => {
                let to = Position::<R>::idx(path[0]) as u32;
                ((Position::<R>::idx(from) as u32 * squares + to) << 1) | u32::from(promotion)
            }
            ClassicalMove::Drop { piece, to, .. } => {
                (((squares + u32::from(piece.id.0)) * squares + Position::<R>::idx(to) as u32) << 1)
                    | 1
            }
            // Never next to an ordinary action in a scheduled turn.
            _ => u32::MAX,
        }
    }
    /// The squares an action reads or writes: origin, destination and the
    /// squares a line move passes. `None` for actions this test cannot judge.
    fn touched(mv: ClassicalMove<R>) -> Option<([[u16; 2]; 10], usize)> {
        let mut squares = [[0; 2]; 10];
        match mv {
            ClassicalMove::Drop { to, .. } => {
                squares[0] = to;
                Some((squares, 1))
            }
            ClassicalMove::Move { from, path, .. } => {
                if path.len() != 1 {
                    return None;
                }
                let to = path[0];
                let dx = i32::from(to[0]) - i32::from(from[0]);
                let dy = i32::from(to[1]) - i32::from(from[1]);
                squares[0] = from;
                squares[1] = to;
                let mut n = 2;
                if dx == 0 || dy == 0 || dx.abs() == dy.abs() {
                    let (sx, sy) = (dx.signum(), dy.signum());
                    let mut at = [i32::from(from[0]) + sx, i32::from(from[1]) + sy];
                    while at != [i32::from(to[0]), i32::from(to[1])] {
                        if n == squares.len() {
                            return None;
                        }
                        squares[n] = [at[0] as u16, at[1] as u16];
                        n += 1;
                        at = [at[0] + sx, at[1] + sy];
                    }
                }
                Some((squares, n))
            }
            _ => None,
        }
    }
    /// Whether `mv`, played after the previous action of the same turn, only
    /// swaps two independent actions: `mv` then the previous action is also
    /// legal and reaches the same position, and `mv` sorts first, so a search
    /// that expands every action at both plies visits that order instead.
    fn reorders_previous_action(&self, mv: ClassicalMove<R>) -> bool {
        let Some(previous) = self.previous_action() else {
            return false;
        };
        if Self::action_order(mv) >= Self::action_order(previous) {
            return false;
        }
        let (Some((a, na)), Some((b, nb))) = (Self::touched(previous), Self::touched(mv)) else {
            return false;
        };
        if a[..na].iter().any(|s| b[..nb].contains(s)) {
            return false;
        }
        let before = &self.history[self.history.len() - 2];
        let now = self.current();
        let captures = |p: &Position<R>, m: ClassicalMove<R>| match m {
            ClassicalMove::Move { path, .. } => p.cells[Position::<R>::idx(path[0])],
            _ => None,
        };
        // A royal capture ends the game, so the other action never follows.
        if captures(now, mv).is_some_and(|c| Position::<R>::def(c).royal) {
            return false;
        }
        // A capture can supply the dropped piece.
        let is_drop = |m: ClassicalMove<R>| matches!(m, ClassicalMove::Drop { .. });
        if (captures(before, previous).is_some() && is_drop(mv))
            || (captures(now, mv).is_some() && is_drop(previous))
        {
            return false;
        }
        // A file-limited drop depends on that piece's moves and drops anywhere.
        let limited = |p: &Position<R>, m: ClassicalMove<R>| match m {
            ClassicalMove::Drop { piece, .. } => R::file_limit(piece.id) > 0,
            ClassicalMove::Move { from, .. } => {
                p.cells[Position::<R>::idx(from)].is_some_and(|c| R::file_limit(c.piece) > 0)
            }
            _ => false,
        };
        if (is_drop(mv) || is_drop(previous)) && limited(before, previous) && limited(now, mv) {
            return false;
        }
        true
    }
    pub fn perft(&mut self, depth: u8) -> u64 {
        if depth == 0 {
            return 1;
        }
        let mut nodes = 0;
        for mv in self.moves() {
            self.push(mv);
            nodes += self.perft(depth - 1);
            self.pop();
        }
        nodes
    }
}
/// A square of a Speed shogi walk and the index of the one before it.
type SpeedStep = ([u16; 2], Option<usize>);
/// Speed shogi turns for search. A piece may keep stepping to empty squares
/// for as long as it likes, so a search that spends one ply per step can
/// always push the opponent's reply past its horizon and never passes. The
/// search therefore sees a whole turn as one move: a turn-ending first step
/// (capture, promotion or drop), or `from` → `[end, end]`, which walks the
/// piece through quiet steps to `end` and passes. Only search uses these
/// moves; `root_turn` turns one back into the steps of a shortest walk.
impl<R: ClassicalRule> ClassicalGame<R> {
    fn speed_turn_end(mv: ClassicalMove<R>) -> Option<[u16; 2]> {
        match mv {
            ClassicalMove::Move {
                path,
                promotion: false,
                ..
            } if R::SPECIAL == Special::Speed && path.len() == 2 && path[0] == path[1] => {
                Some(path[0])
            }
            _ => None,
        }
    }
    fn speed_turn(from: [u16; 2], end: [u16; 2]) -> ClassicalMove<R> {
        ClassicalMove::board(from, Path::two(end, end), false)
    }
    /// Squares the moving piece already stood on during the current turn.
    /// Walking back onto one only repeats an earlier position of the turn.
    fn speed_visited(&self) -> <R::Geometry as BoardGeometry>::Bits {
        let mut visited = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        let mut i = self.history.len() - 1;
        while self.history[i].continuing_speed() {
            visited.insert(Position::<R>::idx(
                R::special(&self.history[i].state).moving.unwrap(),
            ));
            if i == 0 || self.played.len() + 1 != self.history.len() {
                break;
            }
            if let ClassicalMove::Move { from, .. } = self.played[i - 1] {
                visited.insert(Position::<R>::idx(from));
            }
            i -= 1;
        }
        visited
    }
    /// The squares the quiet first `steps` of one piece lead to, each with the
    /// index of the square before it on a shortest walk, and the indices of
    /// those where the turn may end.
    fn speed_ends(
        &self,
        steps: &[(ClassicalMove<R>, Position<R>)],
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<(Vec<SpeedStep>, Vec<usize>)> {
        let mut seen = self.speed_visited();
        if let Some((ClassicalMove::Move { from, .. }, _)) = steps.first() {
            // Walking back to the start square would only pass the turn.
            seen.insert(Position::<R>::idx(*from));
        }
        let mut walked = Vec::with_capacity(16);
        let mut queue = std::collections::VecDeque::with_capacity(16);
        for (mv, next) in steps {
            let to = mv.destination();
            if seen.contains(Position::<R>::idx(to)) {
                continue;
            }
            seen.insert(Position::<R>::idx(to));
            queue.push_back((next.clone(), walked.len()));
            walked.push((to, None));
        }
        let mut ends = Vec::new();
        while let Some((position, here)) = queue.pop_front() {
            for mv in position.classical_moves(usize::MAX, stop)? {
                match mv {
                    ClassicalMove::Pass { .. } => ends.push(here),
                    ClassicalMove::Move { path, .. } => {
                        let to = Position::<R>::idx(path[0]);
                        if !seen.contains(to) {
                            seen.insert(to);
                            queue.push_back((position.classical_apply(mv), walked.len()));
                            walked.push((path[0], Some(here)));
                        }
                    }
                    _ => {}
                }
            }
        }
        Some((walked, ends))
    }
    fn speed_turns(
        &self,
        limit: usize,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<ClassicalMove<R>>> {
        let current = self.current();
        let mut out = Vec::new();
        let mut steps: Vec<(ClassicalMove<R>, Position<R>)> = Vec::new();
        for mv in self.paths(usize::MAX, stop)? {
            if let ClassicalMove::Move { .. } = mv {
                let next = current.classical_apply(mv);
                if next.continuing_speed() {
                    steps.push((mv, next));
                    continue;
                }
            }
            out.push(mv);
        }
        let source = |m: &ClassicalMove<R>| match m {
            ClassicalMove::Move { from, .. } => *from,
            _ => unreachable!(),
        };
        steps.sort_by_key(|(m, _)| source(m));
        for group in steps.chunk_by(|(a, _), (b, _)| source(a) == source(b)) {
            let from = source(&group[0].0);
            let (walked, ends) = self.speed_ends(group, stop)?;
            for end in ends {
                out.push(Self::speed_turn(from, walked[end].0));
            }
        }
        out.truncate(limit);
        Some(out)
    }
    /// The steps of the walk a search turn stands for, and the pass that ends it.
    fn speed_walk(&self, mv: ClassicalMove<R>) -> Vec<ClassicalMove<R>> {
        let (Some(end), ClassicalMove::Move { from, .. }) = (Self::speed_turn_end(mv), mv) else {
            return vec![mv];
        };
        let current = self.current();
        let steps: Vec<_> = self
            .paths(usize::MAX, &mut || false)
            .unwrap()
            .into_iter()
            .filter(|m| matches!(m, ClassicalMove::Move { from: f, .. } if *f == from))
            .map(|m| (m, current.classical_apply(m)))
            .filter(|(_, next)| next.continuing_speed())
            .collect();
        let (walked, ends) = self.speed_ends(&steps, &mut || false).unwrap();
        let mut at = ends.into_iter().find(|&i| walked[i].0 == end);
        assert!(at.is_some(), "speed turn ends on a reachable square");
        let mut turn = vec![ClassicalMove::Pass { schema_version: 3 }];
        while let Some(i) = at {
            let (to, previous) = walked[i];
            let source = previous.map_or(from, |i| walked[i].0);
            turn.push(ClassicalMove::board(source, Path::one(to), false));
            at = previous;
        }
        turn.reverse();
        turn
    }
}
impl<R: ClassicalRule> SearchGame for ClassicalGame<R> {
    type Move = ClassicalMove<R>;
    const SCHEMA: u8 = 3;
    const MAY_FORCE_TACTICS: bool = R::CHECKER || R::SQUEEZE;
    const NO_MOVE_LOSES: bool = R::STUCK_LOSES;
    const REDUCE_QUIET_MOVES: bool = R::REDUCE_QUIET_MOVES;
    const STAGED_MOVES: bool = R::OPEN_REACH;
    const FORCES_CAPTURE: bool = R::FORCE_CAPTURE;
    const MAY_KEEP_SIDE: bool = !R::TURN_SCHEDULE.is_empty()
        || matches!(R::SPECIAL, Special::Speed | Special::Duck | Special::Tokoyo);
    fn must_evade_check(&self) -> bool {
        let position = self.current();
        (R::KOKOSE || R::ALL_IN) && position.classical_attacked(position.active_color())
    }
    fn depth_one_ends_mid_turn(&self) -> bool {
        let period = R::TURN_SCHEDULE.len();
        if period == 0 {
            return false;
        }
        let phase = R::turn_phase(&self.current().state);
        (1..=2).all(|n| R::TURN_SCHEDULE[(phase + n) % period] == self.current().side)
    }
    fn finish_turn_in_quiescence(&self, left: u8) -> bool {
        let position = self.current();
        if position.mandatory_special() || position.continuing_tokoyo() {
            return true;
        }
        if position.continuing_speed() {
            return left > 0 || !position.special_threatened(position.side);
        }
        if R::TURN_SCHEDULE.is_empty() {
            return false;
        }
        let phase = R::turn_phase(&self.current().state);
        let period = R::TURN_SCHEDULE.len();
        let previous = (phase + period - 1) % period;
        let next = (phase + 1) % period;
        let side = self.current().side;
        // Resolve the last action of a turn in quiescence. For a three-action
        // turn with two left, the main search expands quiet moves; quiescence
        // stays tactical to keep shallow iterations within the node budget.
        R::TURN_SCHEDULE[previous] == side && R::TURN_SCHEDULE[next] != side
    }
    fn quiescence_turn_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        let position = self.current();
        if position.continuing_speed() && !position.special_threatened(position.side) {
            if stop() {
                return None;
            }
            // Quiet extensions of a legal speed sequence are searched at full
            // depth. At the horizon, commit it before probing enemy captures.
            return Some(vec![ClassicalMove::Pass { schema_version: 3 }]);
        }
        self.paths(usize::MAX, stop)
    }
    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        if R::SPECIAL == Special::Speed {
            return self.speed_turns(limit, stop);
        }
        self.paths(limit, stop)
    }
    fn root_turn(&self, mv: Self::Move) -> Vec<Self::Move> {
        self.speed_walk(mv)
    }
    fn turn_previous(&self) -> Option<u32> {
        self.previous_action().map(Self::action_order)
    }
    fn reorders_turn(&self, mv: Self::Move) -> bool {
        self.reorders_previous_action(mv)
    }
    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        self.outcome_cancel(stop)
    }
    fn side(&self) -> u8 {
        self.current().side
    }
    fn evaluate(&self) -> i32 {
        let position = self.current();
        if R::NUMBERS.is_some() {
            return position.number_evaluate();
        }
        position
            .decided_evaluate()
            .unwrap_or_else(|| position.evaluate())
    }
    fn push(&mut self, mv: Self::Move) {
        ClassicalGame::push(self, mv);
    }
    fn pop(&mut self) {
        ClassicalGame::pop(self);
    }
    fn key(&self) -> u64 {
        self.context_key()
    }
    fn all_moves_quiet(&self) -> bool {
        self.current().mandatory_special() || self.current().continuing_speed()
    }
    fn requires_tactical_move(&self) -> bool {
        if self.current().shrinks_next() {
            return true;
        }
        #[cfg(feature = "checker-shogi")]
        if R::CHECKER {
            return self.pending().is_some() || self.current().checker_requires_capture();
        }
        false
    }
    fn tactical_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        if self.current().shrinks_next() {
            return self.paths(usize::MAX, stop);
        }
        if self.pending().is_some() {
            let mut moves = self.paths(usize::MAX, stop)?;
            moves.retain(|&m| self.capture_value(m) != 0 || m.promotes());
            return Some(moves);
        }
        // Filter before validating, so quiet moves are never checked for legality.
        let keep = |m: ClassicalMove<R>| self.capture_value(m) != 0 || m.promotes();
        let moves = self.current().classical_moves_where::<true>(
            usize::MAX,
            R::MOVE_EFFECTS
                .is_empty()
                .then_some(&keep as &dyn Fn(ClassicalMove<R>) -> bool),
            None,
            stop,
        )?;
        #[cfg(test)]
        {
            let mut all = self.paths(usize::MAX, &mut || false).unwrap();
            all.retain(|&m| keep(m));
            assert_eq!(moves, all);
        }
        Some(moves)
    }
    fn tactical_moves_onto(
        &self,
        landing: [u16; 2],
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<Self::Move>> {
        if !R::OPEN_REACH || self.pending().is_some() {
            return self.tactical_moves(stop);
        }
        let position = self.current();
        let onto = position
            .squares_where(position.side ^ 1, |piece| R::PIECES[piece.0 as usize].royal)
            .with(Position::<R>::idx(landing));
        let keep = |m: ClassicalMove<R>| {
            (self.landing(m) == Some(landing) && (self.capture_value(m) != 0 || m.promotes()))
                || self.captures_royal(m)
        };
        let moves = position.classical_moves_where::<true>(
            usize::MAX,
            Some(&keep as &dyn Fn(ClassicalMove<R>) -> bool),
            Some(onto),
            stop,
        )?;
        #[cfg(test)]
        {
            let mut all = self.tactical_moves(&mut || false).unwrap();
            all.retain(|&m| self.landing(m) == Some(landing) || self.captures_royal(m));
            assert_eq!(moves, all);
        }
        Some(moves)
    }
    fn capture_value(&self, mv: Self::Move) -> i32 {
        if R::GO_HYBRID {
            return self.current().go_capture_value(mv);
        }
        let ClassicalMove::Move { from, path, .. } = mv else {
            return 0;
        };
        #[cfg(feature = "checker-shogi")]
        if R::CHECKER {
            return self.current().checker_capture_value(from, &path);
        }
        if R::HASAMI {
            return 100
                * self
                    .current()
                    .hasami_victims(Position::<R>::idx(from), Position::<R>::idx(path[0]))
                    .count() as i32;
        }
        if R::CHESS_HYBRID
            && let Some(at) = self
                .current()
                .en_passant_victim(Position::<R>::idx(from), Position::<R>::idx(path[0]))
        {
            return Position::<R>::def(self.current().cells[at].unwrap()).value;
        }
        let capture_sign = if (R::SPECIAL == Special::Hanno || R::KOKOSE || R::ALL_IN)
            && self.current().cells[Position::<R>::idx(from)].is_some_and(|c| {
                (R::SPECIAL == Special::Hanno && c.piece == PieceId(14))
                    || ((R::KOKOSE || R::ALL_IN) && c.color != self.current().side)
            }) {
            -1
        } else {
            1
        };
        let victim_value = |at| {
            if at == from {
                return 0;
            }
            self.current().cells[Position::<R>::idx(at)]
                .map_or(0, |c| capture_sign * Position::<R>::def(c).value)
        };
        match *path {
            [to] if R::NUMBERS.is_some() => match victim_value(to) {
                0 => self.current().number_goal_value(Position::<R>::idx(to)),
                value => value,
            },
            [to] => victim_value(to),
            [via, to] => victim_value(via) + if to == via { 0 } else { victim_value(to) },
            _ => unreachable!("a classical path has one or two hops"),
        }
    }
    fn promotion(mv: Self::Move) -> bool {
        mv.promotes()
    }
    fn mover_value(&self, mv: Self::Move) -> i32 {
        let ClassicalMove::Move { from, .. } = mv else {
            return 0;
        };
        self.current().cells[Position::<R>::idx(from)].map_or(0, |c| Position::<R>::def(c).value)
    }
    fn loses_exchange(&self, mv: Self::Move, margin: i32) -> bool {
        if !R::EXCHANGES {
            return false;
        }
        let ClassicalMove::Move {
            from,
            path,
            promotion: false,
            ..
        } = mv
        else {
            return false;
        };
        let &[to] = &path[..] else {
            return false;
        };
        let position = self.current();
        let (from, to) = (Position::<R>::idx(from), Position::<R>::idx(to));
        let (Some(mover), Some(victim)) = (position.cells[from], position.cells[to]) else {
            return false;
        };
        let (mover, victim) = (Position::<R>::def(mover), Position::<R>::def(victim));
        !mover.royal
            && !victim.royal
            && victim.value + margin < mover.value
            && position.protected_classical_lion(to, position.side, from)
    }
    fn landing(&self, mv: Self::Move) -> Option<[u16; 2]> {
        match mv {
            ClassicalMove::Move { path, .. } if R::EXCHANGES => path.last().copied(),
            _ => None,
        }
    }
    fn captures_royal(&self, mv: Self::Move) -> bool {
        // Only these rules bound quiescence; elsewhere nothing is skipped.
        let ClassicalMove::Move { path, .. } = mv else {
            return true;
        };
        let position = self.current();
        !R::EXCHANGES
            || path.iter().any(|&at| {
                position.cells[Position::<R>::idx(at)]
                    .is_some_and(|c| c.color != position.side && Position::<R>::def(c).royal)
            })
    }
    fn quiet_for_reduction(&self, mv: Self::Move) -> bool {
        if (R::CHESS_HYBRID || R::GO_HYBRID) && self.capture_value(mv) != 0 {
            return false;
        }
        if R::CAREFUL_LIONS
            && let ClassicalMove::Move { from, .. } = mv
        {
            let position = self.current();
            let mover = position.cells[Position::<R>::idx(from)].unwrap();
            if position.state.senjishi()
                || Position::<R>::def(mover).royal
                || R::continues(mover.piece)
            {
                return false;
            }
        }
        matches!(mv, ClassicalMove::Move { path, promotion: false, .. }
            if (path.len() == 1 || Self::speed_turn_end(mv).is_some()) && self.pending().is_none()
                && self.current().cells[Position::<R>::idx(path[0])].is_none()
                && (!(R::HASAMI || R::NUMBERS.is_some()) || self.capture_value(mv) == 0))
    }
    fn royal_threatened(&self, side: u8) -> bool {
        let color = if R::KOKOSE && side == self.current().side {
            self.current().active_color()
        } else {
            side
        };
        self.current().classical_attacked(color)
            || R::CAREFUL_LIONS && self.current().lion_near_royal(color)
    }
    fn position_key(&self) -> u64 {
        let p = self.current();
        let mut current = p.search_key();
        if let Some(pending) = self.pending() {
            current = fold_pending(pending, current);
        }
        if R::NUMBERS.is_some() && self.repeats.at_most(p.key) == 1 {
            return search::repetition_key(current, 0);
        }
        if p.continuing_speed() {
            // The squares walked this turn decide where it may still end.
            let mut visited = self.speed_visited();
            while let Some(square) = visited.pop_first() {
                current ^= search::repetition_key(square as u64 + 1, 0);
            }
        }
        let earlier = self.history[..self.history.len() - 1]
            .iter()
            .filter(|q| {
                q.key == p.key
                    && (!R::ALL_IN || q.side == p.side)
                    && (!R::KOKOSE || R::turn_phase(&q.state) == R::turn_phase(&p.state))
            })
            .count();
        search::repetition_key(current, earlier)
    }
    fn history_key(&self, mv: Self::Move) -> Option<u32> {
        let squares = R::Geometry::SQUARES as u32;
        match mv {
            ClassicalMove::Move { from, path, .. } => {
                let &to = path.last()?;
                Some(Position::<R>::idx(from) as u32 * squares + Position::<R>::idx(to) as u32)
            }
            ClassicalMove::Drop {
                piece, to, color, ..
            } => {
                let bank = if color.is_some() {
                    R::PIECES.len() as u32
                } else {
                    0
                };
                Some(
                    (squares + bank + u32::from(piece.id.0)) * squares
                        + Position::<R>::idx(to) as u32,
                )
            }
            _ => None,
        }
    }
    fn push_null(&mut self) -> bool {
        // A try win makes a quiet king move decisive; forced captures make
        // passing unsound. A pending prefix must be completed. A scheduled
        // or timed rule cannot pass by merely flipping the side.
        if R::TRY
            || R::NUMBERS.is_some()
            || R::ALL_IN
            || R::FORCE_CAPTURE
            || !R::TURN_SCHEDULE.is_empty()
            || R::TIMED_PLIES != 0
            || R::SPECIAL != Special::None
            || R::CHESS_HYBRID && R::chess_state(&self.current().state).en_passant.is_some()
            || self.pending().is_some()
        {
            return false;
        }
        let mut next = self.spare.0.pop().unwrap_or_else(|| self.current().clone());
        next.clone_from(self.current());
        next.side ^= 1;
        if R::LION_CAPTURE_RULES {
            // The lion-trade restriction binds only the turn that was passed.
            next.state.set_senjishi(false);
        }
        if self.contexts.len() == self.history.len() {
            let last = *self.contexts.last().unwrap();
            self.contexts.push(fold_context(last, next.search_key()));
        }
        self.history.push(next);
        true
    }
    fn pop_null(&mut self) {
        if let Some(p) = self.history.pop() {
            self.spare.0.push(p);
        }
        if self.contexts.len() > self.history.len() {
            self.contexts.truncate(self.history.len());
        }
    }
    fn reducible(&self, mv: Self::Move) -> bool {
        // A move to an empty square is not quiet under a try win or forced captures.
        !R::TRY
            && !R::FORCE_CAPTURE
            && self.pending().is_none()
            && match mv {
                ClassicalMove::Drop { .. } => !R::GO_HYBRID || self.capture_value(mv) == 0,
                ClassicalMove::Move { .. } => self.quiet_for_reduction(mv),
                _ => false,
            }
    }
}
#[cfg(any(
    feature = "torishogi",
    feature = "washogi",
    feature = "heian-dai",
    feature = "daishogi",
    feature = "kyoto",
    feature = "kinkei-mai",
    feature = "microshogi",
    feature = "kyoto-minishogi",
    feature = "narazu",
    feature = "nifu-ari",
    feature = "sho-kyo-left",
    feature = "sho-kyo-right",
    feature = "nakodo",
    feature = "queen-king",
    feature = "torazu-gin",
    feature = "ai-torazu-gin",
    feature = "zarikani",
    feature = "zarikani-tonbo",
    feature = "semai",
    feature = "semmai",
    feature = "hiroi",
    feature = "dobutsu",
    feature = "toruichi",
    feature = "hisha",
    feature = "kaku",
    feature = "seireigi",
    feature = "kyo-left",
    feature = "kyo-right",
    feature = "totsugeki",
    feature = "ai-happokei",
    feature = "happokei",
    feature = "patrol",
    feature = "lortap",
    feature = "shishio",
    feature = "hono-shishi",
    feature = "nigyoku",
    feature = "gravity",
    feature = "coin",
    feature = "kiruke",
    feature = "reversi",
    feature = "anti-kiruke",
    feature = "donden-gaeshi",
    feature = "underwater",
    feature = "nuclear",
    feature = "epoxy",
    feature = "atomic",
    feature = "gyaku",
    feature = "footwork",
    feature = "doukin",
    feature = "shishi",
    feature = "kanashibari",
    feature = "madrasi",
    feature = "cylinder",
    feature = "reflect",
    feature = "donut",
    feature = "diamond",
    feature = "rensa",
    feature = "checker-shogi",
    feature = "naname",
    feature = "rokuroku",
    feature = "fuseki",
    feature = "shibori",
    feature = "taihou",
    feature = "xiangqi",
    feature = "mini-xiangqi-1",
    feature = "mini-xiangqi-2",
    feature = "mini-xiangqi-3",
    feature = "hasamishogi",
    feature = "hasami-tenbin-hashiotoshi",
    feature = "nitesashishogi",
    feature = "volleyball",
    feature = "alice",
    feature = "speed",
    feature = "tokoyo",
    feature = "hanno",
    feature = "duck",
    feature = "shogi-vs-chess",
    feature = "shogi-vs-go",
    feature = "kokose",
    feature = "all-in",
    feature = "shogi-3d",
    feature = "minishogi-3d",
    feature = "kerorinmura",
    feature = "medamagaeru",
    feature = "random-shogi",
    feature = "gorimuchu",
))]
pub mod compiled {
    use super::*;
    #[cfg(feature = "torishogi")]
    pub type Selected = Torishogi;
    #[cfg(feature = "washogi")]
    pub type Selected = Washogi;
    #[cfg(feature = "heian-dai")]
    pub type Selected = HeianDai;
    #[cfg(feature = "daishogi")]
    pub type Selected = Daishogi;
    #[cfg(feature = "kyoto")]
    pub type Selected = Kyoto;
    #[cfg(feature = "kinkei-mai")]
    pub type Selected = KinkeiMai;
    #[cfg(feature = "microshogi")]
    pub type Selected = Microshogi;
    #[cfg(feature = "kyoto-minishogi")]
    pub type Selected = KyotoMinishogi;

    #[cfg(feature = "narazu")]
    pub type Selected = Narazu;
    #[cfg(feature = "nifu-ari")]
    pub type Selected = NifuAri;

    #[cfg(feature = "sho-kyo-left")]
    pub type Selected = ShoKyoLeft;
    #[cfg(feature = "sho-kyo-right")]
    pub type Selected = ShoKyoRight;
    #[cfg(feature = "nakodo")]
    pub type Selected = Nakodo;
    #[cfg(feature = "queen-king")]
    pub type Selected = QueenKing;

    #[cfg(feature = "torazu-gin")]
    pub type Selected = TorazuGin;
    #[cfg(feature = "ai-torazu-gin")]
    pub type Selected = AiTorazuGin;
    #[cfg(feature = "zarikani")]
    pub type Selected = Zarikani;
    #[cfg(feature = "zarikani-tonbo")]
    pub type Selected = ZarikaniTonbo;

    #[cfg(feature = "semai")]
    pub type Selected = Semai;
    #[cfg(feature = "semmai")]
    pub type Selected = Semmai;
    #[cfg(feature = "hiroi")]
    pub type Selected = Hiroi;

    #[cfg(feature = "dobutsu")]
    pub type Selected = Dobutsu;

    #[cfg(feature = "toruichi")]
    pub type Selected = Toruichi;

    #[cfg(feature = "hisha")]
    pub type Selected = Hisha;
    #[cfg(feature = "kaku")]
    pub type Selected = Kaku;
    #[cfg(feature = "seireigi")]
    pub type Selected = Seireigi;
    #[cfg(feature = "kyo-left")]
    pub type Selected = KyoLeft;
    #[cfg(feature = "kyo-right")]
    pub type Selected = KyoRight;

    #[cfg(feature = "totsugeki")]
    pub type Selected = Totsugeki;
    #[cfg(feature = "ai-happokei")]
    pub type Selected = AiHappokei;
    #[cfg(feature = "happokei")]
    pub type Selected = Happokei;
    #[cfg(feature = "patrol")]
    pub type Selected = Patrol;
    #[cfg(feature = "lortap")]
    pub type Selected = Lortap;

    #[cfg(feature = "shishio")]
    pub type Selected = Shishio;
    #[cfg(feature = "hono-shishi")]
    pub type Selected = HonoShishi;
    #[cfg(feature = "nigyoku")]
    pub type Selected = Nigyoku;

    #[cfg(feature = "gravity")]
    pub type Selected = Gravity;
    #[cfg(feature = "coin")]
    pub type Selected = Coin;
    #[cfg(feature = "kiruke")]
    pub type Selected = Kiruke;
    #[cfg(feature = "reversi")]
    pub type Selected = Reversi;
    #[cfg(feature = "anti-kiruke")]
    pub type Selected = AntiKiruke;
    #[cfg(feature = "donden-gaeshi")]
    pub type Selected = DondenGaeshi;
    #[cfg(feature = "underwater")]
    pub type Selected = Underwater;
    #[cfg(feature = "nuclear")]
    pub type Selected = Nuclear;
    #[cfg(feature = "epoxy")]
    pub type Selected = Epoxy;
    #[cfg(feature = "atomic")]
    pub type Selected = Atomic;

    #[cfg(feature = "gyaku")]
    pub type Selected = Gyaku;
    #[cfg(feature = "footwork")]
    pub type Selected = Footwork;
    #[cfg(feature = "doukin")]
    pub type Selected = Doukin;
    #[cfg(feature = "shishi")]
    pub type Selected = Shishi;

    #[cfg(feature = "kanashibari")]
    pub type Selected = movement::Kanashibari;
    #[cfg(feature = "madrasi")]
    pub type Selected = movement::Madrasi;
    #[cfg(feature = "cylinder")]
    pub type Selected = movement::Cylinder;
    #[cfg(feature = "reflect")]
    pub type Selected = movement::Reflect;
    #[cfg(feature = "donut")]
    pub type Selected = movement::Donut;
    #[cfg(feature = "diamond")]
    pub type Selected = movement::Diamond;
    #[cfg(feature = "rensa")]
    pub type Selected = movement::Rensa;
    #[cfg(feature = "checker-shogi")]
    pub type Selected = movement::CheckerShogi;
    #[cfg(feature = "naname")]
    pub type Selected = shogitter::Naname;
    #[cfg(feature = "rokuroku")]
    pub type Selected = shogitter::Rokuroku;
    #[cfg(feature = "fuseki")]
    pub type Selected = shogitter::Fuseki;
    #[cfg(feature = "shibori")]
    pub type Selected = shogitter::Shibori;
    #[cfg(feature = "taihou")]
    pub type Selected = shogitter::Taihou;
    #[cfg(feature = "xiangqi")]
    pub type Selected = xiangqi::Xiangqi;
    #[cfg(feature = "mini-xiangqi-1")]
    pub type Selected = xiangqi::MiniXiangqi1;
    #[cfg(feature = "mini-xiangqi-2")]
    pub type Selected = xiangqi::MiniXiangqi2;
    #[cfg(feature = "mini-xiangqi-3")]
    pub type Selected = xiangqi::MiniXiangqi3;
    #[cfg(feature = "hasamishogi")]
    pub type Selected = hasami::HasamiShogi;
    #[cfg(feature = "hasami-tenbin-hashiotoshi")]
    pub type Selected = hasami::HasamiTenbinHashiotoshi;
    #[cfg(feature = "nitesashishogi")]
    pub type Selected = multi_turn::NitesashiShogi;
    #[cfg(feature = "volleyball")]
    pub type Selected = multi_turn::Volleyball;
    #[cfg(feature = "alice")]
    pub type Selected = special::Alice;
    #[cfg(feature = "speed")]
    pub type Selected = special::Speed;
    #[cfg(feature = "tokoyo")]
    pub type Selected = special::Tokoyo;
    #[cfg(feature = "hanno")]
    pub type Selected = special::Hanno;
    #[cfg(feature = "duck")]
    pub type Selected = special::Duck;
    #[cfg(feature = "shogi-vs-chess")]
    pub type Selected = hybrid::ShogiVsChess;
    #[cfg(feature = "shogi-vs-go")]
    pub type Selected = hybrid::ShogiVsGo;
    #[cfg(feature = "kokose")]
    pub type Selected = multi_turn::Kokose;
    #[cfg(feature = "all-in")]
    pub type Selected = piece_control::AllIn;
    #[cfg(feature = "shogi-3d")]
    pub type Selected = Shogi3d;
    #[cfg(feature = "minishogi-3d")]
    pub type Selected = Minishogi3d;
    #[cfg(feature = "kerorinmura")]
    pub type Selected = numbers::Kerorinmura;
    #[cfg(feature = "medamagaeru")]
    pub type Selected = numbers::Medamagaeru;
    #[cfg(feature = "random-shogi")]
    pub type Selected = random::RandomShogi;
    #[cfg(feature = "gorimuchu")]
    pub type Selected = fog::Gorimuchu;

    pub type CompiledGame = ClassicalGame<Selected>;
    pub const PROTOCOL: &str = super::PROTOCOL;
    pub const NAME: &str = Selected::NAME;
    pub const RULE_ID: u32 = Selected::ID;
    pub fn start_position_json() -> String {
        CompiledGame::start().to_json()
    }
    pub fn validate_position_json(json: &str) -> Result<String, String> {
        Ok(CompiledGame::parse(json)?.to_json())
    }
    pub fn legal_moves_json(json: &str) -> Result<String, String> {
        serde_json::to_string(&CompiledGame::parse(json)?.moves()).map_err(|e| e.to_string())
    }
    pub fn apply_move_json(json: &str, mv: &str) -> Result<String, String> {
        let mut game = CompiledGame::parse(json)?;
        let mv = serde_json::from_str(mv).map_err(|e| e.to_string())?;
        game.play(mv)?;
        Ok(game.to_json())
    }
    pub fn inspect_json(json: &str) -> Result<String, String> {
        let g = CompiledGame::parse(json)?;
        Ok(serde_json::json!({"schemaVersion":3,"positionHash":format!("{:016x}",g.position_hash()),"contextHash":format!("{:016x}",g.context_key()),"outcome":g.outcome()}).to_string())
    }
    pub fn perft_json(json: &str, depth: u8) -> Result<String, String> {
        if depth > 4 {
            return Err("classical perft depth must be <= 4".into());
        }
        let mut g = CompiledGame::parse(json)?;
        let t = Instant::now();
        let nodes = g.perft(depth);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        Ok(serde_json::json!({"nodes":nodes,"elapsedMs":ms,"nps":(nodes as f64*1000./ms.max(0.001))as u64}).to_string())
    }
    pub fn search_json(
        json: &str,
        max_depth: u8,
        timeout_ms: u32,
        node_budget: u32,
    ) -> Result<String, String> {
        let mut game = CompiledGame::parse(json)?;
        #[cfg(feature = "random-shogi")]
        return game.search(max_depth, timeout_ms, node_budget)?.to_json();
        #[cfg(not(feature = "random-shogi"))]
        search::search_json(&mut game, max_depth, timeout_ms, node_budget)
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "classical/attack_tests.rs"]
mod attack_tests;

#[cfg(test)]
#[path = "classical/memory_tests.rs"]
mod memory_tests;

#[cfg(test)]
#[cfg(any(
    feature = "narazu",
    feature = "nifu-ari",
    feature = "sho-kyo-left",
    feature = "sho-kyo-right",
    feature = "nakodo",
    feature = "queen-king",
    feature = "torazu-gin",
    feature = "ai-torazu-gin",
    feature = "zarikani",
    feature = "zarikani-tonbo",
    feature = "semai",
    feature = "semmai",
    feature = "hiroi",
    feature = "dobutsu",
    feature = "toruichi",
    feature = "hisha",
    feature = "kaku",
    feature = "seireigi",
    feature = "kyo-left",
    feature = "kyo-right",
    feature = "totsugeki",
    feature = "ai-happokei",
    feature = "happokei",
    feature = "patrol",
    feature = "lortap",
    feature = "shishio",
    feature = "hono-shishi",
    feature = "nigyoku"
))]
#[path = "classical/selected_tests.rs"]
mod selected_tests;

#[cfg(all(
    test,
    any(
        feature = "mini-xiangqi-1",
        feature = "hasamishogi",
        feature = "hasami-tenbin-hashiotoshi",
        feature = "nitesashishogi",
        feature = "volleyball",
    )
))]
mod new_rule_tests;
