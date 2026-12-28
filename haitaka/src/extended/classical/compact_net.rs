//! Incremental network input for the compact board: the piece rows of
//! `FeatureLayout`, as they change with a move.
use super::compact::{Board, HAND_KINDS, KING, SQUARES, Step};
use super::nnue::{FeatureLayout, Network};
use super::*;

/// The network evaluation of a dedicated search, which implements its own
/// `Evaluator` with it.
pub(super) struct NetworkEval<'a, R: ClassicalRule, N: Network<R>> {
    pub model: &'a N,
    pub rule: PhantomData<R>,
}

#[inline]
fn cell(code: usize) -> Cell {
    Cell {
        piece: PieceId((code >> 1) as u16),
        color: (code & 1) as u8,
    }
}

/// A few rows to remove and add, per perspective.
#[derive(Default)]
pub(super) struct Rows {
    /// Removed, then added.
    rows: [[[u16; 4]; 2]; 2],
    len: [[usize; 2]; 2],
}
impl Rows {
    #[inline]
    pub(super) fn push(&mut self, perspective: usize, add: bool, row: u16) {
        let (perspective, add) = (perspective & 1, usize::from(add));
        let len = &mut self.len[perspective][add];
        self.rows[perspective][add][*len] = row;
        *len += 1;
    }
    #[inline]
    pub(super) fn slices(&self) -> [[&[u16]; 2]; 2] {
        let of = |p: usize, add: usize| &self.rows[p][add][..self.len[p][add]];
        [[of(0, 0), of(0, 1)], [of(1, 0), of(1, 1)]]
    }
}

impl<R: ClassicalRule, N: Network<R>> NetworkEval<'_, R, N> {
    #[inline]
    fn change(&self, rows: &mut Rows, at: usize, code: usize, add: bool) {
        for perspective in 0..2 {
            let row = FeatureLayout::<R>::board_row(at, cell(code), perspective as u8);
            rows.push(perspective, add, row);
        }
    }

    #[inline]
    fn change_hand(&self, rows: &mut Rows, kind: usize, color: usize, slot: u8, add: bool) {
        for perspective in 0..2 {
            let relative = (color ^ perspective) as u8;
            let row = self.model.layout().hand_row(kind, relative, slot.into());
            rows.push(perspective, add, row);
        }
    }

    /// The piece rows changed by `step`; `board` is the position after it.
    #[inline]
    pub(super) fn moved(&self, board: &Board, step: Step, old: u8, captured: u8) -> Rows {
        let mut rows = Rows::default();
        let (from, to) = (usize::from(step.from), usize::from(step.to));
        let code = usize::from(step.code);
        let color = code & 1;
        if old == 0 {
            let kind = from - SQUARES;
            self.change_hand(&mut rows, kind, color, board.hands[color][kind], false);
        } else {
            self.change(&mut rows, from, usize::from(old) - 1, false);
        }
        if captured != 0 {
            let victim = usize::from(captured) - 1;
            self.change(&mut rows, to, victim, false);
            if victim >> 1 != KING {
                let kind = Board::base(victim);
                self.change_hand(&mut rows, kind, color, board.hands[color][kind] - 1, true);
            }
        }
        self.change(&mut rows, to, code, true);
        rows
    }

    /// The accumulators of `board`, from nothing.
    pub(super) fn refresh(&self, board: &Board) -> [N::Accumulator; 2] {
        let mut state = [self.model.empty(); 2];
        let mut add = |rows: Rows| state = self.model.changed(&state, rows.slices());
        for (at, &cell) in board.cells.iter().enumerate() {
            if cell != 0 {
                let mut rows = Rows::default();
                self.change(&mut rows, at, usize::from(cell) - 1, true);
                add(rows);
            }
        }
        for color in 0..2 {
            for kind in 0..HAND_KINDS {
                for slot in 0..board.hands[color][kind] {
                    let mut rows = Rows::default();
                    self.change_hand(&mut rows, kind, color, slot, true);
                    add(rows);
                }
            }
        }
        state
    }
}
