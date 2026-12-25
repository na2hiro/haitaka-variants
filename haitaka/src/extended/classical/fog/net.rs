//! Network evaluation for the fog search. The network judges complete
//! positions, but learns from games between players in the fog, so its scores
//! allow for what both sides overlook.
use super::super::compact::{Board, HAND_KINDS, Step};
use super::super::compact_net::{NetworkEval, Rows};
use super::super::nnue::{FeatureLayout, Network};
use super::search::Evaluator;
use super::*;
use std::cell::OnceCell;

/// The accumulators of a position, or how to get them: most positions are
/// evaluated once and never searched deeper, which needs no accumulators.
pub(super) struct NetState<'p, A> {
    full: OnceCell<[A; 2]>,
    parent: Option<(&'p NetState<'p, A>, Rows)>,
}

impl<A: Copy> NetState<'_, A> {
    fn full<N: Network<Gorimuchu, Accumulator = A>>(&self, model: &N) -> &[A; 2] {
        self.full.get_or_init(|| {
            let (parent, rows) = self.parent.as_ref().unwrap();
            model.changed(parent.full(model), rows.slices())
        })
    }
}

#[allow(private_interfaces)]
impl<N: Network<Gorimuchu>> Evaluator for NetworkEval<'_, Gorimuchu, N> {
    type State<'p> = NetState<'p, N::Accumulator>;

    fn root(&self, board: &Board) -> NetState<'static, N::Accumulator> {
        NetState {
            full: OnceCell::from(self.refresh(board)),
            parent: None,
        }
    }

    #[inline]
    fn advance<'p>(
        &self,
        parent: &'p NetState<'_, N::Accumulator>,
        board: &Board,
        step: Step,
        old: u8,
        captured: u8,
    ) -> NetState<'p, N::Accumulator> {
        NetState {
            full: OnceCell::new(),
            parent: Some((parent, self.moved(board, step, old, captured))),
        }
    }

    fn value(&self, state: &NetState<'_, N::Accumulator>, board: &Board) -> i32 {
        let bucket = self.model.layout().bucket_of(usize::from(board.pieces));
        let score = match (&state.parent, state.full.get()) {
            (Some((parent, rows)), None) => {
                let parent = parent.full(self.model);
                self.model
                    .evaluate_changed(parent, rows.slices(), board.side, bucket)
            }
            _ => self
                .model
                .evaluate(state.full(self.model), board.side, bucket),
        };
        score.clamp(-20_000, 20_000)
    }
}

/// The input rows of `board` for one perspective, and its output bucket.
pub(super) fn input(
    layout: &FeatureLayout<Gorimuchu>,
    board: &Board,
    perspective: u8,
) -> (Vec<u16>, usize) {
    let mut rows = Vec::with_capacity(40);
    for (at, &cell) in board.cells.iter().enumerate() {
        if let Some(code) = cell.checked_sub(1) {
            let cell = Cell {
                piece: PieceId(u16::from(code >> 1)),
                color: code & 1,
            };
            rows.push(FeatureLayout::<Gorimuchu>::board_row(at, cell, perspective));
        }
    }
    for color in 0..2 {
        for kind in 0..HAND_KINDS {
            for slot in 0..board.hands[color][kind] {
                rows.push(layout.hand_row(kind, color as u8 ^ perspective, slot.into()));
            }
        }
    }
    (rows, layout.bucket_of(usize::from(board.pieces)))
}
