//! The two ends of a game in the fog: the referee, who knows everything, and
//! a player, who is told one view after each move.
use super::super::compact::{Board, SQUARES, Step, tables};
use super::super::compact_net::NetworkEval;
use super::super::nnue::Network;
use super::belief::{Belief, Opponent, Random, Sample};
use super::board::{Bits, View};
use super::policy::Policy;
use super::search::{Decision, Evaluator, FogParams, Limits, decide};
use super::*;

pub type FogMove = ClassicalMove<Gorimuchu>;

pub(super) fn to_move(board: &Board, step: Step) -> FogMove {
    let to = Position::<Gorimuchu>::at(usize::from(step.to));
    let from = usize::from(step.from);
    if from >= SQUARES {
        return ClassicalMove::drop(PieceId((from - SQUARES) as u16), to);
    }
    let promotes = step.code + 1 != board.cells[from];
    ClassicalMove::board(Position::<Gorimuchu>::at(from), Path::one(to), promotes)
}

/// The complete game, as the server plays it.
#[derive(Clone)]
pub struct FogGame {
    board: Board,
    /// The key of every position so far, and whether its mover was in check.
    history: Vec<(u64, bool)>,
}

/// One searched move and its expected result for the mover, -1 to 1.
#[derive(Clone, Copy, Debug)]
pub struct FogChoice {
    pub mv: FogMove,
    pub value: f32,
    pub(super) step: Step,
}

pub struct FogDecision {
    /// Best first. A pawn drop may turn out to be an illegal mate; the next
    /// choice then stands in.
    pub ranking: Vec<FogChoice>,
    pub score: i32,
    pub nodes: u64,
    pub depth: u32,
    pub samples: usize,
    pub elapsed_ms: f64,
}

impl FogGame {
    pub fn start() -> Self {
        Self::from_position(ClassicalGame::<Gorimuchu>::start().current())
    }

    pub fn from_position(position: &Position<Gorimuchu>) -> Self {
        let board = Board::new(position);
        let mut game = Self {
            board,
            history: Vec::new(),
        };
        game.record();
        game
    }

    fn record(&mut self) {
        let checked = self.board.checked(tables(), self.board.side.into());
        self.history.push((self.board.key, checked));
    }

    pub fn side_to_move(&self) -> u8 {
        self.board.side
    }

    pub fn view(&self, side: u8) -> View {
        self.board.view(tables(), side.into())
    }

    pub fn moves(&self) -> Vec<FogMove> {
        if self.outcome() != Outcome::ONGOING {
            return Vec::new();
        }
        self.steps()
            .into_iter()
            .map(|step| to_move(&self.board, step))
            .collect()
    }

    pub(super) fn steps(&self) -> Vec<Step> {
        self.board.legal(tables())
    }

    pub fn outcome(&self) -> Outcome {
        if let Some(winner) = self.board.winner(tables()) {
            return Outcome::win(winner);
        }
        let last = self.history.len() - 1;
        let key = self.board.key;
        let mut repeats = (0..=last).filter(|&i| self.history[i].0 == key);
        let first = repeats.next().unwrap();
        if repeats.count() < 3 {
            return Outcome::ONGOING;
        }
        // One side checking all the way loses.
        for (offset, victim) in [(0, self.board.side), (1, self.board.side ^ 1)] {
            if (first + 1..=last)
                .rev()
                .skip(offset)
                .step_by(2)
                .all(|i| self.history[i].1)
            {
                return Outcome::win(victim);
            }
        }
        Outcome::DRAW
    }

    pub fn play(&mut self, mv: FogMove) -> Result<(), String> {
        let step = self
            .steps()
            .into_iter()
            .find(|&step| to_move(&self.board, step) == mv)
            .ok_or("illegal move")?;
        self.play_step(step);
        Ok(())
    }

    /// Play the best legal choice. Only a pawn-drop mate can be illegal.
    pub fn play_choice(&mut self, ranking: &[FogChoice]) -> Result<FogChoice, String> {
        let choice = ranking
            .iter()
            .find(|c| !self.board.pawn_drop_mates(tables(), c.step))
            .ok_or("no legal choice")?;
        self.play_step(choice.step);
        Ok(*choice)
    }

    fn play_step(&mut self, step: Step) {
        self.board.make(tables(), step);
        self.record();
    }

    /// How a player who knew the position would rank the moves.
    pub(super) fn decide_openly<E: Evaluator>(
        &self,
        eval: &E,
        params: FogParams,
        limits: Limits,
    ) -> FogDecision {
        report(
            &[known(&self.board)],
            eval,
            Policy::handcrafted(),
            params,
            limits,
        )
    }

    pub(super) fn board(&self) -> &Board {
        &self.board
    }
}

fn known(board: &Board) -> Sample {
    Sample {
        board: board.clone(),
        opponent: Opponent::default(),
    }
}

fn report<E: Evaluator>(
    samples: &[Sample],
    eval: &E,
    policy: &Policy,
    params: FogParams,
    limits: Limits,
) -> FogDecision {
    let started = Instant::now();
    let decision: Decision = decide(samples, eval, policy, params, limits);
    FogDecision {
        ranking: decision
            .ranking
            .iter()
            .map(|r| FogChoice {
                mv: to_move(&samples[0].board, r.step),
                value: r.value,
                step: r.step,
            })
            .collect(),
        score: decision.score,
        nodes: decision.nodes,
        depth: decision.depth,
        samples: decision.samples,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.,
    }
}

/// A player: what it believes, and how it decides.
#[derive(Clone)]
pub struct FogPlayer {
    pub belief: Belief,
    pub params: FogParams,
}

impl FogPlayer {
    /// A player of `side` in a game that starts from `game`.
    pub fn new(game: &FogGame, side: u8, params: FogParams, seed: u64) -> Self {
        Self {
            belief: Belief::new(&game.board, side, params.particles, seed),
            params,
        }
    }

    /// Told after every move: `own` is the player's own move, if it was one.
    pub fn observe(&mut self, view: &View, own: Option<FogChoice>, policy: &Policy) {
        match own {
            Some(choice) => self.belief.own_move(choice.step, view),
            None => self.belief.enemy_move(view, policy),
        }
    }

    pub(super) fn decide<E: Evaluator>(
        &self,
        eval: &E,
        policy: &Policy,
        limits: Limits,
    ) -> FogDecision {
        let samples = self.belief.sample(self.params.samples);
        report(&samples, eval, policy, self.params, limits)
    }

    pub fn search(&self, limits: Limits, policy: &Policy) -> FogDecision {
        self.decide(&search::Handcrafted, policy, limits)
    }

    pub fn search_with_nnue<N: Network<Gorimuchu>>(
        &self,
        limits: Limits,
        policy: &Policy,
        model: &N,
    ) -> FogDecision {
        let rule = PhantomData;
        self.decide(&NetworkEval { model, rule }, policy, limits)
    }
}

/// A seeded choice for openings.
pub fn random_choice(game: &FogGame, seed: u64) -> Option<FogChoice> {
    let steps = game.steps();
    if steps.is_empty() || game.outcome() != Outcome::ONGOING {
        return None;
    }
    let step = steps[Random(seed).below(steps.len())];
    Some(FogChoice {
        mv: to_move(&game.board, step),
        value: 0.,
        step,
    })
}

/// How well a player's belief matches the truth.
#[derive(Clone, Copy, Debug, Default)]
pub struct BeliefQuality {
    /// Probability given to the hidden king's square, if it is hidden.
    pub king: Option<f32>,
    /// Probabilities given to the squares of the hidden pieces: sum and count.
    pub pieces: (f32, u32),
}

impl FogGame {
    pub fn judge(&self, belief: &Belief) -> BeliefQuality {
        let view = belief.view();
        let foe = usize::from(view.side ^ 1);
        let mut quality = BeliefQuality::default();
        for at in Bits(self.board.occupied[foe] & !view.seen) {
            let cell = self.board.cells[at];
            let p = belief.probability(at, cell);
            if Board::is_king(cell) {
                quality.king = Some(p);
            }
            quality.pieces.0 += p;
            quality.pieces.1 += 1;
        }
        quality
    }

    /// Search as if nothing were on the squares the mover does not see.
    pub fn search_visible(&self, params: FogParams, limits: Limits) -> FogDecision {
        let side = usize::from(self.board.side);
        let view = self.board.view(tables(), side);
        let mut hands = [[0; 7]; 2];
        hands[side] = view.hand;
        let visible = Board::from_parts(&view.cells, hands, view.side_to_move);
        report(
            &[known(&visible)],
            &search::Handcrafted,
            Policy::handcrafted(),
            params,
            limits,
        )
    }

    pub fn search(&self, params: FogParams, limits: Limits) -> FogDecision {
        self.decide_openly(&search::Handcrafted, params, limits)
    }
}
