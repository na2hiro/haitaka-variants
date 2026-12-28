//! Self-play games in a compact file, for training. A game is its number of
//! plies, its winner (2: none), and six bytes per ply.
use super::super::compact::{Board, Step, tables};
use super::super::compact_net::NetworkEval;
use super::super::nnue::{FeatureLayout, Network};
use super::game::{FogChoice, FogGame};
use super::policy::{PolicyFit, PolicyTrainer};
use super::search::{Evaluator, Handcrafted, open_score};
use super::*;

/// A position of a game as training data for the network.
#[derive(Clone, Debug)]
pub struct FogSample {
    pub ply: u16,
    pub side: u8,
    pub bucket: usize,
    /// Input rows by perspective.
    pub rows: [Vec<u16>; 2],
    /// Of a search that sees everything, for the side to move.
    pub score: i32,
    /// 1 if the side to move won, -1 if it lost.
    pub result: i8,
}

#[derive(Clone, Debug, Default)]
pub struct FogRecord {
    pub winner: Option<u8>,
    pub(super) plies: Vec<Ply>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Ply {
    pub step: Step,
    /// Drawn at random instead of chosen.
    pub random: bool,
    /// What the player expected, for the mover.
    pub score: i16,
}

impl FogRecord {
    pub fn push(&mut self, choice: FogChoice, score: i32, random: bool) {
        self.plies.push(Ply {
            step: choice.step,
            random,
            score: score as i16,
        });
    }

    pub fn len(&self) -> usize {
        self.plies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plies.is_empty()
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        out.extend((self.plies.len() as u16).to_le_bytes());
        out.push(self.winner.unwrap_or(2));
        for ply in &self.plies {
            let Step { from, to, code } = ply.step;
            out.extend([from, to, code, ply.random.into()]);
            out.extend(ply.score.to_le_bytes());
        }
    }

    /// The games of a file.
    pub fn read_all(mut bytes: &[u8]) -> Result<Vec<Self>, String> {
        let mut games = Vec::new();
        let damaged = || "damaged game file".to_string();
        while !bytes.is_empty() {
            let (head, rest) = bytes.split_first_chunk::<3>().ok_or_else(damaged)?;
            let count = usize::from(u16::from_le_bytes([head[0], head[1]]));
            let (plies, rest) = rest.split_at_checked(count * 6).ok_or_else(damaged)?;
            bytes = rest;
            games.push(Self {
                winner: (head[2] < 2).then_some(head[2]),
                plies: plies
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .map(|&[from, to, code, random, a, b]| Ply {
                        step: Step { from, to, code },
                        random: random != 0,
                        score: i16::from_le_bytes([a, b]),
                    })
                    .collect(),
            });
        }
        Ok(games)
    }

    /// Every position of the game with the ply played from it.
    pub(super) fn replay(&self, mut visit: impl FnMut(usize, &Board, Ply)) {
        let mut board = FogGame::start().board().clone();
        for (i, &ply) in self.plies.iter().enumerate() {
            visit(i, &board, ply);
            board.make(tables(), ply.step);
        }
    }

    /// Teach `trainer` the chosen moves, or only measure it.
    pub fn fit_policy(&self, trainer: &mut PolicyTrainer, learn: bool, fit: &mut PolicyFit) {
        self.replay(|_, board, ply| {
            if !ply.random {
                trainer.visit(board, ply.step, learn, fit);
            }
        });
    }

    /// The quiet enough positions, scored by searching `nodes` nodes with
    /// `model`, or the handcrafted evaluation without one.
    pub fn samples<N: Network<Gorimuchu>>(
        &self,
        layout: &FeatureLayout<Gorimuchu>,
        nodes: u64,
        model: Option<&N>,
        visit: impl FnMut(FogSample),
    ) {
        match model {
            Some(model) => {
                let rule = PhantomData;
                self.score(layout, nodes, &NetworkEval { model, rule }, visit)
            }
            None => self.score(layout, nodes, &Handcrafted, visit),
        }
    }

    fn score<E: Evaluator>(
        &self,
        layout: &FeatureLayout<Gorimuchu>,
        nodes: u64,
        eval: &E,
        mut visit: impl FnMut(FogSample),
    ) {
        let t = tables();
        self.replay(|ply, board, _| {
            let side = usize::from(board.side);
            // The search never evaluates these.
            if board.checked(t, side ^ 1) || board.checked(t, side) {
                return;
            }
            let score = open_score(board, eval, nodes);
            let input = [0, 1].map(|perspective| net::input(layout, board, perspective));
            let bucket = input[0].1;
            visit(FogSample {
                ply: ply as u16,
                side: board.side,
                bucket,
                rows: input.map(|(rows, _)| rows),
                score,
                result: match self.winner {
                    Some(winner) if winner == board.side => 1,
                    Some(_) => -1,
                    None => 0,
                },
            });
        });
    }

    /// The chosen moves for `scripts/fog_policy_train.py`: `visit` gets the
    /// words of one decision at a time.
    pub fn decisions(&self, mut visit: impl FnMut(&[u16])) {
        let mut words = Vec::new();
        self.replay(|_, board, ply| {
            words.clear();
            if !ply.random && policy::write_decision(board, ply.step, &mut words) {
                visit(&words);
            }
        });
    }
}
