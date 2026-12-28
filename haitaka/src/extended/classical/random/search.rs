//! Expectimax search. A turn is a max node over choices (piece and promotion
//! wish, or drop kind) followed by a chance node over the landing squares.
//!
//! Averages only make sense on a linear scale, so the search works with the
//! expected result in [-1, 1] (loss to win) instead of centipawns; the
//! reported score is converted back with [`centipawns`].
//!
//! The tree is far too wide for a full search: a turn has about 25 choices
//! with 100 to 500 landings. Three approximations keep it small:
//! - every choice is first valued one ply deep, and only the best few are
//!   searched deeper;
//! - a chance node with many landings searches a sample of them, and corrects
//!   the cheap mean over all of them by the sample's average change;
//! - a chance node stops early when the unsearched landings cannot plausibly
//!   bring it back into the window.
use super::super::super::search::{SearchResult, SearchStats};
use super::super::compact::{Board, HAND_KINDS, KING, SQUARES, Step, Tables, tables};
use super::board::Action;
use super::*;
use core::cell::Cell as LocalCell;
use instant::Instant;

/// Centipawn scale: a score `s` means a win probability of `1 / (1 + e^(-s/K))`.
pub(super) const SCALE: f32 = 600.;
const CP_LIMIT: i32 = 6_000;
const CP_STEP: i32 = 4;

/// The expected result, in (-1, 1), of a centipawn score.
#[inline]
pub(super) fn utility(cp: i32) -> f32 {
    static TABLE: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (-CP_LIMIT / CP_STEP..=CP_LIMIT / CP_STEP)
            // Rounded from f64, so native and WebAssembly math libraries agree on every bit.
            .map(|i| ((i * CP_STEP) as f64 / (2. * SCALE as f64)).tanh() as f32)
            .collect()
    });
    table[((cp.clamp(-CP_LIMIT, CP_LIMIT) + CP_LIMIT) / CP_STEP) as usize]
}

/// The inverse of `utility`; a certain result becomes a mate score.
pub(super) fn centipawns(value: f32) -> i32 {
    if value.abs() > 0.999_95 {
        return if value > 0. { MATE - 1 } else { 1 - MATE };
    }
    (SCALE * ((1. + value) / (1. - value)).ln()) as i32
}

/// Search shape, tunable at run time for experiments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RandomParams {
    /// Choices valued at a node one ply above the leaves.
    pub leaf_choices: usize,
    /// Extra such choices while the mover's king is attacked.
    pub leaf_check: usize,
    /// Choices valued one ply deep at deeper nodes, before selecting.
    pub scan: usize,
    /// Choices searched to full depth, at depth 2 and deeper.
    pub width: usize,
    /// Search on beyond `width` while the best value is this far below the
    /// one-ply value of the next choice: the promising ones were all refuted
    /// (advancing into a capture, say) and a quiet one may do better.
    pub slack: f32,
    /// Drop choices this far below the best one-ply value.
    pub margin: f32,
    /// The same at the root.
    pub root_margin: f32,
    /// Quiet landings valued per choice at a leaf parent and in a scan.
    pub leaf_sample: usize,
    pub scan_sample: usize,
    /// Landings searched per choice inside the tree and at the root.
    pub sample: usize,
    pub root_sample: usize,
    /// How fast the ordering learns from valued choices; 0 disables it.
    pub learn: f32,
    /// Assumed largest gain and loss of a landing against its static value.
    pub gain: f32,
    pub loss: f32,
}

impl Default for RandomParams {
    fn default() -> Self {
        Self {
            leaf_choices: 6,
            leaf_check: 4,
            scan: 12,
            width: 4,
            slack: 0.02,
            margin: 0.12,
            root_margin: 0.25,
            leaf_sample: 6,
            scan_sample: 8,
            sample: 4,
            root_sample: 10,
            learn: 0.1,
            gain: 0.15,
            loss: 0.6,
        }
    }
}

impl RandomParams {
    /// Parse `name=value` pairs separated by commas over the defaults.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut p = Self::default();
        for pair in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (name, value) = pair.split_once('=').ok_or("expected name=value")?;
            let real: f32 = value.parse().map_err(|_| format!("bad value: {pair}"))?;
            let count = real as usize;
            match name {
                "leaf_choices" => p.leaf_choices = count,
                "leaf_check" => p.leaf_check = count,
                "scan" => p.scan = count,
                "width" => p.width = count,
                "slack" => p.slack = real,
                "margin" => p.margin = real,
                "root_margin" => p.root_margin = real,
                "leaf_sample" => p.leaf_sample = count,
                "scan_sample" => p.scan_sample = count,
                "sample" => p.sample = count,
                "root_sample" => p.root_sample = count,
                "learn" => p.learn = real,
                "gain" => p.gain = real,
                "loss" => p.loss = real,
                _ => return Err(format!("unknown random search parameter: {name}")),
            }
        }
        if [
            p.leaf_choices,
            p.scan,
            p.width,
            p.leaf_sample,
            p.scan_sample,
            p.sample,
            p.root_sample,
        ]
        .contains(&0)
        {
            return Err("counts must be positive".into());
        }
        Ok(p)
    }
}

thread_local! {
    static PARAMS: LocalCell<Option<RandomParams>> = const { LocalCell::new(None) };
}
/// Select the search shape for later searches on this thread.
pub fn set_random_params(params: Option<RandomParams>) {
    PARAMS.with(|p| p.set(params));
}
pub fn random_params() -> RandomParams {
    PARAMS.with(LocalCell::get).unwrap_or_default()
}

/// Static evaluation with incremental state.
#[allow(private_interfaces)]
pub trait Evaluator {
    type State: Copy;
    /// Whether remembering values is cheaper than computing them again.
    const REMEMBER: bool;
    fn root(&self, board: &Board) -> Self::State;
    /// The state after `step` turned `old` into `step.code` on `step.to`,
    /// taking `captured`. `board` is the position after the move.
    fn advance(
        &self,
        parent: &Self::State,
        board: &Board,
        step: Step,
        old: u8,
        captured: u8,
    ) -> Self::State;
    /// The expected result for the side to move of `board`.
    fn value(&self, state: &Self::State, board: &Board) -> f32;
    /// `value` of `advance`.
    #[inline]
    fn value_after(
        &self,
        parent: &Self::State,
        board: &Board,
        step: Step,
        old: u8,
        captured: u8,
    ) -> f32 {
        let state = self.advance(parent, board, step, old, captured);
        self.value(&state, board)
    }
}

/// Material and immediate king threats.
pub struct Handcrafted;

// Fitted to the results of 1.8 million self-play positions. A piece is worth
// about the same whatever its kind: long reach also means less control.
/// Average board values by piece, for move ordering.
const BOARD_VALUE: [i32; 14] = [55, 27, 60, 27, 40, 33, 25, 0, 52, 40, 32, 58, 15, 0];
pub(super) const HAND_VALUE: [i32; HAND_KINDS] = [22, 31, 28, 30, 45, 60, 48];
/// Board values by piece and rank, the farthest rank first.
const RANK_VALUE: [[i32; 9]; 14] = [
    [47, 47, 40, 62, 58, 60, 54, 48, 35],
    [20, 14, 15, 30, 28, 20, 25, 20, 28],
    [69, 69, 71, 75, 60, 75, 63, 55, 57],
    [20, 22, 35, 42, 40, 30, 30, 24, 14],
    [50, 35, 45, 49, 50, 35, 40, 33, 45],
    [38, 45, 40, 45, 50, 48, 36, 12, 20],
    [84, 60, 49, 34, 26, 24, 20, 23, 21],
    [0, 5, 5, 5, 15, -20, -34, -20, 5],
    [68, 48, 54, 60, 57, 54, 57, 57, 57],
    [25, 48, 42, 46, 46, 44, 42, 40, 40],
    [12, 18, 38, 36, 45, 36, 33, 32, 32],
    [62, 56, 60, 75, 66, 62, 64, 64, 64],
    [22, 12, 16, 24, 10, 16, 12, 0, 15],
    [-5, 0, -8, 5, -5, -8, -8, -5, -8],
];
/// By `Board::threat_bucket`: the mover, or the waiting side, attacks a king.
pub(super) const MOVER_THREAT: [i32; 12] =
    [1800, 660, 590, 425, 330, 300, 170, 170, 170, 140, 110, 60];
pub(super) const WAITING_THREAT: [i32; 12] =
    [390, 350, 350, 345, 285, 230, 150, 150, 150, 120, 100, 60];

#[inline]
pub(super) fn board_value(code: usize, at: usize) -> i32 {
    let rank = at % 9;
    RANK_VALUE[code >> 1][if code & 1 == 0 { rank } else { 8 - rank }]
}

#[inline]
pub(super) fn signed(value: i32, color: usize) -> i32 {
    if color == 0 { value } else { -value }
}

#[allow(private_interfaces)]
impl Evaluator for Handcrafted {
    type State = i32;
    const REMEMBER: bool = false;
    fn root(&self, board: &Board) -> i32 {
        let mut sum = 0;
        for (at, &cell) in board.cells.iter().enumerate() {
            if cell != 0 {
                let code = usize::from(cell) - 1;
                sum += signed(board_value(code, at), code & 1);
            }
        }
        for (color, hand) in board.hands.iter().enumerate() {
            for (kind, &count) in hand.iter().enumerate() {
                sum += signed(HAND_VALUE[kind] * i32::from(count), color);
            }
        }
        sum
    }
    #[inline]
    fn advance(&self, parent: &i32, _: &Board, step: Step, old: u8, captured: u8) -> i32 {
        let code = usize::from(step.code);
        let (from, to) = (usize::from(step.from), usize::from(step.to));
        let mut gain = board_value(code, to);
        gain -= if old == 0 {
            HAND_VALUE[from - SQUARES]
        } else {
            board_value(usize::from(old) - 1, from)
        };
        if captured != 0 {
            let victim = usize::from(captured) - 1;
            gain += board_value(victim, to);
            if victim >> 1 != KING {
                gain += HAND_VALUE[Board::base(victim)];
            }
        }
        parent + signed(gain, code & 1)
    }
    #[inline]
    fn value(&self, state: &i32, board: &Board) -> f32 {
        let mut score = signed(*state, usize::from(board.side));
        let [ours, theirs] = board.threats(tables());
        if ours != 0 {
            score += MOVER_THREAT[Board::threat_bucket(ours)];
        }
        if theirs != 0 {
            score -= WAITING_THREAT[Board::threat_bucket(theirs)];
        }
        utility(score)
    }
}

#[derive(Clone, Copy)]
struct Landing {
    step: Step,
    /// How many landing squares this one stands for.
    weight: f32,
    /// Its static value for the player who chose; 1 when it takes the king.
    value: f32,
    wins: bool,
}

#[derive(Clone, Copy, Default)]
struct Choice {
    action: Action,
    reach: u128,
    /// Ordering key: a cheap guess, then the one-ply value.
    order: f32,
    /// Its landings in `Search::landings`.
    start: usize,
    end: usize,
}

#[derive(Clone, Copy, Default)]
struct Entry {
    check: u32,
    value: f32,
    from: u8,
    promote: bool,
    depth: u8,
    /// 1: at least, 2: at most, 3: exact.
    bound: u8,
}

/// Table size (log2) by node budget; clearing a large table would dominate
/// short self-play searches.
fn table_bits(node_budget: u32) -> u32 {
    if node_budget == 0 {
        18
    } else {
        node_budget.ilog2().clamp(10, 18)
    }
}

struct Search<'a, E: Evaluator> {
    eval: &'a E,
    t: &'static Tables,
    p: RandomParams,
    board: Board,
    landings: Vec<Landing>,
    choices: Vec<Choice>,
    actions: Vec<(Action, u128)>,
    table: Vec<Entry>,
    /// Static values by position; empty unless `Evaluator::REMEMBER`.
    values: Vec<(u32, f32)>,
    /// By side and action: how much better choices were valued than guessed,
    /// in centipawns. Neighboring positions share most of it.
    surprise: Box<[[[f32; 2]; SQUARES + HAND_KINDS]; 2]>,
    start: Instant,
    timeout_ms: u32,
    limit: u64,
    nodes: u64,
    next_clock: u64,
    stopped: bool,
}

impl<'a, E: Evaluator> Search<'a, E> {
    fn new(eval: &'a E, board: Board, p: RandomParams, timeout_ms: u32, node_budget: u32) -> Self {
        Self {
            eval,
            t: tables(),
            p,
            board,
            landings: Vec::with_capacity(1024),
            choices: Vec::with_capacity(256),
            actions: Vec::with_capacity(64),
            table: vec![Entry::default(); 1 << table_bits(node_budget)],
            surprise: Box::new([[[0.; 2]; SQUARES + HAND_KINDS]; 2]),
            values: if E::REMEMBER {
                vec![(0, 0.); 1 << table_bits(node_budget).min(16)]
            } else {
                Vec::new()
            },
            start: Instant::now(),
            timeout_ms,
            limit: if node_budget == 0 {
                u64::MAX
            } else {
                u64::from(node_budget)
            },
            nodes: 0,
            next_clock: 256,
            stopped: false,
        }
    }

    fn expired(&mut self) -> bool {
        if self.nodes >= self.limit {
            self.stopped = true;
        } else if self.nodes >= self.next_clock {
            self.next_clock = self.nodes + 256;
            if self.start.elapsed().as_millis() >= u128::from(self.timeout_ms) {
                self.stopped = true;
            }
        }
        self.stopped
    }

    #[inline]
    fn slot(&self) -> (usize, u32) {
        let key = self.board.key;
        ((key >> 32) as usize & (self.table.len() - 1), key as u32)
    }

    /// Play `step`, run `f` on the resulting state, and take it back.
    #[inline]
    fn with_step<T>(
        &mut self,
        state: &E::State,
        step: Step,
        f: impl FnOnce(&mut Self, &E::State) -> T,
    ) -> T {
        let old = self
            .board
            .cells
            .get(usize::from(step.from))
            .copied()
            .unwrap_or(0);
        let key = self.board.key;
        let captured = self.board.make(self.t, step);
        let next = self.eval.advance(state, &self.board, step, old, captured);
        let result = f(self, &next);
        self.board.unmake(step, captured, old, key);
        result
    }

    /// List the choices with a cheap ordering value: the mean immediate gain.
    fn list_choices(&mut self, static_value: f32) -> usize {
        let first = self.choices.len();
        let mut actions = core::mem::take(&mut self.actions);
        self.board.actions(self.t, &mut actions);
        let side = usize::from(self.board.side);
        let enemies = self.board.occupied[side ^ 1];
        let king_gain = 2. * SCALE / (1.001 + static_value);
        let threatened = self.board.king_threat(self.t, side);
        for &(action, reach) in &actions {
            let count = reach.count_ones() as f32;
            let mut gain = 0.;
            let from = usize::from(action.from);
            if from < SQUARES {
                let mut hits = reach & enemies;
                while hits != 0 {
                    let to = hits.trailing_zeros() as usize;
                    hits &= hits - 1;
                    let victim = usize::from(self.board.cells[to]) - 1;
                    gain += if victim >> 1 == KING {
                        king_gain
                    } else {
                        (BOARD_VALUE[victim >> 1] + HAND_VALUE[Board::base(victim)]) as f32
                    };
                }
                let code = usize::from(self.board.cells[from]) - 1;
                if action.promote {
                    let zone = self.t.zone[side];
                    let landings = if zone >> from & 1 != 0 {
                        reach
                    } else {
                        reach & zone
                    };
                    gain += landings.count_ones() as f32
                        * (BOARD_VALUE[Board::promoted(code) >> 1] - BOARD_VALUE[code >> 1]) as f32;
                }
                gain /= count;
                if threatened != 0 && code >> 1 == KING {
                    gain += 0.5 * king_gain / threatened as f32;
                }
            }
            self.choices.push(Choice {
                action,
                reach,
                order: gain + self.surprise[side][from][usize::from(action.promote)],
                start: 0,
                end: 0,
            });
        }
        self.actions = actions;
        first
    }

    /// Remember how the one-ply value `v` of the choice at `index` compares
    /// with the guess `order` it was listed with.
    #[inline]
    fn learn(&mut self, index: usize, order: f32, v: f32, static_value: f32) {
        if order.is_finite() {
            let action = self.choices[index].action;
            let side = usize::from(self.board.side);
            let promote = usize::from(action.promote);
            let entry = &mut self.surprise[side][usize::from(action.from)][promote];
            *entry += self.p.learn * ((v - static_value) * 2. * SCALE - order);
        }
    }

    /// Move the `count` best choices from `first` to the front, in order.
    fn select(&mut self, first: usize, count: usize) {
        let choices = &mut self.choices[first..];
        let count = count.min(choices.len());
        for i in 0..count {
            let mut best = i;
            for j in i + 1..choices.len() {
                if choices[j].order > choices[best].order {
                    best = j;
                }
            }
            choices.swap(i, best);
        }
    }

    /// Value the landings of a choice one ply deep and return their mean.
    /// At most about `sample` quiet landings are looked at.
    fn scan(&mut self, state: &E::State, index: usize, sample: usize) -> f32 {
        let Choice { action, reach, .. } = self.choices[index];
        let start = self.landings.len();
        let side = usize::from(self.board.side);
        let total = reach.count_ones();
        let enemies = self.board.occupied[side ^ 1];
        let mut sum = 0.;
        let mut taking = reach & enemies;
        while taking != 0 {
            let to = taking.trailing_zeros() as usize;
            taking &= taking - 1;
            sum += self.value_landing(state, action, to, 1.);
        }
        let mut quiet = reach & !enemies;
        let count = quiet.count_ones() as usize;
        if count <= sample + sample / 2 {
            while quiet != 0 {
                let to = quiet.trailing_zeros() as usize;
                quiet &= quiet - 1;
                sum += self.value_landing(state, action, to, 1.);
            }
        } else {
            // Every k-th square: spread over the board, the same for siblings.
            let weight = count as f32 / sample as f32;
            let mut seen = 0;
            let mut taken = 0;
            while taken < sample {
                let to = quiet.trailing_zeros() as usize;
                quiet &= quiet - 1;
                if seen == (2 * taken + 1) * count / (2 * sample) {
                    sum += self.value_landing(state, action, to, weight);
                    taken += 1;
                }
                seen += 1;
            }
        }
        let mean = sum / total as f32;
        let choice = &mut self.choices[index];
        choice.start = start;
        choice.end = self.landings.len();
        choice.order = mean;
        mean
    }

    /// `compute`, unless this position was valued before.
    #[inline]
    fn remembered(&mut self, compute: impl FnOnce(&Self) -> f32) -> f32 {
        if !E::REMEMBER {
            return compute(self);
        }
        let (slot, check) = self.slot();
        let slot = slot & (self.values.len() - 1);
        let (stored, value) = self.values[slot];
        if stored == check {
            return value;
        }
        let value = compute(self);
        self.values[slot] = (check, value);
        value
    }

    #[inline]
    fn value_landing(&mut self, state: &E::State, action: Action, to: usize, weight: f32) -> f32 {
        let step = Step {
            from: action.from,
            to: to as u8,
            code: self.board.landed(self.t, action, to) as u8,
        };
        let captured = self.board.cells[to];
        let wins = captured != 0 && usize::from(captured - 1) >> 1 == KING;
        let value = if wins {
            1.
        } else {
            self.nodes += 1;
            let old = self.board.cells.get(usize::from(step.from));
            let old = old.copied().unwrap_or(0);
            let key = self.board.key;
            self.board.make(self.t, step);
            let value =
                self.remembered(|s| s.eval.value_after(state, &s.board, step, old, captured));
            self.board.unmake(step, captured, old, key);
            -value
        };
        self.landings.push(Landing {
            step,
            weight,
            value,
            wins,
        });
        value * weight
    }

    /// The value of a scanned choice with its landings searched `depth` plies
    /// (at least one) deeper. Outside the window only a bound is returned.
    fn deepen(
        &mut self,
        state: &E::State,
        index: usize,
        depth: u8,
        (alpha, beta): (f32, f32),
        sample: usize,
    ) -> f32 {
        let Choice {
            reach,
            order: mean,
            start,
            end,
            ..
        } = self.choices[index];
        let total = reach.count_ones() as f32;
        let first = self.landings.len();
        let mut weight = 0.;
        for i in start..end {
            let landing = self.landings[i];
            if !landing.wins {
                weight += landing.weight;
                self.landings.push(landing);
            }
        }
        let open = self.landings.len() - first;
        if open == 0 {
            return mean;
        }
        if open > sample {
            // One landing per equal slice of the static distribution.
            let slice = &mut self.landings[first..];
            slice.sort_unstable_by(|a, b| b.value.total_cmp(&a.value));
            let each = weight / sample as f32;
            let (mut passed, mut from) = (0., 0);
            for i in 0..sample {
                let target = each * (i as f32 + 0.5);
                while from + 1 < slice.len() && passed + slice[from].weight <= target {
                    passed += slice[from].weight;
                    from += 1;
                }
                let picked = slice[from];
                slice[i] = Landing {
                    weight: each,
                    ..picked
                };
            }
            self.landings.truncate(first + sample);
        }
        let count = self.landings.len() - first;
        // The choice's value is `mean` plus the weighted changes below.
        let mut value = mean;
        let mut rest = weight / total;
        for i in 0..count {
            let landing = self.landings[first + i];
            let share = landing.weight / total;
            rest = (rest - share).max(0.);
            // Bounds on this landing beyond which the others cannot matter.
            let low = landing.value + (alpha - value - rest * self.p.gain) / share;
            let high = landing.value + (beta - value + rest * self.p.loss) / share;
            if low >= 1. || high <= -1. {
                break;
            }
            let v = self.with_step(state, landing.step, |s, next| {
                -s.node(
                    next,
                    depth,
                    (-high).max(-1.),
                    (-low).min(1.),
                    -landing.value,
                )
            });
            if self.stopped {
                break;
            }
            value += share * (v - landing.value);
            if value + rest * self.p.gain <= alpha || value - rest * self.p.loss >= beta {
                break;
            }
        }
        self.landings.truncate(first);
        value.clamp(-1., 1.)
    }

    /// The value for the side to move, `depth` (at least one) plies deep.
    fn node(
        &mut self,
        state: &E::State,
        depth: u8,
        mut alpha: f32,
        beta: f32,
        static_value: f32,
    ) -> f32 {
        if self.expired() {
            return 0.;
        }
        self.nodes += 1;
        let (slot, check) = self.slot();
        let entry = self.table[slot];
        let mut hint = None;
        if entry.bound != 0 && entry.check == check {
            if entry.depth >= depth
                && (entry.bound & 1 != 0 && entry.value >= beta
                    || entry.bound & 2 != 0 && entry.value <= alpha
                    || entry.bound == 3)
            {
                return entry.value;
            }
            hint = Some(Action {
                from: entry.from,
                promote: entry.promote,
            });
        }
        let original = alpha;
        let first = self.list_choices(static_value);
        let first_landing = self.landings.len();
        let total = self.choices.len() - first;
        if total == 0 {
            return -1.;
        }
        if let Some(hint) = hint
            && let Some(choice) = self.choices[first..].iter_mut().find(|c| c.action == hint)
        {
            choice.order = f32::INFINITY;
        }
        let mut best: f32 = -1.;
        let mut best_action = Action::default();
        if depth == 1 {
            let mut count = self.p.leaf_choices;
            if self.p.leaf_check != 0
                && self.board.king_threat(self.t, usize::from(self.board.side)) != 0
            {
                count += self.p.leaf_check;
            }
            self.select(first, count);
            for i in first..first + count.min(total) {
                let order = self.choices[i].order;
                let v = self.scan(state, i, self.p.leaf_sample);
                self.learn(i, order, v, static_value);
                self.landings.truncate(first_landing);
                if v > best {
                    (best, best_action) = (v, self.choices[i].action);
                    if best >= beta {
                        break;
                    }
                }
            }
        } else {
            let scanned = self.p.scan.min(total);
            self.select(first, scanned);
            for i in first..first + scanned {
                let order = self.choices[i].order;
                let v = self.scan(state, i, self.p.scan_sample);
                self.learn(i, order, v, static_value);
            }
            self.choices.truncate(first + scanned);
            self.select(first, scanned);
            let floor = self.choices[first].order - self.p.margin;
            for i in first..first + scanned {
                let order = self.choices[i].order;
                if order < floor || i >= first + self.p.width && best >= order - self.p.slack {
                    break;
                }
                let v = self.deepen(state, i, depth - 1, (alpha, beta), self.p.sample);
                if self.stopped {
                    break;
                }
                if v > best {
                    (best, best_action) = (v, self.choices[i].action);
                    alpha = alpha.max(best);
                    if best >= beta {
                        break;
                    }
                }
            }
        }
        self.landings.truncate(first_landing);
        self.choices.truncate(first);
        if self.stopped {
            return 0.;
        }
        self.table[slot] = Entry {
            check,
            value: best,
            from: best_action.from,
            promote: best_action.promote,
            depth,
            bound: if best >= beta {
                1
            } else if best <= original {
                2
            } else {
                3
            },
        };
        best
    }
}

/// The best choice, its value, and the completed depth.
struct Found {
    action: Option<Action>,
    value: f32,
    depth: u8,
}

impl<E: Evaluator> Search<'_, E> {
    fn root(&mut self, max_depth: u8) -> Found {
        let eval = self.eval;
        let state = eval.root(&self.board);
        let static_value = eval.value(&state, &self.board);
        let first = self.list_choices(static_value);
        let total = self.choices.len();
        if total == first {
            return Found {
                action: None,
                value: -1.,
                depth: 0,
            };
        }
        for i in first..total {
            self.scan(&state, i, SQUARES);
        }
        self.select(first, total);
        let one_ply: Vec<(Action, f32)> =
            self.choices.iter().map(|c| (c.action, c.order)).collect();
        let mut found = Found {
            action: Some(one_ply[0].0),
            value: one_ply[0].1,
            depth: 1,
        };
        // Values of the last iteration, best first.
        let mut order: Vec<(usize, f32)> = one_ply.iter().map(|c| c.1).enumerate().collect();
        for depth in 2..=max_depth {
            let floor = order[0].1 - self.p.root_margin;
            order.retain(|&(_, v)| v >= floor);
            if order.len() == 1 || found.value.abs() >= 1. {
                break;
            }
            let mut best: Option<(usize, f32)> = None;
            for item in &mut order {
                let alpha = best.map_or(-1., |b| b.1);
                // Bounds are kept for ordering, so look a little below alpha.
                let window = ((alpha - 0.02).max(-1.), 1.);
                let v = self.deepen(&state, item.0, depth - 1, window, self.p.root_sample);
                if self.stopped {
                    break;
                }
                item.1 = v;
                if best.is_none_or(|b| v > b.1) {
                    best = Some((item.0, v));
                }
            }
            // An interrupted iteration still counts once its first choice,
            // the previous best, is done.
            if let Some((index, value)) = best {
                found.action = Some(one_ply[index].0);
                found.value = value;
            }
            if self.stopped {
                break;
            }
            found.depth = depth;
            order.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        found
    }
}

/// Search the current position of `game`.
pub(in super::super) fn search<R: ClassicalRule, E: Evaluator>(
    game: &ClassicalGame<R>,
    eval: &E,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<SearchResult<ClassicalMove<R>>, String> {
    if max_depth == 0 || max_depth > 100 || timeout_ms == 0 {
        return Err("depth must be 1..100 and timeoutMs must be positive".into());
    }
    let outcome = game.outcome_cancel(&mut || false).unwrap();
    let board = Board::new(game.current());
    let mut search = Search::new(eval, board, random_params(), timeout_ms, node_budget);
    let found = if outcome == Outcome::ONGOING {
        search.root(max_depth)
    } else {
        Found {
            action: None,
            value: outcome
                .winner
                .map_or(0., |w| if w == search.board.side { 1. } else { -1. }),
            depth: 0,
        }
    };
    let best_move = found.action.map(|action| search.wire_move::<R>(action));
    let elapsed_ms = search.start.elapsed().as_secs_f64() * 1000.;
    Ok(SearchResult {
        schema_version: 3,
        best_move,
        best_turn: vec![],
        completed_depth: found.depth,
        timed_out: search.stopped && search.nodes < search.limit,
        node_limit_reached: search.nodes >= search.limit,
        elapsed_ms,
        states: search.nodes,
        nps: (search.nodes as f64 * 1000. / elapsed_ms.max(0.001)) as u64,
        score: centipawns(found.value),
        outcome,
        stats: SearchStats::default(),
    })
}

impl<E: Evaluator> Search<'_, E> {
    /// A legal move standing for `action`: one that promotes exactly when
    /// the action wishes to, if any landing allows it.
    fn wire_move<R: ClassicalRule>(&self, action: Action) -> ClassicalMove<R> {
        let from = usize::from(action.from);
        let mut reach = self.board.landings(self.t, action);
        if from >= SQUARES {
            let to = reach.trailing_zeros() as usize;
            return ClassicalMove::drop(PieceId((from - SQUARES) as u16), Position::<R>::at(to));
        }
        let mut chosen = None;
        while reach != 0 {
            let to = reach.trailing_zeros() as usize;
            reach &= reach - 1;
            let promotes =
                self.board.landed(self.t, action, to) as u8 + 1 != self.board.cells[from];
            if chosen.is_none() || promotes == action.promote {
                chosen = Some((to, promotes));
                if promotes == action.promote {
                    break;
                }
            }
        }
        let (to, promotes) = chosen.unwrap();
        ClassicalMove::board(
            Position::<R>::at(from),
            Path::one(Position::<R>::at(to)),
            promotes,
        )
    }
}

/// Every choice at the root with its value `depth` plies deep under `params`,
/// without bounds at the root. A yardstick for comparing search shapes.
pub fn choice_values<R: ClassicalRule, E: Evaluator>(
    game: &ClassicalGame<R>,
    eval: &E,
    depth: u8,
    params: RandomParams,
) -> Vec<(ClassicalMove<R>, f32)> {
    let mut search = Search::new(eval, Board::new(game.current()), params, u32::MAX, 0);
    let state = eval.root(&search.board);
    let value = eval.value(&state, &search.board);
    let first = search.list_choices(value);
    (first..search.choices.len())
        .map(|i| {
            let mut v = search.scan(&state, i, SQUARES);
            if depth > 1 {
                v = search.deepen(&state, i, depth - 1, (-1., 1.), params.root_sample);
            }
            (search.wire_move::<R>(search.choices[i].action), v)
        })
        .collect()
}
