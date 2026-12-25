//! Network evaluation for the random shogi search: the ordinary piece rows are
//! kept incrementally, the king-threat rows are added at each evaluation.
use super::super::compact::{Board, SQUARES, Step, tables};
use super::super::compact_net::{NetworkEval, Rows};
use super::super::nnue::Network;
use super::search::{
    Evaluator, HAND_VALUE, MOVER_THREAT, WAITING_THREAT, board_value, signed, utility,
};
use super::*;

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

impl<R: ClassicalRule, N: Network<R>> NetworkEval<'_, R, N> {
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
        self.refresh(board)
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
