//! Pieces, reserves and the turn, seen from each seat.
use super::*;

pub const ROW_CAPACITY: usize = 96;
const BUCKETS: usize = 8;
const BOARD_ROWS: usize = PIECES.len() * 4 * SQUARES;
const _: () = assert!(BOARD_ROWS < u16::MAX as usize);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureLayout {
    rule_id: u32,
    pub feature_hash: u32,
    pub material: Vec<i32>,
    max_pieces: usize,
    #[serde(skip)]
    hand_offsets: [usize; HAND_KINDS],
    #[serde(skip)]
    turn_offset: usize,
}

impl FeatureLayout {
    pub fn new() -> Result<Self, String> {
        let max_pieces = INVENTORY.iter().map(|&n| usize::from(n)).sum();
        let mut material_rows = Vec::new();
        let mut hash = 0x811c9dc5u32;
        let mut hash_bytes = |bytes: &[u8]| {
            for &byte in bytes {
                hash = (hash ^ u32::from(byte)).wrapping_mul(0x01000193);
            }
        };
        hash_bytes(b"FourPlayerPieceIds1");
        hash_bytes(&RULE_ID.to_le_bytes());
        for (piece, id) in PIECES.iter().enumerate() {
            hash_bytes(id.as_bytes());
            for role in 0..4 {
                material_rows.extend(std::iter::repeat_n(
                    feature_value(piece as u8, role),
                    SQUARES,
                ));
            }
        }
        let hand_offsets = std::array::from_fn(|piece| {
            let start = material_rows.len();
            let count = INVENTORY[piece];
            hash_bytes(&[count]);
            for role in 0..4 {
                material_rows.extend(std::iter::repeat_n(
                    feature_value(piece as u8, role),
                    usize::from(count),
                ));
            }
            start
        });
        let turn_offset = material_rows.len();
        material_rows.extend([0; 4]);
        if material_rows.len() > usize::from(u16::MAX) + 1 || max_pieces + 1 > ROW_CAPACITY {
            return Err("four-player NNUE layout exceeds feature capacity".into());
        }
        Ok(Self {
            rule_id: RULE_ID,
            feature_hash: hash,
            material: material_rows,
            max_pieces,
            hand_offsets,
            turn_offset,
        })
    }

    fn board_row(square: Square, cell: u8, perspective: u8) -> u16 {
        let inverse = [0, 1, 3, 2][perspective as usize];
        let oriented = geometry().rotated[inverse][square as usize] as usize;
        let plane = usize::from(kind(cell)) * 4 + relative(color(cell), perspective);
        (plane * SQUARES + oriented) as u16
    }

    fn hand_row(&self, color: u8, piece: u8, slot: u8, perspective: u8) -> u16 {
        let kind = piece as usize;
        (self.hand_offsets[kind]
            + relative(color, perspective) * usize::from(INVENTORY[kind])
            + usize::from(slot)) as u16
    }

    fn turn_row(&self, side: u8, perspective: u8) -> u16 {
        (self.turn_offset + relative(side, perspective)) as u16
    }

    pub fn rows<'a>(
        &'a self,
        position: &'a Position,
        perspective: u8,
    ) -> impl Iterator<Item = u16> + 'a {
        let board = squares(position.occupied)
            .map(move |sq| Self::board_row(sq as Square, position.cells[sq], perspective));
        let hands = position
            .hands
            .iter()
            .enumerate()
            .flat_map(move |(color, hand)| {
                hand.iter().enumerate().flat_map(move |(piece, &count)| {
                    (0..count)
                        .map(move |slot| self.hand_row(color as u8, piece as u8, slot, perspective))
                })
            });
        board
            .chain(hands)
            .chain(std::iter::once(self.turn_row(position.side, perspective)))
    }

    pub fn bucket(&self, position: &Position) -> usize {
        ((position.occupied.count() as usize).saturating_sub(1) * BUCKETS / self.max_pieces)
            .min(BUCKETS - 1)
    }

    pub fn perspectives(side: u8) -> [Option<u8>; 2] {
        [Some(side), TEAMS.then(|| NEXT[side as usize])]
    }
}

fn feature_value(piece: u8, role: usize) -> i32 {
    let value = material(pack(0, piece));
    if TEAMS {
        if role % 2 == 0 { value / 2 } else { -value / 2 }
    } else if role == 0 {
        value * 2
    } else {
        -value * 2 / 3
    }
}

#[derive(Clone, Copy)]
pub struct Delta {
    mv: Move,
    undo: Undo,
    placed: u8,
    flipped_seats: [u8; 4],
    hand: Option<(u8, u8, bool)>,
    next: u8,
}

impl Delta {
    pub(super) fn new(position: &Position, mv: Move, undo: Undo) -> Self {
        let flipped_seats = undo.flipped.map(|square| {
            if square == OFF {
                0
            } else {
                color(position.cells[square as usize])
            }
        });
        let captured = undo.cells.1;
        let hand = if mv == Move::RESIGN {
            None
        } else if let Some(piece) = mv.drop_piece() {
            Some((
                piece,
                position.hands[undo.seat as usize][piece as usize],
                false,
            ))
        } else if captured != EMPTY {
            let piece = def(kind(captured)).base as u8;
            Some((
                piece,
                position.hands[undo.seat as usize][piece as usize] - 1,
                true,
            ))
        } else {
            None
        };
        Self {
            mv,
            undo,
            placed: if mv == Move::RESIGN {
                EMPTY
            } else {
                position.cells[mv.to as usize]
            },
            flipped_seats,
            hand,
            next: position.side,
        }
    }

    pub(super) fn apply<N: Network>(&self, model: &N, seat: u8, acc: &mut N::Accumulator) {
        let layout = model.layout();
        let mut board = |square, cell, add| {
            model.update(acc, FeatureLayout::board_row(square, cell, seat), add);
        };
        if let Some(from) = self.mv.from() {
            board(from, self.undo.cells.0, false);
        }
        let captured = self.undo.cells.1;
        if captured != EMPTY {
            board(self.mv.to, captured, false);
        }
        if self.placed != EMPTY {
            board(self.mv.to, self.placed, true);
        }
        for (square, color) in self.undo.flipped.into_iter().zip(self.flipped_seats) {
            if square == OFF {
                break;
            }
            board(square, pack(color, KING), false);
            board(square, pack(color, GHOST), true);
        }
        if let Some((piece, slot, add)) = self.hand {
            model.update(acc, layout.hand_row(self.undo.seat, piece, slot, seat), add);
        }
        if self.undo.seat != self.next {
            model.update(acc, layout.turn_row(self.undo.seat, seat), false);
            model.update(acc, layout.turn_row(self.next, seat), true);
        }
    }
}
