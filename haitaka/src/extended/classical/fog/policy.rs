//! How likely each move is for a player who sees only part of the board: a
//! log-linear model over features of the move and of what the mover sees.
//! The belief tracker weighs hidden moves with it.
use super::super::compact::{Board, HAND_KINDS, KING, SQUARES, Step, Tables, tables};
use super::board::{Bits, Scored};
use std::sync::OnceLock;

const KINDS: usize = 14;
/// Piece kinds after a move, then dropped kinds.
const ARRIVALS: usize = KINDS + HAND_KINDS;
const PHASES: usize = 3;

const TO: usize = 0;
const FROM: usize = TO + PHASES * ARRIVALS * SQUARES;
const CAPTURE: usize = FROM + PHASES * KINDS * SQUARES;
const LANDING: usize = CAPTURE + KINDS * KINDS;
const LEAVING: usize = LANDING + ARRIVALS * 4 * 2;
const DECLINE: usize = LEAVING + KINDS * 4;
const KING_NEAR: usize = DECLINE + KINDS;
const TARGET_NEAR: usize = KING_NEAR + ARRIVALS * 9;
const EVASION: usize = TARGET_NEAR + ARRIVALS * 9;
pub(super) const FEATURES: usize = EVASION + 4;
/// Features of one move at most.
pub(super) const ACTIVE: usize = 9;

/// The weights, one per feature, and the network if there is one.
#[derive(Clone)]
pub struct Policy {
    pub(super) weights: Vec<f32>,
    net: Option<Net>,
}

const HIDDEN: usize = 64;
type Vector = [f32; HIDDEN];

/// Adds to the score of a move the product of a hidden layer over the mover's
/// view and the vectors of the move's target and source.
#[derive(Clone)]
struct Net {
    styles: usize,
    bias: Vector,
    inputs: Vec<Vector>,
    targets: Vec<Vector>,
    sources: Vec<Vector>,
}

impl Net {
    #[inline]
    fn hidden(&self, rows: &[u16], style: u8) -> Vector {
        let mut sums = self.bias;
        let style = (STYLE + usize::from(style)) as u16;
        for &row in rows.iter().chain([&style]) {
            for (sum, x) in sums.iter_mut().zip(&self.inputs[usize::from(row)]) {
                *sum += x;
            }
        }
        sums.map(|x| x.clamp(0., 1.))
    }

    #[inline]
    fn score(&self, hidden: &Vector, (target, source): (usize, usize)) -> f32 {
        let (target, source) = (&self.targets[target], &self.sources[source]);
        let mut lanes = [0f32; 8];
        for at in (0..HIDDEN).step_by(8) {
            for (i, lane) in lanes.iter_mut().enumerate() {
                *lane += hidden[at + i] * (target[at + i] + source[at + i]);
            }
        }
        lanes.iter().sum()
    }
}

/// Active features of one move.
#[derive(Clone, Copy)]
pub(super) struct Active {
    pub rows: [u16; ACTIVE],
    pub len: usize,
}

/// What the mover knows that matters to every move.
pub(super) struct Context {
    phase: usize,
    /// Squares attacked by enemy pieces the mover sees.
    danger: u128,
    /// Squares reached by exactly one, or several, of the mover's pieces.
    support: [u128; 2],
    king: usize,
    enemy_king: usize,
    checked: bool,
    seen: u128,
}

/// Inputs of the network part: what the mover sees, from its own side.
const EMPTY: usize = 2 * KINDS * SQUARES;
const OWN_HAND: usize = EMPTY + SQUARES;
const HAND_SLOTS: [usize; HAND_KINDS] = [18, 4, 4, 4, 2, 2, 4];
const PIECES_LEFT: usize = OWN_HAND + 38;
const DANGER: usize = PIECES_LEFT + 8;
const DOUBLE: usize = DANGER + SQUARES;
/// One input tells whose games to imitate.
const STYLE: usize = DOUBLE + SQUARES;
pub(super) const STYLES: usize = 16;
pub(super) const INPUTS: usize = STYLE + STYLES;
/// Outputs: a vector per arriving kind and square, and one per leaving kind
/// and square or dropped kind.
pub(super) const TARGETS: usize = ARRIVALS * SQUARES;
pub(super) const SOURCES: usize = KINDS * SQUARES + HAND_KINDS;

#[inline]
fn distance(a: usize, b: usize) -> usize {
    (a / 9).abs_diff(b / 9).max((a % 9).abs_diff(b % 9))
}

impl Board {
    pub(super) fn policy_context(&self, t: &Tables) -> Context {
        let side = usize::from(self.side);
        let all = self.all();
        let mut support = [0u128; 2];
        for at in Bits(self.occupied[side]) {
            let reach = t.attacks(usize::from(self.cells[at]) - 1, at, all);
            support[1] |= support[0] & reach;
            support[0] |= reach;
        }
        let seen = support[0] | self.occupied[side];
        // The mover sees its own pieces as blockers, and lines over unseen
        // squares as open: only what is seen can stop them.
        let mut danger = 0;
        for at in Bits(self.occupied[side ^ 1] & seen) {
            danger |= t.attacks(usize::from(self.cells[at]) - 1, at, all & seen);
        }
        let king = usize::from(self.kings[side]);
        let enemy_king = usize::from(self.kings[side ^ 1]);
        Context {
            phase: match self.pieces {
                38.. => 0,
                30..=37 => 1,
                _ => 2,
            },
            danger,
            support,
            king,
            enemy_king: if enemy_king < SQUARES && seen >> enemy_king & 1 != 0 {
                enemy_king
            } else {
                SQUARES
            },
            checked: king < SQUARES && danger >> king & 1 != 0,
            seen,
        }
    }

    /// Active network inputs.
    pub(super) fn policy_inputs(&self, context: &Context, rows: &mut Vec<u16>) {
        let side = usize::from(self.side);
        let orient = |at: usize| if side == 0 { at } else { SQUARES - 1 - at };
        rows.clear();
        for at in Bits(context.seen) {
            rows.push(match self.cells[at] {
                0 => EMPTY + orient(at),
                cell => {
                    let code = usize::from(cell) - 1;
                    let theirs = usize::from(code & 1 != side);
                    ((theirs * KINDS) + (code >> 1)) * SQUARES + orient(at)
                }
            } as u16);
        }
        let mut offset = OWN_HAND;
        for (count, slots) in self.hands[side].iter().zip(HAND_SLOTS) {
            rows.extend((0..usize::from(*count).min(slots)).map(|i| (offset + i) as u16));
            offset += slots;
        }
        rows.push((PIECES_LEFT + usize::from(self.pieces.clamp(9, 40) - 9) / 4) as u16);
        rows.extend(Bits(context.danger).map(|at| (DANGER + orient(at)) as u16));
        rows.extend(Bits(context.support[1]).map(|at| (DOUBLE + orient(at)) as u16));
    }

    /// Output vectors of one move.
    #[inline]
    pub(super) fn move_outputs(&self, &(_, step): &Scored) -> (usize, usize) {
        let side = usize::from(self.side);
        let orient = |at: usize| if side == 0 { at } else { SQUARES - 1 - at };
        let (from, to) = (usize::from(step.from), usize::from(step.to));
        let after = usize::from(step.code) >> 1;
        if from >= SQUARES {
            let kind = from - SQUARES;
            return (
                (KINDS + kind) * SQUARES + orient(to),
                KINDS * SQUARES + kind,
            );
        }
        let before = (usize::from(self.cells[from]) - 1) >> 1;
        (
            after * SQUARES + orient(to),
            before * SQUARES + orient(from),
        )
    }

    #[inline]
    pub(super) fn move_features(&self, context: &Context, &(_, step): &Scored) -> Active {
        let side = usize::from(self.side);
        let orient = |at: usize| if side == 0 { at } else { SQUARES - 1 - at };
        let (from, to) = (usize::from(step.from), usize::from(step.to));
        let after = usize::from(step.code) >> 1;
        let drop = from >= SQUARES;
        let arrival = if drop { KINDS + after } else { after };
        let mut active = Active {
            rows: [0; ACTIVE],
            len: 0,
        };
        let mut push = |row: usize| {
            active.rows[active.len] = row as u16;
            active.len += 1;
        };
        push(TO + (context.phase * ARRIVALS + arrival) * SQUARES + orient(to));
        let bit = |bits: u128, at: usize| usize::from(bits >> at & 1 != 0);
        // Support for the target without the piece that moves there itself.
        let supported = bit(context.support[usize::from(!drop)], to);
        let captured = self.cells[to];
        let state = bit(context.danger, to) * 2 + supported;
        push(LANDING + (arrival * 4 + state) * 2 + usize::from(captured != 0));
        if !drop {
            let before = (usize::from(self.cells[from]) - 1) >> 1;
            push(FROM + (context.phase * KINDS + before) * SQUARES + orient(from));
            let state = bit(context.danger, from) * 2 + bit(context.support[0], from);
            push(LEAVING + before * 4 + state);
            if captured != 0 {
                let victim = (usize::from(captured) - 1) >> 1;
                push(CAPTURE + victim * KINDS + before);
            }
            let zone = if side == 0 { 0..3 } else { 6..9 };
            if before == after
                && before < 6
                && (zone.contains(&(to % 9)) || zone.contains(&(from % 9)))
            {
                push(DECLINE + before);
            }
        }
        if context.king < SQUARES && after != KING {
            push(KING_NEAR + arrival * 9 + distance(to, context.king));
        }
        if context.enemy_king < SQUARES {
            push(TARGET_NEAR + arrival * 9 + distance(to, context.enemy_king));
        }
        if context.checked {
            // A king move, a capture, or anything else.
            push(
                EVASION
                    + if after == KING {
                        0
                    } else if captured != 0 {
                        1
                    } else {
                        2
                    },
            );
        }
        active
    }
}

/// Rough values in hundredths of a pawn, by piece.
pub(super) const VALUES: [i32; KINDS] = [
    100, 270, 290, 460, 720, 860, 500, 15_000, 520, 470, 480, 490, 1000, 1150,
];

impl Policy {
    /// Hand-written weights to start from: take what is seen, move out of
    /// danger, do not step into it.
    pub fn handcrafted() -> &'static Self {
        static POLICY: OnceLock<Policy> = OnceLock::new();
        POLICY.get_or_init(|| {
            let mut weights = vec![0.; FEATURES];
            let value = |kind: usize| (VALUES[kind].min(1200) as f32) / 100.;
            for kind in 0..KINDS {
                for victim in 0..KINDS {
                    weights[CAPTURE + victim * KINDS + kind] = if victim == KING {
                        20.
                    } else {
                        1. + 0.45 * value(victim)
                    };
                }
                weights[DECLINE + kind] = -2.;
                for supported in 0..2 {
                    weights[LEAVING + kind * 4 + 2 + supported] =
                        0.25 * value(kind) * if supported == 0 { 1. } else { 0.5 };
                }
            }
            for arrival in 0..ARRIVALS {
                let kind = if arrival >= KINDS {
                    arrival - KINDS
                } else {
                    arrival
                };
                for supported in 0..2 {
                    for capture in 0..2 {
                        weights[LANDING + (arrival * 4 + 2 + supported) * 2 + capture] =
                            -0.35 * value(kind) * if supported == 0 { 1. } else { 0.6 };
                    }
                }
            }
            weights[EVASION] = 2.;
            weights[EVASION + 1] = 2.;
            Policy { weights, net: None }
        })
    }

    /// `FOGP0001`: the feature weights as floats. `FOGP0002`, written by
    /// `scripts/fog_policy_train.py`: also a network, its matrices in bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (magic, mut rest) = bytes.split_at_checked(8).ok_or("not a fog policy file")?;
        let mut take = |count: usize| {
            let (head, tail) = rest.split_at_checked(count).ok_or("truncated fog policy")?;
            rest = tail;
            Ok::<_, String>(head)
        };
        let floats = |bytes: &[u8]| -> Vec<f32> {
            let (chunks, _) = bytes.as_chunks::<4>();
            chunks.iter().map(|b| f32::from_le_bytes(*b)).collect()
        };
        let (weights, net) = match magic {
            b"FOGP0001" => (floats(take(FEATURES * 4)?), None),
            b"FOGP0002" => {
                let head = take(8)?;
                if head[..4] != (HIDDEN as u32).to_le_bytes() {
                    return Err("the policy has another hidden size".into());
                }
                let styles = usize::from(head[4]);
                if !(1..=STYLES).contains(&styles) {
                    return Err("the policy has an invalid number of styles".into());
                }
                let weights = floats(take(FEATURES * 4)?);
                let bias = floats(take(HIDDEN * 4)?).try_into().unwrap();
                let mut matrix = |rows: usize| -> Result<Vec<Vector>, String> {
                    let scale = floats(take(4)?)[0];
                    let (rows, _) = take(rows * HIDDEN)?.as_chunks::<HIDDEN>();
                    let value = |b: u8| f32::from(b as i8) * scale;
                    Ok(rows.iter().map(|row| row.map(value)).collect())
                };
                let net = Net {
                    styles,
                    bias,
                    inputs: matrix(INPUTS)?,
                    targets: matrix(TARGETS)?,
                    sources: matrix(SOURCES)?,
                };
                (weights, Some(net))
            }
            _ => return Err("not a fog policy file".into()),
        };
        if !rest.is_empty() {
            return Err("the policy was made for other features".into());
        }
        let finite = |net: &Net| {
            let rows = [&net.inputs, &net.targets, &net.sources];
            let mut all = rows.into_iter().flatten().chain([&net.bias]).flatten();
            all.all(|x| x.is_finite())
        };
        if weights.iter().any(|w| !w.is_finite()) || !net.as_ref().is_none_or(finite) {
            return Err("the policy has invalid weights".into());
        }
        Ok(Self { weights, net })
    }

    /// How many kinds of players the policy imitates.
    pub(super) fn styles(&self) -> usize {
        self.net.as_ref().map_or(1, |net| net.styles)
    }

    /// The feature weights alone.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = b"FOGP0001".to_vec();
        out.extend(self.weights.iter().flat_map(|w| w.to_le_bytes()));
        out
    }

    /// Set `out` to unnormalized probabilities of `moves` for a player of
    /// `style`, and return their sum.
    pub(super) fn weigh(
        &self,
        t: &Tables,
        board: &Board,
        moves: &[Scored],
        style: u8,
        out: &mut Vec<f32>,
    ) -> f32 {
        out.clear();
        let context = board.policy_context(t);
        let net = self.net.as_ref().map(|net| {
            let mut rows = Vec::with_capacity(160);
            board.policy_inputs(&context, &mut rows);
            (net, net.hidden(&rows, style))
        });
        let mut best = f32::MIN;
        for mv in moves {
            let active = board.move_features(&context, mv);
            let mut logit = active.rows[..active.len]
                .iter()
                .map(|&row| self.weights[usize::from(row)])
                .sum::<f32>();
            if let Some((net, hidden)) = &net {
                logit += net.score(hidden, board.move_outputs(mv));
            }
            best = best.max(logit);
            out.push(logit);
        }
        let mut sum = 0.;
        for p in out.iter_mut() {
            *p = fast_exp(*p - best);
            sum += *p;
        }
        sum
    }
}

/// `exp(x)` for `x <= 0`, within a few percent; zero far below.
#[inline]
fn fast_exp(x: f32) -> f32 {
    if x < -20. {
        return 0.;
    }
    let y = (1. + x / 256.).max(0.);
    let y = y * y;
    let y = y * y;
    let y = y * y;
    let y = y * y;
    let y = y * y;
    let y = y * y;
    let y = y * y;
    y * y
}

/// Fits a [`Policy`] to played moves by stochastic gradient ascent on their
/// likelihood, with a step size per weight (Adagrad).
pub struct PolicyTrainer {
    pub policy: Policy,
    squares: Vec<f32>,
    rate: f32,
    moves: Vec<Scored>,
    active: Vec<Active>,
    odds: Vec<f32>,
}

/// Write one decision for `scripts/fog_policy_train.py`: counts of inputs and
/// moves, the played one, the inputs, then per move its outputs and features.
pub(super) fn write_decision(board: &Board, played: Step, out: &mut Vec<u16>) -> bool {
    let t = tables();
    let mut moves = Vec::with_capacity(128);
    board.all_moves(t, &mut moves);
    let Some(index) = moves.iter().position(|(_, step)| *step == played) else {
        return false;
    };
    let context = board.policy_context(t);
    let mut rows = Vec::with_capacity(128);
    board.policy_inputs(&context, &mut rows);
    out.extend([rows.len() as u16, moves.len() as u16, index as u16]);
    out.extend(rows);
    for mv in &moves {
        let (target, source) = board.move_outputs(mv);
        out.extend([target as u16, source as u16]);
        let mut active = board.move_features(&context, mv);
        active.rows[active.len..].fill(FEATURES as u16);
        out.extend(active.rows);
    }
    true
}

/// Sums over the positions seen.
#[derive(Clone, Copy, Debug, Default)]
pub struct PolicyFit {
    pub positions: f64,
    /// Of the played moves, natural logarithm.
    pub log_likelihood: f64,
    /// How often the played move was the likeliest.
    pub first: f64,
}

impl PolicyTrainer {
    pub fn new(policy: Policy, rate: f32) -> Self {
        Self {
            squares: vec![1.; policy.weights.len()],
            policy,
            rate,
            moves: Vec::new(),
            active: Vec::new(),
            odds: Vec::new(),
        }
    }

    /// Account for `played` in `board`, and learn from it if `learn`.
    pub(super) fn visit(&mut self, board: &Board, played: Step, learn: bool, fit: &mut PolicyFit) {
        let t = tables();
        self.moves.clear();
        board.all_moves(t, &mut self.moves);
        let Some(index) = self.moves.iter().position(|(_, step)| *step == played) else {
            return;
        };
        let context = board.policy_context(t);
        self.active.clear();
        self.active.extend(
            self.moves
                .iter()
                .map(|mv| board.move_features(&context, mv)),
        );
        let weights = &mut self.policy.weights;
        self.odds.clear();
        self.odds.extend(self.active.iter().map(|active| {
            active.rows[..active.len]
                .iter()
                .map(|&row| weights[usize::from(row)])
                .sum::<f32>()
        }));
        let best = self.odds.iter().copied().fold(f32::MIN, f32::max);
        fit.positions += 1.;
        fit.first += f64::from(u8::from(self.odds[index] == best));
        self.odds.iter_mut().for_each(|p| *p = (*p - best).exp());
        let sum: f32 = self.odds.iter().sum();
        fit.log_likelihood += f64::from((self.odds[index] / sum).max(1e-30).ln());
        if !learn {
            return;
        }
        for (i, (active, p)) in self.active.iter().zip(&self.odds).enumerate() {
            let gradient = f32::from(u8::from(i == index)) - p / sum;
            if gradient.abs() < 1e-4 {
                continue;
            }
            for &row in &active.rows[..active.len] {
                let row = usize::from(row);
                self.squares[row] += gradient * gradient;
                weights[row] += self.rate * gradient / self.squares[row].sqrt();
            }
        }
    }
}
