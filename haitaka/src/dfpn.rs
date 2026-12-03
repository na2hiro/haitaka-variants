use core::mem::size_of;
use core::sync::atomic::{AtomicBool, Ordering};

use instant::Instant;

use crate::*;

const INF_PN: u32 = u32::MAX / 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DfpnStatus {
    Mate,
    NoMate,
    Unknown,
}

impl DfpnStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mate => "mate",
            Self::NoMate => "no_mate",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DfpnOptions {
    pub max_nodes: Option<u64>,
    pub max_time_ms: Option<u64>,
    pub tt_megabytes: usize,
    pub max_pv_moves: usize,
}

impl Default for DfpnOptions {
    fn default() -> Self {
        Self {
            max_nodes: None,
            max_time_ms: None,
            tt_megabytes: 16,
            max_pv_moves: 256,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DfpnStats {
    pub nodes: u64,
    pub tt_hits: u64,
    pub tt_stores: u64,
    pub tt_collisions: u64,
    pub elapsed_ms: f64,
    pub repetition_hits: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DfpnResult {
    pub status: DfpnStatus,
    pub pv: Vec<Move>,
    pub stats: DfpnStats,
    pub completed: bool,
    pub interruption_reason: Option<DfpnInterruptionReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DfpnInterruptionReason {
    UnsupportedRuleset,
    NodeBudget,
    Deadline,
    Cancelled,
}

impl DfpnInterruptionReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedRuleset => "unsupported-ruleset",
            Self::NodeBudget => "node-budget",
            Self::Deadline => "deadline",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Attacker,
    Defender,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProofNumbers {
    pn: u32,
    dn: u32,
}

impl ProofNumbers {
    const UNKNOWN: Self = Self { pn: 1, dn: 1 };
    const MATE: Self = Self { pn: 0, dn: INF_PN };
    const NO_MATE: Self = Self { pn: INF_PN, dn: 0 };

    const fn is_resolved(self) -> bool {
        self.pn == 0 || self.dn == 0 || self.pn >= INF_PN || self.dn >= INF_PN
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NodeEvaluation {
    numbers: ProofNumbers,
    best_move: Option<Move>,
}

#[derive(Debug, Clone)]
struct Child {
    mv: Move,
    board: Board,
    numbers: ProofNumbers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TtEntry {
    hash: u64,
    numbers: ProofNumbers,
    best_move: Option<Move>,
    generation: u8,
    occupied: bool,
}

impl Default for TtEntry {
    fn default() -> Self {
        Self {
            hash: 0,
            numbers: ProofNumbers::UNKNOWN,
            best_move: None,
            generation: 0,
            occupied: false,
        }
    }
}

impl TtEntry {
    const fn evaluation(self) -> NodeEvaluation {
        NodeEvaluation {
            numbers: self.numbers,
            best_move: self.best_move,
        }
    }
}

struct DfpnSolver<'a> {
    attacker: Color,
    options: DfpnOptions,
    stop: Option<&'a AtomicBool>,
    started_at: Instant,
    stats: DfpnStats,
    interruption_reason: Option<DfpnInterruptionReason>,
    generation: u8,
    tt: Vec<TtEntry>,
}

impl<'a> DfpnSolver<'a> {
    fn new(attacker: Color, options: DfpnOptions, stop: Option<&'a AtomicBool>) -> Self {
        let tt_size = tt_capacity(options.tt_megabytes.max(1));
        Self {
            attacker,
            options,
            stop,
            started_at: Instant::now(),
            stats: DfpnStats {
                nodes: 0,
                tt_hits: 0,
                tt_stores: 0,
                tt_collisions: 0,
                elapsed_ms: 0.0,
                repetition_hits: 0,
            },
            interruption_reason: None,
            generation: 1,
            tt: vec![TtEntry::default(); tt_size],
        }
    }

    fn solve(mut self, board: &Board, history: &PositionHistory) -> DfpnResult {
        let mut path = history.clone();
        let evaluation = if path.adjudication() == HistoryAdjudication::Ongoing {
            self.search(board, INF_PN, INF_PN, &mut path)
        } else {
            self.stats.repetition_hits += 1;
            NodeEvaluation {
                numbers: ProofNumbers::NO_MATE,
                best_move: None,
            }
        };
        self.stats.elapsed_ms = self.started_at.elapsed().as_secs_f64() * 1_000.0;

        let mut status = if evaluation.numbers.pn == 0 {
            DfpnStatus::Mate
        } else if evaluation.numbers.dn == 0 {
            DfpnStatus::NoMate
        } else {
            DfpnStatus::Unknown
        };

        let pv = if status == DfpnStatus::Mate {
            let pv = self.reconstruct_pv(board, history);
            if verify_mating_line(board, self.attacker, &pv) {
                pv
            } else {
                status = DfpnStatus::Unknown;
                Vec::new()
            }
        } else {
            Vec::new()
        };

        DfpnResult {
            status,
            pv,
            stats: self.stats,
            completed: status != DfpnStatus::Unknown,
            interruption_reason: self.interruption_reason,
        }
    }

    fn search(
        &mut self,
        board: &Board,
        phi: u32,
        delta: u32,
        path: &mut PositionHistory,
    ) -> NodeEvaluation {
        if self.over_budget() {
            return NodeEvaluation {
                numbers: ProofNumbers::UNKNOWN,
                best_move: None,
            };
        }
        self.stats.nodes += 1;

        if path.adjudication() != HistoryAdjudication::Ongoing {
            self.stats.repetition_hits += 1;
            return NodeEvaluation {
                numbers: repetition_numbers(),
                best_move: None,
            };
        }
        let hash = path.tt_key();

        if let Some(entry) = self.probe(hash) {
            if entry.numbers.is_resolved() || entry.numbers.pn >= phi || entry.numbers.dn >= delta {
                return entry.evaluation();
            }
        }

        let kind = self.node_kind(board);
        let tt_move = self.entry(hash).and_then(|entry| entry.best_move);
        let moves = collect_candidate_moves(board, kind, tt_move);
        if moves.is_empty() {
            let numbers = terminal_numbers(board, self.attacker);
            self.store(hash, numbers, None);
            return NodeEvaluation {
                numbers,
                best_move: None,
            };
        }

        let mut children = Vec::with_capacity(moves.len());
        for mv in moves {
            let mut child = board.clone();
            child.play_unchecked(mv);
            children.push(Child {
                mv,
                numbers: self.initial_child_numbers(&child, path),
                board: child,
            });
        }

        let mut evaluation = summarize(kind, &children);
        let mut stalled = vec![false; children.len()];
        while evaluation.numbers.pn < phi && evaluation.numbers.dn < delta {
            let Some((best_index, second_numbers)) =
                select_most_proving_child(kind, &children, &stalled)
            else {
                break;
            };
            let best_child = &children[best_index];
            let (child_phi_target, child_delta_target) = child_thresholds(
                kind,
                evaluation.numbers,
                best_child.numbers,
                second_numbers,
                phi,
                delta,
            );
            let child_phi = mid(best_child.numbers.pn, child_phi_target);
            let child_delta = mid(best_child.numbers.dn, child_delta_target);

            let previous_node_numbers = evaluation.numbers;
            let previous_child_numbers = best_child.numbers;

            path.push(best_child.board.clone());
            let child_evaluation = self.search(&best_child.board, child_phi, child_delta, path);
            path.pop();

            children[best_index].numbers = child_evaluation.numbers;
            evaluation = summarize(kind, &children);

            if evaluation.numbers == previous_node_numbers
                && children[best_index].numbers == previous_child_numbers
            {
                stalled[best_index] = true;
            } else {
                stalled.fill(false);
            }
        }

        self.store(hash, evaluation.numbers, evaluation.best_move);
        evaluation
    }

    fn node_kind(&self, board: &Board) -> NodeKind {
        if board.side_to_move() == self.attacker {
            NodeKind::Attacker
        } else {
            NodeKind::Defender
        }
    }

    fn over_budget(&mut self) -> bool {
        if self.stop.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            self.interruption_reason = Some(DfpnInterruptionReason::Cancelled);
            return true;
        }

        if self
            .options
            .max_nodes
            .is_some_and(|max_nodes| self.stats.nodes >= max_nodes)
        {
            self.interruption_reason = Some(DfpnInterruptionReason::NodeBudget);
            return true;
        }

        if self
            .options
            .max_time_ms
            .is_some_and(|max_time_ms| self.started_at.elapsed().as_millis() >= max_time_ms as u128)
        {
            self.interruption_reason = Some(DfpnInterruptionReason::Deadline);
            return true;
        }

        false
    }

    fn initial_child_numbers(&mut self, board: &Board, path: &PositionHistory) -> ProofNumbers {
        let mut child_path = path.clone();
        child_path.push(board.clone());
        if child_path.adjudication() != HistoryAdjudication::Ongoing {
            self.stats.repetition_hits += 1;
            return repetition_numbers();
        }
        let hash = child_path.tt_key();
        self.probe(hash)
            .map(|entry| entry.numbers)
            .unwrap_or(ProofNumbers::UNKNOWN)
    }

    fn entry(&self, hash: u64) -> Option<TtEntry> {
        let entry = self.tt[tt_index(hash, self.tt.len())];
        (entry.occupied && entry.hash == hash).then_some(entry)
    }

    fn probe(&mut self, hash: u64) -> Option<TtEntry> {
        let entry = self.entry(hash)?;
        self.stats.tt_hits += 1;
        Some(entry)
    }

    fn store(&mut self, hash: u64, numbers: ProofNumbers, best_move: Option<Move>) {
        let index = tt_index(hash, self.tt.len());
        if self.tt[index].occupied && self.tt[index].hash != hash {
            self.stats.tt_collisions += 1;
        }
        self.tt[index] = TtEntry {
            hash,
            numbers,
            best_move,
            generation: self.generation,
            occupied: true,
        };
        self.stats.tt_stores += 1;
    }

    fn reconstruct_pv(&self, root: &Board, root_history: &PositionHistory) -> Vec<Move> {
        let mut board = root.clone();
        let mut pv = Vec::new();
        let mut path = root_history.clone();

        while pv.len() < self.options.max_pv_moves {
            if path.adjudication() != HistoryAdjudication::Ongoing {
                break;
            }
            let hash = path.tt_key();

            let Some(entry) = self.entry(hash) else {
                break;
            };
            let Some(mv) = entry.best_move else {
                break;
            };

            pv.push(mv);
            board.play_unchecked(mv);
            path.push(board.clone());

            let next_kind = if board.side_to_move() == self.attacker {
                NodeKind::Attacker
            } else {
                NodeKind::Defender
            };
            if !has_candidates(&board, next_kind) {
                break;
            }
        }

        pv
    }
}

impl Board {
    /// Solve a forced mate using checking moves for the attacker.
    ///
    /// With special outcome features this remains a checking-move solver. A
    /// reconstructed mating line is accepted only when [`Board::winner`] names
    /// the attacker, but DFPN is not a complete solver for plans that require
    /// non-checking preparation.
    pub fn dfpn(&self, options: &DfpnOptions) -> DfpnResult {
        if !SelectedRule::ALLOW_DFPN {
            return unsupported_ruleset();
        }
        if crate::hand_rules::allows_ignored_check() {
            return disabled_capture_king_dfpn();
        }
        let history = PositionHistory::new(self.clone());
        self.dfpn_with_history(options, &history)
            .expect("matching root")
    }

    pub fn dfpn_with_history(
        &self,
        options: &DfpnOptions,
        history: &PositionHistory,
    ) -> Result<DfpnResult, &'static str> {
        self.dfpn_with_history_and_stop(options, history, None)
    }

    #[doc(hidden)]
    pub fn dfpn_with_history_and_stop(
        &self,
        options: &DfpnOptions,
        history: &PositionHistory,
        stop: Option<&AtomicBool>,
    ) -> Result<DfpnResult, &'static str> {
        if !SelectedRule::ALLOW_DFPN {
            return Err("DFPN_UNSUPPORTED_RULESET");
        }
        if !history.matches_current(self) {
            return Err("DFPN history current position does not match root");
        }
        // Checking-only proof search cannot prove a move-limit victory.
        if cfg!(feature = "tesushogi") {
            return Ok(DfpnResult {
                status: DfpnStatus::Unknown,
                pv: Vec::new(),
                stats: DfpnStats {
                    nodes: 0,
                    tt_hits: 0,
                    tt_stores: 0,
                    tt_collisions: 0,
                    elapsed_ms: 0.0,
                    repetition_hits: 0,
                },
                completed: false,
                interruption_reason: Some(DfpnInterruptionReason::UnsupportedRuleset),
            });
        }
        if crate::hand_rules::allows_ignored_check() {
            return Ok(disabled_capture_king_dfpn());
        }
        Ok(DfpnSolver::new(self.side_to_move(), *options, stop).solve(self, history))
    }
}

fn unsupported_ruleset() -> DfpnResult {
    DfpnResult {
        status: DfpnStatus::Unknown,
        pv: Vec::new(),
        completed: false,
        stats: DfpnStats {
            nodes: 0,
            tt_hits: 0,
            tt_stores: 0,
            tt_collisions: 0,
            elapsed_ms: 0.0,
            repetition_hits: 0,
        },
        interruption_reason: Some(DfpnInterruptionReason::UnsupportedRuleset),
    }
}

const fn repetition_numbers() -> ProofNumbers {
    // DFPN only expands legal checking moves for the attacker, so an exact
    // path repetition corresponds to a perpetual-check loop rather than a
    // forced mate.
    ProofNumbers::NO_MATE
}

fn tt_capacity(tt_megabytes: usize) -> usize {
    let bytes = tt_megabytes.saturating_mul(1024 * 1024);
    let entries = (bytes / size_of::<TtEntry>()).max(1);
    entries.next_power_of_two()
}

fn tt_index(hash: u64, capacity: usize) -> usize {
    debug_assert!(capacity > 0);
    (hash as usize) & (capacity - 1)
}

fn collect_candidate_moves(board: &Board, kind: NodeKind, tt_move: Option<Move>) -> Vec<Move> {
    let mut moves = Vec::new();
    match kind {
        NodeKind::Attacker => board.generate_checks(|piece_moves| {
            moves.extend(piece_moves.into_iter().filter(|mv| board.is_legal(*mv)));
            false
        }),
        NodeKind::Defender => board.generate_moves(|piece_moves| {
            moves.extend(piece_moves);
            false
        }),
    };

    if let Some(tt_move) = tt_move
        && let Some(index) = moves.iter().position(|mv| *mv == tt_move)
    {
        moves.swap(0, index);
    }

    moves
}

fn has_candidates(board: &Board, kind: NodeKind) -> bool {
    match kind {
        NodeKind::Attacker => {
            let mut found = false;
            board.generate_checks(|moves| {
                found = moves.into_iter().any(|mv| board.is_legal(mv));
                found
            });
            found
        }
        NodeKind::Defender => board.generate_moves(|_| true),
    }
}

fn verify_mating_line(board: &Board, attacker: Color, pv: &[Move]) -> bool {
    if pv.is_empty() {
        return false;
    }

    let mut board = board.clone();
    for &mv in pv {
        if !board.is_legal(mv) {
            return false;
        }
        let is_attacker_turn = board.side_to_move() == attacker;
        board.play_unchecked(mv);
        if is_attacker_turn && board.checkers().is_empty() {
            return false;
        }
    }

    board.side_to_move() != attacker
        && !board.generate_moves(|_| true)
        && board.winner() == Some(attacker)
}

fn terminal_numbers(board: &Board, attacker: Color) -> ProofNumbers {
    if board.winner() == Some(attacker) {
        ProofNumbers::MATE
    } else {
        ProofNumbers::NO_MATE
    }
}

fn summarize(kind: NodeKind, children: &[Child]) -> NodeEvaluation {
    debug_assert!(!children.is_empty());
    let mut best_index = 0;

    match kind {
        NodeKind::Attacker => {
            let mut pn = INF_PN;
            let mut dn = 0;
            for (index, child) in children.iter().enumerate() {
                if child.numbers.pn < children[best_index].numbers.pn
                    || (child.numbers.pn == children[best_index].numbers.pn
                        && child.numbers.dn > children[best_index].numbers.dn)
                {
                    best_index = index;
                }
                pn = pn.min(child.numbers.pn);
                dn = add_pn(dn, child.numbers.dn);
            }
            NodeEvaluation {
                numbers: ProofNumbers { pn, dn },
                best_move: Some(children[best_index].mv),
            }
        }
        NodeKind::Defender => {
            let mut pn = 0;
            let mut dn = INF_PN;
            for (index, child) in children.iter().enumerate() {
                if child.numbers.dn < children[best_index].numbers.dn
                    || (child.numbers.dn == children[best_index].numbers.dn
                        && child.numbers.pn > children[best_index].numbers.pn)
                {
                    best_index = index;
                }
                pn = add_pn(pn, child.numbers.pn);
                dn = dn.min(child.numbers.dn);
            }
            NodeEvaluation {
                numbers: ProofNumbers { pn, dn },
                best_move: Some(children[best_index].mv),
            }
        }
    }
}

fn select_most_proving_child(
    kind: NodeKind,
    children: &[Child],
    stalled: &[bool],
) -> Option<(usize, ProofNumbers)> {
    debug_assert_eq!(children.len(), stalled.len());

    let mut best_index = None;
    let mut second_index: Option<usize> = None;

    for index in 0..children.len() {
        if stalled[index] {
            continue;
        }

        let Some(current_best) = best_index else {
            best_index = Some(index);
            continue;
        };

        let is_better = child_is_better(kind, &children[index], &children[current_best]);

        if is_better {
            second_index = Some(current_best);
            best_index = Some(index);
        } else if second_index
            .is_none_or(|candidate| child_is_better(kind, &children[index], &children[candidate]))
        {
            second_index = Some(index);
        }
    }

    let best_index = best_index?;
    let second_numbers =
        second_index
            .map(|index| children[index].numbers)
            .unwrap_or(ProofNumbers {
                pn: INF_PN,
                dn: INF_PN,
            });

    Some((best_index, second_numbers))
}

fn child_is_better(kind: NodeKind, lhs: &Child, rhs: &Child) -> bool {
    match kind {
        NodeKind::Attacker => {
            lhs.numbers.pn < rhs.numbers.pn
                || (lhs.numbers.pn == rhs.numbers.pn && lhs.numbers.dn > rhs.numbers.dn)
        }
        NodeKind::Defender => {
            lhs.numbers.dn < rhs.numbers.dn
                || (lhs.numbers.dn == rhs.numbers.dn && lhs.numbers.pn > rhs.numbers.pn)
        }
    }
}

fn child_thresholds(
    kind: NodeKind,
    parent: ProofNumbers,
    best_child: ProofNumbers,
    second_best: ProofNumbers,
    phi: u32,
    delta: u32,
) -> (u32, u32) {
    match kind {
        NodeKind::Attacker => (
            phi.min(second_best.pn.saturating_add(1)),
            delta_target(delta, parent.dn, best_child.dn),
        ),
        NodeKind::Defender => (
            delta_target(phi, parent.pn, best_child.pn),
            delta.min(second_best.dn.saturating_add(1)),
        ),
    }
}

fn delta_target(target: u32, total: u32, current: u32) -> u32 {
    if target >= INF_PN {
        INF_PN
    } else {
        target
            .saturating_sub(total.saturating_sub(current))
            .min(INF_PN)
    }
}

fn add_pn(lhs: u32, rhs: u32) -> u32 {
    lhs.saturating_add(rhs).min(INF_PN)
}

fn mid(current: u32, target: u32) -> u32 {
    if target <= current {
        return target;
    }
    if target >= INF_PN {
        if current >= INF_PN {
            return INF_PN;
        }
        return current
            .saturating_mul(2)
            .saturating_add(1)
            .max(current.saturating_add(1))
            .min(INF_PN);
    }

    let gap = target - current;
    current + (gap / 2).max(1)
}

#[cfg(test)]
#[cfg(not(feature = "variant-board"))]
mod tests {
    use super::*;

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    const TSUME_SFEN: &str = "lpg6/3s2R2/1kpppp3/p8/9/P8/2N6/9/9 b BGN 1";
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    const BESTSEL_LIVE_SHAPE_13_SFEN: &str = "4+B2nl/7k1/6p1p/6bN1/9/9/9/9/9 b R2GLr2g4s2n2l16p 1";
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    const BESTSEL_LIGHTNING_7_SFEN: &str = "9/9/9/4+B4/7+B1/5k3/4p1ps1/4s4/9 b 4G2r2s4n4l16p 1";
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    const BESTSEL_CONGRATS_37_SFEN: &str =
        "9/9/3+p1+p3/2+p1+p1L2/4P3k/3+B5/1G7/B5S2/5RR2 b 2S3gs4n3l13p 1";
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    const BESTSEL_SWAPPED_7_SFEN: &str = "9/9/9/7R1/7S1/5S1k1/6+psR/8L/9 b G2b3gs4n3l17p 1";
    #[cfg(not(feature = "tenjiku-mate"))]
    const ONE_PLY_MATE_SFEN: &str = "8k/6G2/7B1/9/9/9/9/9/K8 b R 1";
    #[cfg(not(any(feature = "ningenshogi", feature = "tenjiku-mate")))]
    const ONE_PLY_MATE_WHITE_SFEN: &str = "k8/9/9/9/9/9/7b1/6g2/8K w r 1";
    // Gold checks still mate when the defender can borrow Gold movement.
    #[cfg(feature = "tenjiku-mate")]
    const ONE_PLY_MATE_SFEN: &str = "8k/6G2/7K1/9/9/9/9/9/9 b G 1";
    #[cfg(all(feature = "tenjiku-mate", not(feature = "ningenshogi")))]
    const ONE_PLY_MATE_WHITE_SFEN: &str = "9/9/9/9/9/9/1k7/2g6/K8 w g 1";
    const NO_MATE_SFEN: &str = "4k4/9/9/9/9/9/9/9/4K4 b - 1";
    #[cfg(feature = "annan")]
    const ANNAN_PROBLEM_SFEN: &str = "7p1/8k/5+R3/6P2/7G1/9/9/9/9 b N 1";

    #[cfg(not(feature = "ningenshogi"))]
    fn assert_mating_line(board: &Board, pv: &[Move]) {
        assert!(
            verify_mating_line(board, board.side_to_move(), pv),
            "PV should be a legal mating line"
        );

        let attacker = board.side_to_move();
        let mut board = board.clone();
        for &mv in pv {
            if board.side_to_move() == attacker {
                let mut checks = Vec::new();
                board.generate_checks(|moves| {
                    checks.extend(moves);
                    false
                });
                assert!(checks.contains(&mv), "{mv} should be a legal checking move");
            } else {
                assert!(board.is_legal(mv), "{mv} should be a legal defense move");
            }
            board.play_unchecked(mv);
        }

        assert_ne!(
            board.side_to_move(),
            attacker,
            "line should end on defender turn"
        );
        assert!(
            !board.generate_moves(|_| true),
            "defender should have no legal replies at the end of the PV"
        );
    }

    #[cfg(feature = "ningenshogi")]
    #[test]
    fn mating_line_is_rejected_when_human_shogi_mater_has_an_unmoved_piece() {
        let mut board: Board = "3pkp3/R8/p8/5K3/9/9/8P/9/9 b - 1".parse().unwrap();
        board.play("4d4c".parse().unwrap());
        board.play("9c9d".parse().unwrap());
        let mate: Move = "9b5b".parse().unwrap();

        assert!(board.is_legal(mate));
        assert!(!verify_mating_line(&board, Color::Black, &[mate]));
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::NoMate);
        assert!(result.pv.is_empty());
    }

    #[cfg(feature = "ningenshogi")]
    #[test]
    fn human_shogi_mating_line_is_rejected_until_defender_finishes_moving() {
        let mut board: Board = "3pkp3/R8/p8/5K3/9/9/9/9/9 b - 1".parse().unwrap();
        board.play("4d4c".parse().unwrap());
        board.play("9c9d".parse().unwrap());
        let mv: Move = "9b5b".parse().unwrap();
        let mut child = board.clone();
        child.play(mv);
        assert!((child.unmoved_pieces() & child.colors(Color::Black)).is_empty());
        assert!(!(child.unmoved_pieces() & child.colors(Color::White)).is_empty());
        assert_eq!(child.winner(), Some(Color::White));
        assert!(!verify_mating_line(&board, Color::Black, &[mv]));
    }

    #[cfg(feature = "shihonkangen")]
    #[test]
    fn mating_line_is_rejected_when_capture_reaches_five_hand_pieces() {
        let board: Board = "3pkp3/4s4/4RK3/9/9/9/9/9/9 b RBGS 1".parse().unwrap();
        let mate: Move = "5c5b".parse().unwrap();

        assert!(board.is_legal(mate));
        assert!(!verify_mating_line(&board, Color::Black, &[mate]));
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::NoMate);
        assert!(result.pv.is_empty());
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    fn generated_checks_are_legal_on_sample_positions() {
        for sfen in [
            ONE_PLY_MATE_SFEN,
            "lnsgkgsnl/1r5b1/ppppppppp/9/9/9/PPPPPPPPP/1B5R1/LNSGKGSNL b - 1",
            TSUME_SFEN,
        ] {
            let board = parse_problem_board(sfen);
            board.generate_checks(|moves| {
                for mv in moves {
                    assert!(board.is_legal(mv), "{mv} should be legal for {sfen}");
                }
                false
            });
        }
    }

    #[cfg(any(
        feature = "annan",
        not(any(
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        ))
    ))]
    fn parse_problem_board(sfen: &str) -> Board {
        Board::from_sfen(sfen)
            .or_else(|_| Board::tsume(sfen))
            .unwrap()
    }

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    fn assert_solves_standard_regression(sfen: &str) {
        let board = parse_problem_board(sfen);
        let result = board.dfpn(&DfpnOptions {
            tt_megabytes: 64,
            ..DfpnOptions::default()
        });
        assert_eq!(result.status, DfpnStatus::Mate);
        assert_mating_line(&board, &result.pv);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(any(feature = "shihonkangen", feature = "ningenshogi")))]
    #[cfg(not(feature = "tenjiku-mate"))]
    fn solves_existing_tsume_position() {
        let board = Board::tsume(TSUME_SFEN).unwrap();
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::Mate);
        assert_eq!(result.pv.first().copied(), Some("N*7e".parse().unwrap()));
        assert_mating_line(&board, &result.pv);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    fn solves_best_selection_live_shape_13_regression() {
        assert_solves_standard_regression(BESTSEL_LIVE_SHAPE_13_SFEN);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    fn solves_best_selection_lightning_7_regression() {
        assert_solves_standard_regression(BESTSEL_LIGHTNING_7_SFEN);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    fn solves_best_selection_congrats_37_regression() {
        assert_solves_standard_regression(BESTSEL_CONGRATS_37_SFEN);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "tenjiku-mate"))]
    fn solves_best_selection_swapped_7_regression() {
        assert_solves_standard_regression(BESTSEL_SWAPPED_7_SFEN);
    }

    #[test]
    #[cfg(not(feature = "ningenshogi"))]
    fn finds_one_ply_mate() {
        let board = Board::from_sfen(ONE_PLY_MATE_SFEN).unwrap();
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::Mate);
        assert_mating_line(&board, &result.pv);
    }

    #[test]
    fn cancellation_interrupts_the_mate_search_before_the_first_node() {
        if !SelectedRule::ALLOW_DFPN
            || cfg!(feature = "tesushogi")
            || crate::hand_rules::allows_ignored_check()
        {
            return;
        }
        let board = Board::startpos();
        let history = PositionHistory::new(board.clone());
        let stop = AtomicBool::new(true);
        let result = board
            .dfpn_with_history_and_stop(&DfpnOptions::default(), &history, Some(&stop))
            .unwrap();
        assert_eq!(result.status, DfpnStatus::Unknown);
        assert_eq!(result.stats.nodes, 0);
        assert_eq!(
            result.interruption_reason,
            Some(DfpnInterruptionReason::Cancelled)
        );
    }

    #[test]
    fn returns_no_mate_when_no_checks_exist() {
        let board = Board::from_sfen(NO_MATE_SFEN).unwrap();
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::NoMate);
        assert!(result.pv.is_empty());
    }

    #[test]
    fn returns_unknown_when_budget_is_too_small() {
        let board = Board::from_sfen(ONE_PLY_MATE_SFEN).unwrap();
        let options = DfpnOptions {
            max_nodes: Some(1),
            ..DfpnOptions::default()
        };
        let result = board.dfpn(&options);
        assert_eq!(result.status, DfpnStatus::Unknown);
    }

    #[test]
    #[cfg(not(feature = "ningenshogi"))]
    fn solves_white_to_move_mate() {
        let board = Board::from_sfen(ONE_PLY_MATE_WHITE_SFEN).unwrap();
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::Mate);
        assert_mating_line(&board, &result.pv);
    }

    #[test]
    fn reports_statistics() {
        let board = Board::from_sfen(ONE_PLY_MATE_SFEN).unwrap();
        let result = board.dfpn(&DfpnOptions::default());
        assert!(result.stats.nodes > 0);
        assert!(result.stats.elapsed_ms >= 0.0);
    }

    #[test]
    #[cfg(feature = "annan")]
    fn solves_annan_mate_position() {
        let board = Board::from_sfen(ONE_PLY_MATE_SFEN).unwrap();
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::Mate);
        assert_mating_line(&board, &result.pv);
    }

    #[test]
    #[cfg(feature = "annan")]
    #[cfg(not(feature = "oute"))]
    fn solves_specific_annan_problem() {
        let board = parse_problem_board(ANNAN_PROBLEM_SFEN);
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::Mate);
        assert_eq!(result.pv.first().copied(), Some("4c1c".parse().unwrap()));
        assert_mating_line(&board, &result.pv);
    }

    #[test]
    #[cfg(feature = "annan")]
    fn solves_annan_no_mate_position() {
        let board = Board::from_sfen(NO_MATE_SFEN).unwrap();
        let result = board.dfpn(&DfpnOptions::default());
        assert_eq!(result.status, DfpnStatus::NoMate);
    }

    #[test]
    #[cfg(feature = "annan")]
    fn returns_unknown_for_annan_when_budget_is_too_small() {
        let board = Board::from_sfen(ONE_PLY_MATE_SFEN).unwrap();
        let options = DfpnOptions {
            max_nodes: Some(1),
            ..DfpnOptions::default()
        };
        let result = board.dfpn(&options);
        assert_eq!(result.status, DfpnStatus::Unknown);
    }

    #[test]
    #[cfg(feature = "annan")]
    fn does_not_false_mate_shared_backer_double_check_position() {
        let board = parse_problem_board(
            "1nsgkgs+Bl/1r5b1/2pp2p1p/1p5P1/2n6/1P1Pl4/2P2PP1P/5K3/1+lS+rpGSN+l w N4Pgp 1",
        );
        let result = board.dfpn(&DfpnOptions {
            max_nodes: Some(10_000),
            max_time_ms: Some(25),
            tt_megabytes: 4,
            max_pv_moves: 64,
        });
        assert_ne!(result.status, DfpnStatus::Mate);
    }
}

fn disabled_capture_king_dfpn() -> DfpnResult {
    DfpnResult {
        status: DfpnStatus::Unknown,
        pv: vec![],
        completed: false,
        interruption_reason: None,
        stats: DfpnStats {
            nodes: 0,
            tt_hits: 0,
            tt_stores: 0,
            tt_collisions: 0,
            elapsed_ms: 0.0,
            repetition_hits: 0,
        },
    }
}
