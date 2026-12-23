//! A compact board for the random shogi search: plain arrays and bitboards
//! with make and unmake, no history. Squares are `file * 9 + rank`, as in
//! `Rect<9, 9>`; piece codes are `piece * 2 + color`, plus one for "occupied".
use super::*;
use std::sync::OnceLock;

pub(in super::super) const SQUARES: usize = 81;
const CODES: usize = 28;
pub(super) const KING: usize = 7;
/// Unpromoted kinds that can be in hand (all but the king).
pub(super) const HAND_KINDS: usize = 7;
const ALL: u128 = (1 << SQUARES) - 1;
/// Rows: (the mover, the waiting side attacks) x (ours, theirs) x these.
const THREAT_BUCKETS: usize = 12;

pub(super) struct Tables {
    steps: [[u128; SQUARES]; CODES],
    /// Ascending rays first: (0,1), (1,0), (1,1), (1,-1), then their opposites.
    rays: [[u128; SQUARES]; 8],
    /// Squares from which a step of any piece of the other color reaches a
    /// king of this color.
    near: [[u128; SQUARES]; 2],
    /// Squares on a rank, file or diagonal with this one.
    lines: [u128; SQUARES],
    pub(super) zone: [u128; 2],
    /// Squares where an unpromoted piece could never move again.
    dead: [u128; CODES],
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
                for (piece, def) in RandomShogi::PIECES.iter().enumerate() {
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

/// What to play: a source square or a drop kind, and the wish to promote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Action {
    /// A square, or `SQUARES + kind` for a drop.
    pub from: u8,
    pub promote: bool,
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
pub(in super::super) struct Board {
    /// `code + 1`, or zero.
    pub(super) cells: [u8; SQUARES],
    pub(super) occupied: [u128; 2],
    /// Pieces of either color that move along lines.
    sliders: u128,
    pub(super) hands: [[u8; HAND_KINDS]; 2],
    /// King squares, `SQUARES` when captured.
    pub(super) kings: [u8; 2],
    pub(super) side: u8,
    pub(super) pieces: u8,
    pub(super) key: u64,
}

/// One if the piece moves along lines (L, B, R, +B, +R).
#[inline]
fn slides(code: usize) -> u128 {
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
    #[inline]
    fn rook(&self, at: usize, occupied: u128) -> u128 {
        upward(self.rays[0][at], occupied)
            | upward(self.rays[1][at], occupied)
            | downward(self.rays[4][at], occupied)
            | downward(self.rays[5][at], occupied)
    }
    #[inline]
    fn bishop(&self, at: usize, occupied: u128) -> u128 {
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
    pub(in super::super) fn new<R: ClassicalRule>(position: &Position<R>) -> Self {
        let mut board = Self {
            cells: [0; SQUARES],
            occupied: [0; 2],
            sliders: 0,
            hands: [[0; HAND_KINDS]; 2],
            kings: [SQUARES as u8; 2],
            side: position.side,
            pieces: 0,
            key: 0,
        };
        let t = tables();
        for (at, cell) in position.cells.iter().enumerate() {
            if let Some(cell) = cell {
                board.place(
                    t,
                    at,
                    usize::from(cell.piece.0) * 2 + usize::from(cell.color),
                );
            }
        }
        for color in 0..2u8 {
            for kind in 0..HAND_KINDS {
                let count = position.hands.count(color, PieceId(kind as u16)) as u8;
                board.hands[color as usize][kind] = count;
                board.key ^= t.hand_keys[color as usize][kind][usize::from(count)];
            }
        }
        if board.side == 1 {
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

    /// The landing squares of `action`; empty if it cannot be played.
    #[inline]
    pub(super) fn landings(&self, t: &Tables, action: Action) -> u128 {
        let from = usize::from(action.from);
        if from >= SQUARES {
            self.drops(t, from - SQUARES)
        } else {
            self.reach(t, from)
        }
    }

    /// The piece code of `action` after landing on `to`.
    #[inline]
    pub(super) fn landed(&self, t: &Tables, action: Action, to: usize) -> usize {
        let from = usize::from(action.from);
        if from >= SQUARES {
            return (from - SQUARES) * 2 + usize::from(self.side);
        }
        let code = usize::from(self.cells[from]) - 1;
        if code >> 1 < 6
            && t.zone[code & 1] & (1 << from | 1 << to) != 0
            && (action.promote || t.dead[code] & (1 << to) != 0)
        {
            Self::promoted(code)
        } else {
            code
        }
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

    /// The smallest number of landing squares among the pieces attacking the
    /// king of `victim`: its captor succeeds with one over this. Zero if none.
    #[inline]
    pub(super) fn king_threat(&self, t: &Tables, victim: usize) -> u32 {
        let king = usize::from(self.kings[victim]);
        if king >= SQUARES {
            return 0;
        }
        let own = self.occupied[victim ^ 1];
        let all = self.all();
        let mut near = own & (t.near[victim][king] | t.lines[king] & self.sliders);
        let mut best = 0;
        while near != 0 {
            let at = near.trailing_zeros() as usize;
            near &= near - 1;
            let code = usize::from(self.cells[at]) - 1;
            // The attacker's step seen from the king, in the king's color.
            let steps = t.steps[code ^ 1][king] >> at & 1 != 0;
            if !steps && slides(code) == 0 {
                continue;
            }
            let reach = t.attacks(code, at, all) & !own;
            if steps || reach & (1 << king) != 0 {
                let n = reach.count_ones();
                if best == 0 || n < best {
                    best = n;
                }
            }
        }
        best
    }

    /// King threats of (the mover, the waiting side).
    #[inline]
    pub(super) fn threats(&self, t: &Tables) -> [u32; 2] {
        let side = usize::from(self.side);
        [self.king_threat(t, side ^ 1), self.king_threat(t, side)]
    }

    #[inline]
    pub(super) fn threat_bucket(n: u32) -> usize {
        match n {
            1..=8 => n as usize - 1,
            9..=10 => 8,
            11..=12 => 9,
            13..=15 => 10,
            _ => 11,
        }
    }

    /// The network's threat rows for `threats`, for one perspective.
    pub(in super::super) fn threat_rows(
        threats: [u32; 2],
        perspective_moves: bool,
    ) -> impl Iterator<Item = usize> {
        threats
            .into_iter()
            .enumerate()
            .filter(|&(_, n)| n != 0)
            .map(move |(waiting, n)| {
                let theirs = (waiting == 0) != perspective_moves;
                (waiting * 2 + usize::from(theirs)) * THREAT_BUCKETS + Self::threat_bucket(n)
            })
    }

    pub(in super::super) fn position_threats(&self) -> [u32; 2] {
        self.threats(tables())
    }

    /// Every distinct choice of the mover. A wish not to promote is listed
    /// only where it can change the outcome.
    /// Each comes with its landing squares.
    pub(super) fn actions(&self, t: &Tables, out: &mut Vec<(Action, u128)>) {
        out.clear();
        let side = usize::from(self.side);
        let mut own = self.occupied[side];
        while own != 0 {
            let at = own.trailing_zeros() as usize;
            own &= own - 1;
            let reach = self.reach(t, at);
            if reach == 0 {
                continue;
            }
            let code = usize::from(self.cells[at]) - 1;
            let zone = t.zone[side];
            let promotes = code >> 1 < 6 && (zone >> at & 1 != 0 || reach & zone != 0);
            let action = |promote| Action {
                from: at as u8,
                promote,
            };
            out.push((action(promotes), reach));
            if promotes {
                let free = reach & !t.dead[code] & if zone >> at & 1 != 0 { ALL } else { zone };
                if free != 0 {
                    out.push((action(false), reach));
                }
            }
        }
        for kind in 0..HAND_KINDS {
            if self.hands[side][kind] == 0 {
                continue;
            }
            let reach = self.drops(t, kind);
            if reach != 0 {
                let action = Action {
                    from: (SQUARES + kind) as u8,
                    promote: false,
                };
                out.push((action, reach));
            }
        }
    }
}
