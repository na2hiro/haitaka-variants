//! What the fog search needs from the compact board: sight, attacks, moves and
//! mate. A king may stay attacked, so moves are only checked for the pieces'
//! own movement, seen drops, double pawns and dead squares.
use super::super::compact::{ALL, Board, HAND_KINDS, KING, SQUARES, Step, Tables, slides};

/// Promoting is never worse for pawns, bishops and rooks.
const ALWAYS_PROMOTES: u32 = 1 << 0 | 1 << 4 | 1 << 5;
const PAWN: usize = 0;

/// Squares of a bit set, lowest first.
#[derive(Clone, Copy)]
pub(super) struct Bits(pub u128);
impl Iterator for Bits {
    type Item = usize;
    #[inline]
    fn next(&mut self) -> Option<usize> {
        if self.0 == 0 {
            return None;
        }
        let at = self.0.trailing_zeros() as usize;
        self.0 &= self.0 - 1;
        Some(at)
    }
}

pub(super) type Scored = (i32, Step);

/// Everything one side knows of a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// The viewer.
    pub side: u8,
    pub side_to_move: u8,
    /// Seen squares, `file * 9 + rank`.
    pub seen: u128,
    /// `piece * 2 + color + 1`, zero where empty or unseen.
    pub cells: [u8; SQUARES],
    /// The viewer's hand, in piece order.
    pub hand: [u8; HAND_KINDS],
}

impl Board {
    /// Squares `color` sees: its pieces and the squares they reach.
    #[inline]
    pub(super) fn sight(&self, t: &Tables, color: usize) -> u128 {
        let all = self.all();
        let own = self.occupied[color];
        Bits(own).fold(own, |seen, at| {
            seen | t.attacks(usize::from(self.cells[at]) - 1, at, all)
        })
    }

    pub(super) fn view(&self, t: &Tables, color: usize) -> View {
        let seen = self.sight(t, color);
        let mut cells = [0; SQUARES];
        for at in Bits(seen & self.all()) {
            cells[at] = self.cells[at];
        }
        View {
            side: color as u8,
            side_to_move: self.side,
            seen,
            cells,
            hand: self.hands[color],
        }
    }

    /// Does this position look like `view` to its viewer?
    #[inline]
    pub(super) fn looks_like(&self, view: &View) -> bool {
        // Equal contents on the seen squares block the same lines, so the
        // sight is equal too.
        let mut diff = 0;
        for at in Bits(view.seen) {
            diff |= self.cells[at] ^ view.cells[at];
        }
        let own = self.occupied[usize::from(view.side)];
        diff == 0 && own & !view.seen == 0 && self.hands[usize::from(view.side)] == view.hand
    }

    #[inline]
    pub(super) fn attacked(&self, t: &Tables, at: usize, by: usize) -> bool {
        self.reached(t, at, by, self.all())
    }

    /// Whether a piece of `by` reaches `at` given the occupied squares.
    #[inline]
    pub(super) fn reached(&self, t: &Tables, at: usize, by: usize, occupied: u128) -> bool {
        let own = self.occupied[by] & occupied;
        Bits(own & t.near[by ^ 1][at]).any(|from| {
            let code = usize::from(self.cells[from]) - 1;
            t.steps[code ^ 1][at] >> from & 1 != 0
        }) || Bits(own & self.sliders & t.lines[at]).any(|from| {
            let code = usize::from(self.cells[from]) - 1;
            // Nothing stands between the slider and the target.
            t.open[code][from] >> at & 1 != 0 && t.between(from, at) & occupied == 0
        })
    }

    /// Whether `color`'s king could be captured. False once it is gone.
    #[inline]
    pub(super) fn checked(&self, t: &Tables, color: usize) -> bool {
        let king = usize::from(self.kings[color]);
        king < SQUARES && self.attacked(t, king, color ^ 1)
    }

    #[inline]
    fn push_steps<const FULL: bool>(
        &self,
        t: &Tables,
        from: usize,
        targets: u128,
        out: &mut Vec<Scored>,
    ) {
        let code = usize::from(self.cells[from]) - 1;
        let kind = code >> 1;
        let zone = t.zone[code & 1];
        for to in Bits(targets) {
            let step = |code: usize| {
                let (from, to) = (from as u8, to as u8);
                (
                    0,
                    Step {
                        from,
                        to,
                        code: code as u8,
                    },
                )
            };
            let promotes = kind < 6 && zone & (1 << from | 1 << to) != 0;
            if promotes {
                out.push(step(Self::promoted(code)));
            }
            let dead = t.dead[code] >> to & 1 != 0;
            if !promotes || !dead && (FULL || ALWAYS_PROMOTES >> kind & 1 == 0) {
                out.push(step(code));
            }
        }
    }

    /// Captures, and promotions of pawns, bishops and rooks.
    #[inline]
    pub(super) fn tactical(&self, t: &Tables, out: &mut Vec<Scored>) {
        let side = usize::from(self.side);
        let zone = t.zone[side];
        for from in Bits(self.occupied[side]) {
            let code = usize::from(self.cells[from]) - 1;
            let mut targets = self.occupied[side ^ 1];
            if ALWAYS_PROMOTES >> (code >> 1) & 1 != 0 {
                targets |= if zone >> from & 1 != 0 { ALL } else { zone };
            }
            targets &= !self.occupied[side] & t.open[code][from];
            if targets != 0 && slides(code) != 0 {
                targets &= t.attacks(code, from, self.all());
            }
            if targets != 0 {
                self.push_steps::<false>(t, from, targets, out);
            }
        }
    }

    /// The moves `tactical` leaves out. Drops go to seen squares.
    #[inline]
    pub(super) fn quiet(&self, t: &Tables, out: &mut Vec<Scored>) {
        let side = usize::from(self.side);
        let zone = t.zone[side];
        let mut seen = 0;
        for from in Bits(self.occupied[side]) {
            let reach = self.reach(t, from);
            seen |= reach;
            let kind = (usize::from(self.cells[from]) - 1) >> 1;
            let mut targets = !self.occupied[side ^ 1];
            if ALWAYS_PROMOTES >> kind & 1 != 0 {
                targets &= if zone >> from & 1 != 0 { 0 } else { !zone };
            }
            self.push_steps::<false>(t, from, reach & targets, out);
        }
        self.push_drops(t, seen, out);
    }

    #[inline]
    fn push_drops(&self, t: &Tables, seen: u128, out: &mut Vec<Scored>) {
        let side = usize::from(self.side);
        for kind in 0..HAND_KINDS {
            if self.hands[side][kind] == 0 {
                continue;
            }
            for to in Bits(self.drops(t, kind) & seen) {
                out.push((
                    0,
                    Step {
                        from: (SQUARES + kind) as u8,
                        to: to as u8,
                        code: (kind * 2 + side) as u8,
                    },
                ));
            }
        }
    }

    /// Every move the pieces allow, pawn-drop mates included.
    pub(super) fn all_moves(&self, t: &Tables, out: &mut Vec<Scored>) {
        let side = usize::from(self.side);
        let mut seen = 0;
        for from in Bits(self.occupied[side]) {
            let reach = self.reach(t, from);
            seen |= reach;
            self.push_steps::<true>(t, from, reach, out);
        }
        self.push_drops(t, seen, out);
    }

    #[inline]
    pub(super) fn source(&self, step: Step) -> u8 {
        self.cells.get(usize::from(step.from)).copied().unwrap_or(0)
    }

    /// The mover's king is attacked and no move saves it.
    pub(super) fn mated(&self, t: &Tables) -> bool {
        let side = usize::from(self.side);
        if !self.checked(t, side) {
            return false;
        }
        let mut moves = Vec::with_capacity(128);
        self.all_moves(t, &mut moves);
        let mut board = self.clone();
        !moves.into_iter().any(|(_, step)| {
            let (old, key) = (board.source(step), board.key);
            let captured = board.make(t, step);
            let safe = !board.checked(t, side);
            board.unmake(step, captured, old, key);
            safe
        })
    }

    /// Whether `step` drops a pawn that mates, which is illegal.
    pub(super) fn pawn_drop_mates(&self, t: &Tables, step: Step) -> bool {
        if usize::from(step.from) != SQUARES + PAWN {
            return false;
        }
        let mut next = self.clone();
        next.make(t, step);
        next.mated(t)
    }

    pub(super) fn legal(&self, t: &Tables) -> Vec<Step> {
        let mut moves = Vec::with_capacity(128);
        self.all_moves(t, &mut moves);
        moves
            .into_iter()
            .map(|(_, step)| step)
            .filter(|&step| !self.pawn_drop_mates(t, step))
            .collect()
    }

    /// The winner after a completed move, repetition aside.
    pub(super) fn winner(&self, t: &Tables) -> Option<u8> {
        if let Some(lost) = (0..2).find(|&c| usize::from(self.kings[c]) >= SQUARES) {
            return Some(lost as u8 ^ 1);
        }
        let mover = self.side ^ 1;
        (self.mated(t) && !self.checked(t, usize::from(mover))).then_some(mover)
    }

    #[inline]
    pub(super) fn is_king(cell: u8) -> bool {
        cell != 0 && usize::from(cell - 1) >> 1 == KING
    }
}
