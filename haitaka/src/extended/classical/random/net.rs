//! Network evaluation for the random shogi search: the ordinary piece rows are
//! kept incrementally, the king-threat rows are added at each evaluation.
use super::super::nnue::{FeatureLayout, Network};
use super::board::{Board, HAND_KINDS, KING, SQUARES, Step, tables};
use super::search::{
    Evaluator, HAND_VALUE, MOVER_THREAT, WAITING_THREAT, board_value, signed, utility,
};
use super::*;

pub(in super::super) struct NetworkEval<'a, R: ClassicalRule, N: Network<R>> {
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

/// `choice_values` with a network.
pub fn network_choice_values<R: ClassicalRule, N: Network<R>>(
    game: &ClassicalGame<R>,
    model: &N,
    depth: u8,
    params: RandomParams,
) -> Vec<(ClassicalMove<R>, f32)> {
    let rule = PhantomData;
    choice_values(game, &NetworkEval { model, rule }, depth, params)
}

/// Starting values of the feature rows for training: the handcrafted
/// evaluation. `rows` holds the board and hand rows; threat rows are appended.
pub(in super::super) fn initial_rows(rows: &mut Vec<i32>, hand_offsets: &[usize]) {
    for piece in 0..14 {
        for at in 0..SQUARES {
            // Seen from side 0: its own pieces, then those of side 1.
            rows[2 * piece * SQUARES + at] = board_value(2 * piece, at);
            rows[(2 * piece + 1) * SQUARES + at] = -board_value(2 * piece + 1, at);
        }
        let hand = &mut rows[hand_offsets[piece]..hand_offsets[piece + 1]];
        let slots = hand.len() / 2;
        for (i, row) in hand.iter_mut().enumerate() {
            *row = signed(HAND_VALUE[piece], usize::from(i >= slots));
        }
    }
    for values in [MOVER_THREAT, WAITING_THREAT] {
        rows.extend(values);
        rows.extend(values.map(|v| -v));
    }
}

/// A few rows to remove and add, per perspective.
#[derive(Default)]
struct Rows {
    /// Removed, then added.
    rows: [[[u16; 4]; 2]; 2],
    len: [[usize; 2]; 2],
}
impl Rows {
    #[inline]
    fn push(&mut self, perspective: usize, add: bool, row: u16) {
        let (perspective, add) = (perspective & 1, usize::from(add));
        let len = &mut self.len[perspective][add];
        self.rows[perspective][add][*len] = row;
        *len += 1;
    }
    #[inline]
    fn slices(&self) -> [[&[u16]; 2]; 2] {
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
    fn moved(&self, board: &Board, step: Step, old: u8, captured: u8) -> Rows {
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

    #[inline]
    fn evaluate(&self, state: &[N::Accumulator; 2], board: &Board, mut rows: Rows) -> f32 {
        let threats = board.threats(tables());
        let offset = self.model.layout().threat_offset();
        for perspective in 0..2 {
            for row in Board::threat_rows(threats, perspective == usize::from(board.side)) {
                rows.push(perspective, true, (offset + row) as u16);
            }
        }
        let bucket = self.model.layout().bucket_of(usize::from(board.pieces));
        utility(
            self.model
                .evaluate_changed(state, rows.slices(), board.side, bucket),
        )
    }
}

#[allow(private_interfaces)]
impl<R: ClassicalRule, N: Network<R>> Evaluator for NetworkEval<'_, R, N> {
    type State = [N::Accumulator; 2];
    const REMEMBER: bool = true;

    fn root(&self, board: &Board) -> Self::State {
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

    #[inline]
    fn advance(
        &self,
        parent: &Self::State,
        board: &Board,
        step: Step,
        old: u8,
        captured: u8,
    ) -> Self::State {
        let rows = self.moved(board, step, old, captured);
        self.model.changed(parent, rows.slices())
    }

    fn value(&self, state: &Self::State, board: &Board) -> f32 {
        self.evaluate(state, board, Rows::default())
    }

    fn value_after(
        &self,
        parent: &Self::State,
        board: &Board,
        step: Step,
        old: u8,
        captured: u8,
    ) -> f32 {
        self.evaluate(parent, board, self.moved(board, step, old, captured))
    }
}
