//! Shogitter rules 166 and 170. On the wire, [x, (z - 1) * size + y] is one-based.
use super::*;
use crate::extended::layered::Cube;

const PIECES: &[PieceDef] = &[
    SHO_PIECES[0],
    SHO_PIECES[1],
    SHO_PIECES[2],
    SHO_PIECES[3],
    SHO_PIECES[4],
    SHO_PIECES[5],
    SHO_PIECES[6],
    SHO_PIECES[7],
    SHO_PIECES[8],
    SHO_PIECES[9],
    SHO_PIECES[10],
    SHO_PIECES[11],
    SHO_PIECES[12],
    SHO_PIECES[13],
];
const PAWN: PieceId = PieceId(0);
const ROOK: PieceId = PieceId(5);
const BISHOP: PieceId = PieceId(4);

macro_rules! cube_rule {
    ($name:ident, $feature:literal, $id:literal, $size:literal, $height:literal,
     $ranks:literal, $allow_stranded_knight:literal, $inventory:expr, $initial:ident) => {
        #[cfg(feature = $feature)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $name;

        #[cfg(feature = $feature)]
        impl CaptureRoyalRule for $name {
            type Geometry = Rect<$size, $height>;
            type State = ClassicalState;
            type Hands = Hands<7>;
            type Placement = ClassicalPiece;
            const ID: u32 = $id;
            const PIECES: &'static [PieceDef] = PIECES;
            const INVENTORY: &'static [usize] = &$inventory;
            const PROMOTION_RANKS: usize = $ranks;
            const LOCAL_RANKS: usize = $size;
            const CACHE_ROYALS: bool = true;
            const TRACK_KINDS: bool = true;
            const ALLOW_DEAD_BOARD_PIECES: bool = $allow_stranded_knight;

            fn initial() -> Vec<ClassicalPiece> {
                $initial()
            }
            fn file_limit(piece: PieceId) -> usize {
                usize::from(piece == PAWN)
            }
            fn capture_return(piece: PieceId) -> Option<PieceId> {
                let def = &PIECES[piece.0 as usize];
                (!def.royal).then_some(PieceId(def.base as u16))
            }
            fn validate_position(position: &Position<Self>) -> Result<(), String> {
                if (0..2).any(|color| position.royals(color) > 1) {
                    return Err("a side cannot have more than one king".into());
                }
                if $allow_stranded_knight {
                    for (square, &cell) in position.cells.iter().enumerate() {
                        if let Some(cell) = cell {
                            let rank = position.relative_rank(square, cell.color);
                            // The one-rank zone can strand a knight on the penultimate
                            // rank. It cannot be dropped there, or land dead in the zone.
                            if rank < Position::<Self>::def(cell).dead_ranks
                                && !(cell.piece == PieceId(2) && rank == 1)
                            {
                                return Err("unpromoted piece on a dead rank".into());
                            }
                        }
                    }
                }
                Ok(())
            }
            fn layered_attacks()
            -> Option<&'static LayeredAttacks<<Self::Geometry as BoardGeometry>::Bits>> {
                static TABLES: std::sync::OnceLock<
                    LayeredAttacks<<Rect<$size, $height> as BoardGeometry>::Bits>,
                > = std::sync::OnceLock::new();
                Some(TABLES.get_or_init(|| Cube::<$size>::build($ranks)))
            }
        }

        #[cfg(feature = $feature)]
        impl ClassicalRule for $name {
            const NAME: &'static str = $feature;
            const FORCED: bool = false;
            const CHECK: bool = true;
            const STALEMATE: bool = false;
            const ONLY_KINGS: bool = false;
            const LION: bool = false;
            const UCHIFU: Option<PieceId> = Some(PAWN);
            const BITBOARD_MOVEGEN: bool = true;
            const SORTED_MOVES: bool = true;
            // Every capture takes one piece on its landing square.
            const EXCHANGES: bool = true;

            fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
                None
            }
        }
    };
}

cube_rule!(
    Shogi3d,
    "shogi-3d",
    166,
    9,
    81,
    3,
    false,
    [81, 32, 24, 16, 12, 12, 8, 1],
    full_initial
);
cube_rule!(
    Minishogi3d,
    "minishogi-3d",
    170,
    5,
    25,
    1,
    true,
    [9, 2, 2, 2, 1, 1, 2, 1],
    mini_initial
);

fn place<const N: u16>(at: [u16; 3], piece: PieceId, color: u8) -> ClassicalPiece {
    let [x, y, z] = at;
    ClassicalPiece::make(
        [x, (z - 1) * N + y],
        PIECES[piece.0 as usize].id,
        color,
        None,
    )
}

#[cfg(feature = "shogi-3d")]
fn full_initial() -> Vec<ClassicalPiece> {
    let mut pieces = Vec::with_capacity(372);
    let rings = [7, 6, 3, 2, 1];
    for x in 1..=9u16 {
        for z in 1..=9u16 {
            let ring = x.abs_diff(5).max(z.abs_diff(5)) as usize;
            for (color, back, pawns) in [(0, 9, 7), (1, 1, 3)] {
                pieces.push(place::<9>([x, back, z], PieceId(rings[ring]), color));
                pieces.push(place::<9>([x, pawns, z], PAWN, color));
            }
        }
    }
    for z in 2..=8 {
        for (x, black, white) in [(2, ROOK, BISHOP), (8, BISHOP, ROOK)] {
            pieces.push(place::<9>([x, 8, z], black, 0));
            pieces.push(place::<9>([x, 2, z], white, 1));
        }
    }
    for x in 3..=7 {
        for (z, black, white) in [(2, ROOK, BISHOP), (8, BISHOP, ROOK)] {
            pieces.push(place::<9>([x, 8, z], black, 0));
            pieces.push(place::<9>([x, 2, z], white, 1));
        }
    }
    pieces
}

#[cfg(feature = "minishogi-3d")]
fn mini_initial() -> Vec<ClassicalPiece> {
    let back = [
        (1, 2, 3),
        (1, 4, 6),
        (2, 1, 2),
        (2, 3, 5),
        (2, 5, 2),
        (3, 3, 7),
        (4, 1, 1),
        (4, 3, 4),
        (4, 5, 1),
        (5, 2, 6),
        (5, 4, 3),
    ];
    let mut pieces = Vec::with_capacity(40);
    for (x, z, id) in back {
        let piece = PieceId(id);
        pieces.push(place::<5>([x, 5, z], piece, 0));
        pieces.push(place::<5>([6 - x, 1, 6 - z], piece, 1));
        if piece != ROOK && piece != BISHOP {
            pieces.push(place::<5>([x, 4, z], PAWN, 0));
            pieces.push(place::<5>([6 - x, 2, 6 - z], PAWN, 1));
        }
    }
    pieces
}

#[cfg(test)]
mod tests;
