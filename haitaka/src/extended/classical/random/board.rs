//! What random shogi adds to the compact board: choices, their landings and
//! how likely each king is to be captured.
pub(super) use super::super::compact::{
    ALL, Board, HAND_KINDS, SQUARES, Tables, slides, tables,
};

/// Rows: (the mover, the waiting side attacks) x (ours, theirs) x these.
const THREAT_BUCKETS: usize = 12;

/// What to play: a source square or a drop kind, and the wish to promote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Action {
    /// A square, or `SQUARES + kind` for a drop.
    pub from: u8,
    pub promote: bool,
}

impl Board {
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
