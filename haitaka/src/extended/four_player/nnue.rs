//! Four rotated perspectives over the same feature table.
use super::*;
use crate::extended::search::SearchResult;
use std::cell::Cell;

pub const WIDTH: usize = 256;
#[cfg_attr(feature = "yonin-medamagaeru", path = "nnue/number_features.rs")]
mod features;
use features::Delta;
pub use features::{FeatureLayout, ROW_CAPACITY};

/// Seats counted in turn order from `perspective`, which is 0.
fn relative(seat: u8, perspective: u8) -> usize {
    let index = [0, 2, 1, 3];
    (index[seat as usize] + 4 - index[perspective as usize]) & 3
}

pub trait Network {
    type Accumulator: Copy + core::fmt::Debug + Eq;
    fn layout(&self) -> &FeatureLayout;
    fn empty(&self) -> Self::Accumulator;
    fn update(&self, acc: &mut Self::Accumulator, row: u16, add: bool);
    fn evaluate(
        &self,
        us: &Self::Accumulator,
        them: Option<&Self::Accumulator>,
        bucket: usize,
    ) -> i32;
}

fn refresh<N: Network>(model: &N, position: &Position) -> [N::Accumulator; 4] {
    std::array::from_fn(|seat| {
        let mut acc = model.empty();
        for row in model.layout().rows(position, seat as u8) {
            model.update(&mut acc, row, true);
        }
        acc
    })
}

pub fn evaluate<N: Network>(model: &N, position: &Position) -> i32 {
    Evaluator::new(model, position).score(position, position.side)
}

struct Frame<A: Copy> {
    delta: Option<Delta>,
    accumulators: [Cell<Option<A>>; 4],
}

struct Evaluator<'a, N: Network> {
    model: &'a N,
    frames: Vec<Frame<N::Accumulator>>,
    ply: usize,
}

impl<'a, N: Network> Evaluator<'a, N> {
    fn new(model: &'a N, position: &Position) -> Self {
        let root = Frame {
            delta: None,
            accumulators: refresh(model, position).map(|a| Cell::new(Some(a))),
        };
        Self {
            model,
            frames: vec![root],
            ply: 0,
        }
    }

    fn accumulator(&self, ply: usize, seat: u8) -> N::Accumulator {
        let frame = &self.frames[ply];
        let cached = &frame.accumulators[seat as usize];
        if let Some(value) = cached.get() {
            return value;
        }
        let mut value = self.accumulator(ply - 1, seat);
        frame
            .delta
            .as_ref()
            .unwrap()
            .apply(self.model, seat, &mut value);
        cached.set(Some(value));
        value
    }
}

use super::search::Evaluation;
impl<N: Network> Evaluation for Evaluator<'_, N> {
    const EXPENSIVE: bool = true;
    fn score(&self, position: &Position, seat: u8) -> i32 {
        let them =
            FeatureLayout::perspectives(seat)[1].map(|other| self.accumulator(self.ply, other));
        let us = self.accumulator(self.ply, seat);
        self.model
            .evaluate(&us, them.as_ref(), self.model.layout().bucket(position))
    }
    fn push(&mut self, position: &Position, mv: Move, undo: &Undo) {
        self.ply += 1;
        let delta = Some(Delta::new(position, mv, *undo));
        if let Some(frame) = self.frames.get_mut(self.ply) {
            frame.delta = delta;
            for accumulator in &frame.accumulators {
                accumulator.set(None);
            }
        } else {
            self.frames.push(Frame {
                delta,
                accumulators: std::array::from_fn(|_| Cell::new(None)),
            });
        }
    }
    fn pop(&mut self, _position: &Position, _mv: Move, _undo: &Undo) {
        self.ply -= 1;
    }
}

impl Game {
    pub fn search_with_nnue<N: Network>(
        &self,
        depth: u8,
        ms: u32,
        nodes: u32,
        model: &N,
    ) -> Result<SearchResult<Move>, String> {
        self.search_using(depth, ms, nodes, Evaluator::new(model, &self.position))
    }

    /// `search_view` with a network.
    pub fn search_view_with_nnue<N: Network>(
        &self,
        seat: u8,
        nodes: u32,
        model: &N,
    ) -> Result<SearchResult<Move>, String> {
        self.view_using(seat, nodes, Evaluator::new(model, &self.position))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestNet(FeatureLayout);
    impl Network for TestNet {
        type Accumulator = u64;
        fn layout(&self) -> &FeatureLayout {
            &self.0
        }
        fn empty(&self) -> u64 {
            0
        }
        fn update(&self, acc: &mut u64, row: u16, add: bool) {
            let value = mix64(u64::from(row));
            *acc = if add {
                acc.wrapping_add(value)
            } else {
                acc.wrapping_sub(value)
            };
        }
        fn evaluate(&self, us: &u64, them: Option<&u64>, bucket: usize) -> i32 {
            (mix64(*us ^ them.copied().unwrap_or_default().rotate_left(23) ^ bucket as u64) % 2000)
                as i32
                - 1000
        }
    }

    #[test]
    fn incremental_accumulators_match_refresh_for_four_perspectives() {
        use rand::{SeedableRng, rngs::StdRng, seq::IndexedRandom};
        let mut rng = StdRng::seed_from_u64(270);
        let model = TestNet(FeatureLayout::new().unwrap());
        for _ in 0..4 {
            let mut game = Game::start();
            let mut evaluator = Evaluator::new(&model, &game.position);
            let mut moves = Vec::new();
            for _ in 0..125 {
                let mv = match game.moves().choose(&mut rng) {
                    Some(_) if !TEAMS && moves.len() == 40 => Move::RESIGN,
                    Some(&mv) => mv,
                    None => break,
                };
                let undo = game.position.push(mv).unwrap();
                evaluator.push(&game.position, mv, &undo);
                let seat = game.side_to_move();
                assert_eq!(
                    evaluator.accumulator(evaluator.ply, seat),
                    refresh(&model, &game.position)[seat as usize]
                );
                moves.push((mv, undo));
            }
            while let Some((mv, undo)) = moves.pop() {
                evaluator.pop(&game.position, mv, &undo);
                game.position.pop(mv, undo);
                assert_eq!(
                    std::array::from_fn(|seat| evaluator.accumulator(evaluator.ply, seat as u8)),
                    refresh(&model, &game.position)
                );
            }
        }
    }
    struct FullEvaluation<'a>(Evaluator<'a, TestNet>);
    impl Evaluation for FullEvaluation<'_> {
        fn score(&self, position: &Position, seat: u8) -> i32 {
            self.0.score(position, seat)
        }
        fn push(&mut self, position: &Position, mv: Move, undo: &Undo) {
            self.0.push(position, mv, undo);
        }
        fn pop(&mut self, position: &Position, mv: Move, undo: &Undo) {
            self.0.pop(position, mv, undo);
        }
    }

    #[test]
    fn scoring_only_the_selected_leaf_matches_full_max_n() {
        if TEAMS {
            return;
        }
        let game = Game::start();
        let model = TestNet(FeatureLayout::new().unwrap());
        let fast = game.search_with_nnue(100, u32::MAX, 5_000, &model).unwrap();
        let full = game
            .search_using(
                100,
                u32::MAX,
                5_000,
                FullEvaluation(Evaluator::new(&model, game.current())),
            )
            .unwrap();
        assert_eq!(fast.best_move, full.best_move);
        assert_eq!(fast.score, full.score);
        assert_eq!(fast.completed_depth, full.completed_depth);
        assert_eq!(fast.states, full.states);
    }
}
