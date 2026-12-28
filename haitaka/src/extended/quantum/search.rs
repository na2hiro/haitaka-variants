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

/// Pruning and reduction switches. `Default` is the shipped search; the
/// others exist to measure each technique (spec strings via [`QPruning::parse`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QPruning {
    /// Reverse futility: margin per depth, 0 = off.
    pub rfp: i32,
    pub nmp: bool,
    pub lmr: bool,
    /// Futility for shallow quiets: margin per depth, 0 = off.
    pub futility: i32,
    pub lmp: bool,
    /// Quiescence: skip captures that cannot reach alpha.
    pub qs_delta: bool,
    /// Quiescence: skip defended victims worth less than the capturer.
    pub qs_losing: bool,
    /// Quiescence: only recaptures after two plies.
    pub qs_recapture: bool,
    /// One more ply of LMR for quiet drops, from the third move on.
    pub drop_r: bool,
    /// At depth <= 2 (non-PV), search at most this many quiet drops; 0 = off.
    pub drop_lmp: i32,
    /// Order quiet drops after quiet board moves of equal history.
    pub drop_order: bool,
    /// Quiescence does not stand pat while the own determined king is attacked.
    pub q_evade: bool,
    /// Extend one ply while the side to move's determined king is attacked
    /// (on by default: +60 Elo at 100 and 300 ms per move).
    pub check_ext: bool,
    /// Extend captures that leave the opponent a single king candidate.
    pub king_ext: bool,
    /// Quiescence probes the transposition table.
    pub q_tt: bool,
    /// History of drops per hand mask instead of one row for all drops.
    pub drop_hist: bool,
    /// Internal iterative reduction: one ply less without a TT move (depth >= 4).
    pub iir: bool,
    /// Logarithmic LMR table instead of the step formula.
    pub lmr_log: bool,
    /// Minimum depth of null move.
    pub nmp_depth: i32,
    /// Maximum depth of reverse futility.
    pub rfp_depth: i32,
    /// Scale RFP/futility margins down while the side to move has many
    /// superposed pieces (percent at twenty pieces; 100 = no scaling).
    pub adapt: i32,
    /// Danger also when the own king has two candidates on the board and the
    /// opponent attacks one (taking it would determine the king).
    pub king_danger: bool,
    /// Quiescence also tries quiet moves that attack the opponent's
    /// determined king (first quiescence ply only).
    pub q_checks: bool,
}
impl Default for QPruning {
    fn default() -> Self {
        Self {
            rfp: 120,
            nmp: true,
            lmr: true,
            futility: 150,
            lmp: true,
            qs_delta: true,
            qs_losing: true,
            qs_recapture: true,
            drop_r: false,
            drop_lmp: 0,
            drop_order: false,
            q_evade: false,
            check_ext: true,
            king_ext: false,
            q_tt: false,
            drop_hist: false,
            iir: false,
            lmr_log: false,
            nmp_depth: 3,
            rfp_depth: 3,
            adapt: 100,
            king_danger: false,
            q_checks: false,
        }
    }
}
impl QPruning {
    pub const NONE: Self = Self {
        rfp: 0,
        nmp: false,
        lmr: false,
        futility: 0,
        lmp: false,
        qs_delta: false,
        qs_losing: false,
        qs_recapture: false,
        drop_r: false,
        drop_lmp: 0,
        drop_order: false,
        q_evade: false,
        check_ext: false,
        king_ext: false,
        q_tt: false,
        drop_hist: false,
        iir: false,
        lmr_log: false,
        nmp_depth: 3,
        rfp_depth: 3,
        adapt: 100,
        king_danger: false,
        q_checks: false,
    };
    /// Comma-separated tokens applied in order: `base` (the default set),
    /// `none`, a name to turn it on, `-name` to turn it off, `name=N` for a
    /// margin. Names: rfp, nmp, lmr, fut, lmp, qdelta, qlosing, qrecap,
    /// dropr, droplmp(=N), droporder, qevade, checkext, kingext, qtt,
    /// drophist, iir, lmrlog, nmpd=N, rfpd=N, adapt(=N), kdanger, qchecks.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut p = Self::default();
        let base = Self::default();
        for tok in spec.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            let (on, tok) = match tok.strip_prefix('-') {
                Some(t) => (false, t),
                None => (true, tok),
            };
            let (name, val) = match tok.split_once('=') {
                Some((n, v)) => (
                    n,
                    Some(v.parse::<i32>().map_err(|e| format!("{tok}: {e}"))?),
                ),
                None => (tok, None),
            };
            let margin = |d: i32| if on { val.unwrap_or(d) } else { 0 };
            match name {
                "base" => p = base,
                "none" => p = Self::NONE,
                "rfp" => p.rfp = margin(base.rfp),
                "fut" => p.futility = margin(base.futility),
                "nmp" => p.nmp = on,
                "lmr" => p.lmr = on,
                "lmp" => p.lmp = on,
                "qdelta" => p.qs_delta = on,
                "qlosing" => p.qs_losing = on,
                "qrecap" => p.qs_recapture = on,
                "dropr" => p.drop_r = on,
                "droplmp" => p.drop_lmp = margin(8),
                "droporder" => p.drop_order = on,
                "qevade" => p.q_evade = on,
                "checkext" => p.check_ext = on,
                "kingext" => p.king_ext = on,
                "qtt" => p.q_tt = on,
                "drophist" => p.drop_hist = on,
                "iir" => p.iir = on,
                "lmrlog" => p.lmr_log = on,
                "nmpd" => p.nmp_depth = val.unwrap_or(base.nmp_depth),
                "rfpd" => p.rfp_depth = val.unwrap_or(base.rfp_depth),
                "kdanger" => p.king_danger = on,
                "qchecks" => p.q_checks = on,
                "adapt" => p.adapt = if on { val.unwrap_or(60) } else { 100 },
                _ => return Err(format!("unknown pruning token {tok}")),
            }
        }
        Ok(p)
    }
}

/// Counters for studying the search (not part of the wire result).
#[derive(Clone, Copy, Debug, Default)]
pub struct QStats {
    pub main_nodes: u64,
    pub q_nodes: u64,
    /// Moves generated at main-search nodes, and how many were drops.
    pub moves: u64,
    pub drops: u64,
    /// Beta cutoffs, those by the first move, and the sum of cutting indices.
    pub cuts: u64,
    pub cuts_first: u64,
    pub cut_index_sum: u64,
    pub cuts_drop: u64,
    pub tt_cuts: u64,
    pub rfp_cuts: u64,
    pub nmp_tries: u64,
    pub nmp_cuts: u64,
    pub fut_skips: u64,
    pub lmp_skips: u64,
}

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
    pub pruning: QPruning,
    pub qstats: QStats,
}

/// Rows per side: 81 board origins, then one per drop mask.
const HIST_ROWS: usize = 81 + 256;
#[inline]
fn hist_index(side: u8, mv: QMove, by_mask: bool) -> usize {
    let from = match (mv.is_drop(), by_mask) {
        (false, _) => mv.from as usize,
        (true, false) => 81,
        (true, true) => 81 + mv.drop_mask as usize,
    };
    (side as usize * HIST_ROWS + from) * 81 + mv.to as usize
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
            history: vec![0; 2 * HIST_ROWS * 81],
            stack: Vec::with_capacity(MAX_PLY + 1),
            game_keys: vec![],
            nnue: None,
            nnue_stack: vec![],
            nnue_scratch: vec![0; super::nnue::FEATURES],
            stats: SearchStats::default(),
            pruning: QPruning::default(),
            qstats: QStats::default(),
        }
    }
    pub fn with_pruning(mut self, pruning: QPruning) -> Self {
        self.pruning = pruning;
        self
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
                        let h = self.history[hist_index(p.side, m, self.pruning.drop_hist)]
                            .clamp(-(1 << 22), 1 << 22);
                        if self.pruning.drop_order && m.is_drop() {
                            h - 4096
                        } else {
                            h
                        }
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
    /// Whether the side to move's king is under threat: its determined king is
    /// attacked, or (with `king_danger`) one of its last two candidates is.
    fn danger(&self, ply: usize) -> bool {
        let p = &self.stack[ply];
        if p.king_attacked(p.side) {
            return true;
        }
        if !self.pruning.king_danger {
            return false;
        }
        let mut cands = [0u8; 2];
        let mut n = 0;
        for id in p.world_ids(p.side as usize) {
            let q = p.pieces[id];
            if q.sq != 0xff && q.mask & super::OU != 0 {
                if n == 2 {
                    return false;
                }
                cands[n] = q.sq;
                n += 1;
            }
        }
        n == 2 && cands.iter().any(|&sq| p.square_attacked_by(sq, p.side ^ 1))
    }
    /// Score if the side to move can capture the opponent's determined king.
    #[inline]
    fn immediate_win(&self, ply: usize) -> bool {
        let p = &self.stack[ply];
        p.king_attacked(p.side ^ 1)
    }
    fn qsearch(&mut self, ply: usize, mut alpha: i32, beta: i32, qply: u32, last_to: u8) -> i32 {
        self.nodes += 1;
        self.qstats.q_nodes += 1;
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
        if self.pruning.q_tt
            && beta - alpha == 1
            && let Some(e) = self.tt_probe(self.stack[ply].key)
        {
            let ok = match e.bound {
                EXACT => true,
                LOWER => e.score >= beta,
                _ => e.score <= alpha,
            };
            if ok && !mate_score(e.score) {
                return e.score;
            }
        }
        let stand = self.eval(ply);
        if self.pruning.q_evade && qply < 6 && ply + 1 < MAX_PLY {
            let p = &self.stack[ply];
            if p.king_attacked(p.side) {
                // No standing pat with the king en prise: try every move.
                let moves = p.moves();
                let mut best = -MATE + ply as i32;
                for mv in moves {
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
                return best;
            }
        }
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
            if self.pruning.qs_recapture && qply >= 2 && mv.to != last_to {
                continue;
            }
            // Delta pruning: even winning this piece cannot reach alpha.
            let gain = self.stack[ply].capture_value(mv);
            if self.pruning.qs_delta && stand + gain + 200 <= alpha && gain < WIN_CAPTURE {
                continue;
            }
            // Losing captures: a defended victim worth less than the capturer.
            if self.pruning.qs_losing {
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
                        return best;
                    }
                }
            }
        }
        if self.pruning.q_checks && qply == 0 {
            let p = &self.stack[ply];
            let opp = p.side ^ 1;
            let determined = p
                .world_ids(opp as usize)
                .any(|id| p.pieces[id].mask == super::OU && p.pieces[id].sq != 0xff);
            if determined {
                let mut moves = Vec::with_capacity(160);
                p.moves_into(&mut moves);
                for mv in moves {
                    let p = &self.stack[ply];
                    if mv.promotion || p.capture_value(mv) != 0 {
                        continue;
                    }
                    let next = p.play_unchecked(mv);
                    if !next.king_attacked(next.side) {
                        continue;
                    }
                    if self.stack.len() > ply + 1 {
                        self.stack[ply + 1] = next;
                    } else {
                        self.stack.push(next);
                    }
                    let v = -self.qsearch(ply + 1, -beta, -alpha, qply + 1, mv.to);
                    if self.stopped {
                        return 0;
                    }
                    if v > best {
                        best = v;
                        if v > alpha {
                            alpha = v;
                            if v >= beta {
                                return best;
                            }
                        }
                    }
                }
            }
        }
        best
    }
    fn negamax(
        &mut self,
        ply: usize,
        mut depth: i32,
        mut alpha: i32,
        beta: i32,
        null_ok: bool,
    ) -> (i32, Option<QMove>) {
        if self.pruning.check_ext
            && ply > 0
            && ply < MAX_PLY / 2
            && self.stack[ply].winner.is_none()
            && self.danger(ply)
        {
            depth += 1;
        }
        if depth <= 0 {
            return (self.qsearch(ply, alpha, beta, 0, 0xff), None);
        }
        self.nodes += 1;
        self.qstats.main_nodes += 1;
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
                self.qstats.tt_cuts += 1;
                return (e.score, e.mv);
            }
        }
        let side = self.stack[ply].side;
        let in_danger = self.danger(ply);
        let static_eval = self.eval(ply);
        // Reverse futility: far above beta at shallow depth.
        let pr = self.pruning;
        let scale = if pr.adapt == 100 {
            100
        } else {
            let p = &self.stack[ply];
            let sup = p
                .world_ids(0)
                .chain(p.world_ids(1))
                .filter(|&id| p.pieces[id].owner == side && p.pieces[id].mask.count_ones() > 1)
                .count()
                .min(20) as i32;
            100 - (100 - pr.adapt) * sup / 20
        };
        let rfp_margin = pr.rfp * scale / 100;
        let fut_margin = pr.futility * scale / 100;
        if pr.rfp > 0
            && !pv
            && !in_danger
            && depth <= pr.rfp_depth
            && !mate_score(beta)
            && static_eval - rfp_margin * depth >= beta
        {
            self.qstats.rfp_cuts += 1;
            return (static_eval, None);
        }
        // Null move: give the opponent a free move; if we still beat beta, cut.
        if pr.nmp
            && null_ok
            && !pv
            && !in_danger
            && depth >= pr.nmp_depth
            && static_eval >= beta
            && !mate_score(beta)
        {
            let mut next = self.stack[ply].clone();
            next.side ^= 1;
            next.key ^= 0x5bd1e9955bd1e995;
            if self.stack.len() > ply + 1 {
                self.stack[ply + 1] = next;
            } else {
                self.stack.push(next);
            }
            self.qstats.nmp_tries += 1;
            let r = 2 + depth / 4;
            let (v, _) = self.negamax(ply + 1, depth - 1 - r, -beta, -beta + 1, false);
            if self.stopped {
                return (0, None);
            }
            if -v >= beta {
                self.qstats.nmp_cuts += 1;
                return (beta, None);
            }
        }
        let mut moves = self.stack[ply].moves();
        if moves.is_empty() {
            return (-MATE + ply as i32, None);
        }
        if pr.iir && depth >= 4 && tt.and_then(|e| e.mv).is_none() {
            depth -= 1;
        }
        self.qstats.moves += moves.len() as u64;
        self.qstats.drops += moves.iter().filter(|m| m.is_drop()).count() as u64;
        let scored = self.order(ply, &mut moves, tt.and_then(|e| e.mv));
        let orig_alpha = alpha;
        let mut best = -INF;
        let mut best_move = None;
        let mut drops_searched = 0;
        let opp_candidates = if pr.king_ext {
            self.stack[ply].king_candidates(side ^ 1)
        } else {
            0
        };
        for (i, &(score, mv)) in scored.iter().enumerate() {
            let quiet = score < (1 << 23) - (1 << 20) && !mv.promotion;
            if pr.drop_lmp > 0
                && quiet
                && mv.is_drop()
                && !pv
                && !in_danger
                && depth <= 2
                && i > 0
                && !mate_score(alpha)
            {
                if drops_searched >= pr.drop_lmp {
                    self.qstats.lmp_skips += 1;
                    continue;
                }
                drops_searched += 1;
            }
            // A capture of a king candidate that leaves exactly one: the king is determined.
            let ext = (opp_candidates == 2 && {
                let p = &self.stack[ply];
                let c = p.cells[mv.to as usize];
                !mv.is_drop()
                    && c != 0xff
                    && p.pieces[c as usize].mask & super::OU != 0
                    && p.pieces[c as usize].owner != side
            }) as i32;
            // Futility: shallow quiet moves that cannot lift the eval to alpha.
            if pr.futility > 0
                && quiet
                && !pv
                && !in_danger
                && depth <= 2
                && i > 0
                && !mate_score(alpha)
                && static_eval + fut_margin * depth <= alpha
            {
                self.qstats.fut_skips += 1;
                continue;
            }
            // Late move pruning at shallow depth.
            if pr.lmp
                && quiet
                && !pv
                && !in_danger
                && depth <= 2
                && i >= 12 + 18 * (depth as usize - 1)
                && !mate_score(alpha)
            {
                self.qstats.lmp_skips += 1;
                continue;
            }
            self.push(ply, mv);
            let mut v;
            if i == 0 {
                v = -self
                    .negamax(ply + 1, depth - 1 + ext, -beta, -alpha, true)
                    .0;
            } else {
                let mut r = 0;
                let first = if pr.drop_r && mv.is_drop() { 2 } else { 4 };
                if pr.lmr && quiet && depth >= 3 && i >= first && !in_danger {
                    r = if pr.lmr_log {
                        (0.5 + (depth as f32).ln() * (i as f32).ln() / 2.0) as i32
                    } else {
                        1 + (i >= 12) as i32 + (depth >= 6 && i >= 24) as i32
                    };
                    if pr.drop_r && mv.is_drop() {
                        r += 1;
                    }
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
                    .negamax(ply + 1, depth - 1 - r + ext, -alpha - 1, -alpha, true)
                    .0;
                if !self.stopped && v > alpha && r > 0 {
                    self.stats.lmr_researches += 1;
                    v = -self
                        .negamax(ply + 1, depth - 1 + ext, -alpha - 1, -alpha, true)
                        .0;
                }
                if !self.stopped && v > alpha && v < beta {
                    self.stats.pvs_researches += 1;
                    v = -self
                        .negamax(ply + 1, depth - 1 + ext, -beta, -alpha, true)
                        .0;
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
                        self.qstats.cuts += 1;
                        self.qstats.cuts_first += (i == 0) as u64;
                        self.qstats.cut_index_sum += i as u64;
                        self.qstats.cuts_drop += mv.is_drop() as u64;
                        if quiet {
                            let k = &mut self.killers[ply];
                            if k[0] != Some(mv) {
                                k[1] = k[0];
                                k[0] = Some(mv);
                            }
                            let h = &mut self.history[hist_index(side, mv, pr.drop_hist)];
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
            best_turn: vec![],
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
