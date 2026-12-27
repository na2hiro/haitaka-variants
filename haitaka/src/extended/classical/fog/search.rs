//! Choosing a move without knowing the position. Each believed position is
//! searched as if it were known (alpha-beta, kings are captured), and a move is
//! worth its average expected result over them. Rounds of deeper searches keep
//! only the moves that did best so far.
//!
//! The average is taken over results in -1..1, not over scores: being a rook
//! up in one position does not make up for being mated in another.
use super::super::compact::{Board, CODES, HAND_KINDS, SQUARES, Step, Tables, tables};
use super::belief::{Random, Sample};
use super::board::Scored;
use super::policy::{Policy, VALUES};
use super::*;

/// A king captured now scores this; every ply of delay costs one.
pub(super) const WIN: i32 = 30_000;
const DECIDED: i32 = 28_000;
const MAX_PLY: usize = 48;

/// Scores positions for the side to move, in hundredths of a pawn.
pub(super) trait Evaluator {
    /// What is kept along a line of moves. It may borrow from the state before
    /// the last move.
    type State<'p>;
    fn root(&self, board: &Board) -> Self::State<'static>;
    /// `parent` advanced by `step`, which led to `board`.
    fn advance<'p>(
        &self,
        parent: &'p Self::State<'_>,
        board: &Board,
        step: Step,
        old: u8,
        captured: u8,
    ) -> Self::State<'p>;
    fn value(&self, state: &Self::State<'_>, board: &Board) -> i32;
}

/// Piece values with small terms for advancing and for guarding the king.
pub struct Handcrafted;

/// Hand pieces, from pawn to gold.
const HAND_VALUES: [i32; HAND_KINDS] = [115, 280, 300, 480, 780, 930, 530];

fn square_value(code: usize, at: usize) -> i32 {
    let kind = code >> 1;
    let (file, rank) = (at / 9, at % 9);
    let rank = if code & 1 == 0 { rank } else { 8 - rank } as i32;
    let center = 4 - file.abs_diff(4) as i32;
    let bonus = match kind {
        0 => (8 - rank) * 4,
        2 => (8 - rank) * 5 + center * 3,
        3 | 6 => (8 - rank) * 3 + center * 4,
        7 => rank * 14 - center * 8,
        8..=11 => (rank - 2).abs() * -5 + center * 6,
        _ => center * 2,
    };
    let value = if kind == 7 { 0 } else { VALUES[kind] };
    value + bonus
}

impl Handcrafted {
    fn table() -> &'static [[i32; SQUARES]; CODES] {
        static TABLE: std::sync::OnceLock<[[i32; SQUARES]; CODES]> = std::sync::OnceLock::new();
        TABLE.get_or_init(|| {
            std::array::from_fn(|code| {
                std::array::from_fn(|at| {
                    let value = square_value(code, at);
                    if code & 1 == 0 { value } else { -value }
                })
            })
        })
    }
}

impl Evaluator for Handcrafted {
    /// Side 0 minus side 1.
    type State<'p> = i32;

    fn root(&self, board: &Board) -> i32 {
        let table = Self::table();
        let cells: i32 = (0..SQUARES)
            .filter(|&at| board.cells[at] != 0)
            .map(|at| table[usize::from(board.cells[at]) - 1][at])
            .sum();
        let hand = |color: usize| -> i32 {
            HAND_VALUES
                .iter()
                .zip(board.hands[color])
                .map(|(value, count)| value * i32::from(count))
                .sum()
        };
        cells + hand(0) - hand(1)
    }

    #[inline]
    fn advance(&self, parent: &i32, _: &Board, step: Step, old: u8, captured: u8) -> i32 {
        let table = Self::table();
        let sign = if step.code & 1 == 0 { 1 } else { -1 };
        let to = usize::from(step.to);
        let mut score = parent + table[usize::from(step.code)][to];
        score -= match old {
            0 => sign * HAND_VALUES[usize::from(step.from) - SQUARES],
            _ => table[usize::from(old) - 1][usize::from(step.from)],
        };
        if captured != 0 {
            let code = usize::from(captured) - 1;
            score -= table[code][to];
            if !Board::is_king(captured) {
                score += sign * HAND_VALUES[Board::base(code)];
            }
        }
        score
    }

    #[inline]
    fn value(&self, state: &i32, board: &Board) -> i32 {
        if board.side == 0 { *state } else { -*state }
    }
}

/// Pade approximation: the library's own differs between targets, which would
/// then play different moves.
#[inline]
fn tanh(x: f32) -> f32 {
    let x = x.clamp(-4.9, 4.9);
    let y = x * x;
    let above = x * (135_135. + y * (17_325. + y * (378. + y)));
    let below = 135_135. + y * (62_370. + y * (3_150. + y * 28.));
    (above / below).clamp(-1., 1.)
}

#[inline]
fn result_of(score: i32, scale: f32) -> f32 {
    if score.abs() >= DECIDED {
        // Nearer mates first, but never at the cost of another position.
        let ply = (WIN - score.abs()) as f32;
        return (1. - 0.0005 * ply) * score.signum() as f32;
    }
    tanh(score as f32 / scale) * 0.97
}

/// The score whose expected result is `result`.
fn score_of(result: f32, scale: f32) -> i32 {
    ((result / 0.97).clamp(-0.9999, 0.9999).atanh() * scale) as i32
}

#[derive(Clone, Copy, Default)]
struct Entry {
    key: u64,
    score: i16,
    step: Step,
    depth: i8,
    /// 1: at least, 2: at most, 3: exact.
    bound: u8,
}

/// The shape of the search.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogParams {
    /// Believed positions kept while tracking the game.
    pub particles: usize,
    /// Positions searched per move at most.
    pub samples: usize,
    /// Positions every round visits at least.
    pub least: usize,
    /// Moves kept after the first round; later rounds keep half as many each.
    pub width: usize,
    /// Rounds at most.
    pub depth: usize,
    /// Scores this large are an expected result of tanh(1).
    pub scale: usize,
    /// Percentage of the opponent's replies that follow the move model instead
    /// of being the best ones: the opponent does not see everything either.
    pub guess: usize,
    /// Percentage of earlier rounds that counts in later ones.
    pub carry: usize,
    /// Percentage of the budget for the first round.
    pub first: usize,
}

impl Default for FogParams {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl FogParams {
    pub const DEFAULT: Self = {
        Self {
            particles: 256,
            samples: 256,
            least: 12,
            width: 24,
            depth: 20,
            scale: 900,
            guess: 40,
            carry: 100,
            first: 50,
        }
    };

    /// `name=value,...` over the defaults.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut out = Self::default();
        for part in spec.split(',').filter(|part| !part.is_empty()) {
            let (name, value) = part.split_once('=').ok_or("use name=value")?;
            let error = |_| format!("invalid value in {part}");
            let field = match name.trim() {
                "particles" => &mut out.particles,
                "samples" => &mut out.samples,
                "least" => &mut out.least,
                "width" => &mut out.width,
                "depth" => &mut out.depth,
                "scale" => &mut out.scale,
                "guess" => &mut out.guess,
                "carry" => &mut out.carry,
                "first" => &mut out.first,
                _ => return Err(format!("unknown parameter {name}")),
            };
            *field = value.trim().parse().map_err(error)?;
            if *field == 0 && !matches!(name, "guess" | "carry") {
                return Err(format!("{name} must be positive"));
            }
        }
        Ok(out)
    }
}

/// When to stop.
#[derive(Clone, Copy)]
pub struct Limits {
    pub nodes: u64,
    pub milliseconds: u32,
    pub depth: u32,
}

/// A move with what it is worth over the searched positions.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ranked {
    pub step: Step,
    pub value: f32,
    /// Sum and number of the results behind `value`.
    seen: (f32, f32),
}

pub(super) struct Decision {
    /// Best first.
    pub ranking: Vec<Ranked>,
    pub score: i32,
    pub nodes: u64,
    pub depth: u32,
    /// Positions visited by the last round.
    pub samples: usize,
}

const TABLE_BITS: u32 = 16;

pub(super) struct Searcher<'a, E: Evaluator> {
    eval: &'a E,
    t: &'static Tables,
    table: Vec<Entry>,
    history: Box<[[i32; SQUARES]; CODES]>,
    killers: [[Step; 2]; MAX_PLY + 1],
    lists: Vec<Vec<Scored>>,
    replies: Vec<Scored>,
    odds: Vec<f32>,
    pub nodes: u64,
    limits: Limits,
    started: Instant,
    pub stopped: bool,
}

/// How the opponent in one position answers without seeing everything.
pub(super) struct Guess<'a> {
    pub policy: &'a Policy,
    pub style: u8,
    /// What the opponent sees before the move that is to be answered.
    pub sight: u128,
    /// Which of the answers is drawn, from 0 to 1: the same for all moves, so
    /// that they are compared under equal luck.
    pub chance: f32,
    /// The answer to any move the opponent does not see.
    pub unnoticed: Option<Step>,
}

const NO_STEP: Step = Step {
    from: 0,
    to: 0,
    code: 0,
};

impl<'a, E: Evaluator> Searcher<'a, E> {
    pub fn new(eval: &'a E, limits: Limits) -> Self {
        Self {
            eval,
            t: tables(),
            table: vec![Entry::default(); 1 << TABLE_BITS],
            history: vec![[0; SQUARES]; CODES].try_into().unwrap(),
            killers: [[NO_STEP; 2]; MAX_PLY + 1],
            lists: vec![Vec::new(); MAX_PLY + 1],
            replies: Vec::new(),
            odds: Vec::new(),
            nodes: 0,
            limits,
            started: Instant::now(),
            stopped: false,
        }
    }

    #[inline]
    fn tick(&mut self) -> bool {
        if self.stopped {
            return true;
        }
        self.nodes += 1;
        if self.nodes >= self.limits.nodes
            || self.nodes & 255 == 0
                && self.started.elapsed().as_millis() >= u128::from(self.limits.milliseconds)
        {
            self.stopped = true;
        }
        self.stopped
    }

    /// The value of `step` in `board` for its mover, seen `depth` plies deep.
    pub fn value_after(
        &mut self,
        board: &mut Board,
        state: &E::State<'_>,
        step: Step,
        depth: i32,
    ) -> i32 {
        let (old, key) = (board.source(step), board.key);
        let captured = board.make(self.t, step);
        let score = if Board::is_king(captured) {
            WIN
        } else {
            let next = self.eval.advance(state, board, step, old, captured);
            -self.visit(board, &next, -WIN, WIN, depth - 1, 1)
        };
        board.unmake(step, captured, old, key);
        score
    }

    /// The expected result of `step` in `board` for its mover if the opponent
    /// answers with the move that `guess` draws, seen `depth` plies deep.
    pub fn result_guessed(
        &mut self,
        board: &mut Board,
        state: &E::State<'_>,
        step: Step,
        depth: i32,
        guess: &mut Guess,
        scale: f32,
    ) -> f32 {
        let (old, key) = (board.source(step), board.key);
        let captured = board.make(self.t, step);
        let result = if Board::is_king(captured) {
            1.
        } else {
            let state = self.eval.advance(state, board, step, old, captured);
            match self.reply(board, step, guess) {
                Some(reply) => {
                    let (old, key) = (board.source(reply), board.key);
                    let captured = board.make(self.t, reply);
                    let score = if Board::is_king(captured) {
                        2 - WIN
                    } else {
                        let state = self.eval.advance(&state, board, reply, old, captured);
                        self.visit(board, &state, -WIN, WIN, depth - 2, 2)
                    };
                    board.unmake(reply, captured, old, key);
                    result_of(score, scale)
                }
                None => 1.,
            }
        };
        board.unmake(step, captured, old, key);
        result
    }

    /// The answer to `step`, which led to `board`.
    fn reply(&mut self, board: &Board, step: Step, guess: &mut Guess) -> Option<Step> {
        // An opponent who sees neither end of the move sees no difference, so
        // all such moves are answered alike.
        let noticed = guess.sight >> step.to & 1 != 0
            || usize::from(step.from) < SQUARES && guess.sight >> step.from & 1 != 0;
        if !noticed && let Some(reply) = guess.unnoticed {
            return Some(reply);
        }
        self.replies.clear();
        board.all_moves(self.t, &mut self.replies);
        // Weighing the replies takes about as long as this many nodes.
        self.nodes = (self.nodes + 16).min(self.limits.nodes - 1);
        let sum = guess
            .policy
            .weigh(self.t, board, &self.replies, guess.style, &mut self.odds);
        let mut left = guess.chance * sum;
        let choice = self.odds.iter().position(|p| {
            left -= p;
            left <= 0.
        });
        let reply = self
            .replies
            .get(choice.unwrap_or(0))
            .map(|&(_, reply)| reply);
        if !noticed {
            guess.unnoticed = reply;
        }
        reply
    }

    #[inline]
    fn slot(&self, key: u64) -> usize {
        (key >> (64 - TABLE_BITS)) as usize
    }

    fn visit(
        &mut self,
        board: &mut Board,
        state: &E::State<'_>,
        mut alpha: i32,
        mut beta: i32,
        mut depth: i32,
        ply: usize,
    ) -> i32 {
        let side = usize::from(board.side);
        // The king that was left attacked is captured.
        if board.checked(self.t, side ^ 1) {
            self.tick();
            return WIN - ply as i32;
        }
        let checked = board.checked(self.t, side);
        if checked && ply < 24 {
            depth += 1;
        }
        if depth <= 0 {
            return self.quiesce(board, state, alpha, beta, ply, 0, checked);
        }
        if self.tick() || ply >= MAX_PLY {
            return self.eval.value(state, board);
        }
        // Nothing beats winning at once, nothing is worse than losing next ply.
        alpha = alpha.max(ply as i32 + 1 - WIN);
        beta = beta.min(WIN - ply as i32 - 2);
        if alpha >= beta {
            return alpha;
        }
        let entry = self.table[self.slot(board.key)];
        let mut hint = NO_STEP;
        if entry.key == board.key && entry.bound != 0 {
            hint = entry.step;
            let score = i32::from(entry.score);
            if i32::from(entry.depth) >= depth
                && score.abs() < DECIDED
                && (entry.bound & 1 != 0 && score >= beta
                    || entry.bound & 2 != 0 && score <= alpha
                    || entry.bound == 3)
            {
                return score;
            }
        }
        let still = if checked {
            -WIN
        } else {
            self.eval.value(state, board)
        };
        if !checked
            && beta - alpha == 1
            && depth <= 2
            && still - 220 * depth >= beta
            && beta.abs() < DECIDED
        {
            return still;
        }
        let mut list = std::mem::take(&mut self.lists[ply]);
        list.clear();
        let start = alpha;
        let (mut best, mut best_step) = (-WIN + ply as i32 + 1, NO_STEP);
        let futile = !checked && depth <= 2 && still + 150 + 200 * depth <= alpha;
        // The remembered move, captures, then the rest: most positions are
        // done before the later moves are needed.
        let (mut stage, mut next, mut tried) = (0, 0, 0);
        loop {
            let mut quiet = false;
            let step = if next < list.len() {
                select(&mut list, next);
                next += 1;
                quiet = stage == 2;
                let step = list[next - 1].1;
                if step == hint {
                    continue;
                }
                step
            } else if stage == 0 {
                stage = 1;
                board.tactical(self.t, &mut list);
                for (order, step) in &mut list {
                    *order = capture_order(board, *step);
                }
                if hint == NO_STEP {
                    continue;
                }
                hint
            } else if stage == 1 {
                stage = 2;
                if futile && tried > 0 && best > -DECIDED {
                    best = best.max(still);
                    break;
                }
                board.quiet(self.t, &mut list);
                let killers = self.killers[ply];
                for (order, step) in &mut list[next..] {
                    *order = if killers.contains(step) {
                        1 << 23
                    } else {
                        self.history[usize::from(step.code)][usize::from(step.to)]
                    };
                }
                continue;
            } else {
                break;
            };
            if futile && quiet && tried > 0 && best > -DECIDED {
                best = best.max(still);
                break;
            }
            let i = tried;
            tried += 1;
            let (old, key) = (board.source(step), board.key);
            let captured = board.make(self.t, step);
            let next = self.eval.advance(state, board, step, old, captured);
            let mut score;
            if i == 0 {
                score = -self.visit(board, &next, -beta, -alpha, depth - 1, ply + 1);
            } else {
                let less = if depth >= 2 && quiet && !checked && i >= 4 {
                    1 + i32::from(i >= 12) + i32::from(depth >= 4 && i >= 24)
                } else {
                    0
                };
                score = -self.visit(board, &next, -alpha - 1, -alpha, depth - 1 - less, ply + 1);
                if score > alpha && less > 0 {
                    score = -self.visit(board, &next, -alpha - 1, -alpha, depth - 1, ply + 1);
                }
                if score > alpha && score < beta {
                    score = -self.visit(board, &next, -beta, -alpha, depth - 1, ply + 1);
                }
            }
            board.unmake(step, captured, old, key);
            if self.stopped {
                self.lists[ply] = list;
                return best.max(alpha);
            }
            if score > best {
                best = score;
                best_step = step;
                if score > alpha {
                    alpha = score;
                    if alpha >= beta {
                        if quiet {
                            let killers = &mut self.killers[ply];
                            if killers[0] != step {
                                *killers = [step, killers[0]];
                            }
                            let gain =
                                &mut self.history[usize::from(step.code)][usize::from(step.to)];
                            *gain += depth * depth * 16 - *gain / 32;
                        }
                        break;
                    }
                }
            }
        }
        self.lists[ply] = list;
        let slot = self.slot(board.key);
        let entry = &mut self.table[slot];
        if entry.key != board.key || i32::from(entry.depth) <= depth {
            *entry = Entry {
                key: board.key,
                score: best as i16,
                step: if best_step == NO_STEP {
                    hint
                } else {
                    best_step
                },
                depth: depth as i8,
                bound: if best >= beta {
                    1
                } else if best <= start {
                    2
                } else {
                    3
                },
            };
        }
        best
    }

    #[allow(clippy::too_many_arguments)]
    fn quiesce(
        &mut self,
        board: &mut Board,
        state: &E::State<'_>,
        mut alpha: i32,
        beta: i32,
        ply: usize,
        steps: u32,
        checked: bool,
    ) -> i32 {
        if self.tick() || ply >= MAX_PLY {
            return self.eval.value(state, board);
        }
        // Answer checks for a while, then trust the evaluation.
        let evade = checked && steps < 4;
        let still = if evade {
            ply as i32 + 1 - WIN
        } else {
            self.eval.value(state, board)
        };
        let mut best = still;
        if best >= beta {
            return best;
        }
        alpha = alpha.max(best);
        let mut list = std::mem::take(&mut self.lists[ply]);
        list.clear();
        board.tactical(self.t, &mut list);
        for (order, step) in &mut list {
            *order = (1 << 24) + capture_order(board, *step);
        }
        if evade {
            let tactical = list.len();
            board.quiet(self.t, &mut list);
            for (order, step) in &mut list[tactical..] {
                *order = self.history[usize::from(step.code)][usize::from(step.to)];
            }
        }
        let side = usize::from(board.side);
        for i in 0..list.len() {
            select(&mut list, i);
            let (_, step) = list[i];
            if !evade {
                let gain = gain(board, step);
                if still + gain + 120 <= alpha {
                    continue;
                }
                let moved = VALUES[usize::from(step.code) >> 1];
                if gain < moved && steps > 0 || gain + 100 < moved {
                    let (from, to) = (usize::from(step.from), usize::from(step.to));
                    let occupied = board.all() & !(1 << from);
                    if gain < moved && board.reached(self.t, to, side ^ 1, occupied) {
                        // Losing more than it takes, unless it is guarded and even.
                        continue;
                    }
                }
            }
            let (old, key) = (board.source(step), board.key);
            let captured = board.make(self.t, step);
            let score = if board.checked(self.t, side) {
                self.tick();
                ply as i32 + 1 - WIN
            } else {
                let next = self.eval.advance(state, board, step, old, captured);
                let checked = board.checked(self.t, side ^ 1);
                -self.quiesce(board, &next, -beta, -alpha, ply + 1, steps + 1, checked)
            };
            board.unmake(step, captured, old, key);
            if self.stopped {
                break;
            }
            if score > best {
                best = score;
                alpha = alpha.max(score);
                if alpha >= beta {
                    break;
                }
            }
        }
        self.lists[ply] = list;
        best
    }
}

/// What `step` wins on the spot: the captured piece, in hand, and promotion.
#[inline]
fn gain(board: &Board, step: Step) -> i32 {
    let captured = board.cells[usize::from(step.to)];
    let taken = if captured == 0 {
        0
    } else {
        let code = usize::from(captured) - 1;
        VALUES[code >> 1] + HAND_VALUES.get(Board::base(code)).copied().unwrap_or(0)
    };
    let old = usize::from(board.source(step).max(1)) - 1;
    let promoted = if old != usize::from(step.code) {
        VALUES[usize::from(step.code) >> 1] - VALUES[old >> 1]
    } else {
        0
    };
    taken + promoted
}

#[inline]
fn capture_order(board: &Board, step: Step) -> i32 {
    gain(board, step) * 16 - VALUES[usize::from(step.code) >> 1]
}

/// Bring the best remaining move to `i`.
#[inline]
fn select(list: &mut [Scored], i: usize) {
    let mut best = i;
    for j in i + 1..list.len() {
        if list[j].0 > list[best].0 {
            best = j;
        }
    }
    list.swap(i, best);
}

/// Rank the moves of the side to move over `samples`, which all look alike to
/// that side.
pub(super) fn decide<E: Evaluator>(
    samples: &[Sample],
    eval: &E,
    policy: &Policy,
    params: FogParams,
    limits: Limits,
) -> Decision {
    let t = tables();
    let mut moves = Vec::with_capacity(128);
    samples[0].board.all_moves(t, &mut moves);
    let mut ranking: Vec<Ranked> = moves
        .into_iter()
        .map(|(_, step)| Ranked {
            step,
            value: 0.,
            seen: (0., 0.),
        })
        .collect();
    let mut searcher = Searcher::new(eval, limits);
    let states: Vec<_> = samples.iter().map(|s| eval.root(&s.board)).collect();
    let mut boards: Vec<_> = samples.iter().map(|s| s.board.clone()).collect();
    let mut decision = Decision {
        ranking: Vec::new(),
        score: 0,
        nodes: 0,
        depth: 0,
        samples: 0,
    };
    let mut kept = ranking.len();
    let scale = params.scale as f32;
    let mut offset = 0;
    let mut random = Random(samples[0].board.key);
    for depth in 1..=limits.depth.min(params.depth as u32) as i32 {
        if depth > 1 {
            kept = kept.min((params.width >> (depth - 2)).max(3));
        }
        // Spread what is left over this round and the next ones.
        let start = searcher.nodes;
        let begun = searcher.started.elapsed().as_secs_f64();
        let share = |left: f64| {
            left * if depth == 1 {
                params.first as f64 / 100.
            } else {
                0.5
            }
        };
        let node_share = share(limits.nodes.saturating_sub(start) as f64);
        let time_share = share((f64::from(limits.milliseconds) / 1000. - begun).max(0.));
        let mut sums = vec![(0f32, 0f32); kept];
        let mut visited = 0;
        while visited < samples.len() {
            let index = (offset + visited) % samples.len();
            let (board, state) = (&mut boards[index], &states[index]);
            let mut row = [f32::NAN; 600];
            let opponent = samples[index].opponent;
            let mut guess = Guess {
                policy,
                style: opponent.style,
                sight: board.sight(t, usize::from(board.side ^ 1)),
                chance: random.unit(),
                unnoticed: None,
            };
            for (ranked, value) in ranking[..kept].iter().zip(&mut row) {
                if board.pawn_drop_mates(t, ranked.step) {
                    continue;
                }
                let score = searcher.value_after(board, state, ranked.step, depth);
                *value = result_of(score, scale);
                if params.guess > 0 && !searcher.stopped {
                    let guessed = searcher.result_guessed(
                        board,
                        state,
                        ranked.step,
                        depth,
                        &mut guess,
                        scale,
                    );
                    *value += (guessed - *value) * params.guess as f32 / 100.;
                }
            }
            if searcher.stopped {
                break;
            }
            for (sum, value) in sums.iter_mut().zip(row) {
                if !value.is_nan() {
                    sum.0 += value;
                    sum.1 += 1.;
                }
            }
            visited += 1;
            let spent = (searcher.nodes - start) as f64;
            if visited >= params.least
                && (spent >= node_share
                    || searcher.started.elapsed().as_secs_f64() - begun >= time_share)
            {
                break;
            }
        }
        // A round cut short compared the moves on too few positions.
        if visited == 0 || searcher.stopped && depth > 1 && visited * 2 < params.least {
            break;
        }
        for (ranked, sum) in ranking.iter_mut().zip(&sums) {
            let carry = params.carry as f32 / 100.;
            let seen = &mut ranked.seen;
            *seen = (seen.0 * carry + sum.0, seen.1 * carry + sum.1);
            ranked.value = if seen.1 == 0. { -1. } else { seen.0 / seen.1 };
        }
        ranking[..kept].sort_by(|a, b| b.value.total_cmp(&a.value));
        decision.depth = depth as u32;
        decision.samples = visited;
        decision.score = score_of(ranking[0].value, scale);
        offset += visited;
        if searcher.stopped || kept <= 1 {
            break;
        }
    }
    decision.nodes = searcher.nodes;
    decision.ranking = ranking;
    decision
}

/// The score of a known position after `nodes` nodes, for the side to move.
pub(super) fn open_score<E: Evaluator>(board: &Board, eval: &E, nodes: u64) -> i32 {
    let mut searcher = Searcher::new(
        eval,
        Limits {
            nodes,
            milliseconds: u32::MAX,
            depth: 0,
        },
    );
    let mut board = board.clone();
    let state = eval.root(&board);
    let mut score = searcher.visit(&mut board, &state, -WIN, WIN, 0, 0);
    for depth in 1..12 {
        let next = searcher.visit(&mut board, &state, -WIN, WIN, depth, 0);
        if searcher.stopped {
            break;
        }
        score = next;
        // The next iteration would hardly finish.
        if searcher.nodes * 3 >= nodes {
            break;
        }
    }
    score
}
