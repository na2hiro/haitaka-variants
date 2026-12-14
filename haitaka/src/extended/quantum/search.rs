//! Dedicated alpha-beta for quantum shogi.
//!
//! The shared extended-rules search re-generates every move in quiescence and
//! includes quiet promotions there; at quantum shogi's branching factor
//! (~180 at the start, 300+ with drops) that never gets past depth 1. This
//! searcher uses copy-make on a position stack, a fixed transposition table,
//! PVS, null move, LMR, killers/history and capture-only quiescence.
use super::nnue::{NnueState, QNnue};
use super::{MATE, Outcome, QGame, QMove, QPosition};
use crate::extended::{SearchResult, SearchStats};
use core::sync::atomic::{AtomicBool, Ordering};
use instant::Instant;

const INF: i32 = MATE + 1;
const MAX_PLY: usize = 128;
const WIN_CAPTURE: i32 = 100_000;

#[derive(Clone, Copy, Default)]
struct Entry {
    key: u64,
    mv: Option<QMove>,
    score: i32,
    depth: i8,
    bound: u8, // 0 exact, 1 lower, 2 upper
}
const EXACT: u8 = 0;
const LOWER: u8 = 1;
const UPPER: u8 = 2;

pub struct Searcher<'a> {
    start: Instant,
    timeout_ms: u32,
    limit: u64,
    pub nodes: u64,
    stopped: bool,
    cancel: Option<&'a AtomicBool>,
    tt: Vec<Entry>,
    killers: [[Option<QMove>; 2]; MAX_PLY],
    /// history[side][from or 81 for drops][to]
    history: Vec<i32>,
    stack: Vec<QPosition>,
    /// Keys of the game before the root, for repetition.
    game_keys: Vec<u64>,
    /// Learned evaluation; the handcrafted one when absent.
    nnue: Option<&'a QNnue>,
    /// Accumulators per ply, valid when their key matches the stack.
    nnue_stack: Vec<NnueState>,
    nnue_scratch: Vec<i8>,
    pub stats: SearchStats,
}

#[inline]
fn hist_index(side: u8, mv: QMove) -> usize {
    let from = if mv.is_drop() { 81 } else { mv.from as usize };
    (side as usize * 82 + from) * 81 + mv.to as usize
}
#[inline]
fn mate_score(s: i32) -> bool {
    s.abs() > MATE - 1000
}

impl<'a> Searcher<'a> {
    pub fn new(timeout_ms: u32, node_budget: u32, cancel: Option<&'a AtomicBool>) -> Self {
        Self {
            start: Instant::now(),
            timeout_ms,
            limit: if node_budget == 0 {
                u64::MAX
            } else {
                u64::from(node_budget)
            },
            nodes: 0,
            stopped: false,
            cancel,
            tt: vec![Entry::default(); 1 << 20],
            killers: [[None; 2]; MAX_PLY],
            history: vec![0; 2 * 82 * 81],
            stack: Vec::with_capacity(MAX_PLY + 1),
            game_keys: vec![],
            nnue: None,
            nnue_stack: vec![],
            nnue_scratch: vec![0; super::nnue::FEATURES],
            stats: SearchStats::default(),
        }
    }
    pub fn with_nnue(mut self, nnue: Option<&'a QNnue>) -> Self {
        self.nnue = nnue;
        self
    }
    #[inline]
    fn eval(&mut self, ply: usize) -> i32 {
        let p = &self.stack[ply];
        let Some(n) = self.nnue else {
            return p.evaluate();
        };
        if self.nnue_stack.len() <= ply {
            self.nnue_stack.resize_with(ply + 1, NnueState::default);
        }
        let (before, rest) = self.nnue_stack.split_at_mut(ply);
        let st = &mut rest[0];
        if st.key != p.key || st.acc[0].is_empty() {
            match before.last() {
                Some(parent)
                    if !parent.acc[0].is_empty() && parent.key == self.stack[ply - 1].key =>
                {
                    n.update(parent, p, st, &mut self.nnue_scratch)
                }
                _ => n.refresh(p, st),
            }
        }
        let base = if n.residual() { p.evaluate() } else { 0 };
        (base + n.output(st, p.side)).clamp(-MATE + 1000, MATE - 1000)
    }
    #[cfg(test)]
    pub fn push_root(&mut self, p: QPosition) {
        self.stack.push(p);
    }
    #[cfg(test)]
    pub fn qsearch_root(&mut self) -> i32 {
        self.qsearch(0, -INF, INF, 0, 0xff)
    }
    #[inline]
    fn poll(&mut self) -> bool {
        if self.stopped {
            return true;
        }
        self.stopped = self.nodes >= self.limit
            || (self.nodes & 1023 == 0
                && (self.start.elapsed().as_millis() >= u128::from(self.timeout_ms)
                    || self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))));
        self.stopped
    }
    #[inline]
    fn tt_probe(&self, key: u64) -> Option<Entry> {
        let e = self.tt[(key as usize) & (self.tt.len() - 1)];
        (e.key == key).then_some(e)
    }
    #[inline]
    fn tt_store(&mut self, key: u64, mv: Option<QMove>, score: i32, depth: i32, bound: u8) {
        let i = (key as usize) & (self.tt.len() - 1);
        let old = self.tt[i];
        if old.key != key || depth as i8 >= old.depth || bound == EXACT {
            self.tt[i] = Entry {
                key,
                mv: mv.or(if old.key == key { old.mv } else { None }),
                score,
                depth: depth as i8,
                bound,
            };
        }
    }
    /// Whether the position at `ply` already occurred (same side to move)
    /// earlier on the search path or in the game before the root.
    fn repeated(&self, ply: usize) -> bool {
        let key = self.stack[ply].key;
        let g = self.game_keys.len() as isize;
        let mut i = g + ply as isize - 2;
        while i >= 0 {
            let k = if i >= g {
                self.stack[(i - g) as usize].key
            } else {
                self.game_keys[i as usize]
            };
            if k == key {
                return true;
            }
            i -= 2;
        }
        false
    }
    /// Move ordering scores: TT move, king captures, MVV-LVA captures,
    /// promotions, killers, history.
    fn order(
        &self,
        ply: usize,
        moves: &mut Vec<QMove>,
        tt_move: Option<QMove>,
    ) -> Vec<(i32, QMove)> {
        let p = &self.stack[ply];
        let mut scored: Vec<(i32, QMove)> = moves
            .drain(..)
            .map(|m| {
                let s = if Some(m) == tt_move {
                    1 << 30
                } else {
                    let cap = p.capture_value(m);
                    if cap >= WIN_CAPTURE {
                        1 << 29
                    } else if cap > 0 {
                        let attacker = if m.is_drop() {
                            0
                        } else {
                            QPosition::piece_value(p.pieces[p.cells[m.from as usize] as usize])
                        };
                        if attacker > cap + 50 && p.square_attacked_by(m.to, p.side ^ 1) {
                            // Likely losing: after killers, before plain quiets.
                            (1 << 23) + cap - attacker
                        } else {
                            (1 << 26) + cap * 32 - attacker
                        }
                    } else if m.promotion {
                        1 << 25
                    } else if self.killers[ply][0] == Some(m) {
                        (1 << 24) + 2
                    } else if self.killers[ply][1] == Some(m) {
                        (1 << 24) + 1
                    } else {
                        self.history[hist_index(p.side, m)].clamp(-(1 << 22), 1 << 22)
                    }
                };
                (s, m)
            })
            .collect();
        scored.sort_unstable_by_key(|&(score, _)| core::cmp::Reverse(score));
        scored
    }
    #[inline]
    fn push(&mut self, ply: usize, mv: QMove) {
        let next = self.stack[ply].play_unchecked(mv);
        if self.stack.len() > ply + 1 {
            self.stack[ply + 1] = next;
        } else {
            self.stack.push(next);
        }
    }
    /// Score if the side to move can capture the opponent's determined king.
    #[inline]
    fn immediate_win(&self, ply: usize) -> bool {
        let p = &self.stack[ply];
        p.king_attacked(p.side ^ 1)
    }
    fn qsearch(&mut self, ply: usize, mut alpha: i32, beta: i32, qply: u32, last_to: u8) -> i32 {
        self.nodes += 1;
        if self.poll() {
            return 0;
        }
        let p = &self.stack[ply];
        if p.winner.is_some() {
            return -MATE + ply as i32;
        }
        if self.immediate_win(ply) {
            return MATE - ply as i32 - 1;
        }
        let stand = self.eval(ply);
        let p = &self.stack[ply];
        if stand >= beta {
            return stand;
        }
        if qply >= 6 || ply + 1 >= MAX_PLY {
            return stand;
        }
        alpha = alpha.max(stand);
        let mut moves = Vec::with_capacity(64);
        p.captures_into(&mut moves);
        // One variant per capture: the promotion only when not promoting is illegal.
        let mut dedup: Vec<QMove> = Vec::with_capacity(moves.len());
        for m in moves {
            if m.promotion
                && dedup
                    .last()
                    .is_some_and(|l: &QMove| l.from == m.from && l.to == m.to)
            {
                continue;
            }
            dedup.push(m);
        }
        let mut scored: Vec<(i32, QMove)> = dedup
            .into_iter()
            .map(|m| {
                let attacker = QPosition::piece_value(p.pieces[p.cells[m.from as usize] as usize]);
                (p.capture_value(m) * 32 - attacker, m)
            })
            .collect();
        scored.sort_unstable_by_key(|&(score, _)| core::cmp::Reverse(score));
        let mut best = stand;
        for (_, mv) in scored {
            // Beyond the first two plies only recaptures continue the exchange.
            if qply >= 2 && mv.to != last_to {
                continue;
            }
            // Delta pruning: even winning this piece cannot reach alpha.
            let gain = self.stack[ply].capture_value(mv);
            if stand + gain + 200 <= alpha && gain < WIN_CAPTURE {
                continue;
            }
            // Losing captures: a defended victim worth less than the capturer.
            {
                let p = &self.stack[ply];
                let attacker = QPosition::piece_value(p.pieces[p.cells[mv.from as usize] as usize]);
                if gain < WIN_CAPTURE
                    && attacker > gain + 50
                    && p.square_attacked_by(mv.to, p.side ^ 1)
                {
                    continue;
                }
            }
            self.push(ply, mv);
            let v = -self.qsearch(ply + 1, -beta, -alpha, qply + 1, mv.to);
            if self.stopped {
                return 0;
            }
            if v > best {
                best = v;
                if v > alpha {
                    alpha = v;
                    if v >= beta {
                        break;
                    }
                }
            }
        }
        best
    }
    fn negamax(
        &mut self,
        ply: usize,
        depth: i32,
        mut alpha: i32,
        beta: i32,
        null_ok: bool,
    ) -> (i32, Option<QMove>) {
        if depth <= 0 {
            return (self.qsearch(ply, alpha, beta, 0, 0xff), None);
        }
        self.nodes += 1;
        if self.poll() {
            return (0, None);
        }
        let pv = beta - alpha > 1;
        {
            let p = &self.stack[ply];
            if p.winner.is_some() {
                return (-MATE + ply as i32, None);
            }
        }
        if ply > 0 && self.repeated(ply) {
            return (0, None);
        }
        if self.immediate_win(ply) {
            // Find the capture so the root can return it.
            let p = &self.stack[ply];
            let mut moves = Vec::new();
            p.captures_into(&mut moves);
            let win = moves
                .into_iter()
                .find(|&m| p.capture_value(m) >= WIN_CAPTURE);
            return (MATE - ply as i32 - 1, win);
        }
        if ply + 1 >= MAX_PLY {
            return (self.eval(ply), None);
        }
        let key = self.stack[ply].key;
        let tt = self.tt_probe(key);
        if let Some(e) = tt
            && !pv
            && i32::from(e.depth) >= depth
            && ply > 0
        {
            let ok = match e.bound {
                EXACT => true,
                LOWER => e.score >= beta,
                _ => e.score <= alpha,
            };
            if ok {
                return (e.score, e.mv);
            }
        }
        let side = self.stack[ply].side;
        let in_danger = self.stack[ply].king_attacked(side);
        let static_eval = self.eval(ply);
        // Reverse futility: far above beta at shallow depth.
        if !pv && !in_danger && depth <= 3 && !mate_score(beta) && static_eval - 120 * depth >= beta
        {
            return (static_eval, None);
        }
        // Null move: give the opponent a free move; if we still beat beta, cut.
        if null_ok && !pv && !in_danger && depth >= 3 && static_eval >= beta && !mate_score(beta) {
            let mut next = self.stack[ply].clone();
            next.side ^= 1;
            next.key ^= 0x5bd1e9955bd1e995;
            if self.stack.len() > ply + 1 {
                self.stack[ply + 1] = next;
            } else {
                self.stack.push(next);
            }
            let r = 2 + depth / 4;
            let (v, _) = self.negamax(ply + 1, depth - 1 - r, -beta, -beta + 1, false);
            if self.stopped {
                return (0, None);
            }
            if -v >= beta {
                return (beta, None);
            }
        }
        let mut moves = self.stack[ply].moves();
        if moves.is_empty() {
            return (-MATE + ply as i32, None);
        }
        let scored = self.order(ply, &mut moves, tt.and_then(|e| e.mv));
        let orig_alpha = alpha;
        let mut best = -INF;
        let mut best_move = None;
        for (i, &(score, mv)) in scored.iter().enumerate() {
            let quiet = score < (1 << 23) - (1 << 20) && !mv.promotion;
            // Futility: shallow quiet moves that cannot lift the eval to alpha.
            if quiet
                && !pv
                && !in_danger
                && depth <= 2
                && i > 0
                && !mate_score(alpha)
                && static_eval + 150 * depth <= alpha
            {
                continue;
            }
            // Late move pruning at shallow depth.
            if quiet
                && !pv
                && !in_danger
                && depth <= 2
                && i >= 12 + 18 * (depth as usize - 1)
                && !mate_score(alpha)
            {
                continue;
            }
            self.push(ply, mv);
            let mut v;
            if i == 0 {
                v = -self.negamax(ply + 1, depth - 1, -beta, -alpha, true).0;
            } else {
                let mut r = 0;
                if quiet && depth >= 3 && i >= 4 && !in_danger {
                    r = 1 + (i >= 12) as i32 + (depth >= 6 && i >= 24) as i32;
                    if pv {
                        r -= 1;
                    }
                    r = r.min(depth - 2).max(0);
                    if r > 0 {
                        self.stats.lmr_reductions += 1;
                    }
                }
                self.stats.pvs_probes += 1;
                v = -self
                    .negamax(ply + 1, depth - 1 - r, -alpha - 1, -alpha, true)
                    .0;
                if !self.stopped && v > alpha && r > 0 {
                    self.stats.lmr_researches += 1;
                    v = -self.negamax(ply + 1, depth - 1, -alpha - 1, -alpha, true).0;
                }
                if !self.stopped && v > alpha && v < beta {
                    self.stats.pvs_researches += 1;
                    v = -self.negamax(ply + 1, depth - 1, -beta, -alpha, true).0;
                }
            }
            if self.stopped {
                return (0, best_move);
            }
            if v > best {
                best = v;
                best_move = Some(mv);
                if v > alpha {
                    alpha = v;
                    if v >= beta {
                        if quiet {
                            let k = &mut self.killers[ply];
                            if k[0] != Some(mv) {
                                k[1] = k[0];
                                k[0] = Some(mv);
                            }
                            let h = &mut self.history[hist_index(side, mv)];
                            *h += depth * depth;
                        }
                        break;
                    }
                }
            }
        }
        if best == -INF {
            // Everything was pruned: fall back to the static evaluation.
            return (static_eval.min(alpha), None);
        }
        let bound = if best >= beta {
            LOWER
        } else if best > orig_alpha {
            EXACT
        } else {
            UPPER
        };
        self.tt_store(key, best_move, best, depth, bound);
        (best, best_move)
    }
}

pub fn search(
    game: &QGame,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
    cancel: Option<&AtomicBool>,
) -> Result<SearchResult<QMove>, String> {
    Searcher::new(timeout_ms, node_budget, cancel).run(
        game,
        max_depth,
        timeout_ms,
        node_budget,
        None,
    )
}

impl Searcher<'_> {
    /// Iterative deepening from the game's current position. The searcher
    /// (transposition table, history) can be reused across calls.
    ///
    /// With `stop_factor` set, a new iteration starts only if the nodes used so
    /// far plus `factor` times the previous iteration's nodes fit in the node
    /// budget, so self-play labels do not pay for iterations that cannot finish.
    pub fn run(
        &mut self,
        game: &QGame,
        max_depth: u8,
        timeout_ms: u32,
        node_budget: u32,
        stop_factor: Option<u32>,
    ) -> Result<SearchResult<QMove>, String> {
        if max_depth == 0 || max_depth > 100 || timeout_ms == 0 {
            return Err("depth must be 1..100 and timeoutMs must be positive".into());
        }
        let s = self;
        s.start = Instant::now();
        s.timeout_ms = timeout_ms;
        s.limit = if node_budget == 0 {
            u64::MAX
        } else {
            u64::from(node_budget)
        };
        s.nodes = 0;
        s.stopped = false;
        s.stats = SearchStats::default();
        s.killers = [[None; 2]; MAX_PLY];
        s.history.iter_mut().for_each(|h| *h /= 8);
        let outcome = game.outcome();
        let n = game.history.len();
        s.game_keys = game.history[..n - 1].iter().map(|p| p.key).collect();
        s.stack.clear();
        s.stack.push(game.current().clone());
        let root_moves = if outcome == Outcome::ONGOING {
            game.current().moves()
        } else {
            vec![]
        };
        let mut best_move = root_moves.first().copied();
        let mut completed_depth = 0;
        let mut score = s.eval(0);
        if !root_moves.is_empty() {
            let mut before = 0;
            for depth in 1..=i32::from(max_depth) {
                let (v, mv) = s.negamax(0, depth, -INF, INF, false);
                if s.stopped {
                    // An unfinished first iteration still beats the generation order:
                    // its best move was searched to depth 1 against everything before it.
                    if completed_depth == 0 && mv.is_some() {
                        best_move = mv;
                    }
                    break;
                }
                score = v;
                if mv.is_some() {
                    best_move = mv;
                }
                completed_depth = depth as u8;
                if mate_score(v) {
                    break;
                }
                if let Some(f) = stop_factor
                    && s.nodes + u64::from(f) * (s.nodes - before) > s.limit
                {
                    break;
                }
                before = s.nodes;
            }
        }
        let elapsed_ms = s.start.elapsed().as_secs_f64() * 1000.;
        Ok(SearchResult {
            schema_version: super::SCHEMA,
            best_move,
            completed_depth,
            timed_out: s.stopped && elapsed_ms >= f64::from(timeout_ms),
            node_limit_reached: s.stopped && s.nodes >= s.limit,
            elapsed_ms,
            states: s.nodes,
            nps: (s.nodes as f64 * 1000. / elapsed_ms.max(0.001)) as u64,
            score,
            outcome,
            stats: s.stats,
        })
    }
}
