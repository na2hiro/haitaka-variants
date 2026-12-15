//! Four 9×9 variants from Shogitter's rule database.
use super::*;

const STANDARD_PIECES: &[PieceDef] = SHO_PIECES.split_at(14).0;
const STANDARD_INVENTORY: &[usize] = &[9, 2, 2, 2, 1, 1, 2, 1];

macro_rules! standard_variant {
    ($rule:ident, $state:ty, $id:literal, $name:literal, $reverse:literal, $wrap:literal, $no_recapture:literal) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $rule;

        impl CaptureRoyalRule for $rule {
            type Geometry = Rect<9, 9>;
            type Placement = ClassicalPiece;
            type State = $state;
            type Hands = Hands<8>;
            atom_tables!(9, 9);

            const ID: u32 = $id;
            const PIECES: &'static [PieceDef] = STANDARD_PIECES;
            const INVENTORY: &'static [usize] = STANDARD_INVENTORY;
            const PROMOTION_RANKS: usize = 3;
            const CACHE_ROYALS: bool = true;
            const ALLOW_DEAD_BOARD_PIECES: bool = $reverse;
            const WRAP_ROYAL_FILES: bool = $wrap;

            fn capture_return(id: PieceId) -> Option<PieceId> {
                Some(PieceId(Self::PIECES[id.0 as usize].base as u16))
            }

            fn file_limit(id: PieceId) -> usize {
                usize::from(id == PieceId(0))
            }

            fn initial() -> Vec<ClassicalPiece> {
                standard_start($reverse)
            }
        }

        impl ClassicalRule for $rule {
            const NAME: &'static str = $name;
            const FORCED: bool = false;
            const CHECK: bool = !$wrap;
            const CHECKMATE: bool = true;
            const STALEMATE: bool = false;
            const ONLY_KINGS: bool = false;
            const LION: bool = false;
            const UCHIFU: Option<PieceId> = Some(PieceId(0));
            const NO_RECAPTURE: bool = $no_recapture;
            const ALLOW_DEAD_DROPS: bool = $reverse;
            const UNRESTRICTED_CHECK_ATTACKS: bool = true;
            const SORTED_MOVES: bool = true;

            fn droppable(id: PieceId) -> bool {
                !Self::PIECES[id.0 as usize].royal && Self::capture_return(id) == Some(id)
            }

            fn promotion_options(
                id: PieceId,
                from_rank: usize,
                to_rank: usize,
                _: bool,
            ) -> (bool, bool) {
                let def = &Self::PIECES[id.0 as usize];
                if $reverse {
                    let own_camp = Self::Geometry::HEIGHT - Self::PROMOTION_RANKS;
                    return (
                        def.promotion.is_some() && from_rank.max(to_rank) >= own_camp,
                        false,
                    );
                }
                let can = def.promotion.is_some() && from_rank.min(to_rank) < Self::PROMOTION_RANKS;
                (can, can && to_rank < def.dead_ranks)
            }

            fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
                None
            }
        }
    };
}

fn standard_start(reverse: bool) -> Vec<ClassicalPiece> {
    let back = ["ab", "ac", "ad", "ae", "ah", "ae", "ad", "ac", "ab"];
    let mut pieces = Vec::with_capacity(40);
    for color in 0..2 {
        let rank = |y: u16| if color == 0 { y } else { 10 - y };
        let owner = color ^ u8::from(reverse);
        for (file, id) in (1..=9).zip(back) {
            pieces.push(ClassicalPiece::make([file, rank(9)], id, owner, None));
            pieces.push(ClassicalPiece::make([file, rank(7)], "aa", owner, None));
        }
        let (rook, bishop) = if color == 0 { (2, 8) } else { (8, 2) };
        pieces.push(ClassicalPiece::make([rook, rank(8)], "ag", owner, None));
        pieces.push(ClassicalPiece::make([bishop, rank(8)], "af", owner, None));
    }
    pieces
}

/// Same-square captures depend on the most recent move or drop, even at a
/// snapshot root. Include the square in search identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DoukinState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_destination: Option<[u16; 2]>,
}
impl PositionState for DoukinState {
    fn hash_bytes(&self, add: &mut impl FnMut(u8)) {
        if let Some(at) = self.last_destination {
            for value in at {
                value.to_le_bytes().into_iter().for_each(&mut *add);
            }
        }
    }

    fn last_destination(&self) -> Option<[u16; 2]> {
        self.last_destination
    }

    fn set_last_destination(&mut self, at: [u16; 2]) {
        self.last_destination = Some(at);
    }
}

standard_variant!(Gyaku, ClassicalState, 175, "gyaku", true, false, false);
standard_variant!(Footwork, ClassicalState, 38, "footwork", false, true, false);
standard_variant!(Doukin, DoukinState, 145, "doukin", false, false, true);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Shishi;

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

const SHISHI_PIECES: &[PieceDef] = &[
    piece!("aa", &[(0, -1)], &[], Some(PieceId(12)), 0, false, 1, 100),
    piece!("ab", &[], &[(0, -1)], Some(PieceId(13)), 1, false, 1, 300),
    piece!("ad", SILVER, &[], Some(PieceId(14)), 2, false, 0, 450),
    piece!("ae", GOLD, &[], Some(PieceId(15)), 3, false, 0, 550),
    piece!(
        "co",
        &[
            (0, -2),
            (2, 0),
            (-2, 0),
            (0, 2),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1)
        ],
        &[],
        Some(PieceId(16)),
        4,
        false,
        0,
        500
    ),
    piece!(
        "cp",
        &[
            (-2, -2),
            (2, -2),
            (-2, 2),
            (2, 2),
            (0, -1),
            (1, 0),
            (-1, 0),
            (0, 1)
        ],
        &[],
        Some(PieceId(17)),
        5,
        false,
        0,
        460
    ),
    piece!("am", ORTH, DIAG, Some(PieceId(18)), 6, false, 0, 1050),
    piece!("an", DIAG, ORTH, Some(PieceId(19)), 7, false, 0, 1200),
    piece!("bl", LION_STEPS, &[], None, 8, false, 0, 2200),
    piece!("ct", &[], KING, None, 9, false, 0, 1800),
    piece!("cf", ELEPHANT, &[], Some(PieceId(20)), 10, false, 0, 650),
    piece!("ah", KING, &[], None, 11, true, 0, 2500),
    piece!("ai", GOLD, &[], None, 0, false, 0, 550),
    piece!(
        "cu",
        &[],
        &[(-1, -1), (0, -1), (1, -1), (0, 1)],
        None,
        1,
        false,
        0,
        740
    ),
    piece!(
        "de",
        &[(-1, 0), (1, 0)],
        &[(0, -1), (0, 1)],
        None,
        2,
        false,
        0,
        750
    ),
    piece!("dd", &[], ORTH, None, 3, false, 0, 900),
    piece!("dh", LION_STEPS, &[], None, 4, false, 0, 2200),
    piece!("dj", &[], KING, None, 5, false, 0, 1800),
    piece!(
        "cz",
        &[(0, -2), (0, -1)],
        &[(-1, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)],
        None,
        6,
        false,
        0,
        1700
    ),
    piece!(
        "db",
        &[(-2, -2), (2, -2), (-1, -1), (1, -1)],
        &[(0, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)],
        None,
        7,
        false,
        0,
        1900
    ),
    piece!("cg", KING, &[], None, 10, true, 0, 2500),
];

impl CaptureRoyalRule for Shishi {
    type Geometry = Rect<9, 9>;
    type Placement = ClassicalPiece;
    type State = ClassicalState;
    type Hands = NoHands;
    atom_tables!(9, 9);

    const ID: u32 = 127;
    const PIECES: &'static [PieceDef] = SHISHI_PIECES;
    const INVENTORY: &'static [usize] = &[9, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1];
    const PROMOTION_RANKS: usize = 3;
    const CACHE_ROYALS: bool = true;

    fn file_limit(id: PieceId) -> usize {
        usize::from(id == PieceId(0))
    }

    fn initial() -> Vec<ClassicalPiece> {
        let back = ["ab", "cp", "ad", "ae", "ah", "ae", "ad", "co", "ab"];
        let second = [(2, "an"), (4, "ct"), (5, "cf"), (6, "bl"), (8, "am")];
        let mut pieces = Vec::with_capacity(46);
        for color in 0..2 {
            let file = |x| if color == 0 { x } else { 10 - x };
            let rank = |y| if color == 0 { y } else { 10 - y };
            for (x, id) in (1..=9).zip(back) {
                pieces.push(ClassicalPiece::make([file(x), rank(9)], id, color, None));
                pieces.push(ClassicalPiece::make([file(x), rank(7)], "aa", color, None));
            }
            for (x, id) in second {
                pieces.push(ClassicalPiece::make([file(x), rank(8)], id, color, None));
            }
        }
        pieces
    }
}

impl ClassicalRule for Shishi {
    const NAME: &'static str = "shishi";
    const FORCED: bool = false;
    const CHECK: bool = false;
    const STALEMATE: bool = false;
    const ONLY_KINGS: bool = false;
    const LION: bool = true;
    const LION_CAPTURE_RULES: bool = false;
    const FOXON_LION_CAPTURES: bool = true;
    const SORTED_MOVES: bool = true;
    const UCHIFU: Option<PieceId> = None;

    fn continuation(id: PieceId, (dx, dy): (isize, isize)) -> Option<&'static [(isize, isize)]> {
        match SHISHI_PIECES[id.0 as usize].id {
            "bl" | "dh" if dx.abs().max(dy.abs()) == 1 => Some(KING),
            "cz" if (dx, dy) == (0, -1) => Some(&[(0, -1), (0, 1)]),
            "db" if (dx, dy) == (-1, -1) => Some(&[(-1, -1), (1, 1)]),
            "db" if (dx, dy) == (1, -1) => Some(&[(1, -1), (-1, 1)]),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
