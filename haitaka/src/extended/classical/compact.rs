//! A compact 9x9 shogi board for the dedicated searches (random and fog shogi):
//! plain arrays and bitboards with make and unmake, no history. Squares are `file * 9 + rank`, as in
//! `Rect<9, 9>`; piece codes are `piece * 2 + color`, plus one for "occupied".
use super::*;
use std::sync::OnceLock;

pub(super) const SQUARES: usize = 81;
pub(super) const CODES: usize = 28;
pub(super) const PIECES: &[PieceDef] = SHO_PIECES.split_at(14).0;
pub(super) const KING: usize = 7;
/// Unpromoted kinds that can be in hand (all but the king).
pub(super) const HAND_KINDS: usize = 7;
pub(super) const ALL: u128 = (1 << SQUARES) - 1;
pub(super) struct Tables {
    pub(super) steps: [[u128; SQUARES]; CODES],
    /// Ascending rays first: (0,1), (1,0), (1,1), (1,-1), then their opposites.
    pub(super) rays: [[u128; SQUARES]; 8],
    /// Squares from which a step of any piece of the other color reaches a
    /// king of this color.
    pub(super) near: [[u128; SQUARES]; 2],
    /// Squares on a rank, file or diagonal with this one.
    pub(super) lines: [u128; SQUARES],
    /// What a piece reaches on an empty board.
    #[cfg(feature = "gorimuchu")]
    pub(super) open: [[u128; SQUARES]; CODES],
    pub(super) zone: [u128; 2],
    /// Squares where an unpromoted piece could never move again.
    pub(super) dead: [u128; CODES],
    keys: [[u64; SQUARES]; CODES],
    hand_keys: [[[u64; 19]; HAND_KINDS]; 2],
    pub(super) side_key: u64,
}

pub(super) fn tables() -> &'static Tables {
    static TABLES: OnceLock<Box<Tables>> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut t = Box::new(Tables {
            steps: [[0; SQUARES]; CODES],
            rays: [[0; SQUARES]; 8],
            near: [[0; SQUARES]; 2],
            lines: [0; SQUARES],
            #[cfg(feature = "gorimuchu")]
            open: [[0; SQUARES]; CODES],
            zone: [0; 2],
            dead: [0; CODES],
            keys: [[0; SQUARES]; CODES],
            hand_keys: [[[0; 19]; HAND_KINDS]; 2],
            side_key: mix64(0x52_41_4e_44),
        });
        const RAYS: [(isize, isize); 8] = [
            (0, 1),
            (1, 0),
            (1, 1),
            (1, -1),
            (0, -1),
            (-1, 0),
            (-1, -1),
            (-1, 1),
        ];
        for at in 0..SQUARES {
            for (ray, (dx, dy)) in t.rays.iter_mut().zip(RAYS) {
                let mut next = at;
                while let Some(to) = Rect::<9, 9>::offset(next, dx, dy) {
                    ray[at] |= 1 << to;
                    next = to;
                }
            }
            t.lines[at] = t.rays.iter().fold(0, |all, ray| all | ray[at]);
            for color in 0..2 {
                let rank = if color == 0 { at % 9 } else { 8 - at % 9 };
                if rank < 3 {
                    t.zone[color] |= 1 << at;
                }
                for (piece, def) in PIECES.iter().enumerate() {
                    let code = piece * 2 + color;
                    let sign = if color == 0 { 1 } else { -1 };
                    for &(dx, dy) in def.steps {
                        if let Some(to) = Rect::<9, 9>::offset(at, dx * sign, dy * sign) {
                            t.steps[code][at] |= 1 << to;
                        }
                    }
                    // A king sees a step attacker by the attacker's own step
                    // in its color.
                    t.near[color][at] |= t.steps[code][at];
                    if rank < def.dead_ranks {
                        t.dead[code] |= 1 << at;
                    }
                    t.keys[code][at] = cell_key(
                        at,
                        Some(Cell {
                            piece: PieceId(piece as u16),
                            color: color as u8,
                        }),
                    );
                }
            }
        }
        #[cfg(feature = "gorimuchu")]
        for code in 0..CODES {
            for at in 0..SQUARES {
                t.open[code][at] = t.attacks(code, at, 0);
            }
        }
        for color in 0..2u8 {
            for kind in 0..HAND_KINDS {
                for count in 0..19 {
                    t.hand_keys[color as usize][kind][count] =
                        hand_key(color, PieceId(kind as u16), count as u16);
                }
            }
        }
        t
    })
}

/// One landing square: where the piece goes and what it is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Step {
    pub from: u8,
    pub to: u8,
    /// The piece code after the move (not offset by one).
    pub code: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Board {
    /// `code + 1`, or zero.
    pub(super) cells: [u8; SQUARES],
    pub(super) occupied: [u128; 2],
    /// Pieces of either color that move along lines.
    pub(super) sliders: u128,
    pub(super) hands: [[u8; HAND_KINDS]; 2],
    /// King squares, `SQUARES` when captured.
    pub(super) kings: [u8; 2],
    pub(super) side: u8,
    pub(super) pieces: u8,
    pub(super) key: u64,
}

/// One if the piece moves along lines (L, B, R, +B, +R).
#[inline]
pub(super) fn slides(code: usize) -> u128 {
    const SLIDERS: u32 = 1 << 1 | 1 << 4 | 1 << 5 | 1 << 12 | 1 << 13;
    u128::from(SLIDERS >> (code >> 1) & 1)
}

#[inline]
fn upward(ray: u128, occupied: u128) -> u128 {
    // Everything up to and including the first blocker.
    let hit = ray & occupied;
    ray & (hit ^ hit.wrapping_sub(1))
}
#[inline]
fn downward(ray: u128, occupied: u128) -> u128 {
    // The sentinel makes the shift well defined when nothing blocks.
    let hit = (ray & occupied) | 1;
    ray & (ALL << (127 - hit.leading_zeros()))
}

impl Tables {
    /// The squares strictly between two squares on one line.
    #[cfg(feature = "gorimuchu")]
    #[inline]
    pub(super) fn between(&self, a: usize, b: usize) -> u128 {
        let (low, high) = if a < b { (a, b) } else { (b, a) };
        let ray = |i: usize| self.rays[i][low];
        let i = (0..4).find(|&i| ray(i) >> high & 1 != 0);
        i.map_or(0, |i| ray(i) & !self.rays[i][high] & !(1 << high))
    }
    #[inline]
    pub(super) fn rook(&self, at: usize, occupied: u128) -> u128 {
        upward(self.rays[0][at], occupied)
            | upward(self.rays[1][at], occupied)
            | downward(self.rays[4][at], occupied)
            | downward(self.rays[5][at], occupied)
    }
    #[inline]
    pub(super) fn bishop(&self, at: usize, occupied: u128) -> u128 {
        upward(self.rays[2][at], occupied)
            | upward(self.rays[3][at], occupied)
            | downward(self.rays[6][at], occupied)
            | downward(self.rays[7][at], occupied)
    }
    #[inline]
    pub(super) fn attacks(&self, code: usize, at: usize, occupied: u128) -> u128 {
        let steps = self.steps[code][at];
        match code >> 1 {
            1 if code & 1 == 0 => downward(self.rays[4][at], occupied),
            1 => upward(self.rays[0][at], occupied),
            4 | 12 => steps | self.bishop(at, occupied),
            5 | 13 => steps | self.rook(at, occupied),
            _ => steps,
        }
    }
}

impl Board {
    pub(super) fn new<R: ClassicalRule>(position: &Position<R>) -> Self {
        let mut cells = [0; SQUARES];
        for (to, cell) in cells.iter_mut().zip(&position.cells) {
            *to = cell.map_or(0, |c| c.piece.0 as u8 * 2 + c.color + 1);
        }
        let hands = std::array::from_fn(|color| {
            std::array::from_fn(|kind| {
                position.hands.count(color as u8, PieceId(kind as u16)) as u8
            })
        });
        Self::from_parts(&cells, hands, position.side)
    }

    pub(super) fn from_parts(
        cells: &[u8; SQUARES],
        hands: [[u8; HAND_KINDS]; 2],
        side: u8,
    ) -> Self {
        let mut board = Self {
            cells: [0; SQUARES],
            occupied: [0; 2],
            sliders: 0,
            hands,
            kings: [SQUARES as u8; 2],
            side,
            pieces: 0,
            key: 0,
        };
        let t = tables();
        for (at, &cell) in cells.iter().enumerate() {
            if cell != 0 {
                board.place(t, at, usize::from(cell) - 1);
            }
        }
        for (keys, hand) in t.hand_keys.iter().zip(hands) {
            for (keys, count) in keys.iter().zip(hand) {
                board.key ^= keys[usize::from(count)];
            }
        }
        if side == 1 {
            board.key ^= t.side_key;
        }
        board
    }

    #[inline]
    fn place(&mut self, t: &Tables, at: usize, code: usize) {
        self.cells[at] = code as u8 + 1;
        self.occupied[code & 1] |= 1 << at;
        self.sliders |= slides(code) << at;
        self.key ^= t.keys[code][at];
        self.pieces += 1;
        if code >> 1 == KING {
            self.kings[code & 1] = at as u8;
        }
    }

    #[inline]
    pub(super) fn all(&self) -> u128 {
        self.occupied[0] | self.occupied[1]
    }

    /// Where a friendly piece on `at` may land.
    #[inline]
    pub(super) fn reach(&self, t: &Tables, at: usize) -> u128 {
        let code = usize::from(self.cells[at]) - 1;
        t.attacks(code, at, self.all()) & !self.occupied[code & 1]
    }

    /// Where a piece of `kind` from the mover's hand may land.
    #[inline]
    pub(super) fn drops(&self, t: &Tables, kind: usize) -> u128 {
        let code = kind * 2 + usize::from(self.side);
        let mut empty = ALL & !self.all() & !t.dead[code];
        if kind == 0 {
            for file in 0..9 {
                let mask = 0x1ffu128 << (file * 9);
                let mut own = self.occupied[usize::from(self.side)] & mask;
                while own != 0 {
                    let at = own.trailing_zeros() as usize;
                    own &= own - 1;
                    if usize::from(self.cells[at]) == code + 1 {
                        empty &= !mask;
                        break;
                    }
                }
            }
        }
        empty
    }

    /// P, L, N, S, B, R (0..=5) promote to 8..=13.
    #[inline]
    pub(super) fn promoted(code: usize) -> usize {
        code + 16
    }

    /// The hand kind of a captured piece.
    #[inline]
    pub(super) fn base(code: usize) -> usize {
        let piece = code >> 1;
        if piece >= 8 { piece - 8 } else { piece }
    }

    /// Play `step` and return the captured cell for `unmake`.
    #[inline]
    pub(super) fn make(&mut self, t: &Tables, step: Step) -> u8 {
        let (from, to, code) = (
            usize::from(step.from),
            usize::from(step.to),
            usize::from(step.code),
        );
        let side = usize::from(self.side);
        if from >= SQUARES {
            let count = &mut self.hands[side][from - SQUARES];
            let keys = &t.hand_keys[side][from - SQUARES];
            self.key ^= keys[usize::from(*count)] ^ keys[usize::from(*count - 1)];
            *count -= 1;
        } else {
            let old = usize::from(self.cells[from]) - 1;
            self.cells[from] = 0;
            self.occupied[side] ^= 1 << from;
            self.sliders &= !(1 << from);
            self.key ^= t.keys[old][from];
            self.pieces -= 1;
        }
        let captured = self.cells[to];
        if captured != 0 {
            let victim = usize::from(captured) - 1;
            self.occupied[side ^ 1] ^= 1 << to;
            self.sliders &= !(1 << to);
            self.key ^= t.keys[victim][to];
            self.pieces -= 1;
            if victim >> 1 == KING {
                self.kings[side ^ 1] = SQUARES as u8;
            } else {
                let kind = Self::base(victim);
                let count = &mut self.hands[side][kind];
                let keys = &t.hand_keys[side][kind];
                self.key ^= keys[usize::from(*count)] ^ keys[usize::from(*count + 1)];
                *count += 1;
            }
        }
        self.place(t, to, code);
        self.side ^= 1;
        self.key ^= t.side_key;
        captured
    }

    /// Undo `make(step)`; `key` and `old` are the key and source cell before it.
    #[inline]
    pub(super) fn unmake(&mut self, step: Step, captured: u8, old: u8, key: u64) {
        let (from, to, code) = (
            usize::from(step.from),
            usize::from(step.to),
            usize::from(step.code),
        );
        self.side ^= 1;
        let side = usize::from(self.side);
        self.occupied[side] ^= 1 << to;
        self.sliders &= !(1 << to);
        self.cells[to] = captured;
        if captured != 0 {
            let victim = usize::from(captured) - 1;
            self.sliders |= slides(victim) << to;
            self.occupied[side ^ 1] ^= 1 << to;
            if victim >> 1 == KING {
                self.kings[side ^ 1] = to as u8;
            } else {
                self.hands[side][Self::base(victim)] -= 1;
            }
        } else {
            self.pieces -= 1;
        }
        if from >= SQUARES {
            self.hands[side][from - SQUARES] += 1;
        } else {
            self.cells[from] = old;
            self.occupied[side] ^= 1 << from;
            self.sliders |= slides(usize::from(old) - 1) << from;
            self.pieces += 1;
            if code >> 1 == KING {
                self.kings[side] = from as u8;
            }
        }
        self.key = key;
    }
}
