//! Shogi movement variants sharing the standard pieces and reserves.
use super::*;
use crate::extended::atoms::Topology;

const PIECES: &[PieceDef] = &[
    piece!("aa", &[(0, -1)], &[], Some(PieceId(8)), 0, false, 1, 100),
    piece!("ab", &[], &[(0, -1)], Some(PieceId(9)), 1, false, 1, 300),
    piece!(
        "ac",
        &[(1, -2), (-1, -2)],
        &[],
        Some(PieceId(10)),
        2,
        false,
        2,
        300
    ),
    piece!(
        "ad",
        &[(1, -1), (0, -1), (-1, -1), (1, 1), (-1, 1)],
        &[],
        Some(PieceId(11)),
        3,
        false,
        0,
        450
    ),
    piece!(
        "ae",
        &[(1, -1), (0, -1), (-1, -1), (1, 0), (-1, 0), (0, 1)],
        &[],
        None,
        4,
        false,
        0,
        550
    ),
    piece!(
        "af",
        &[],
        &[(1, -1), (-1, -1), (1, 1), (-1, 1)],
        Some(PieceId(12)),
        5,
        false,
        0,
        750
    ),
    piece!(
        "ag",
        &[],
        &[(0, -1), (1, 0), (-1, 0), (0, 1)],
        Some(PieceId(13)),
        6,
        false,
        0,
        900
    ),
    piece!(
        "ah",
        &[
            (1, -1),
            (0, -1),
            (-1, -1),
            (1, 0),
            (-1, 0),
            (1, 1),
            (0, 1),
            (-1, 1)
        ],
        &[],
        None,
        7,
        true,
        0,
        2500
    ),
    piece!(
        "ai",
        &[(1, -1), (0, -1), (-1, -1), (1, 0), (-1, 0), (0, 1)],
        &[],
        None,
        0,
        false,
        0,
        470
    ),
    piece!(
        "aj",
        &[(1, -1), (0, -1), (-1, -1), (1, 0), (-1, 0), (0, 1)],
        &[],
        None,
        1,
        false,
        0,
        470
    ),
    piece!(
        "ak",
        &[(1, -1), (0, -1), (-1, -1), (1, 0), (-1, 0), (0, 1)],
        &[],
        None,
        2,
        false,
        0,
        470
    ),
    piece!(
        "al",
        &[(1, -1), (0, -1), (-1, -1), (1, 0), (-1, 0), (0, 1)],
        &[],
        None,
        3,
        false,
        0,
        470
    ),
    piece!(
        "am",
        &[(0, -1), (1, 0), (-1, 0), (0, 1)],
        &[(1, -1), (-1, -1), (1, 1), (-1, 1)],
        None,
        5,
        false,
        0,
        750
    ),
    piece!(
        "an",
        &[(1, -1), (-1, -1), (1, 1), (-1, 1)],
        &[(0, -1), (1, 0), (-1, 0), (0, 1)],
        None,
        6,
        false,
        0,
        750
    ),
];
macro_rules! movement_rule {
    ($rule:ident, $id:literal, $name:literal, $h:literal, $topology:ident, $freeze:ident, $mate:literal) => {
        #[cfg(feature = $name)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $rule;

        #[cfg(feature = $name)]
        impl CaptureRoyalRule for $rule {
            type Geometry = Rect<9, $h>;
            type State = ClassicalState;
            type Hands = Hands<14>;
            type Placement = ClassicalPiece;
            atom_tables!(9, $h, true);
            const ID: u32 = $id;
            const PIECES: &'static [PieceDef] = PIECES;
            const INVENTORY: &'static [usize] = if Self::ID == 174 {
                &[18, 4, 4, 4, 4, 0, 0, 2]
            } else {
                &[18, 4, 4, 4, 4, 2, 2, 2]
            };
            const INVENTORY_MULTIPLIER: usize = 1;
            const CACHE_ROYALS: bool = true;
            const PROMOTION_RANKS: usize = 3;
            const TOPOLOGY: Topology = Topology::$topology;

            fn initial() -> Vec<ClassicalPiece> {
                standard_initial($h, Self::ID == 174)
            }

            fn capture_return(piece: PieceId) -> Option<PieceId> {
                Some(PieceId(Self::PIECES[piece.0 as usize].base as u16))
            }

            fn file_limit(piece: PieceId) -> usize {
                usize::from(piece == PieceId(0))
            }
        }

        #[cfg(feature = $name)]
        impl ClassicalRule for $rule {
            const NAME: &'static str = $name;
            const CHECK: bool = false;
            const CHECKMATE: bool = $mate;
            const STALEMATE: bool = false;
            const ONLY_KINGS: bool = false;
            const FORCED: bool = false;
            const LION: bool = false;
            const UCHIFU: Option<PieceId> = if $mate { Some(PieceId(0)) } else { None };
            const FREEZE: Freeze = Freeze::$freeze;
            const RENSA: bool = Self::ID == 67;
            const CHECKER: bool = Self::ID == 174;
            const ROYAL_CAPTURE_PRIORITY: bool = true;
            const BITBOARD_MOVEGEN: bool = true;

            fn droppable(piece: PieceId) -> bool {
                let def = &Self::PIECES[piece.0 as usize];
                !def.royal
                    && Self::INVENTORY[def.base] != 0
                    && Self::capture_return(piece) == Some(piece)
            }

            fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
                None
            }
        }
    };
}

movement_rule!(Kanashibari, 29, "kanashibari", 9, Flat, Any, false);
movement_rule!(Madrasi, 40, "madrasi", 9, Flat, SameKind, false);
movement_rule!(Cylinder, 33, "cylinder", 9, Cylinder, None, true);
movement_rule!(Reflect, 37, "reflect", 9, Reflect, None, true);
movement_rule!(Donut, 41, "donut", 11, Donut, None, true);
movement_rule!(Diamond, 62, "diamond", 9, Diamond, None, true);
movement_rule!(Rensa, 67, "rensa", 9, Flat, None, false);
movement_rule!(CheckerShogi, 174, "checker-shogi", 9, Flat, None, true);

#[cfg(test)]
mod tests;
