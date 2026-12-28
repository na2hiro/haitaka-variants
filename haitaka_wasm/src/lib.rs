mod movepick;
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub mod native_usi;
mod nnue;
#[cfg(any(feature = "classical-nnue", feature = "four-player"))]
pub use nnue::classical::ClassicalNnue;
#[cfg(feature = "chushogi")]
mod chu_nnue;
#[cfg(feature = "chushogi")]
pub use chu_nnue::ChuNnue;
#[doc(hidden)]
pub mod nnue_kernels;
mod pruning;
/// SFNN model and incremental position state used by the search runtime.
pub mod sfnn;
#[cfg(feature = "sfnn-diagnostics")]
mod sfnn_diagnostics;
#[doc(hidden)]
pub mod sfnn_kernels;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod sfnn_runtime_tests;
mod tt;

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, OnceLock, RwLock};

use haitaka::search::{
    ChildResult, ChildSearchPhase, ChildTrial, QuiescenceWindow, search_child,
    search_ordered_moves, select_root_move,
};
use haitaka::{
    Board, Color, DfpnOptions, DfpnResult as CoreDfpnResult, DfpnStatus, GameStatus,
    HistoryAdjudication, Move, Piece, PositionHistory, RuleSpec, SelectedRule,
};
use instant::Instant;
use movepick::{
    MovePicker, MoveSource, PickedMove, QsearchMovePicker, SearchOrdering, SearchOrderingStats,
};
pub use nnue::{
    DonorReceiverPairV2QuantizedRows, DonorReceiverPairV2Row, DonorReceiverPairV2Stats,
    KING_FREE_A_BASE_FEATURES, KING_FREE_A_DONOR_SINGLE_FEATURE_NAME,
    KING_FREE_A_DONOR_SINGLE_FEATURES, KING_FREE_BUILD_FEATURES, KING_FREE_BUILD_SUPPORTED,
    KING_ZONE9_A_DONOR_SINGLE_FEATURE_NAME, KING_ZONE9_A_DONOR_SINGLE_FEATURES, NNUE_MAX_PIECES,
    NNUE_OUTPUT_LAYER_HASH, NNUE_TRANSFORMER_OUTPUT_WIDTH, NNUE_TRANSFORMER_WIDTH, NnueModel,
    NnuePositionState, R1_HALFKAV2_BASE_FEATURES, R1_SENTINEL_CONSTRUCTION, R1ActiveFeatureIndices,
    R1InferenceTrace, R1SentinelNetwork, collapse_donor_receiver_pair_v2,
    donor_receiver_pair_v2_active_rows, donor_receiver_pair_v2_quantized_rows,
    donor_receiver_pair_v2_stats, king_free_active_feature_indices,
    king_free_donor_single_active_feature_indices, king_zone9_donor_single_active_feature_indices,
    migrate_donor_single_to_receiver_pair_v2, r1_donor_single_active_feature_indices,
};
pub use pruning::{
    PruneStats, SearchPruning, search_pruning, set_search_pruning, take_prune_stats,
};
use sfnn::{SfnnModel, SfnnPositionState};
use tt::{Bound, SearchTtStats, TranspositionTable};
use wasm_bindgen::prelude::*;

const INF_SCORE: i32 = 32_000;
const MATE_SCORE: i32 = 30_000;
const MATE_TT_THRESHOLD: i32 = MATE_SCORE - 1024;
const STANDARD_SEARCH_RULES: bool = SelectedRule::RULE_ID == 0
    && !cfg!(any(
        feature = "donor-category",
        feature = "win-condition-category",
        feature = "king-constraint-category",
        feature = "hand-category",
        feature = "variant-board",
        feature = "extended-json",
    ));
// The native Board search and the extended JSON search use separate engines.
const SEARCH_TRIALS_SUPPORTED: bool = STANDARD_SEARCH_RULES
    || cfg!(all(
        feature = "search-variant-experiments",
        not(feature = "extended-json")
    ));
const MOBILITY_WEIGHT: i32 = 2;
const ENGINE_NAME: &str = "Haitaka Variants";
const HAND_PIECES: [Piece; Piece::HAND_NUM] = [
    Piece::Pawn,
    Piece::Lance,
    Piece::Knight,
    Piece::Silver,
    Piece::Bishop,
    Piece::Rook,
    Piece::Gold,
];

static EVALUATION: OnceLock<RwLock<EvaluationStrategy>> = OnceLock::new();
static SEARCH_TT: OnceLock<RwLock<TranspositionTable>> = OnceLock::new();
const DEADLINE_CHECK_INTERVAL: u64 = 256;
pub const SEARCH_NODE_COUNTING_VERSION: &str = "alpha-beta-plus-qsearch-v2";
pub const SEARCH_NODE_BUDGET_MAX_DEPTH: u8 = 64;
pub const SEARCH_TRAINING_TRACE_VERSION: &str = "qsearch-pv-v1";
pub const SEARCH_MATE_SCORE_THRESHOLD: i32 = 29_000;
const DEFAULT_QSEARCH_LIMITS: QsearchLimits = QsearchLimits {
    max_ply: 8,
    check_budget: 1,
    node_limit: 1_000_000,
    delta_margin: 300,
    delta_min_qply: 1,
};
const NEKO_QSEARCH_LIMITS: QsearchLimits = QsearchLimits {
    max_ply: 6,
    check_budget: 0,
    node_limit: 250_000,
    delta_margin: 500,
    delta_min_qply: u8::MAX,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QsearchLimits {
    max_ply: u8,
    check_budget: u8,
    node_limit: u64,
    delta_margin: i32,
    delta_min_qply: u8,
}

fn qsearch_limits() -> QsearchLimits {
    if cfg!(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )) {
        NEKO_QSEARCH_LIMITS
    } else if cfg!(all(
        feature = "annan",
        feature = "search-variant-experiments"
    )) {
        // The delta estimate can change Annan's score between PVS and full windows.
        QsearchLimits {
            delta_min_qply: u8::MAX,
            ..DEFAULT_QSEARCH_LIMITS
        }
    } else {
        DEFAULT_QSEARCH_LIMITS
    }
}

fn node_budget_qsearch_limits(max_nodes: u64, depth: u8) -> QsearchLimits {
    let mut limits = qsearch_limits();
    // The first completed iteration is the legal interrupted-search result.
    // Do not let one pathological quiescence subtree consume the whole shared
    // budget before its first root child completes.  Three reserved nodes are
    // sufficient for the root, its first child, and the qnode that observes
    // this local ceiling.  This leaves ordinary searches unchanged until the
    // only point where they would otherwise return an emergency move.
    if depth == 1 {
        limits.node_limit = limits.node_limit.min(max_nodes.saturating_sub(3));
    }
    limits
}

fn deadline_qsearch_limits(depth: u8) -> QsearchLimits {
    let mut limits = qsearch_limits();
    // Timed searches must always finish at least one root child so an
    // interrupted iteration can return a searched legal move.  A bounded
    // first-depth qsearch preserves that progress on tactical positions;
    // deeper iterations retain the normal variant-specific ceiling.
    if depth == 1 {
        limits.node_limit = limits.node_limit.min(1_024);
    }
    limits
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct SearchSummary {
    pub best_move: Option<String>,
    pub best_score: Option<i32>,
    pub root_result: SearchRootResult,
    pub elapsed_ms: f64,
    pub states: u64,
    pub nps: f64,
    pub tt_stats: SearchTtStats,
    pub ordering_stats: SearchOrderingStats,
    pub qsearch_stats: SearchQsearchStats,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct NodeBudgetSearchSummary {
    pub best_move: Option<String>,
    pub best_score: Option<i32>,
    pub root_result: SearchRootResult,
    pub completed_depth: u8,
    pub exhausted: bool,
    pub elapsed_ms: f64,
    pub node_limit: u64,
    pub alpha_beta_nodes: u64,
    pub qsearch_nodes: u64,
    pub total_nodes: u64,
    pub cap_hits: u64,
    pub incomplete_iterations: u8,
    pub ordering_stats: SearchOrderingStats,
    pub qsearch_stats: SearchQsearchStats,
}

pub const SEARCH_ROOT_RESULT_SCHEMA: &str = "haitaka-search-root-result-v1";

#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchInterruptionReason {
    None,
    Deadline,
    Cancelled,
    NodeBudget,
    ForcedBeforeRootChild,
    ForcedAfterRootChild,
    ForcedDuringRootChild,
    ForcedBetweenIterations,
    ForcedInsideQsearch,
}

impl SearchInterruptionReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Deadline => "deadline",
            Self::Cancelled => "cancelled",
            Self::NodeBudget => "node-budget",
            Self::ForcedBeforeRootChild => "forced-before-root-child",
            Self::ForcedAfterRootChild => "forced-after-root-child",
            Self::ForcedDuringRootChild => "forced-during-root-child",
            Self::ForcedBetweenIterations => "forced-between-iterations",
            Self::ForcedInsideQsearch => "forced-inside-qsearch",
        }
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRootResult {
    pub play_move_best_so_far: Option<String>,
    pub play_move_was_searched: bool,
    pub last_completed_iteration_value: Option<i32>,
    pub completed_iteration_depth: u8,
    pub completed_root_moves_in_interrupted_iteration: u32,
    pub partial_root_state: bool,
    pub interruption_reason: SearchInterruptionReason,
    pub emergency_fallback_used: bool,
    pub missing_move: bool,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct SearchTrainingTrace {
    pub leaf_board: Board,
    pub static_eval: i32,
    pub root_ply_distance: u16,
    pub terminal: bool,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct IterativeIterationSummary {
    pub depth: u8,
    pub best_move: Option<String>,
    pub elapsed_ms: f64,
    pub states: u64,
    pub nps: f64,
    pub tt_stats: SearchTtStats,
    pub ordering_stats: SearchOrderingStats,
    pub qsearch_stats: SearchQsearchStats,
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchQsearchStats {
    pub qnodes: u64,
    pub qsearch_max_ply: u8,
    pub qsearch_cap_hits: u64,
    pub qsearch_check_move_tries: u64,
    pub qsearch_delta_prunes: u64,
}

impl SearchQsearchStats {
    pub fn add_iteration(&mut self, iteration: Self) {
        self.qnodes += iteration.qnodes;
        self.qsearch_max_ply = self.qsearch_max_ply.max(iteration.qsearch_max_ply);
        self.qsearch_cap_hits += iteration.qsearch_cap_hits;
        self.qsearch_check_move_tries += iteration.qsearch_check_move_tries;
        self.qsearch_delta_prunes += iteration.qsearch_delta_prunes;
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct DfpnSummary {
    pub status: String,
    pub selected: bool,
    pub best_move: Option<String>,
    pub elapsed_ms: f64,
    pub nodes: u64,
    pub tt_hits: u64,
    pub tt_stores: u64,
    pub tt_collisions: u64,
    pub repetition_hits: u64,
    pub completed: bool,
    pub interrupted: bool,
    pub interruption_reason: Option<String>,
    pub reserved_alpha_beta_ms: u32,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct IterativeSearchSummary {
    pub best_move: Option<String>,
    pub best_score: Option<i32>,
    pub root_result: SearchRootResult,
    pub completed_depth: u8,
    pub timed_out: bool,
    pub elapsed_ms: f64,
    pub states: u64,
    pub nps: f64,
    pub tt_stats: SearchTtStats,
    pub ordering_stats: SearchOrderingStats,
    pub qsearch_stats: SearchQsearchStats,
    pub iterations: Vec<IterativeIterationSummary>,
    pub dfpn: Option<DfpnSummary>,
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchEvalMode {
    FullRefresh,
    Incremental,
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub struct SearchWorkspace {
    tt: TranspositionTable,
    ordering: SearchOrdering,
    iteration_stop_factor: Option<u32>,
}

#[cfg(not(target_arch = "wasm32"))]
impl SearchWorkspace {
    pub fn new() -> Self {
        Self {
            tt: TranspositionTable::default(),
            ordering: SearchOrdering::default(),
            iteration_stop_factor: None,
        }
    }

    /// Node-budget searches in this workspace stop before an iteration that is
    /// unlikely to finish: after depth `d` completes, depth `d + 1` starts only if
    /// the nodes used so far plus `factor` times the nodes depth `d` took fit in
    /// the budget. An unfinished iteration only changes the played move, never the
    /// score, so self-play generation spends those nodes on a larger budget instead.
    /// `None` (the default) searches until the budget runs out.
    pub fn set_iteration_stop_factor(&mut self, factor: Option<u32>) {
        self.iteration_stop_factor = factor;
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for SearchWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchInterrupted {
    Stopped(SearchInterruptionReason),
    QsearchTrialCap,
}

impl SearchInterrupted {
    fn reason(self) -> SearchInterruptionReason {
        match self {
            Self::Stopped(reason) => reason,
            Self::QsearchTrialCap => unreachable!("qsearch cap is handled by the outermost trial"),
        }
    }
}

type IterationObserver<'a> = &'a dyn Fn(u8, &SearchSummary);

#[derive(Clone, Copy, Default)]
struct SearchControl<'a> {
    deadline: Option<Instant>,
    stop: Option<&'a AtomicBool>,
    on_iteration: Option<IterationObserver<'a>>,
}

impl SearchControl<'_> {
    fn with_deadline(deadline: Option<Instant>) -> Self {
        Self {
            deadline,
            ..Self::default()
        }
    }

    fn has_limit(self) -> bool {
        self.deadline.is_some() || self.stop.is_some()
    }

    fn check(self) -> Result<(), SearchInterrupted> {
        if self
            .stop
            .is_some_and(|flag| flag.load(AtomicOrdering::Relaxed))
        {
            return Err(SearchInterrupted::Stopped(
                SearchInterruptionReason::Cancelled,
            ));
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(SearchInterrupted::Stopped(
                SearchInterruptionReason::Deadline,
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForcedInterruption {
    BeforeFirstRootChild,
    AfterRootChild(u32),
    DuringRootChild(u32),
    AfterQnode(u64),
}

#[derive(Debug, Default)]
struct RootProgress {
    completed_moves: u32,
    best_move: Option<Move>,
    best_score: Option<i32>,
    training_trace: Option<SearchTrainingTrace>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IterativeSearchConfig {
    run_dfpn: bool,
}

impl Default for IterativeSearchConfig {
    fn default() -> Self {
        Self { run_dfpn: true }
    }
}

#[derive(Debug, Clone)]
enum EvaluationStrategy {
    Handcrafted,
    Nnue {
        model: Arc<NnueModel>,
        mode: SearchEvalMode,
    },
    Sfnn {
        model: Arc<SfnnModel>,
        mode: SearchEvalMode,
    },
}

// Keep the existing HalfKAv2 state inline (no new per-node allocation for it).
#[allow(clippy::large_enum_variant)]
enum EvaluationState {
    Nnue(NnuePositionState),
    Sfnn(SfnnPositionState),
}
impl EvaluationState {
    fn nnue(&self) -> &NnuePositionState {
        match self {
            Self::Nnue(state) => state,
            _ => panic!("expected NNUE state"),
        }
    }
    fn sfnn(&self) -> &SfnnPositionState {
        match self {
            Self::Sfnn(state) => state,
            _ => panic!("expected SFNN state"),
        }
    }
}

struct SearchContext<'a> {
    states: u64,
    evaluation: EvaluationStrategy,
    control: SearchControl<'a>,
    tt: &'a mut TranspositionTable,
    tt_stats: SearchTtStats,
    ordering: &'a mut SearchOrdering,
    ordering_stats: SearchOrderingStats,
    qsearch_stats: SearchQsearchStats,
    qsearch_limits: QsearchLimits,
    qsearch_soft_cap_reached: bool,
    in_trial: bool,
    #[cfg(test)]
    disable_pvs: bool,
    #[cfg(test)]
    disable_lmr: bool,
    node_budget: Option<Arc<SharedNodeBudget>>,
    training_trace: Option<TrainingTraceCollector>,
    forced_interruption: Option<ForcedInterruption>,
    root_child_index: u32,
    artificial_eval_delay_micros: u64,
    history: PositionHistory,
    pruning: SearchPruning,
    /// Static evaluation per ply (`None` in check or when not computed).
    static_evals: Vec<Option<i32>>,
    /// Whether the move into each ply was a null move.
    null_plies: Vec<bool>,
    /// Quiet moves searched so far at each ply (for the history malus).
    tried_quiets: Vec<Vec<Move>>,
}

#[derive(Debug, Default)]
struct TrainingTraceCollector {
    slots: Vec<Option<SearchTrainingTrace>>,
    tt_traces: HashMap<(u64, u8), SearchTrainingTrace>,
}

impl TrainingTraceCollector {
    fn ensure_slot(&mut self, ply: usize) {
        if self.slots.len() <= ply {
            self.slots.resize_with(ply + 1, || None);
        }
    }

    fn clear(&mut self, ply: usize) {
        self.ensure_slot(ply);
        self.slots[ply] = None;
    }

    fn set(&mut self, ply: usize, trace: SearchTrainingTrace) {
        self.ensure_slot(ply);
        self.slots[ply] = Some(trace);
    }

    fn promote_child(&mut self, ply: usize) {
        self.ensure_slot(ply + 1);
        self.slots[ply] = self.slots[ply + 1].clone();
    }

    fn restore_tt(&mut self, key: u64, depth: u8, ply: usize) -> bool {
        let Some(trace) = self.tt_traces.get(&(key, depth)).cloned() else {
            return false;
        };
        self.set(ply, trace);
        true
    }

    fn store_tt(&mut self, key: u64, depth: u8, ply: usize) {
        if let Some(trace) = self.slots.get(ply).and_then(Clone::clone) {
            self.tt_traces.insert((key, depth), trace);
        }
    }

    fn root(&self) -> Option<SearchTrainingTrace> {
        self.slots.first().and_then(Clone::clone)
    }
}

#[derive(Debug)]
struct SharedNodeBudget {
    limit: u64,
    total: AtomicU64,
    alpha_beta: AtomicU64,
    qsearch: AtomicU64,
    cap_hits: AtomicU64,
}

impl SharedNodeBudget {
    fn new(limit: u64) -> Self {
        Self {
            limit,
            total: AtomicU64::new(0),
            alpha_beta: AtomicU64::new(0),
            qsearch: AtomicU64::new(0),
            cap_hits: AtomicU64::new(0),
        }
    }

    fn record(&self, counter: &AtomicU64) -> Result<(), SearchInterrupted> {
        let result =
            self.total
                .fetch_update(AtomicOrdering::Relaxed, AtomicOrdering::Relaxed, |nodes| {
                    (nodes < self.limit).then_some(nodes + 1)
                });
        if result.is_err() {
            self.cap_hits.fetch_add(1, AtomicOrdering::Relaxed);
            return Err(SearchInterrupted::Stopped(
                SearchInterruptionReason::NodeBudget,
            ));
        }
        counter.fetch_add(1, AtomicOrdering::Relaxed);
        Ok(())
    }

    fn record_alpha_beta(&self) -> Result<(), SearchInterrupted> {
        self.record(&self.alpha_beta)
    }

    fn record_qsearch(&self) -> Result<(), SearchInterrupted> {
        self.record(&self.qsearch)
    }

    fn counts(&self) -> (u64, u64, u64, u64) {
        (
            self.alpha_beta.load(AtomicOrdering::Relaxed),
            self.qsearch.load(AtomicOrdering::Relaxed),
            self.total.load(AtomicOrdering::Relaxed),
            self.cap_hits.load(AtomicOrdering::Relaxed),
        )
    }
}

impl SearchContext<'_> {
    fn pvs_enabled(&self) -> bool {
        #[cfg(test)]
        if self.disable_pvs {
            return false;
        }
        (SEARCH_TRIALS_SUPPORTED && cfg!(feature = "search-pvs")) || self.pruning.pvs
    }

    fn tt_key(&self) -> u64 {
        if self.pruning.poskey {
            position_tt_key(&self.history)
        } else {
            self.history.tt_key()
        }
    }

    fn set_static_eval(&mut self, ply: i32, eval: Option<i32>) {
        let ply = usize::try_from(ply).unwrap_or(0);
        if self.static_evals.len() <= ply {
            self.static_evals.resize(ply + 1, None);
        }
        self.static_evals[ply] = eval;
    }

    /// Whether the static eval improved on the side's previous one (two plies up).
    fn improving(&self, ply: i32, eval: Option<i32>) -> bool {
        let Some(eval) = eval else {
            return false;
        };
        let Some(earlier) = usize::try_from(ply - 2)
            .ok()
            .and_then(|index| self.static_evals.get(index).copied().flatten())
        else {
            return true;
        };
        eval > earlier
    }

    fn null_ply(&self, ply: i32) -> bool {
        usize::try_from(ply)
            .ok()
            .and_then(|index| self.null_plies.get(index).copied())
            .unwrap_or(false)
    }

    fn set_null_ply(&mut self, ply: i32, value: bool) {
        let ply = usize::try_from(ply).unwrap_or(0);
        if self.null_plies.len() <= ply {
            self.null_plies.resize(ply + 1, false);
        }
        self.null_plies[ply] = value;
    }

    fn pvs_trial(&self, depth: u8, alpha: i32, beta: i32, first_move: bool) -> ChildTrial {
        ChildTrial::pvs(
            self.pvs_enabled() && !self.qsearch_soft_cap_reached,
            depth,
            (alpha, beta),
            first_move,
        )
    }

    fn clear_training_trace(&mut self, ply: i32) {
        if let Some(trace) = &mut self.training_trace {
            trace.clear(usize::try_from(ply).expect("search ply must be non-negative"));
        }
    }

    fn set_training_leaf(&mut self, board: &Board, ply: i32, static_eval: i32, terminal: bool) {
        if let Some(trace) = &mut self.training_trace {
            let ply = usize::try_from(ply).expect("search ply must be non-negative");
            trace.set(
                ply,
                SearchTrainingTrace {
                    leaf_board: board.clone(),
                    static_eval,
                    root_ply_distance: u16::try_from(ply).unwrap_or(u16::MAX),
                    terminal,
                },
            );
        }
    }

    fn promote_child_training_trace(&mut self, ply: i32) {
        if let Some(trace) = &mut self.training_trace {
            trace.promote_child(usize::try_from(ply).expect("search ply must be non-negative"));
        }
    }

    fn restore_tt_training_trace(&mut self, key: u64, depth: u8, ply: i32) -> bool {
        self.training_trace.as_mut().is_none_or(|trace| {
            trace.restore_tt(
                key,
                depth,
                usize::try_from(ply).expect("search ply must be non-negative"),
            )
        })
    }

    fn store_tt_training_trace(&mut self, key: u64, depth: u8, ply: i32) {
        if let Some(trace) = &mut self.training_trace {
            trace.store_tt(
                key,
                depth,
                usize::try_from(ply).expect("search ply must be non-negative"),
            );
        }
    }

    fn record_state(&mut self) -> Result<(), SearchInterrupted> {
        if let Some(budget) = &self.node_budget {
            budget.record_alpha_beta()?;
        }
        self.states += 1;
        if matches!(
            self.forced_interruption,
            Some(ForcedInterruption::DuringRootChild(child)) if child == self.root_child_index
        ) {
            return Err(SearchInterrupted::Stopped(
                SearchInterruptionReason::ForcedDuringRootChild,
            ));
        }
        if self.control.has_limit() && self.states % DEADLINE_CHECK_INTERVAL == 0 {
            self.control.check()?;
        }
        Ok(())
    }

    fn record_qnode(&mut self, qply: u8) -> Result<bool, SearchInterrupted> {
        if let Some(budget) = &self.node_budget {
            budget.record_qsearch()?;
        }
        self.qsearch_stats.qnodes += 1;
        self.qsearch_stats.qsearch_max_ply = self.qsearch_stats.qsearch_max_ply.max(qply);
        if matches!(
            self.forced_interruption,
            Some(ForcedInterruption::AfterQnode(qnodes))
                if qnodes == self.qsearch_stats.qnodes
        ) {
            return Err(SearchInterrupted::Stopped(
                SearchInterruptionReason::ForcedInsideQsearch,
            ));
        }
        if self.control.has_limit() && self.qsearch_stats.qnodes % DEADLINE_CHECK_INTERVAL == 0 {
            self.control.check()?;
        }
        if self.qsearch_stats.qnodes > self.qsearch_limits.node_limit {
            self.qsearch_stats.qsearch_cap_hits += 1;
            self.qsearch_soft_cap_reached = true;
            if self.in_trial {
                return Err(SearchInterrupted::QsearchTrialCap);
            }
            return Ok(false);
        }
        Ok(true)
    }
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub struct SearchResult {
    best_move: Option<String>,
    root_result: SearchRootResult,
    elapsed_ms: f64,
    states: u64,
    nps: f64,
    tt_stats: SearchTtStats,
    ordering_stats: SearchOrderingStats,
    qsearch_stats: SearchQsearchStats,
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
impl SearchResult {
    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = bestMove))]
    pub fn best_move(&self) -> Option<String> {
        self.best_move.clone()
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = playMoveBestSoFar))]
    pub fn play_move_best_so_far(&self) -> Option<String> {
        self.root_result.play_move_best_so_far.clone()
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = playMoveWasSearched))]
    pub fn play_move_was_searched(&self) -> bool {
        self.root_result.play_move_was_searched
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = lastCompletedIterationValue))]
    pub fn last_completed_iteration_value(&self) -> Option<i32> {
        self.root_result.last_completed_iteration_value
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = completedIterationDepth))]
    pub fn completed_iteration_depth(&self) -> u32 {
        u32::from(self.root_result.completed_iteration_depth)
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = completedRootMovesInInterruptedIteration))]
    pub fn completed_root_moves_in_interrupted_iteration(&self) -> u32 {
        self.root_result
            .completed_root_moves_in_interrupted_iteration
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = partialRootState))]
    pub fn partial_root_state(&self) -> bool {
        self.root_result.partial_root_state
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = interruptionReason))]
    pub fn interruption_reason(&self) -> String {
        self.root_result.interruption_reason.as_str().to_string()
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = emergencyFallbackUsed))]
    pub fn emergency_fallback_used(&self) -> bool {
        self.root_result.emergency_fallback_used
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = missingMove))]
    pub fn missing_move(&self) -> bool {
        self.root_result.missing_move
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = elapsedMs))]
    pub fn elapsed_ms(&self) -> f64 {
        self.elapsed_ms
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn states(&self) -> f64 {
        self.states as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn nps(&self) -> f64 {
        self.nps
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttProbes))]
    pub fn tt_probes(&self) -> f64 {
        self.tt_stats.tt_probes as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttHits))]
    pub fn tt_hits(&self) -> f64 {
        self.tt_stats.tt_hits as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttCutoffs))]
    pub fn tt_cutoffs(&self) -> f64 {
        self.tt_stats.tt_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttStores))]
    pub fn tt_stores(&self) -> f64 {
        self.tt_stats.tt_stores as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttCollisions))]
    pub fn tt_collisions(&self) -> f64 {
        self.tt_stats.tt_collisions as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttHashfull))]
    pub fn tt_hashfull(&self) -> f64 {
        self.tt_stats.tt_hashfull as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = betaCutoffs))]
    pub fn beta_cutoffs(&self) -> f64 {
        self.ordering_stats.beta_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = firstMoveCutoffs))]
    pub fn first_move_cutoffs(&self) -> f64 {
        self.ordering_stats.first_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = hashMoveTries))]
    pub fn hash_move_tries(&self) -> f64 {
        self.ordering_stats.hash_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = hashMoveCutoffs))]
    pub fn hash_move_cutoffs(&self) -> f64 {
        self.ordering_stats.hash_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = killerMoveTries))]
    pub fn killer_move_tries(&self) -> f64 {
        self.ordering_stats.killer_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = killerMoveCutoffs))]
    pub fn killer_move_cutoffs(&self) -> f64 {
        self.ordering_stats.killer_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = historyMoveTries))]
    pub fn history_move_tries(&self) -> f64 {
        self.ordering_stats.history_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = historyMoveCutoffs))]
    pub fn history_move_cutoffs(&self) -> f64 {
        self.ordering_stats.history_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn qnodes(&self) -> f64 {
        self.qsearch_stats.qnodes as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchMaxPly))]
    pub fn qsearch_max_ply(&self) -> u32 {
        u32::from(self.qsearch_stats.qsearch_max_ply)
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchCapHits))]
    pub fn qsearch_cap_hits(&self) -> f64 {
        self.qsearch_stats.qsearch_cap_hits as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchCheckMoveTries))]
    pub fn qsearch_check_move_tries(&self) -> f64 {
        self.qsearch_stats.qsearch_check_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchDeltaPrunes))]
    pub fn qsearch_delta_prunes(&self) -> f64 {
        self.qsearch_stats.qsearch_delta_prunes as f64
    }
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub struct IterativeSearchResult {
    best_move: Option<String>,
    root_result: SearchRootResult,
    completed_depth: u8,
    timed_out: bool,
    elapsed_ms: f64,
    states: u64,
    nps: f64,
    tt_stats: SearchTtStats,
    ordering_stats: SearchOrderingStats,
    qsearch_stats: SearchQsearchStats,
    iterations: Vec<IterativeIterationSummary>,
    dfpn: Option<DfpnSummary>,
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
impl IterativeSearchResult {
    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = bestMove))]
    pub fn best_move(&self) -> Option<String> {
        self.best_move.clone()
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = playMoveBestSoFar))]
    pub fn play_move_best_so_far(&self) -> Option<String> {
        self.root_result.play_move_best_so_far.clone()
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = playMoveWasSearched))]
    pub fn play_move_was_searched(&self) -> bool {
        self.root_result.play_move_was_searched
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = lastCompletedIterationValue))]
    pub fn last_completed_iteration_value(&self) -> Option<i32> {
        self.root_result.last_completed_iteration_value
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = completedRootMovesInInterruptedIteration))]
    pub fn completed_root_moves_in_interrupted_iteration(&self) -> u32 {
        self.root_result
            .completed_root_moves_in_interrupted_iteration
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = partialRootState))]
    pub fn partial_root_state(&self) -> bool {
        self.root_result.partial_root_state
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = interruptionReason))]
    pub fn interruption_reason(&self) -> String {
        self.root_result.interruption_reason.as_str().to_string()
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = emergencyFallbackUsed))]
    pub fn emergency_fallback_used(&self) -> bool {
        self.root_result.emergency_fallback_used
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = missingMove))]
    pub fn missing_move(&self) -> bool {
        self.root_result.missing_move
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = completedDepth))]
    pub fn completed_depth(&self) -> u32 {
        u32::from(self.completed_depth)
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = completedIterationDepth))]
    pub fn completed_iteration_depth(&self) -> u32 {
        u32::from(self.root_result.completed_iteration_depth)
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = timedOut))]
    pub fn timed_out(&self) -> bool {
        self.timed_out
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = elapsedMs))]
    pub fn elapsed_ms(&self) -> f64 {
        self.elapsed_ms
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn states(&self) -> f64 {
        self.states as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn nps(&self) -> f64 {
        self.nps
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttProbes))]
    pub fn tt_probes(&self) -> f64 {
        self.tt_stats.tt_probes as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttHits))]
    pub fn tt_hits(&self) -> f64 {
        self.tt_stats.tt_hits as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttCutoffs))]
    pub fn tt_cutoffs(&self) -> f64 {
        self.tt_stats.tt_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttStores))]
    pub fn tt_stores(&self) -> f64 {
        self.tt_stats.tt_stores as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttCollisions))]
    pub fn tt_collisions(&self) -> f64 {
        self.tt_stats.tt_collisions as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttHashfull))]
    pub fn tt_hashfull(&self) -> f64 {
        self.tt_stats.tt_hashfull as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = betaCutoffs))]
    pub fn beta_cutoffs(&self) -> f64 {
        self.ordering_stats.beta_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = firstMoveCutoffs))]
    pub fn first_move_cutoffs(&self) -> f64 {
        self.ordering_stats.first_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = hashMoveTries))]
    pub fn hash_move_tries(&self) -> f64 {
        self.ordering_stats.hash_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = hashMoveCutoffs))]
    pub fn hash_move_cutoffs(&self) -> f64 {
        self.ordering_stats.hash_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = killerMoveTries))]
    pub fn killer_move_tries(&self) -> f64 {
        self.ordering_stats.killer_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = killerMoveCutoffs))]
    pub fn killer_move_cutoffs(&self) -> f64 {
        self.ordering_stats.killer_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = historyMoveTries))]
    pub fn history_move_tries(&self) -> f64 {
        self.ordering_stats.history_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = historyMoveCutoffs))]
    pub fn history_move_cutoffs(&self) -> f64 {
        self.ordering_stats.history_move_cutoffs as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn qnodes(&self) -> f64 {
        self.qsearch_stats.qnodes as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchMaxPly))]
    pub fn qsearch_max_ply(&self) -> u32 {
        u32::from(self.qsearch_stats.qsearch_max_ply)
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchCapHits))]
    pub fn qsearch_cap_hits(&self) -> f64 {
        self.qsearch_stats.qsearch_cap_hits as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchCheckMoveTries))]
    pub fn qsearch_check_move_tries(&self) -> f64 {
        self.qsearch_stats.qsearch_check_move_tries as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = qsearchDeltaPrunes))]
    pub fn qsearch_delta_prunes(&self) -> f64 {
        self.qsearch_stats.qsearch_delta_prunes as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn iterations(&self) -> js_sys::Array {
        let array = js_sys::Array::new();
        for iteration in &self.iterations {
            array.push(&iterative_iteration_to_js_value(iteration));
        }
        array
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn dfpn(&self) -> JsValue {
        self.dfpn
            .as_ref()
            .map(dfpn_summary_to_js_value)
            .unwrap_or(JsValue::undefined())
    }
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub struct PerftResult {
    elapsed_ms: f64,
    nodes: u64,
    nps: f64,
}

fn set_js_property(target: &js_sys::Object, key: &str, value: JsValue) {
    js_sys::Reflect::set(target.as_ref(), &JsValue::from_str(key), &value)
        .expect("setting JS property should succeed");
}

fn option_string_to_js_value(value: &Option<String>) -> JsValue {
    value
        .as_ref()
        .map(|value| JsValue::from_str(value))
        .unwrap_or(JsValue::NULL)
}

fn iterative_iteration_to_js_value(iteration: &IterativeIterationSummary) -> JsValue {
    let object = js_sys::Object::new();
    set_js_property(
        &object,
        "depth",
        JsValue::from_f64(f64::from(iteration.depth)),
    );
    set_js_property(
        &object,
        "bestMove",
        option_string_to_js_value(&iteration.best_move),
    );
    set_js_property(
        &object,
        "elapsedMs",
        JsValue::from_f64(iteration.elapsed_ms),
    );
    set_js_property(
        &object,
        "states",
        JsValue::from_f64(iteration.states as f64),
    );
    set_js_property(&object, "nps", JsValue::from_f64(iteration.nps));
    set_js_property(
        &object,
        "ttProbes",
        JsValue::from_f64(iteration.tt_stats.tt_probes as f64),
    );
    set_js_property(
        &object,
        "ttHits",
        JsValue::from_f64(iteration.tt_stats.tt_hits as f64),
    );
    set_js_property(
        &object,
        "ttCutoffs",
        JsValue::from_f64(iteration.tt_stats.tt_cutoffs as f64),
    );
    set_js_property(
        &object,
        "ttStores",
        JsValue::from_f64(iteration.tt_stats.tt_stores as f64),
    );
    set_js_property(
        &object,
        "ttCollisions",
        JsValue::from_f64(iteration.tt_stats.tt_collisions as f64),
    );
    set_js_property(
        &object,
        "ttHashfull",
        JsValue::from_f64(iteration.tt_stats.tt_hashfull as f64),
    );
    set_js_property(
        &object,
        "betaCutoffs",
        JsValue::from_f64(iteration.ordering_stats.beta_cutoffs as f64),
    );
    set_js_property(
        &object,
        "firstMoveCutoffs",
        JsValue::from_f64(iteration.ordering_stats.first_move_cutoffs as f64),
    );
    set_js_property(
        &object,
        "hashMoveTries",
        JsValue::from_f64(iteration.ordering_stats.hash_move_tries as f64),
    );
    set_js_property(
        &object,
        "hashMoveCutoffs",
        JsValue::from_f64(iteration.ordering_stats.hash_move_cutoffs as f64),
    );
    set_js_property(
        &object,
        "killerMoveTries",
        JsValue::from_f64(iteration.ordering_stats.killer_move_tries as f64),
    );
    set_js_property(
        &object,
        "killerMoveCutoffs",
        JsValue::from_f64(iteration.ordering_stats.killer_move_cutoffs as f64),
    );
    set_js_property(
        &object,
        "historyMoveTries",
        JsValue::from_f64(iteration.ordering_stats.history_move_tries as f64),
    );
    set_js_property(
        &object,
        "historyMoveCutoffs",
        JsValue::from_f64(iteration.ordering_stats.history_move_cutoffs as f64),
    );
    set_js_property(
        &object,
        "qnodes",
        JsValue::from_f64(iteration.qsearch_stats.qnodes as f64),
    );
    set_js_property(
        &object,
        "qsearchMaxPly",
        JsValue::from_f64(f64::from(iteration.qsearch_stats.qsearch_max_ply)),
    );
    set_js_property(
        &object,
        "qsearchCapHits",
        JsValue::from_f64(iteration.qsearch_stats.qsearch_cap_hits as f64),
    );
    set_js_property(
        &object,
        "qsearchCheckMoveTries",
        JsValue::from_f64(iteration.qsearch_stats.qsearch_check_move_tries as f64),
    );
    set_js_property(
        &object,
        "qsearchDeltaPrunes",
        JsValue::from_f64(iteration.qsearch_stats.qsearch_delta_prunes as f64),
    );
    object.into()
}

fn dfpn_summary_to_js_value(summary: &DfpnSummary) -> JsValue {
    let object = js_sys::Object::new();
    set_js_property(&object, "status", JsValue::from_str(&summary.status));
    set_js_property(&object, "selected", JsValue::from_bool(summary.selected));
    set_js_property(
        &object,
        "bestMove",
        option_string_to_js_value(&summary.best_move),
    );
    set_js_property(&object, "elapsedMs", JsValue::from_f64(summary.elapsed_ms));
    set_js_property(&object, "nodes", JsValue::from_f64(summary.nodes as f64));
    set_js_property(&object, "ttHits", JsValue::from_f64(summary.tt_hits as f64));
    set_js_property(
        &object,
        "ttStores",
        JsValue::from_f64(summary.tt_stores as f64),
    );
    set_js_property(
        &object,
        "ttCollisions",
        JsValue::from_f64(summary.tt_collisions as f64),
    );
    set_js_property(
        &object,
        "repetitionHits",
        JsValue::from_f64(summary.repetition_hits as f64),
    );
    set_js_property(&object, "completed", JsValue::from_bool(summary.completed));
    set_js_property(
        &object,
        "interrupted",
        JsValue::from_bool(summary.interrupted),
    );
    set_js_property(
        &object,
        "interruptionReason",
        summary
            .interruption_reason
            .as_deref()
            .map_or(JsValue::NULL, JsValue::from_str),
    );
    set_js_property(
        &object,
        "reservedAlphaBetaMs",
        JsValue::from_f64(f64::from(summary.reserved_alpha_beta_ms)),
    );
    object.into()
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
impl PerftResult {
    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = elapsedMs))]
    pub fn elapsed_ms(&self) -> f64 {
        self.elapsed_ms
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn nodes(&self) -> f64 {
        self.nodes as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn nps(&self) -> f64 {
        self.nps
    }
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub struct DfpnResult {
    status: String,
    pv: Vec<String>,
    elapsed_ms: f64,
    nodes: u64,
    tt_hits: u64,
    tt_stores: u64,
    tt_collisions: u64,
    repetition_hits: u64,
    completed: bool,
    interruption_reason: Option<String>,
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
impl DfpnResult {
    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn status(&self) -> String {
        self.status.clone()
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn pv(&self) -> js_sys::Array {
        let array = js_sys::Array::new();
        for mv in &self.pv {
            array.push(&JsValue::from_str(mv));
        }
        array
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = elapsedMs))]
    pub fn elapsed_ms(&self) -> f64 {
        self.elapsed_ms
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn nodes(&self) -> f64 {
        self.nodes as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttHits))]
    pub fn tt_hits(&self) -> f64 {
        self.tt_hits as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttStores))]
    pub fn tt_stores(&self) -> f64 {
        self.tt_stores as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = ttCollisions))]
    pub fn tt_collisions(&self) -> f64 {
        self.tt_collisions as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = repetitionHits))]
    pub fn repetition_hits(&self) -> f64 {
        self.repetition_hits as f64
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter))]
    pub fn completed(&self) -> bool {
        self.completed
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(getter, js_name = interruptionReason))]
    pub fn interruption_reason(&self) -> Option<String> {
        self.interruption_reason.clone()
    }
}

fn elapsed_ms_since(started_at: Instant) -> f64 {
    started_at.elapsed().as_secs_f64() * 1_000.0
}

fn current_evaluation_strategy() -> EvaluationStrategy {
    evaluation_slot().read().unwrap().clone()
}

fn best_move_impl(sfen: &str, depth: u8) -> Result<Option<String>, String> {
    Ok(search_impl(sfen, depth)?.best_move)
}

fn load_nnue_impl(bytes: &[u8]) -> Result<String, String> {
    let model =
        NnueModel::from_bytes(bytes).map_err(|err| format!("failed to load NNUE: {err}"))?;
    let description = model.description().to_string();
    let mut tt = search_tt_slot().write().unwrap();
    *evaluation_slot().write().unwrap() = EvaluationStrategy::Nnue {
        model: Arc::new(model),
        mode: SearchEvalMode::Incremental,
    };
    tt.clear();
    Ok(description)
}

/// Native loader counterpart of the wasm-bindgen API. Parsing precedes mutation.
#[doc(hidden)]
pub fn load_sfnn_impl(nn: &[u8], progress: &[u8], arch: &str) -> Result<String, String> {
    let model = SfnnModel::from_bytes(nn, progress, arch).map_err(|e| e.to_string())?;
    let mut tt = search_tt_slot().write().unwrap();
    *evaluation_slot().write().unwrap() = EvaluationStrategy::Sfnn {
        model: Arc::new(model),
        mode: SearchEvalMode::Incremental,
    };
    tt.clear();
    Ok(arch.to_string())
}

fn search_impl(sfen: &str, depth: u8) -> Result<SearchSummary, String> {
    search_impl_with_strategy(sfen, depth, current_evaluation_strategy())
}

fn search_impl_with_strategy(
    sfen: &str,
    depth: u8,
    evaluation: EvaluationStrategy,
) -> Result<SearchSummary, String> {
    let board = Board::from_sfen(sfen).map_err(|err| format!("failed to parse SFEN: {err}"))?;
    search_board_with_strategy(&board, depth.max(1), evaluation, None)
        .map_err(|_| "search timed out unexpectedly".to_string())
}

fn search_board_with_strategy(
    board: &Board,
    depth: u8,
    evaluation: EvaluationStrategy,
    deadline: Option<Instant>,
) -> Result<SearchSummary, SearchInterrupted> {
    let mut tt = search_tt_slot().write().unwrap();
    tt.clear();
    search_board_with_strategy_and_tt(board, depth, evaluation, deadline, &mut tt)
}

fn search_board_with_strategy_and_tt(
    board: &Board,
    depth: u8,
    evaluation: EvaluationStrategy,
    deadline: Option<Instant>,
    tt: &mut TranspositionTable,
) -> Result<SearchSummary, SearchInterrupted> {
    let mut ordering = SearchOrdering::default();
    search_board_with_strategy_tt_and_ordering(
        board,
        depth,
        evaluation,
        deadline,
        tt,
        &mut ordering,
    )
}

fn search_board_with_strategy_and_tt_and_history(
    board: &Board,
    history: &PositionHistory,
    depth: u8,
    evaluation: EvaluationStrategy,
    control: SearchControl<'_>,
    tt: &mut TranspositionTable,
) -> SearchExecutionSummary {
    let mut ordering = SearchOrdering::default();
    search_board_with_strategy_tt_ordering_qsearch_limits_node_budget_and_history(
        board,
        history,
        depth,
        evaluation,
        control,
        tt,
        &mut ordering,
        qsearch_limits(),
        None,
        false,
        None,
        0,
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn search_board_with_strategy_and_workspace(
    board: &Board,
    depth: u8,
    evaluation: EvaluationStrategy,
    workspace: &mut SearchWorkspace,
) -> Result<SearchSummary, SearchInterrupted> {
    workspace.tt.clear();
    workspace.ordering = SearchOrdering::default();
    search_board_with_strategy_tt_and_ordering(
        board,
        depth,
        evaluation,
        None,
        &mut workspace.tt,
        &mut workspace.ordering,
    )
}

fn search_board_with_strategy_tt_and_ordering(
    board: &Board,
    depth: u8,
    evaluation: EvaluationStrategy,
    deadline: Option<Instant>,
    tt: &mut TranspositionTable,
    ordering: &mut SearchOrdering,
) -> Result<SearchSummary, SearchInterrupted> {
    search_board_with_strategy_tt_ordering_and_qsearch_limits(
        board,
        depth,
        evaluation,
        deadline,
        tt,
        ordering,
        qsearch_limits(),
    )
}

fn search_board_with_strategy_tt_ordering_and_qsearch_limits(
    board: &Board,
    depth: u8,
    evaluation: EvaluationStrategy,
    deadline: Option<Instant>,
    tt: &mut TranspositionTable,
    ordering: &mut SearchOrdering,
    qsearch_limits: QsearchLimits,
) -> Result<SearchSummary, SearchInterrupted> {
    search_board_with_strategy_tt_ordering_qsearch_limits_and_node_budget(
        board,
        depth,
        evaluation,
        deadline,
        tt,
        ordering,
        qsearch_limits,
        None,
        false,
        None,
        0,
    )
    .into_completed()
}

struct SearchExecutionSummary {
    summary: SearchSummary,
    iteration_completed: bool,
    completed_root_moves: u32,
    interruption_reason: SearchInterruptionReason,
    partial_play_move: Option<String>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    training_trace: Option<SearchTrainingTrace>,
}

impl SearchExecutionSummary {
    fn into_completed(self) -> Result<SearchSummary, SearchInterrupted> {
        if self.iteration_completed {
            Ok(self.summary)
        } else {
            Err(SearchInterrupted::Stopped(self.interruption_reason))
        }
    }
}

fn legal_root_seed(board: &Board) -> Option<String> {
    let mut seed = None;
    board.generate_moves(|moves| {
        seed = moves.into_iter().next().map(|mv| mv.to_string());
        seed.is_some()
    });
    seed
}

fn root_result(
    play_move_best_so_far: Option<String>,
    play_move_was_searched: bool,
    last_completed_iteration_value: Option<i32>,
    completed_iteration_depth: u8,
    completed_root_moves_in_interrupted_iteration: u32,
    interruption_reason: SearchInterruptionReason,
    emergency_fallback_used: bool,
) -> SearchRootResult {
    SearchRootResult {
        missing_move: play_move_best_so_far.is_none(),
        play_move_best_so_far,
        play_move_was_searched,
        last_completed_iteration_value,
        completed_iteration_depth,
        completed_root_moves_in_interrupted_iteration,
        partial_root_state: completed_root_moves_in_interrupted_iteration > 0
            && interruption_reason != SearchInterruptionReason::None,
        interruption_reason,
        emergency_fallback_used,
    }
}

#[allow(clippy::too_many_arguments)]
fn search_board_with_strategy_tt_ordering_qsearch_limits_and_node_budget(
    board: &Board,
    depth: u8,
    evaluation: EvaluationStrategy,
    deadline: Option<Instant>,
    tt: &mut TranspositionTable,
    ordering: &mut SearchOrdering,
    qsearch_limits: QsearchLimits,
    node_budget: Option<Arc<SharedNodeBudget>>,
    collect_training_trace: bool,
    forced_interruption: Option<ForcedInterruption>,
    artificial_eval_delay_micros: u64,
) -> SearchExecutionSummary {
    let history = PositionHistory::new(board.clone());
    search_board_with_strategy_tt_ordering_qsearch_limits_node_budget_and_history(
        board,
        &history,
        depth,
        evaluation,
        SearchControl::with_deadline(deadline),
        tt,
        ordering,
        qsearch_limits,
        node_budget,
        collect_training_trace,
        forced_interruption,
        artificial_eval_delay_micros,
    )
}

#[allow(clippy::too_many_arguments)]
fn search_board_with_strategy_tt_ordering_qsearch_limits_node_budget_and_history(
    board: &Board,
    history: &PositionHistory,
    depth: u8,
    evaluation: EvaluationStrategy,
    control: SearchControl<'_>,
    tt: &mut TranspositionTable,
    ordering: &mut SearchOrdering,
    qsearch_limits: QsearchLimits,
    node_budget: Option<Arc<SharedNodeBudget>>,
    collect_training_trace: bool,
    forced_interruption: Option<ForcedInterruption>,
    artificial_eval_delay_micros: u64,
) -> SearchExecutionSummary {
    assert!(
        history.matches_current(board),
        "search history/root mismatch"
    );
    let started_at = Instant::now();
    tt.new_search();
    let root_state = match &evaluation {
        EvaluationStrategy::Nnue {
            model,
            mode: SearchEvalMode::Incremental,
        } if has_both_kings(board) => Some(EvaluationState::Nnue(
            model.build_position_state_full(board),
        )),
        EvaluationStrategy::Sfnn {
            model,
            mode: SearchEvalMode::Incremental,
        } if has_both_kings(board) => Some(EvaluationState::Sfnn(
            model.build_position_state_full(board),
        )),
        _ => None,
    };
    let mut ctx = SearchContext {
        states: 0,
        evaluation,
        control,
        tt,
        tt_stats: SearchTtStats::default(),
        ordering,
        ordering_stats: SearchOrderingStats::default(),
        qsearch_stats: SearchQsearchStats::default(),
        qsearch_limits,
        qsearch_soft_cap_reached: false,
        in_trial: false,
        #[cfg(test)]
        disable_pvs: false,
        #[cfg(test)]
        disable_lmr: false,
        node_budget,
        training_trace: collect_training_trace.then(TrainingTraceCollector::default),
        forced_interruption,
        root_child_index: 0,
        artificial_eval_delay_micros,
        history: history.clone(),
        pruning: search_pruning(),
        static_evals: Vec::new(),
        null_plies: Vec::new(),
        tried_quiets: Vec::new(),
    };
    let emergency_move = (ctx.history.adjudication() == HistoryAdjudication::Ongoing)
        .then(|| legal_root_seed(board))
        .flatten();
    let mut progress = RootProgress::default();
    let search_status =
        search_best_move(board, depth, &mut ctx, root_state.as_ref(), &mut progress);
    let (iteration_completed, interruption_reason) = match search_status {
        Ok(()) => (true, SearchInterruptionReason::None),
        Err(interrupted) => (false, interrupted.reason()),
    };
    let completed_best_score = iteration_completed.then_some(progress.best_score).flatten();
    let partial_play_move = progress.best_move.map(|mv| mv.to_string());
    let play_move = partial_play_move.clone().or_else(|| emergency_move.clone());
    let play_move_was_searched = progress.completed_moves > 0;
    let emergency_fallback_used = play_move.is_some() && !play_move_was_searched;
    let execution_root_result = root_result(
        play_move,
        play_move_was_searched,
        completed_best_score,
        u8::from(iteration_completed) * depth,
        if iteration_completed {
            0
        } else {
            progress.completed_moves
        },
        interruption_reason,
        emergency_fallback_used,
    );
    let elapsed_ms = elapsed_ms_since(started_at).max(0.0);
    let nps = if elapsed_ms > 0.0 {
        ctx.states as f64 / (elapsed_ms / 1_000.0)
    } else {
        0.0
    };

    ctx.tt_stats.tt_hashfull = ctx.tt.hashfull(0);

    let training_trace = iteration_completed
        .then(|| progress.training_trace)
        .flatten();
    SearchExecutionSummary {
        summary: SearchSummary {
            best_move: execution_root_result.play_move_best_so_far.clone(),
            best_score: completed_best_score,
            root_result: execution_root_result,
            elapsed_ms,
            states: ctx.states,
            nps,
            tt_stats: ctx.tt_stats,
            ordering_stats: ctx.ordering_stats,
            qsearch_stats: ctx.qsearch_stats,
        },
        iteration_completed,
        completed_root_moves: progress.completed_moves,
        interruption_reason,
        partial_play_move,
        training_trace,
    }
}

fn search_board_with_node_budget_in_tt(
    board: &Board,
    max_nodes: u64,
    max_depth: u8,
    evaluation: EvaluationStrategy,
    tt: &mut TranspositionTable,
    ordering: &mut SearchOrdering,
    collect_training_trace: bool,
    iteration_stop_factor: Option<u32>,
) -> Result<(NodeBudgetSearchSummary, Option<SearchTrainingTrace>), String> {
    let history = PositionHistory::new(board.clone());
    search_board_with_node_budget_in_tt_and_history(
        board,
        &history,
        max_nodes,
        max_depth,
        evaluation,
        SearchControl::default(),
        tt,
        ordering,
        collect_training_trace,
        iteration_stop_factor,
    )
}

#[allow(clippy::too_many_arguments)]
fn search_board_with_node_budget_in_tt_and_history(
    board: &Board,
    history: &PositionHistory,
    max_nodes: u64,
    max_depth: u8,
    evaluation: EvaluationStrategy,
    control: SearchControl<'_>,
    tt: &mut TranspositionTable,
    ordering: &mut SearchOrdering,
    collect_training_trace: bool,
    iteration_stop_factor: Option<u32>,
) -> Result<(NodeBudgetSearchSummary, Option<SearchTrainingTrace>), String> {
    if max_nodes == 0 {
        return Err("node budget must be at least 1".to_string());
    }
    if max_depth == 0 {
        return Err("node-budget depth cap must be at least 1".to_string());
    }

    tt.clear();
    *ordering = SearchOrdering::default();
    let started_at = Instant::now();
    let budget = Arc::new(SharedNodeBudget::new(max_nodes));
    let mut best_move = None;
    let mut best_score = None;
    let mut completed_depth = 0;
    let mut training_trace = None;
    let mut ordering_stats = SearchOrderingStats::default();
    let mut qsearch_stats = SearchQsearchStats::default();
    let mut interruption_reason = SearchInterruptionReason::None;
    let mut completed_root_moves = 0;
    let mut partial_play_move = None;

    // A root position with no legal move is a completed rules-defined terminal
    // result.  Previously the iterative root loop returned no score and the
    // caller could mistake it for a depth-zero/incomplete search.  Keep the
    // same side-to-move mate orientation used by the recursive search below
    // the root, while consuming no artificial search nodes.
    if matches!(
        board.status(),
        GameStatus::Won | GameStatus::WonBySideToMove
    ) {
        let terminal = no_legal_moves_terminal_score(board, 0);
        let node_root_result = root_result(
            None,
            false,
            Some(terminal),
            1,
            0,
            SearchInterruptionReason::None,
            false,
        );
        return Ok((
            NodeBudgetSearchSummary {
                best_move: None,
                best_score: Some(terminal),
                root_result: node_root_result,
                completed_depth: 1,
                exhausted: false,
                elapsed_ms: elapsed_ms_since(started_at).max(0.0),
                node_limit: max_nodes,
                alpha_beta_nodes: 0,
                qsearch_nodes: 0,
                total_nodes: 0,
                cap_hits: 0,
                incomplete_iterations: 0,
                ordering_stats,
                qsearch_stats,
            },
            None,
        ));
    }

    // Nodes used after the previous completed iteration and that iteration's cost.
    let (mut used_after_completed, mut last_iteration_nodes) = (0u64, 0u64);
    for depth in 1..=max_depth {
        if let Err(err) = control.check() {
            interruption_reason = err.reason();
            break;
        }
        if budget.counts().2 == max_nodes {
            interruption_reason = SearchInterruptionReason::NodeBudget;
            break;
        }
        if let Some(factor) = iteration_stop_factor {
            let projected = u128::from(used_after_completed)
                + u128::from(last_iteration_nodes) * u128::from(factor);
            if completed_depth > 0 && projected > u128::from(max_nodes) {
                break;
            }
        }
        let execution =
            search_board_with_strategy_tt_ordering_qsearch_limits_node_budget_and_history(
                board,
                history,
                depth,
                evaluation.clone(),
                control,
                tt,
                ordering,
                node_budget_qsearch_limits(max_nodes, depth),
                Some(Arc::clone(&budget)),
                collect_training_trace,
                None,
                0,
            );
        ordering_stats.add_iteration(execution.summary.ordering_stats);
        qsearch_stats.add_iteration(execution.summary.qsearch_stats);
        if execution.iteration_completed {
            best_move = execution.summary.best_move;
            best_score = execution.summary.best_score;
            completed_depth = depth;
            training_trace = execution.training_trace;
            let used = budget.counts().2;
            last_iteration_nodes = used - used_after_completed;
            used_after_completed = used;
        } else {
            interruption_reason = execution.interruption_reason;
            completed_root_moves = execution.completed_root_moves;
            partial_play_move = execution.partial_play_move;
            break;
        }
    }

    if interruption_reason == SearchInterruptionReason::Cancelled && best_move.is_some() {
        partial_play_move = None;
    }
    let (alpha_beta_nodes, qsearch_nodes, total_nodes, cap_hits) = budget.counts();
    debug_assert_eq!(qsearch_nodes, qsearch_stats.qnodes);
    let (play_move, play_move_was_searched) =
        select_root_move(partial_play_move, best_move.clone(), || {
            (history.adjudication() == HistoryAdjudication::Ongoing)
                .then(|| legal_root_seed(board))
                .flatten()
        });
    let emergency_fallback_used = play_move.is_some() && !play_move_was_searched;
    let node_root_result = root_result(
        play_move.clone(),
        play_move_was_searched,
        best_score,
        completed_depth,
        completed_root_moves,
        interruption_reason,
        emergency_fallback_used,
    );
    Ok((
        NodeBudgetSearchSummary {
            best_move: play_move,
            best_score,
            root_result: node_root_result,
            completed_depth,
            exhausted: total_nodes == max_nodes,
            elapsed_ms: elapsed_ms_since(started_at).max(0.0),
            node_limit: max_nodes,
            alpha_beta_nodes,
            qsearch_nodes,
            total_nodes,
            cap_hits,
            incomplete_iterations: u8::from(interruption_reason != SearchInterruptionReason::None),
            ordering_stats,
            qsearch_stats,
        },
        training_trace,
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn search_board_with_node_budget_in_workspace(
    board: &Board,
    max_nodes: u64,
    max_depth: u8,
    evaluation: EvaluationStrategy,
    workspace: &mut SearchWorkspace,
    collect_training_trace: bool,
) -> Result<(NodeBudgetSearchSummary, Option<SearchTrainingTrace>), String> {
    search_board_with_node_budget_in_tt(
        board,
        max_nodes,
        max_depth,
        evaluation,
        &mut workspace.tt,
        &mut workspace.ordering,
        collect_training_trace,
        workspace.iteration_stop_factor,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UsiSearchBudget {
    Depth(u8),
    Movetime { max_depth: u8, millis: u32 },
    Nodes(u64),
}

pub struct UsiSession {
    engine_name: String,
    board: Board,
    history: PositionHistory,
    evaluation: EvaluationStrategy,
    movetime_max_depth: u8,
    tt: TranspositionTable,
}

impl Default for UsiSession {
    fn default() -> Self {
        Self::new(ENGINE_NAME, 64)
    }
}

fn usi_dfpn_fields(summary: Option<&DfpnSummary>) -> String {
    let Some(summary) = summary else {
        return "dfpnSelected 0 dfpnNodes 0 dfpnStatus none dfpnBestMove null".to_string();
    };
    format!(
        "dfpnSelected {} dfpnNodes {} dfpnStatus {} dfpnBestMove {}",
        u8::from(summary.selected),
        summary.nodes,
        summary.status,
        summary.best_move.as_deref().unwrap_or("null")
    )
}

fn usi_info_line(
    depth: u8,
    elapsed_ms: f64,
    nodes: u64,
    nps: f64,
    hashfull: u32,
    qsearch_stats: SearchQsearchStats,
) -> String {
    format!(
        "info depth {} time {:.0} nodes {} nps {:.0} hashfull {} qnodes {} qsearchMaxPly {} qsearchCapHits {} qsearchCheckMoveTries {} qsearchDeltaPrunes {}",
        depth,
        elapsed_ms.max(0.0),
        nodes,
        nps.max(0.0),
        hashfull,
        qsearch_stats.qnodes,
        qsearch_stats.qsearch_max_ply,
        qsearch_stats.qsearch_cap_hits,
        qsearch_stats.qsearch_check_move_tries,
        qsearch_stats.qsearch_delta_prunes,
    )
}

fn usi_trial_fields(stats: SearchOrderingStats) -> String {
    if cfg!(feature = "search-pvs") {
        format!(
            " pvsProbes {} pvsResearches {} lmrReductions {} lmrResearches {}",
            stats.pvs_probes, stats.pvs_researches, stats.lmr_reductions, stats.lmr_researches,
        )
    } else {
        String::new()
    }
}

fn usi_root_result_fields(result: &SearchRootResult) -> String {
    format!(
        "rootResultSchema {} playMoveWasSearched {} lastCompletedIterationValue {} completedIterationDepth {} completedRootMovesInInterruptedIteration {} partialRootState {} interruptionReason {} emergencyFallbackUsed {} missingMove {}",
        SEARCH_ROOT_RESULT_SCHEMA,
        u8::from(result.play_move_was_searched),
        result
            .last_completed_iteration_value
            .map_or_else(|| "null".to_string(), |value| value.to_string()),
        result.completed_iteration_depth,
        result.completed_root_moves_in_interrupted_iteration,
        u8::from(result.partial_root_state),
        result.interruption_reason.as_str(),
        u8::from(result.emergency_fallback_used),
        u8::from(result.missing_move),
    )
}

impl UsiSession {
    pub fn new(engine_name: impl Into<String>, movetime_max_depth: u8) -> Self {
        let board = Board::from_sfen(haitaka::SFEN_STARTPOS).expect("startpos should parse");
        Self {
            engine_name: engine_name.into(),
            history: PositionHistory::new(board.clone()),
            board,
            evaluation: EvaluationStrategy::Handcrafted,
            movetime_max_depth: movetime_max_depth.max(1),
            tt: TranspositionTable::default(),
        }
    }

    pub fn load_nnue(&mut self, bytes: &[u8]) -> Result<String, String> {
        self.load_nnue_with_multiplier(bytes, 1)
    }

    pub fn load_nnue_with_multiplier(
        &mut self,
        bytes: &[u8],
        multiplier: i32,
    ) -> Result<String, String> {
        let model =
            NnueModel::from_bytes(bytes).map_err(|err| format!("failed to load NNUE: {err}"))?;
        let model = model.with_evaluation_multiplier(multiplier)?;
        let description = model.description().to_string();
        self.evaluation = EvaluationStrategy::Nnue {
            model: Arc::new(model),
            mode: SearchEvalMode::Incremental,
        };
        self.tt.clear();
        Ok(description)
    }

    pub fn load_sfnn(&mut self, nn: &[u8], progress: &[u8], arch: &str) -> Result<String, String> {
        let model = SfnnModel::from_bytes(nn, progress, arch).map_err(|e| e.to_string())?;
        self.evaluation = EvaluationStrategy::Sfnn {
            model: Arc::new(model),
            mode: SearchEvalMode::Incremental,
        };
        self.tt.clear();
        Ok(arch.to_string())
    }

    pub fn handle_line(&mut self, line: &str) -> Vec<String> {
        let command = line.trim();
        if command.is_empty() {
            return Vec::new();
        }

        match command {
            "usi" => vec![
                format!("id name {}", self.engine_name),
                format!(
                    "option name Hash type spin default {} min {} max {}",
                    tt::DEFAULT_HASH_MB,
                    tt::MIN_HASH_MB,
                    tt::MAX_HASH_MB
                ),
                #[cfg(feature = "tesushogi")]
                "option name MoveLimit type combo default 49 var 49 var 99 var 149".to_string(),
                "usiok".to_string(),
            ],
            "isready" => {
                self.tt.clear();
                vec!["readyok".to_string()]
            }
            "usinewgame" => {
                self.tt.clear();
                Vec::new()
            }
            "quit" => Vec::new(),
            command if command.starts_with("setoption ") => match self.apply_setoption(command) {
                Ok(()) => Vec::new(),
                Err(err) => vec![format!("info string invalid setoption command: {err}")],
            },
            command if command.starts_with("position ") => {
                if let Err(err) = self.apply_position(command) {
                    vec![format!("info string invalid position command: {err}")]
                } else {
                    Vec::new()
                }
            }
            command if command.starts_with("go") => {
                match parse_usi_go(command, self.movetime_max_depth) {
                    Ok(budget) => self.search_outputs_for_budget(budget, SearchControl::default()),
                    Err(err) => vec![format!("info string invalid go command: {err}")],
                }
            }
            other => vec![format!("info string unsupported command: {other}")],
        }
    }

    pub fn board_sfen(&self) -> String {
        self.board.to_string()
    }

    fn apply_position(&mut self, command: &str) -> Result<(), String> {
        #[cfg(feature = "tesushogi")]
        let move_limit = self.board.move_limit();
        #[cfg(not(feature = "tesushogi"))]
        let move_limit = 49;
        let (board, history) = parse_usi_position_with_limit(command, move_limit)?;
        self.board = board;
        self.history = history;
        Ok(())
    }

    fn apply_setoption(&mut self, command: &str) -> Result<(), String> {
        let rest = command
            .strip_prefix("setoption ")
            .ok_or_else(|| "expected setoption command".to_string())?;
        let tokens = rest.split_whitespace().collect::<Vec<_>>();
        if tokens.len() < 4 || tokens[0] != "name" {
            return Err("expected setoption name Hash value N".to_string());
        }

        let value_index = tokens
            .iter()
            .position(|token| *token == "value")
            .ok_or_else(|| "missing value".to_string())?;
        if value_index <= 1 {
            return Err("missing option name".to_string());
        }

        let name = tokens[1..value_index].join(" ");
        #[cfg(feature = "tesushogi")]
        if name == "MoveLimit" {
            if tokens.len() != value_index + 2 {
                return Err("expected a single MoveLimit value".to_string());
            }
            let limit = tokens[value_index + 1]
                .parse::<u16>()
                .map_err(|_| "invalid MoveLimit value".to_string())?;
            self.board.set_move_limit(limit).map_err(str::to_string)?;
            // Repetition is disabled in this ruleset. Search only needs the
            // current board, whose move number retains the elapsed plies.
            self.history = PositionHistory::new(self.board.clone());
            self.tt.clear();
            return Ok(());
        }
        if name == "Pruning" {
            let spec = tokens[value_index + 1..].join(",");
            set_search_pruning(SearchPruning::parse(&spec)?);
            return Ok(());
        }
        if name != "Hash" {
            return Err(format!("unsupported option {name}"));
        }

        let value = tokens
            .get(value_index + 1)
            .ok_or_else(|| "missing Hash value".to_string())?
            .parse::<u32>()
            .map_err(|_| "invalid Hash value".to_string())?;
        let size = tt::validate_hash_size_mb(value)?;
        self.tt.resize(size);
        Ok(())
    }

    /// Return a terminal notification without starting a search or changing history.
    /// Side-to-move variant wins include `winner black` or `winner white` in
    /// the gameover line; `bestmove resign` remains a terminal sentinel.
    pub fn terminal_notifications(&self) -> Vec<String> {
        if self.board.is_rule_draw() {
            return vec![
                format!(
                    "info string gameover only-kings-draw rules {}",
                    haitaka::HISTORY_RULES_VERSION
                ),
                "bestmove resign".to_string(),
            ];
        }
        let history_result = self.history.adjudication();
        if history_result != HistoryAdjudication::Ongoing {
            return vec![
                format!(
                    "info string gameover {} rules {}",
                    history_result.as_str(),
                    haitaka::HISTORY_RULES_VERSION
                ),
                "bestmove resign".to_string(),
            ];
        }
        let status = self.board.status();
        if status != haitaka::GameStatus::Ongoing {
            // `resign` is the terminal bestmove sentinel. Reversed variant
            // outcomes must name the winner instead of implying a loss for us.
            let winner = if status == haitaka::GameStatus::WonBySideToMove {
                match self.board.winner().expect("a terminal win has a winner") {
                    Color::Black => " winner black",
                    Color::White => " winner white",
                }
            } else {
                ""
            };
            return vec![
                format!(
                    "info string gameover no-legal-move{winner} rules {}",
                    haitaka::HISTORY_RULES_VERSION
                ),
                "bestmove resign".to_string(),
            ];
        }

        Vec::new()
    }

    fn search_outputs_for_budget(
        &mut self,
        budget: UsiSearchBudget,
        mut control: SearchControl<'_>,
    ) -> Vec<String> {
        let terminal = self.terminal_notifications();
        if !terminal.is_empty() {
            return terminal;
        }

        match budget {
            UsiSearchBudget::Depth(depth) => {
                let summary = search_board_with_strategy_and_tt_and_history(
                    &self.board,
                    &self.history,
                    depth,
                    self.evaluation_strategy(),
                    control,
                    &mut self.tt,
                )
                .summary;
                let best_move = summary
                    .best_move
                    .clone()
                    .unwrap_or_else(|| "resign".to_string());
                Ok(vec![
                    format!(
                        "{}{} {}",
                        usi_info_line(
                            summary.root_result.completed_iteration_depth,
                            summary.elapsed_ms,
                            summary.states,
                            summary.nps,
                            summary.tt_stats.tt_hashfull,
                            summary.qsearch_stats,
                        ),
                        usi_trial_fields(summary.ordering_stats),
                        usi_root_result_fields(&summary.root_result),
                    ),
                    format!("bestmove {best_move}"),
                ])
            }
            UsiSearchBudget::Movetime { max_depth, millis } => {
                if millis > 0 {
                    control.deadline =
                        Some(Instant::now() + std::time::Duration::from_millis(u64::from(millis)));
                }
                search_board_iterative_deepening_with_history(
                    &self.board,
                    &self.history,
                    max_depth,
                    millis,
                    self.evaluation_strategy(),
                    control,
                    &mut self.tt,
                )
                .map(|summary| {
                    let best_move = summary
                        .best_move
                        .clone()
                        .unwrap_or_else(|| "resign".to_string());
                    let mut lines = Vec::new();
                    let pruning = search_pruning();
                    let stats = take_prune_stats();
                    if pruning != SearchPruning::default() {
                        lines.push(format!("info string pruning {pruning} {stats:?}"));
                    }
                    lines.extend([
                        format!(
                            "{}{} {} {}",
                            usi_info_line(
                                summary.completed_depth,
                                summary.elapsed_ms,
                                summary.states,
                                summary.nps,
                                summary.tt_stats.tt_hashfull,
                                summary.qsearch_stats,
                            ),
                            usi_trial_fields(summary.ordering_stats),
                            usi_root_result_fields(&summary.root_result),
                            usi_dfpn_fields(summary.dfpn.as_ref()),
                        ),
                        format!("bestmove {best_move}"),
                    ]);
                    lines
                })
            }
            UsiSearchBudget::Nodes(nodes) => Ok(self.search_outputs_for_nodes(nodes, control)),
        }
        .unwrap_or_else(|err| {
            vec![
                format!("info string search contract failure: {err}"),
                "bestmove resign".to_string(),
            ]
        })
    }

    fn search_outputs_for_nodes(&mut self, nodes: u64, control: SearchControl<'_>) -> Vec<String> {
        let evaluation = self.evaluation_strategy();
        let mut ordering = SearchOrdering::default();
        let result = search_board_with_node_budget_in_tt_and_history(
            &self.board,
            &self.history,
            nodes,
            SEARCH_NODE_BUDGET_MAX_DEPTH,
            evaluation,
            control,
            &mut self.tt,
            &mut ordering,
            false,
            None,
        );
        let Ok((summary, _)) = result else {
            return vec![
                "info string node-budget search failed".to_string(),
                "bestmove resign".to_string(),
            ];
        };

        let best_move = summary
            .best_move
            .clone()
            .unwrap_or_else(|| "resign".to_string());
        let elapsed_ms = summary.elapsed_ms.max(0.0);
        let elapsed_seconds = elapsed_ms / 1_000.0;
        let nps = if elapsed_seconds > 0.0 {
            summary.alpha_beta_nodes as f64 / elapsed_seconds
        } else {
            0.0
        };
        let qnps = if elapsed_seconds > 0.0 {
            summary.qsearch_nodes as f64 / elapsed_seconds
        } else {
            0.0
        };
        vec![
            format!(
                "info depth {} time {:.0} nodes {} nps {:.0} qnodes {} qnps {:.0} \
                 requestedBudgetNodes {} consumedBudgetNodes {} alphaBetaNodes {} \
                 completedDepth {} incompleteIterations {} nodeBudgetCapHits {} \
                 qsearchMaxPly {} qsearchCapHits {} qsearchCheckMoveTries {} \
                 qsearchDeltaPrunes {} fallback {} nodeCountingVersion {}{} {}",
                summary.completed_depth,
                elapsed_ms,
                summary.alpha_beta_nodes,
                nps,
                summary.qsearch_nodes,
                qnps,
                summary.node_limit,
                summary.total_nodes,
                summary.alpha_beta_nodes,
                summary.completed_depth,
                summary.incomplete_iterations,
                summary.cap_hits,
                summary.qsearch_stats.qsearch_max_ply,
                summary.qsearch_stats.qsearch_cap_hits,
                summary.qsearch_stats.qsearch_check_move_tries,
                summary.qsearch_stats.qsearch_delta_prunes,
                u8::from(summary.root_result.emergency_fallback_used),
                SEARCH_NODE_COUNTING_VERSION,
                usi_trial_fields(summary.ordering_stats),
                usi_root_result_fields(&summary.root_result),
            )
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
            format!("bestmove {best_move}"),
        ]
    }

    fn evaluation_strategy(&self) -> EvaluationStrategy {
        self.evaluation.clone()
    }
}

fn parse_usi_position_with_limit(
    command: &str,
    _move_limit: u16,
) -> Result<(Board, PositionHistory), String> {
    let rest = command
        .strip_prefix("position ")
        .ok_or_else(|| "expected position command".to_string())?;
    let tokens = rest.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() {
        return Err("missing position body".to_string());
    }

    let mut index;
    let mut board = match tokens[0] {
        "startpos" => {
            index = 1;
            Board::from_sfen(haitaka::SFEN_STARTPOS).expect("startpos should parse")
        }
        "sfen" => {
            index = 1;
            let sfen_start = index;
            while index < tokens.len() && tokens[index] != "moves" {
                index += 1;
            }
            if sfen_start == index {
                return Err("missing SFEN after position sfen".to_string());
            }
            Board::from_sfen(&tokens[sfen_start..index].join(" "))
                .map_err(|err| format!("failed to parse SFEN: {err}"))?
        }
        other => return Err(format!("unsupported position source {other}")),
    };

    #[cfg(feature = "tesushogi")]
    board.set_move_limit(_move_limit).map_err(str::to_string)?;
    let mut history = PositionHistory::new(board.clone());
    if index < tokens.len() {
        if tokens[index] != "moves" {
            return Err(format!("unexpected token {}", tokens[index]));
        }
        index += 1;
        for move_text in &tokens[index..] {
            let mv = Move::from_str(move_text)
                .map_err(|err| format!("invalid move {move_text}: {err}"))?;
            board
                .try_play(mv)
                .map_err(|_| format!("illegal move {move_text}"))?;
            history.push(board.clone());
        }
    }

    Ok((board, history))
}

fn parse_usi_go(command: &str, movetime_max_depth: u8) -> Result<UsiSearchBudget, String> {
    let rest = command
        .strip_prefix("go")
        .ok_or_else(|| "expected go command".to_string())?;
    let tokens = rest.split_whitespace().collect::<Vec<_>>();
    let mut index = 0;
    let mut depth = None;
    let mut movetime = None;
    let mut nodes = None;

    while index < tokens.len() {
        match tokens[index] {
            "depth" => {
                index += 1;
                let value = tokens
                    .get(index)
                    .ok_or_else(|| "missing depth value".to_string())?;
                depth = Some(
                    value
                        .parse::<u8>()
                        .map_err(|_| format!("invalid depth {value}"))?,
                );
            }
            "movetime" => {
                index += 1;
                let value = tokens
                    .get(index)
                    .ok_or_else(|| "missing movetime value".to_string())?;
                movetime = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("invalid movetime {value}"))?,
                );
            }
            "nodes" => {
                index += 1;
                let value = tokens
                    .get(index)
                    .ok_or_else(|| "missing nodes value".to_string())?;
                let parsed = value
                    .parse::<u64>()
                    .map_err(|_| format!("invalid nodes {value}"))?;
                if parsed == 0 {
                    return Err("nodes value must be greater than 0".to_string());
                }
                nodes = Some(parsed);
            }
            _ => {}
        }
        index += 1;
    }

    if nodes.is_some() && (depth.is_some() || movetime.is_some()) {
        return Err("go nodes N is mutually exclusive with depth and movetime".to_string());
    }
    if let Some(nodes) = nodes {
        return Ok(UsiSearchBudget::Nodes(nodes));
    }

    if let Some(millis) = movetime {
        return Ok(UsiSearchBudget::Movetime {
            max_depth: depth.unwrap_or(movetime_max_depth).max(1),
            millis,
        });
    }
    if let Some(depth) = depth {
        return Ok(UsiSearchBudget::Depth(depth.max(1)));
    }
    Err(
        "only go depth N, go movetime N, go movetime N depth D, and go nodes N are supported"
            .to_string(),
    )
}

fn root_dfpn_options(timeout_ms: u32) -> DfpnOptions {
    let max_time_ms = if timeout_ms == 0 {
        None
    } else {
        Some(u64::from((timeout_ms / 4).min(25).max(1)))
    };

    DfpnOptions {
        max_nodes: Some(10_000),
        max_time_ms,
        tt_megabytes: 4,
        max_pv_moves: 64,
    }
}

fn dfpn_budget_allows(timeout_ms: u32) -> bool {
    SelectedRule::ALLOW_DFPN && !cfg!(feature = "tesushogi") && (timeout_ms == 0 || timeout_ms >= 4)
}

fn dfpn_reserved_alpha_beta_ms(timeout_ms: u32) -> u32 {
    timeout_ms.saturating_sub((timeout_ms / 4).min(25))
}

fn to_dfpn_summary(core: CoreDfpnResult, reserved_alpha_beta_ms: u32) -> DfpnSummary {
    let best_move = core.pv.first().map(ToString::to_string);
    let selected = core.status == DfpnStatus::Mate && best_move.is_some();
    DfpnSummary {
        status: core.status.as_str().to_string(),
        selected,
        best_move,
        elapsed_ms: core.stats.elapsed_ms,
        nodes: core.stats.nodes,
        tt_hits: core.stats.tt_hits,
        tt_stores: core.stats.tt_stores,
        tt_collisions: core.stats.tt_collisions,
        repetition_hits: core.stats.repetition_hits,
        completed: core.completed,
        interrupted: core.interruption_reason.is_some(),
        interruption_reason: core
            .interruption_reason
            .map(|reason| reason.as_str().to_string()),
        reserved_alpha_beta_ms,
    }
}

fn has_checking_move(board: &Board) -> bool {
    board.generate_checks(|_| true)
}

fn strict_parse_error(err: impl std::fmt::Display) -> String {
    format!("failed to parse SFEN: {err}")
}

fn search_iterative_deepening_with_strategy(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    evaluation: EvaluationStrategy,
    config: IterativeSearchConfig,
) -> Result<IterativeSearchSummary, String> {
    let deadline = if timeout_ms == 0 {
        None
    } else {
        Some(Instant::now() + std::time::Duration::from_millis(u64::from(timeout_ms)))
    };
    search_iterative_deepening_with_strategy_and_deadline(
        sfen, max_depth, timeout_ms, evaluation, config, deadline,
    )
}

fn search_iterative_deepening_with_strategy_and_deadline(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    evaluation: EvaluationStrategy,
    config: IterativeSearchConfig,
    deadline: Option<Instant>,
) -> Result<IterativeSearchSummary, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Native callers such as `haitaka_cli self-play` search concurrently.
        // A shared write-locked TT serializes those searches after their
        // deadlines have already started, causing queued searches to time out
        // before completing even depth one. Give each native search its own TT;
        // the wasm build remains single-threaded and keeps reusing its slot.
        let mut tt = TranspositionTable::default();
        return search_iterative_deepening_with_strategy_and_deadline_and_tt(
            sfen, max_depth, timeout_ms, evaluation, config, deadline, &mut tt,
        );
    }

    #[cfg(target_arch = "wasm32")]
    let mut tt = search_tt_slot().write().unwrap();
    #[cfg(target_arch = "wasm32")]
    {
        tt.clear();
        search_iterative_deepening_with_strategy_and_deadline_and_tt(
            sfen, max_depth, timeout_ms, evaluation, config, deadline, &mut tt,
        )
    }
}

fn search_iterative_deepening_with_strategy_and_deadline_and_tt(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    evaluation: EvaluationStrategy,
    config: IterativeSearchConfig,
    deadline: Option<Instant>,
    tt: &mut TranspositionTable,
) -> Result<IterativeSearchSummary, String> {
    let max_depth = max_depth.max(1);
    let started_at = Instant::now();
    let mut dfpn = None;

    let board = match Board::from_sfen(sfen) {
        Ok(board) => board,
        Err(strict_err) => {
            if config.run_dfpn && dfpn_budget_allows(timeout_ms) {
                let options = root_dfpn_options(timeout_ms);
                let root_dfpn = dfpn_impl(
                    sfen,
                    options.max_nodes,
                    options.max_time_ms,
                    options.tt_megabytes,
                    options.max_pv_moves,
                )?;
                let dfpn_summary =
                    to_dfpn_summary(root_dfpn, dfpn_reserved_alpha_beta_ms(timeout_ms));
                if dfpn_summary.selected {
                    let elapsed_ms = elapsed_ms_since(started_at).max(0.0);
                    let best_move = dfpn_summary.best_move.clone();
                    let root_result = root_result(
                        best_move.clone(),
                        best_move.is_some(),
                        None,
                        0,
                        0,
                        SearchInterruptionReason::None,
                        false,
                    );
                    return Ok(IterativeSearchSummary {
                        best_move,
                        best_score: None,
                        root_result,
                        completed_depth: 0,
                        timed_out: false,
                        elapsed_ms,
                        states: 0,
                        nps: 0.0,
                        tt_stats: SearchTtStats::default(),
                        ordering_stats: SearchOrderingStats::default(),
                        qsearch_stats: SearchQsearchStats::default(),
                        iterations: Vec::new(),
                        dfpn: Some(dfpn_summary),
                    });
                }
            }
            return Err(strict_parse_error(strict_err));
        }
    };

    if config.run_dfpn && dfpn_budget_allows(timeout_ms) && has_checking_move(&board) {
        let dfpn_summary = to_dfpn_summary(
            board.dfpn(&root_dfpn_options(timeout_ms)),
            dfpn_reserved_alpha_beta_ms(timeout_ms),
        );
        if dfpn_summary.selected {
            let elapsed_ms = elapsed_ms_since(started_at).max(0.0);
            let best_move = dfpn_summary.best_move.clone();
            let root_result = root_result(
                best_move.clone(),
                best_move.is_some(),
                None,
                0,
                0,
                SearchInterruptionReason::None,
                false,
            );
            return Ok(IterativeSearchSummary {
                best_move,
                best_score: None,
                root_result,
                completed_depth: 0,
                timed_out: false,
                elapsed_ms,
                states: 0,
                nps: 0.0,
                tt_stats: SearchTtStats::default(),
                ordering_stats: SearchOrderingStats::default(),
                qsearch_stats: SearchQsearchStats::default(),
                iterations: Vec::new(),
                dfpn: Some(dfpn_summary),
            });
        }
        dfpn = Some(dfpn_summary);
    }

    search_board_iterative_deepening_with_strategy_and_deadline_and_tt(
        &board, max_depth, evaluation, deadline, tt, started_at, dfpn, None, None, 0,
    )
}

fn search_board_iterative_deepening_with_strategy_and_deadline_and_tt(
    board: &Board,
    max_depth: u8,
    evaluation: EvaluationStrategy,
    deadline: Option<Instant>,
    tt: &mut TranspositionTable,
    started_at: Instant,
    dfpn: Option<DfpnSummary>,
    forced_interruption: Option<ForcedInterruption>,
    force_between_depth: Option<u8>,
    artificial_eval_delay_micros: u64,
) -> Result<IterativeSearchSummary, String> {
    let history = PositionHistory::new(board.clone());
    search_board_iterative_deepening_with_strategy_deadline_tt_and_history(
        board,
        &history,
        max_depth,
        evaluation,
        SearchControl::with_deadline(deadline),
        tt,
        started_at,
        dfpn,
        forced_interruption,
        force_between_depth,
        artificial_eval_delay_micros,
    )
}

fn search_board_iterative_deepening_with_history(
    board: &Board,
    history: &PositionHistory,
    max_depth: u8,
    timeout_ms: u32,
    evaluation: EvaluationStrategy,
    control: SearchControl<'_>,
    tt: &mut TranspositionTable,
) -> Result<IterativeSearchSummary, String> {
    let started_at = Instant::now();
    let mut dfpn = None;
    if control.check().is_ok()
        && history.adjudication() == HistoryAdjudication::Ongoing
        && dfpn_budget_allows(timeout_ms)
        && has_checking_move(board)
    {
        let core = board
            .dfpn_with_history_and_stop(&root_dfpn_options(timeout_ms), history, control.stop)
            .map_err(str::to_string)?;
        let summary = to_dfpn_summary(core, dfpn_reserved_alpha_beta_ms(timeout_ms));
        if summary.selected {
            let best_move = summary.best_move.clone();
            return Ok(IterativeSearchSummary {
                best_move: best_move.clone(),
                best_score: None,
                root_result: root_result(
                    best_move.clone(),
                    best_move.is_some(),
                    None,
                    0,
                    0,
                    SearchInterruptionReason::None,
                    false,
                ),
                completed_depth: 0,
                timed_out: false,
                elapsed_ms: elapsed_ms_since(started_at).max(0.0),
                states: 0,
                nps: 0.0,
                tt_stats: SearchTtStats::default(),
                ordering_stats: SearchOrderingStats::default(),
                qsearch_stats: SearchQsearchStats::default(),
                iterations: Vec::new(),
                dfpn: Some(summary),
            });
        }
        dfpn = Some(summary);
    }

    search_board_iterative_deepening_with_strategy_deadline_tt_and_history(
        board,
        history,
        max_depth.max(1),
        evaluation,
        control,
        tt,
        started_at,
        dfpn,
        None,
        None,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn search_board_iterative_deepening_with_strategy_deadline_tt_and_history(
    board: &Board,
    history: &PositionHistory,
    max_depth: u8,
    evaluation: EvaluationStrategy,
    control: SearchControl<'_>,
    tt: &mut TranspositionTable,
    started_at: Instant,
    dfpn: Option<DfpnSummary>,
    forced_interruption: Option<ForcedInterruption>,
    force_between_depth: Option<u8>,
    artificial_eval_delay_micros: u64,
) -> Result<IterativeSearchSummary, String> {
    let mut iterations = Vec::with_capacity(max_depth as usize);
    let mut completed_depth = 0;
    let mut total_states = 0;
    let mut tt_stats = SearchTtStats::default();
    let mut ordering_stats = SearchOrderingStats::default();
    let mut qsearch_stats = SearchQsearchStats::default();
    let keep_history = search_pruning().keephist;
    let mut ordering = if keep_history {
        take_kept_ordering()
    } else {
        SearchOrdering::default()
    };
    let mut latest_best_move = None;
    let mut latest_best_score = None;
    let mut timed_out = false;
    let mut interruption_reason = SearchInterruptionReason::None;
    let mut completed_root_moves = 0;
    let mut partial_play_move = None;

    for depth in 1..=max_depth {
        if let Err(err) = control.check() {
            let reason = err.reason();
            timed_out = reason == SearchInterruptionReason::Deadline;
            interruption_reason = reason;
            break;
        }

        let execution =
            search_board_with_strategy_tt_ordering_qsearch_limits_node_budget_and_history(
                board,
                history,
                depth,
                evaluation.clone(),
                control,
                tt,
                &mut ordering,
                deadline_qsearch_limits(depth),
                None,
                false,
                forced_interruption,
                artificial_eval_delay_micros,
            );
        let summary = execution.summary;
        total_states += summary.states;
        tt_stats.add_iteration(summary.tt_stats);
        ordering_stats.add_iteration(summary.ordering_stats);
        qsearch_stats.add_iteration(summary.qsearch_stats);
        if execution.iteration_completed {
            if let Some(observe) = control.on_iteration {
                observe(depth, &summary);
            }
            completed_depth = depth;
            latest_best_move = summary.best_move.clone();
            latest_best_score = summary.best_score;
            iterations.push(IterativeIterationSummary {
                depth,
                best_move: summary.best_move,
                elapsed_ms: summary.elapsed_ms,
                states: summary.states,
                nps: summary.nps,
                tt_stats: summary.tt_stats,
                ordering_stats: summary.ordering_stats,
                qsearch_stats: summary.qsearch_stats,
            });
            if force_between_depth == Some(depth) {
                interruption_reason = SearchInterruptionReason::ForcedBetweenIterations;
                break;
            }
        } else {
            timed_out = execution.interruption_reason == SearchInterruptionReason::Deadline;
            interruption_reason = execution.interruption_reason;
            completed_root_moves = execution.completed_root_moves;
            partial_play_move = execution.partial_play_move;
            break;
        }
    }

    if keep_history {
        keep_ordering(ordering);
    }
    let elapsed_ms = elapsed_ms_since(started_at).max(0.0);
    let nps = if elapsed_ms > 0.0 {
        total_states as f64 / (elapsed_ms / 1_000.0)
    } else {
        0.0
    };

    if interruption_reason == SearchInterruptionReason::Cancelled && latest_best_move.is_some() {
        partial_play_move = None;
    }
    let (play_move, play_move_was_searched) =
        select_root_move(partial_play_move, latest_best_move.clone(), || {
            (history.adjudication() == HistoryAdjudication::Ongoing)
                .then(|| legal_root_seed(board))
                .flatten()
        });
    let emergency_fallback_used = play_move.is_some() && !play_move_was_searched;
    let iterative_root_result = root_result(
        play_move.clone(),
        play_move_was_searched,
        latest_best_score,
        completed_depth,
        completed_root_moves,
        interruption_reason,
        emergency_fallback_used,
    );

    Ok(IterativeSearchSummary {
        best_move: play_move,
        best_score: latest_best_score,
        root_result: iterative_root_result,
        completed_depth,
        timed_out,
        elapsed_ms,
        states: total_states,
        nps,
        tt_stats,
        ordering_stats,
        qsearch_stats,
        iterations,
        dfpn,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn search_board_iterative_deepening_with_strategy(
    board: &Board,
    max_depth: u8,
    timeout_ms: u32,
    evaluation: EvaluationStrategy,
) -> Result<IterativeSearchSummary, String> {
    let started_at = Instant::now();
    let deadline = (timeout_ms != 0)
        .then(|| started_at + std::time::Duration::from_millis(u64::from(timeout_ms)));
    let mut tt = TranspositionTable::default();
    search_board_iterative_deepening_with_strategy_and_deadline_and_tt(
        board,
        max_depth.max(1),
        evaluation,
        deadline,
        &mut tt,
        started_at,
        None,
        None,
        None,
        0,
    )
}

#[doc(hidden)]
pub fn search_iterative_deepening_impl(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
) -> Result<IterativeSearchSummary, String> {
    search_iterative_deepening_with_strategy(
        sfen,
        max_depth,
        timeout_ms,
        current_evaluation_strategy(),
        IterativeSearchConfig::default(),
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_iterative_deepening_impl_with_dfpn_mode(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    run_dfpn: bool,
) -> Result<IterativeSearchSummary, String> {
    search_iterative_deepening_with_strategy(
        sfen,
        max_depth,
        timeout_ms,
        current_evaluation_strategy(),
        IterativeSearchConfig { run_dfpn },
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_iterative_deepening_impl(
    board: &Board,
    max_depth: u8,
    timeout_ms: u32,
) -> Result<IterativeSearchSummary, String> {
    search_board_iterative_deepening_with_strategy(
        board,
        max_depth,
        timeout_ms,
        EvaluationStrategy::Handcrafted,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_iterative_deepening_impl_with_history(
    board: &Board,
    history: &PositionHistory,
    max_depth: u8,
    timeout_ms: u32,
) -> Result<IterativeSearchSummary, String> {
    let started_at = Instant::now();
    let deadline = (timeout_ms != 0)
        .then(|| started_at + std::time::Duration::from_millis(u64::from(timeout_ms)));
    let mut tt = TranspositionTable::default();
    search_board_iterative_deepening_with_history(
        board,
        history,
        max_depth,
        timeout_ms,
        EvaluationStrategy::Handcrafted,
        SearchControl::with_deadline(deadline),
        &mut tt,
    )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn search_iterative_deepening_impl_with_deadline(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    deadline: Instant,
) -> Result<IterativeSearchSummary, String> {
    search_iterative_deepening_with_strategy_and_deadline(
        sfen,
        max_depth,
        timeout_ms,
        current_evaluation_strategy(),
        IterativeSearchConfig::default(),
        Some(deadline),
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_impl_with_eval_mode(
    sfen: &str,
    depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
) -> Result<SearchSummary, String> {
    search_impl_with_strategy(sfen, depth, EvaluationStrategy::Nnue { model, mode })
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_iterative_deepening_impl_with_eval_mode(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
) -> Result<IterativeSearchSummary, String> {
    search_iterative_deepening_impl_with_eval_mode_and_dfpn_mode(
        sfen, max_depth, timeout_ms, model, mode, true,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_iterative_deepening_impl_with_eval_mode_and_dfpn_mode(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
    run_dfpn: bool,
) -> Result<IterativeSearchSummary, String> {
    search_iterative_deepening_with_strategy(
        sfen,
        max_depth,
        timeout_ms,
        EvaluationStrategy::Nnue { model, mode },
        IterativeSearchConfig { run_dfpn },
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_iterative_deepening_impl_with_eval_mode(
    board: &Board,
    max_depth: u8,
    timeout_ms: u32,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
) -> Result<IterativeSearchSummary, String> {
    search_board_iterative_deepening_with_strategy(
        board,
        max_depth,
        timeout_ms,
        EvaluationStrategy::Nnue { model, mode },
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_iterative_deepening_impl_with_eval_mode_and_history(
    board: &Board,
    history: &PositionHistory,
    max_depth: u8,
    timeout_ms: u32,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
) -> Result<IterativeSearchSummary, String> {
    let started_at = Instant::now();
    let deadline = (timeout_ms != 0)
        .then(|| started_at + std::time::Duration::from_millis(u64::from(timeout_ms)));
    let mut tt = TranspositionTable::default();
    search_board_iterative_deepening_with_history(
        board,
        history,
        max_depth,
        timeout_ms,
        EvaluationStrategy::Nnue { model, mode },
        SearchControl::with_deadline(deadline),
        &mut tt,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_with_eval_mode(
    board: &Board,
    depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
) -> Result<SearchSummary, String> {
    search_board_with_strategy(
        board,
        depth.max(1),
        EvaluationStrategy::Nnue { model, mode },
        None,
    )
    .map_err(|_| "search timed out unexpectedly".to_string())
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_with_eval_mode_and_history(
    board: &Board,
    history: &PositionHistory,
    depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
) -> Result<SearchSummary, String> {
    let mut tt = TranspositionTable::default();
    search_board_with_strategy_and_tt_and_history(
        board,
        history,
        depth.max(1),
        EvaluationStrategy::Nnue { model, mode },
        SearchControl::default(),
        &mut tt,
    )
    .into_completed()
    .map_err(|_| "search timed out unexpectedly".to_string())
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_with_eval_mode_in_workspace(
    board: &Board,
    depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
    workspace: &mut SearchWorkspace,
) -> Result<SearchSummary, String> {
    search_board_with_strategy_and_workspace(
        board,
        depth.max(1),
        EvaluationStrategy::Nnue { model, mode },
        workspace,
    )
    .map_err(|_| "search timed out unexpectedly".to_string())
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_handcrafted_with_node_budget_in_workspace(
    board: &Board,
    max_nodes: u64,
    max_depth: u8,
    workspace: &mut SearchWorkspace,
) -> Result<NodeBudgetSearchSummary, String> {
    search_board_with_node_budget_in_workspace(
        board,
        max_nodes,
        max_depth,
        EvaluationStrategy::Handcrafted,
        workspace,
        false,
    )
    .map(|(summary, _)| summary)
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_handcrafted_with_node_budget_and_history_in_workspace(
    board: &Board,
    history: &PositionHistory,
    max_nodes: u64,
    max_depth: u8,
    workspace: &mut SearchWorkspace,
) -> Result<NodeBudgetSearchSummary, String> {
    workspace.tt.clear();
    workspace.ordering = SearchOrdering::default();
    search_board_with_node_budget_in_tt_and_history(
        board,
        history,
        max_nodes,
        max_depth,
        EvaluationStrategy::Handcrafted,
        SearchControl::default(),
        &mut workspace.tt,
        &mut workspace.ordering,
        false,
        workspace.iteration_stop_factor,
    )
    .map(|(summary, _)| summary)
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_with_eval_mode_and_node_budget_in_workspace(
    board: &Board,
    max_nodes: u64,
    max_depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
    workspace: &mut SearchWorkspace,
) -> Result<NodeBudgetSearchSummary, String> {
    search_board_with_node_budget_in_workspace(
        board,
        max_nodes,
        max_depth,
        EvaluationStrategy::Nnue { model, mode },
        workspace,
        false,
    )
    .map(|(summary, _)| summary)
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn search_board_impl_with_eval_mode_and_node_budget_and_history_in_workspace(
    board: &Board,
    history: &PositionHistory,
    max_nodes: u64,
    max_depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
    workspace: &mut SearchWorkspace,
) -> Result<NodeBudgetSearchSummary, String> {
    workspace.tt.clear();
    workspace.ordering = SearchOrdering::default();
    search_board_with_node_budget_in_tt_and_history(
        board,
        history,
        max_nodes,
        max_depth,
        EvaluationStrategy::Nnue { model, mode },
        SearchControl::default(),
        &mut workspace.tt,
        &mut workspace.ordering,
        false,
        workspace.iteration_stop_factor,
    )
    .map(|(summary, _)| summary)
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_handcrafted_with_node_budget_and_training_trace_in_workspace(
    board: &Board,
    max_nodes: u64,
    max_depth: u8,
    workspace: &mut SearchWorkspace,
) -> Result<(NodeBudgetSearchSummary, Option<SearchTrainingTrace>), String> {
    search_board_with_node_budget_in_workspace(
        board,
        max_nodes,
        max_depth,
        EvaluationStrategy::Handcrafted,
        workspace,
        true,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_with_eval_mode_and_node_budget_and_training_trace_in_workspace(
    board: &Board,
    max_nodes: u64,
    max_depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
    workspace: &mut SearchWorkspace,
) -> Result<(NodeBudgetSearchSummary, Option<SearchTrainingTrace>), String> {
    search_board_with_node_budget_in_workspace(
        board,
        max_nodes,
        max_depth,
        EvaluationStrategy::Nnue { model, mode },
        workspace,
        true,
    )
}

/// Fixed-node SFNN search, for self-play generation.
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_sfnn_with_node_budget_in_workspace(
    board: &Board,
    max_nodes: u64,
    max_depth: u8,
    model: Arc<SfnnModel>,
    mode: SearchEvalMode,
    workspace: &mut SearchWorkspace,
) -> Result<NodeBudgetSearchSummary, String> {
    search_board_with_node_budget_in_workspace(
        board,
        max_nodes,
        max_depth,
        EvaluationStrategy::Sfnn { model, mode },
        workspace,
        false,
    )
    .map(|(summary, _)| summary)
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_impl_sfnn(
    sfen: &str,
    depth: u8,
    model: Arc<SfnnModel>,
    mode: SearchEvalMode,
) -> Result<SearchSummary, String> {
    search_impl_with_strategy(sfen, depth, EvaluationStrategy::Sfnn { model, mode })
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_iterative_deepening_impl_sfnn(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
    model: Arc<SfnnModel>,
    mode: SearchEvalMode,
    run_dfpn: bool,
) -> Result<IterativeSearchSummary, String> {
    search_iterative_deepening_with_strategy(
        sfen,
        max_depth,
        timeout_ms,
        EvaluationStrategy::Sfnn { model, mode },
        IterativeSearchConfig { run_dfpn },
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_impl_handcrafted(sfen: &str, depth: u8) -> Result<SearchSummary, String> {
    search_impl_with_strategy(sfen, depth, EvaluationStrategy::Handcrafted)
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_handcrafted(board: &Board, depth: u8) -> Result<SearchSummary, String> {
    search_board_with_strategy(board, depth.max(1), EvaluationStrategy::Handcrafted, None)
        .map_err(|_| "search timed out unexpectedly".to_string())
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct R1d1FixtureObservation {
    pub id: &'static str,
    pub root_result: SearchRootResult,
    pub alpha_beta_nodes: u64,
    pub qsearch_stats: SearchQsearchStats,
    pub consumed_nodes: u64,
    pub requested_nodes: Option<u64>,
    pub node_budget_cap_hits: u64,
    pub training_trace_present: bool,
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn r1d1_forced_interruption_observations() -> Result<Vec<R1d1FixtureObservation>, String> {
    const SLOW_EVAL_MICROS: u64 = 25;
    let board = Board::from_sfen(haitaka::SFEN_STARTPOS)
        .map_err(|err| format!("failed to parse startpos: {err}"))?;
    let mut observations = Vec::new();

    for (id, forced) in [
        (
            "before-any-root-child",
            ForcedInterruption::BeforeFirstRootChild,
        ),
        (
            "after-one-root-child",
            ForcedInterruption::AfterRootChild(1),
        ),
        (
            "during-later-root-child",
            ForcedInterruption::DuringRootChild(2),
        ),
        ("inside-qsearch", ForcedInterruption::AfterQnode(1)),
    ] {
        let mut tt = TranspositionTable::default();
        let started_at = Instant::now();
        let summary = search_board_iterative_deepening_with_strategy_and_deadline_and_tt(
            &board,
            1,
            EvaluationStrategy::Handcrafted,
            None,
            &mut tt,
            started_at,
            None,
            Some(forced),
            None,
            SLOW_EVAL_MICROS,
        )?;
        observations.push(R1d1FixtureObservation {
            id,
            root_result: summary.root_result,
            alpha_beta_nodes: summary.states,
            qsearch_stats: summary.qsearch_stats,
            consumed_nodes: summary.states.saturating_add(summary.qsearch_stats.qnodes),
            requested_nodes: None,
            node_budget_cap_hits: 0,
            training_trace_present: false,
        });
    }

    let mut tt = TranspositionTable::default();
    let started_at = Instant::now();
    let between = search_board_iterative_deepening_with_strategy_and_deadline_and_tt(
        &board,
        2,
        EvaluationStrategy::Handcrafted,
        None,
        &mut tt,
        started_at,
        None,
        None,
        Some(1),
        SLOW_EVAL_MICROS,
    )?;
    observations.push(R1d1FixtureObservation {
        id: "between-completed-iterations",
        root_result: between.root_result,
        alpha_beta_nodes: between.states,
        qsearch_stats: between.qsearch_stats,
        consumed_nodes: between.states.saturating_add(between.qsearch_stats.qnodes),
        requested_nodes: None,
        node_budget_cap_hits: 0,
        training_trace_present: false,
    });

    for (id, nodes) in [
        ("node-budget-before-root-child", 1),
        ("node-budget-after-one-root-child", 3),
    ] {
        let mut tt = TranspositionTable::default();
        let mut ordering = SearchOrdering::default();
        let (summary, trace) = search_board_with_node_budget_in_tt(
            &board,
            nodes,
            SEARCH_NODE_BUDGET_MAX_DEPTH,
            EvaluationStrategy::Handcrafted,
            &mut tt,
            &mut ordering,
            true,
            None,
        )?;
        observations.push(R1d1FixtureObservation {
            id,
            root_result: summary.root_result,
            alpha_beta_nodes: summary.alpha_beta_nodes,
            qsearch_stats: summary.qsearch_stats,
            consumed_nodes: summary.total_nodes,
            requested_nodes: Some(summary.node_limit),
            node_budget_cap_hits: summary.cap_hits,
            training_trace_present: trace.is_some(),
        });
    }

    Ok(observations)
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn r1d2_qsearch_handcrafted_with_history(
    board: &Board,
    history: &PositionHistory,
) -> Result<(i32, SearchQsearchStats), String> {
    if !history.matches_current(board) {
        return Err("qsearch history current position does not match root".to_string());
    }
    let mut tt = TranspositionTable::default();
    let mut ordering = SearchOrdering::default();
    let mut ctx = SearchContext {
        states: 0,
        evaluation: EvaluationStrategy::Handcrafted,
        control: SearchControl::default(),
        tt: &mut tt,
        tt_stats: SearchTtStats::default(),
        ordering: &mut ordering,
        ordering_stats: SearchOrderingStats::default(),
        qsearch_stats: SearchQsearchStats::default(),
        qsearch_limits: qsearch_limits(),
        qsearch_soft_cap_reached: false,
        in_trial: false,
        #[cfg(test)]
        disable_pvs: false,
        #[cfg(test)]
        disable_lmr: false,
        node_budget: None,
        training_trace: None,
        forced_interruption: None,
        root_child_index: 0,
        artificial_eval_delay_micros: 0,
        history: history.clone(),
        pruning: search_pruning(),
        static_evals: Vec::new(),
        null_plies: Vec::new(),
        tried_quiets: Vec::new(),
    };
    let score = quiescence(
        board,
        -INF_SCORE,
        INF_SCORE,
        0,
        0,
        qsearch_limits().check_budget,
        &mut ctx,
        None,
    )
    .map_err(|interrupted| interrupted.reason().as_str().to_string())?;
    Ok((score, ctx.qsearch_stats))
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn r1d2_tt_context_probe_counts(
    board: &Board,
    fresh: &PositionHistory,
    contextual: &PositionHistory,
) -> Result<(u64, u64), String> {
    if !fresh.matches_current(board) || !contextual.matches_current(board) {
        return Err("TT history current position does not match root".to_string());
    }
    let mut tt = TranspositionTable::default();
    let mut ordering = SearchOrdering::default();
    let first = search_board_with_strategy_tt_ordering_qsearch_limits_node_budget_and_history(
        board,
        fresh,
        1,
        EvaluationStrategy::Handcrafted,
        SearchControl::default(),
        &mut tt,
        &mut ordering,
        qsearch_limits(),
        None,
        false,
        None,
        0,
    );
    let second = search_board_with_strategy_tt_ordering_qsearch_limits_node_budget_and_history(
        board,
        contextual,
        1,
        EvaluationStrategy::Handcrafted,
        SearchControl::default(),
        &mut tt,
        &mut ordering,
        qsearch_limits(),
        None,
        false,
        None,
        0,
    );
    Ok((
        first.summary.tt_stats.tt_hits,
        second.summary.tt_stats.tt_hits,
    ))
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_handcrafted_in_workspace(
    board: &Board,
    depth: u8,
    workspace: &mut SearchWorkspace,
) -> Result<SearchSummary, String> {
    search_board_with_strategy_and_workspace(
        board,
        depth.max(1),
        EvaluationStrategy::Handcrafted,
        workspace,
    )
    .map_err(|_| "search timed out unexpectedly".to_string())
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_handcrafted_with_history(
    board: &Board,
    history: &PositionHistory,
    depth: u8,
) -> Result<SearchSummary, String> {
    let mut tt = TranspositionTable::default();
    search_board_with_strategy_and_tt_and_history(
        board,
        history,
        depth.max(1),
        EvaluationStrategy::Handcrafted,
        SearchControl::default(),
        &mut tt,
    )
    .into_completed()
    .map_err(|_| "search timed out unexpectedly".to_string())
}

#[cfg(not(target_arch = "wasm32"))]
fn search_board_with_training_trace_in_workspace(
    board: &Board,
    depth: u8,
    evaluation: EvaluationStrategy,
    workspace: &mut SearchWorkspace,
) -> Result<(SearchSummary, Option<SearchTrainingTrace>), String> {
    workspace.tt.clear();
    workspace.ordering = SearchOrdering::default();
    let execution = search_board_with_strategy_tt_ordering_qsearch_limits_and_node_budget(
        board,
        depth.max(1),
        evaluation,
        None,
        &mut workspace.tt,
        &mut workspace.ordering,
        qsearch_limits(),
        None,
        true,
        None,
        0,
    );
    if execution.iteration_completed {
        Ok((execution.summary, execution.training_trace))
    } else {
        Err("search timed out unexpectedly".to_string())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_handcrafted_with_training_trace_in_workspace(
    board: &Board,
    depth: u8,
    workspace: &mut SearchWorkspace,
) -> Result<(SearchSummary, Option<SearchTrainingTrace>), String> {
    search_board_with_training_trace_in_workspace(
        board,
        depth,
        EvaluationStrategy::Handcrafted,
        workspace,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn search_board_impl_with_eval_mode_and_training_trace_in_workspace(
    board: &Board,
    depth: u8,
    model: Arc<NnueModel>,
    mode: SearchEvalMode,
    workspace: &mut SearchWorkspace,
) -> Result<(SearchSummary, Option<SearchTrainingTrace>), String> {
    search_board_with_training_trace_in_workspace(
        board,
        depth,
        EvaluationStrategy::Nnue { model, mode },
        workspace,
    )
}

fn perft_impl(sfen: &str, depth: u8) -> Result<PerftResult, String> {
    let board = Board::from_sfen(sfen).map_err(|err| format!("failed to parse SFEN: {err}"))?;
    let started_at = Instant::now();
    let nodes = perft_bulk(&board, depth);
    let elapsed_ms = elapsed_ms_since(started_at).max(0.0);
    let nps = if elapsed_ms > 0.0 {
        nodes as f64 / (elapsed_ms / 1_000.0)
    } else {
        0.0
    };

    Ok(PerftResult {
        elapsed_ms,
        nodes,
        nps,
    })
}

fn parse_dfpn_board(sfen: &str) -> Result<Board, String> {
    Board::from_sfen(sfen)
        .or_else(|_| Board::tsume(sfen))
        .map_err(|err| format!("failed to parse SFEN: {err}"))
}

#[doc(hidden)]
pub fn dfpn_impl(
    sfen: &str,
    max_nodes: Option<u64>,
    max_time_ms: Option<u64>,
    tt_megabytes: usize,
    max_pv_moves: usize,
) -> Result<CoreDfpnResult, String> {
    if !SelectedRule::ALLOW_DFPN {
        return Err(format!("DFPN_UNSUPPORTED_RULESET: {}", SelectedRule::NAME));
    }
    let board = parse_dfpn_board(sfen)?;
    let options = DfpnOptions {
        max_nodes,
        max_time_ms,
        tt_megabytes,
        max_pv_moves,
    };
    Ok(board.dfpn(&options))
}

fn optional_u64_from_f64(name: &str, value: Option<f64>) -> Result<Option<u64>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 {
        return Err(format!("{name} must be a non-negative integer"));
    }
    Ok(Some(value as u64))
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = best_move))]
pub fn best_move(sfen: &str, depth: u8) -> Result<Option<String>, JsValue> {
    best_move_impl(sfen, depth).map_err(|err| JsValue::from_str(&err))
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = load_nnue))]
pub fn load_nnue(bytes: &[u8]) -> Result<String, JsValue> {
    load_nnue_impl(bytes).map_err(|err| JsValue::from_str(&err))
}

/// Evaluate one position with the currently loaded integer NNUE.
///
/// This deliberately exposes the same full-refresh production evaluator used
/// by search so release-candidate parity can be checked in the actual WASM
/// artifact before any strength games are played.
#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = evaluate_nnue))]
pub fn evaluate_nnue(sfen: &str) -> Result<i32, JsValue> {
    let board = Board::from_sfen(sfen)
        .map_err(|err| JsValue::from_str(&format!("failed to parse SFEN: {err}")))?;
    if !has_both_kings(&board)
        || Color::ALL
            .into_iter()
            .any(|c| board.num_in_hand(c, Piece::King) > 0)
    {
        return Err(JsValue::from_str(
            "terminal King positions are not static NNUE inputs",
        ));
    }
    let EvaluationStrategy::Nnue { model, .. } = current_evaluation_strategy() else {
        return Err(JsValue::from_str("NNUE is not loaded"));
    };
    Ok(model.evaluate_full_refresh(&board))
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = load_sfnn))]
pub fn load_sfnn(nn_bytes: &[u8], progress_bytes: &[u8], arch: &str) -> Result<String, JsValue> {
    load_sfnn_impl(nn_bytes, progress_bytes, arch).map_err(|err| JsValue::from_str(&err))
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = set_hash_size_mb))]
pub fn set_hash_size_mb(size_mb: u32) -> Result<(), JsValue> {
    let size = tt::validate_hash_size_mb(size_mb).map_err(|err| JsValue::from_str(&err))?;
    search_tt_slot().write().unwrap().resize(size);
    Ok(())
}

/// Select the selective search (see `SearchPruning::parse`), e.g. "poskey,lmr".
#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = set_pruning))]
pub fn set_pruning(spec: &str) -> Result<(), JsValue> {
    set_search_pruning(SearchPruning::parse(spec).map_err(|err| JsValue::from_str(&err))?);
    Ok(())
}

/// The current selective search spec.
#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = pruning))]
pub fn pruning_spec() -> String {
    search_pruning().to_string()
}

/// The selective search measured as not harmful for this build's rule;
/// `set_pruning("recommended")` selects it.
#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = recommended_pruning))]
pub fn recommended_pruning() -> String {
    pruning::recommended_spec().to_string()
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = clear_hash))]
pub fn clear_hash() {
    search_tt_slot().write().unwrap().clear();
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub struct UsiEngine {
    session: UsiSession,
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
impl UsiEngine {
    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(constructor))]
    pub fn new() -> Self {
        Self {
            session: UsiSession::default(),
        }
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = load_nnue))]
    pub fn load_nnue(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        self.session
            .load_nnue(bytes)
            .map_err(|err| JsValue::from_str(&err))
    }

    #[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = load_sfnn))]
    pub fn load_sfnn(
        &mut self,
        nn_bytes: &[u8],
        progress_bytes: &[u8],
        arch: &str,
    ) -> Result<String, JsValue> {
        self.session
            .load_sfnn(nn_bytes, progress_bytes, arch)
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Adjudicate the current position without consuming a search budget.
    pub fn terminal_notifications(&self) -> js_sys::Array {
        self.session
            .terminal_notifications()
            .into_iter()
            .map(JsValue::from)
            .collect()
    }

    /// Current normalized SFEN, including rule-specific hand inventory.
    pub fn board_sfen(&self) -> String {
        self.session.board_sfen()
    }

    /// Complete legal move set for the current position, in USI notation.
    pub fn legal_moves(&self) -> js_sys::Array {
        let mut moves = Vec::new();
        self.session.board.generate_moves(|group| {
            moves.extend(group);
            false
        });
        moves
            .into_iter()
            .map(|mv| JsValue::from_str(&mv.to_string()))
            .collect()
    }

    pub fn send(&mut self, line: &str) -> js_sys::Array {
        self.session
            .handle_line(line)
            .into_iter()
            .map(JsValue::from)
            .collect()
    }
}

impl Default for UsiEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub fn search(sfen: &str, depth: u8) -> Result<SearchResult, JsValue> {
    let summary = search_impl(sfen, depth).map_err(|err| JsValue::from_str(&err))?;
    Ok(SearchResult {
        best_move: summary.best_move,
        root_result: summary.root_result,
        elapsed_ms: summary.elapsed_ms,
        states: summary.states,
        nps: summary.nps,
        tt_stats: summary.tt_stats,
        ordering_stats: summary.ordering_stats,
        qsearch_stats: summary.qsearch_stats,
    })
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen(js_name = search_iterative_deepening))]
pub fn search_iterative_deepening(
    sfen: &str,
    max_depth: u8,
    timeout_ms: u32,
) -> Result<IterativeSearchResult, JsValue> {
    let summary = search_iterative_deepening_impl(sfen, max_depth, timeout_ms)
        .map_err(|err| JsValue::from_str(&err))?;
    Ok(IterativeSearchResult {
        best_move: summary.best_move,
        root_result: summary.root_result,
        completed_depth: summary.completed_depth,
        timed_out: summary.timed_out,
        elapsed_ms: summary.elapsed_ms,
        states: summary.states,
        nps: summary.nps,
        tt_stats: summary.tt_stats,
        ordering_stats: summary.ordering_stats,
        qsearch_stats: summary.qsearch_stats,
        iterations: summary.iterations,
        dfpn: summary.dfpn,
    })
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub fn perft(sfen: &str, depth: u8) -> Result<PerftResult, JsValue> {
    perft_impl(sfen, depth).map_err(|err| JsValue::from_str(&err))
}

#[cfg_attr(not(feature = "extended-json"), wasm_bindgen)]
pub fn dfpn(
    sfen: &str,
    max_nodes: Option<f64>,
    max_time_ms: Option<f64>,
    tt_megabytes: Option<u32>,
    max_pv_moves: Option<u32>,
) -> Result<DfpnResult, JsValue> {
    let max_nodes =
        optional_u64_from_f64("max_nodes", max_nodes).map_err(|err| JsValue::from_str(&err))?;
    let max_time_ms =
        optional_u64_from_f64("max_time_ms", max_time_ms).map_err(|err| JsValue::from_str(&err))?;
    let core = dfpn_impl(
        sfen,
        max_nodes,
        max_time_ms,
        tt_megabytes.map(|value| value as usize).unwrap_or(16),
        max_pv_moves.map(|value| value as usize).unwrap_or(256),
    )
    .map_err(|err| JsValue::from_str(&err))?;

    Ok(DfpnResult {
        status: core.status.as_str().to_string(),
        pv: core.pv.iter().map(ToString::to_string).collect(),
        elapsed_ms: core.stats.elapsed_ms,
        nodes: core.stats.nodes,
        tt_hits: core.stats.tt_hits,
        tt_stores: core.stats.tt_stores,
        tt_collisions: core.stats.tt_collisions,
        repetition_hits: core.stats.repetition_hits,
        completed: core.completed,
        interruption_reason: core
            .interruption_reason
            .map(|reason| reason.as_str().to_string()),
    })
}

fn search_best_move(
    board: &Board,
    depth: u8,
    ctx: &mut SearchContext<'_>,
    eval_state: Option<&EvaluationState>,
    progress: &mut RootProgress,
) -> Result<(), SearchInterrupted> {
    ctx.clear_training_trace(0);
    ctx.record_state()?;
    ctx.control.check()?;
    if let Some(terminal) = search_terminal_score(board, 0, ctx) {
        ctx.set_training_leaf(board, 0, terminal, true);
        progress.best_score = Some(terminal);
        return Ok(());
    }
    let key = ctx.tt_key();
    ctx.tt_stats.tt_probes += 1;
    let probe = ctx.tt.probe(key, board.side_to_move());
    let tt_move = probe.data.and_then(|data| data.best_move);
    if probe.found {
        ctx.tt_stats.tt_hits += 1;
    }

    let mut move_picker = MovePicker::new(board, tt_move, &ctx.ordering, 0);
    if move_picker.is_empty() {
        return Ok(());
    }

    let result = search_ordered_moves(
        ctx,
        std::iter::from_fn(|| move_picker.next()),
        (-INF_SCORE, INF_SCORE),
        -INF_SCORE,
        |ctx, picked, node| {
            ctx.root_child_index = node.number;
            if node.number == 1
                && ctx.forced_interruption == Some(ForcedInterruption::BeforeFirstRootChild)
            {
                return Err(SearchInterrupted::Stopped(
                    SearchInterruptionReason::ForcedBeforeRootChild,
                ));
            }
            record_move_try(ctx, picked.source);
            ctx.control.check()?;
            let mv = picked.mv;
            let mut child = board.clone();
            child.play_unchecked(mv);
            let (alpha, beta) = node.window;
            let trial = ctx.pvs_trial(depth, alpha, beta, node.number == 1);
            ctx.history.push(child.clone());
            let score = if let Some(terminal) = search_terminal_score(&child, 1, ctx) {
                ctx.set_training_leaf(&child, 1, terminal, true);
                Ok(Some(-terminal))
            } else {
                let child_state = child_eval_state(ctx, board, &child, eval_state, mv);
                search_main_child(
                    &child,
                    depth.saturating_sub(1),
                    node.window,
                    1,
                    ctx,
                    child_state.as_ref(),
                    trial,
                )
            };
            ctx.history.pop();
            score
        },
        |ctx, _, update| {
            if update.improved {
                ctx.promote_child_training_trace(0);
                progress.training_trace = ctx
                    .training_trace
                    .as_ref()
                    .and_then(TrainingTraceCollector::root);
            }
            progress.completed_moves = update.number;
            progress.best_move = update.best_move.map(|picked| picked.mv);
            progress.best_score = Some(update.best_score);
            if matches!(
                ctx.forced_interruption,
                Some(ForcedInterruption::AfterRootChild(children))
                    if children == progress.completed_moves
            ) {
                return Err(SearchInterrupted::Stopped(
                    SearchInterruptionReason::ForcedAfterRootChild,
                ));
            }
            Ok(())
        },
    )?;

    store_tt_search_result(
        ctx,
        probe,
        key,
        depth,
        0,
        result.score,
        -INF_SCORE,
        INF_SCORE,
        result.best_move.map(|picked| picked.mv),
        0,
        true,
    );

    Ok(())
}

fn negamax(
    board: &Board,
    depth: u8,
    alpha: i32,
    beta: i32,
    ply: i32,
    ctx: &mut SearchContext<'_>,
    eval_state: Option<&EvaluationState>,
) -> Result<i32, SearchInterrupted> {
    ctx.clear_training_trace(ply);
    ctx.record_state()?;
    ctx.control.check()?;
    if let Some(terminal) = search_terminal_score(board, ply, ctx) {
        ctx.set_training_leaf(board, ply, terminal, true);
        return Ok(terminal);
    }
    if depth == 0 {
        return quiescence(
            board,
            alpha,
            beta,
            ply,
            0,
            ctx.qsearch_limits.check_budget,
            ctx,
            eval_state,
        );
    }

    let key = ctx.tt_key();
    let original_alpha = alpha;
    ctx.tt_stats.tt_probes += 1;
    let probe = ctx.tt.probe(key, board.side_to_move());
    let mut tt_move = None;
    if let Some(data) = probe.data {
        ctx.tt_stats.tt_hits += 1;
        let tt_score = score_from_tt(data.score, ply);
        tt_move = data.best_move;
        if data.depth >= depth && data.bound.can_cutoff(tt_score, (alpha, beta)) {
            if ctx.restore_tt_training_trace(key, data.depth, ply) {
                ctx.tt_stats.tt_cutoffs += 1;
                return Ok(tt_score);
            }
        }
    }

    let pruning = ctx.pruning;
    let pv_node = beta > alpha + 1;
    let in_check = !haitaka::hand_rules::allows_ignored_check() && !board.checkers().is_empty();
    let static_eval = (pruning.needs_static_eval() && !in_check)
        .then(|| pruning_static_eval(board, ply, ctx, eval_state))
        .filter(|eval| !is_mate_score(*eval));
    ctx.set_static_eval(ply, static_eval);
    let improving = ctx.improving(ply, static_eval);
    let mut depth = depth;
    if let Some(eval) = static_eval
        && !pv_node
        && !is_mate_score(alpha)
        && !is_mate_score(beta)
    {
        if pruning.rfp
            && pruning.rfp_applies(depth)
            && eval - pruning.rfp_margin(depth, improving) >= beta
        {
            pruning::record_prune(|stats| stats.rfp += 1);
            ctx.set_training_leaf(board, ply, eval, false);
            return Ok(eval);
        }
        if pruning.razor
            && pruning.razor_applies(depth)
            && eval + pruning.razor_margin(depth) <= alpha
        {
            pruning::record_prune(|stats| stats.razor_tries += 1);
            let score = quiescence(
                board,
                alpha,
                alpha + 1,
                ply,
                0,
                ctx.qsearch_limits.check_budget,
                ctx,
                eval_state,
            )?;
            if score <= alpha {
                pruning::record_prune(|stats| stats.razor_cuts += 1);
                return Ok(score);
            }
        }
        if pruning.nmp
            && pruning.nmp_applies(depth)
            && eval >= beta
            && !ctx.null_ply(ply)
            && !ctx.qsearch_soft_cap_reached
            && let Some(null_board) = board.null_move()
        {
            pruning::record_prune(|stats| stats.nmp_tries += 1);
            let reduction = pruning::null_move_reduction(depth, eval - beta);
            let null_depth = depth.saturating_sub(1 + reduction);
            ctx.history.push(null_board.clone());
            ctx.set_null_ply(ply + 1, true);
            let result = if let Some(terminal) = search_terminal_score(&null_board, ply + 1, ctx) {
                Ok(-terminal)
            } else {
                negamax(
                    &null_board,
                    null_depth,
                    -beta,
                    -beta + 1,
                    ply + 1,
                    ctx,
                    eval_state,
                )
                .map(|value| -value)
            };
            ctx.set_null_ply(ply + 1, false);
            ctx.history.pop();
            let score = result?;
            if score >= beta {
                pruning::record_prune(|stats| stats.nmp_cuts += 1);
                ctx.clear_training_trace(ply);
                return Ok(if is_mate_score(score) { beta } else { score });
            }
        }
    }
    if pruning.iir && tt_move.is_none() && pruning.iir_applies(depth) {
        pruning::record_prune(|stats| stats.iir += 1);
        depth -= 1;
    }

    let ply_index = usize::try_from(ply).unwrap_or(usize::MAX);
    let mut move_picker = MovePicker::new(board, tt_move, &ctx.ordering, ply_index);
    if move_picker.is_empty() {
        return Ok(no_legal_moves_terminal_score(board, ply));
    }

    let can_reduce = cfg!(feature = "search-lmr")
        && !pruning.lmr
        && ctx.pvs_enabled()
        && depth >= 3
        && beta == alpha + 1
        && !is_mate_score(alpha)
        && !is_mate_score(beta)
        && board.checkers().is_empty();
    #[cfg(test)]
    let can_reduce = can_reduce && !ctx.disable_lmr;
    let selective = pruning.lmr || pruning.futility || pruning.lmp || pruning.swing;
    if pruning.histmalus {
        if ctx.tried_quiets.len() <= ply_index {
            ctx.tried_quiets.resize_with(ply_index + 1, Vec::new);
        }
        ctx.tried_quiets[ply_index].clear();
    }
    let result = search_ordered_moves(
        ctx,
        std::iter::from_fn(|| move_picker.next()),
        (alpha, beta),
        -INF_SCORE,
        |ctx, picked, node| {
            record_move_try(ctx, picked.source);
            ctx.control.check()?;
            let mv = picked.mv;
            let mut child = board.clone();
            child.play_unchecked(mv);
            let quiet = selective
                && matches!(picked.source, MoveSource::History | MoveSource::Killer)
                && (mv.is_drop() || (!mv.is_promotion() && board.piece_on(mv.to()).is_none()))
                && child.checkers().is_empty();
            let (alpha, beta) = node.window;
            // Prune late quiet moves once a move has been searched and the
            // node is not lost by force.
            if quiet
                && !in_check
                && picked.source == MoveSource::History
                && node.best_score > -MATE_TT_THRESHOLD
                && !is_mate_score(alpha)
            {
                if pruning.lmp
                    && pruning.lmp_applies(depth)
                    && node.number > pruning.lmp_limit(depth, improving)
                {
                    pruning::record_prune(|stats| stats.lmp += 1);
                    return Ok(Some(node.best_score));
                }
                if pruning.futility
                    && let Some(eval) = static_eval
                {
                    let lmr_depth =
                        i32::from(depth) - 1 - pruning.lmr_reduction(depth, node.number);
                    if pruning.futility_applies(lmr_depth)
                        && eval + pruning.futility_margin(lmr_depth) <= alpha
                    {
                        pruning::record_prune(|stats| stats.futility += 1);
                        return Ok(Some(node.best_score));
                    }
                }
            }
            if pruning.histmalus
                && matches!(picked.source, MoveSource::History | MoveSource::Killer)
                && !mv.is_promotion()
            {
                ctx.tried_quiets[ply_index].push(mv);
            }
            ctx.history.push(child.clone());
            let score = if let Some(terminal) = search_terminal_score(&child, ply + 1, ctx) {
                ctx.set_training_leaf(&child, ply + 1, terminal, true);
                Ok(Some(-terminal))
            } else {
                let child_state = child_eval_state(ctx, board, &child, eval_state, mv);
                if pruning.swing
                    && quiet
                    && !in_check
                    && let Some(eval) = static_eval
                {
                    let child_eval =
                        pruning_static_eval(&child, ply + 1, ctx, child_state.as_ref());
                    if !is_mate_score(child_eval) {
                        let bucket = ((-child_eval - eval).max(0) / 50).min(15) as usize;
                        pruning::record_prune(|stats| stats.swing_hist[bucket] += 1);
                    }
                }
                let reduction = if pruning.lmr
                    && quiet
                    && !in_check
                    && depth >= 2
                    && node.number > 1 + u32::from(pv_node)
                    && !ctx.qsearch_soft_cap_reached
                {
                    let mut reduction = pruning.lmr_reduction(depth, node.number);
                    reduction -= i32::from(pv_node);
                    reduction += i32::from(!improving && static_eval.is_some());
                    reduction -= i32::from(picked.source == MoveSource::Killer);
                    reduction.clamp(0, i32::from(depth) - 2)
                } else {
                    0
                };
                let trial = if reduction > 0 {
                    pruning::record_prune(|stats| stats.lmr += 1);
                    ChildTrial::Reduced(reduction as u8)
                } else if can_reduce
                    && !ctx.qsearch_soft_cap_reached
                    && node.number >= 5
                    && !is_mate_score(node.best_score)
                    && lmr_quiet_move(board, &child, picked)
                {
                    ChildTrial::Lmr
                } else {
                    ctx.pvs_trial(depth, alpha, beta, node.number == 1)
                };
                search_main_child(
                    &child,
                    depth - 1,
                    node.window,
                    ply + 1,
                    ctx,
                    child_state.as_ref(),
                    trial,
                )
            };
            ctx.history.pop();
            score
        },
        |ctx, picked, update| {
            if update.improved {
                ctx.promote_child_training_trace(ply);
            }
            if update.cutoff {
                ctx.ordering_stats.beta_cutoffs += 1;
                if update.number == 1 {
                    ctx.ordering_stats.first_move_cutoffs += 1;
                }
                if pruning != SearchPruning::default() {
                    let bucket = pruning::cutoff_bucket(update.number);
                    let quiet = matches!(picked.source, MoveSource::Killer | MoveSource::History);
                    pruning::record_prune(|stats| {
                        stats.cutoffs_at[bucket] += 1;
                        if quiet {
                            stats.quiet_cutoffs_at[bucket] += 1;
                        }
                    });
                }
                record_move_cutoff(ctx, picked.source);
                if !matches!(picked.source, MoveSource::Hash | MoveSource::Tactical) {
                    ctx.ordering.record_beta_cutoff(
                        board.side_to_move(),
                        picked.mv,
                        depth,
                        ply_index,
                    );
                    if pruning.histmalus {
                        let tried = std::mem::take(&mut ctx.tried_quiets[ply_index]);
                        for &mv in tried.iter().filter(|&&mv| mv != picked.mv) {
                            ctx.ordering
                                .record_quiet_malus(board.side_to_move(), mv, depth);
                        }
                        ctx.tried_quiets[ply_index] = tried;
                    }
                }
            }
            Ok(())
        },
    )?;

    if result.may_store {
        store_tt_search_result(
            ctx,
            probe,
            key,
            depth,
            ply,
            result.score,
            original_alpha,
            beta,
            result.best_move.map(|picked| picked.mv),
            0,
            false,
        );
    } else {
        ctx.clear_training_trace(ply);
    }

    Ok(result.score)
}

fn is_mate_score(score: i32) -> bool {
    score.abs() >= MATE_TT_THRESHOLD
}

fn lmr_quiet_move(board: &Board, child: &Board, picked: PickedMove) -> bool {
    picked.source == MoveSource::History
        && !picked.mv.is_drop()
        && !picked.mv.is_promotion()
        && board.piece_on(picked.mv.to()).is_none()
        && child.checkers().is_empty()
}

fn search_main_child(
    child: &Board,
    depth: u8,
    window: (i32, i32),
    ply: i32,
    ctx: &mut SearchContext<'_>,
    eval_state: Option<&EvaluationState>,
    trial: ChildTrial,
) -> Result<Option<i32>, SearchInterrupted> {
    let window_depth = depth;
    search_child(
        depth,
        window,
        trial,
        is_mate_score,
        |depth, (alpha, beta), phase| {
            let was_in_trial = ctx.in_trial;
            match (phase, trial) {
                (ChildSearchPhase::Trial, ChildTrial::Pvs) => ctx.ordering_stats.pvs_probes += 1,
                (ChildSearchPhase::Trial, ChildTrial::Lmr) => {
                    ctx.ordering_stats.lmr_reductions += 1
                }
                (ChildSearchPhase::Research, ChildTrial::Pvs) => {
                    ctx.ordering_stats.pvs_researches += 1
                }
                (ChildSearchPhase::Research, ChildTrial::Lmr) => {
                    ctx.ordering_stats.lmr_researches += 1
                }
                (_, ChildTrial::Reduced(_)) if depth == window_depth => {
                    pruning::record_prune(|stats| stats.lmr_researches += 1)
                }
                _ => {}
            }
            if phase == ChildSearchPhase::Trial {
                ctx.in_trial = true;
            }
            let result = negamax(child, depth, alpha, beta, ply, ctx, eval_state);
            ctx.in_trial = was_in_trial;
            match result {
                // The innermost searches unwind until the outermost trial can
                // replay with the original window and the qsearch cap in effect.
                Err(SearchInterrupted::QsearchTrialCap)
                    if phase == ChildSearchPhase::Trial && !was_in_trial =>
                {
                    Ok(ChildResult::ReplayAfterCap)
                }
                result => result.map(ChildResult::Score),
            }
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn quiescence(
    board: &Board,
    alpha: i32,
    beta: i32,
    ply: i32,
    qply: u8,
    check_budget: u8,
    ctx: &mut SearchContext<'_>,
    eval_state: Option<&EvaluationState>,
) -> Result<i32, SearchInterrupted> {
    ctx.clear_training_trace(ply);
    ctx.control.check()?;
    if let Some(terminal) = search_terminal_score(board, ply, ctx) {
        ctx.set_training_leaf(board, ply, terminal, true);
        return Ok(terminal);
    }
    if !ctx.record_qnode(qply)? || qply >= ctx.qsearch_limits.max_ply {
        ctx.qsearch_stats.qsearch_cap_hits += u64::from(qply >= ctx.qsearch_limits.max_ply);
        let score = evaluate_or_mate(board, ply, ctx, eval_state);
        ctx.set_training_leaf(board, ply, score, false);
        return Ok(score);
    }

    let in_check = !haitaka::hand_rules::allows_ignored_check() && !board.checkers().is_empty();
    let mut window = QuiescenceWindow::new(alpha, beta, in_check);
    let mut stand_pat_for_delta = None;
    if !in_check {
        let stand_pat = evaluate_or_mate(board, ply, ctx, eval_state);
        ctx.set_training_leaf(board, ply, stand_pat, false);
        if let Some(score) = window.stand_pat(stand_pat) {
            return Ok(score);
        }
        stand_pat_for_delta = Some(stand_pat);
    }

    let mut searched_move = false;
    let mut tactical_picker = if in_check {
        QsearchMovePicker::new_evasions(board)
    } else {
        QsearchMovePicker::new_tactical(board)
    };

    while let Some(picked) = tactical_picker.next() {
        let mv = picked.mv;
        if let Some(stand_pat) = stand_pat_for_delta {
            if !cfg!(feature = "hand-category")
                && !ctx.pruning.nodelta
                && qply >= ctx.qsearch_limits.delta_min_qply
                && stand_pat
                    .saturating_add(picked.tactical_score.optimistic_delta)
                    .saturating_add(ctx.qsearch_limits.delta_margin)
                    <= window.alpha()
            {
                ctx.qsearch_stats.qsearch_delta_prunes += 1;
                continue;
            }
        }
        searched_move = true;
        ctx.control.check()?;
        let mut child = board.clone();
        child.play_unchecked(mv);
        ctx.history.push(child.clone());
        let (child_alpha, child_beta) = window.child_window();
        let score_result = if let Some(terminal) = search_terminal_score(&child, ply + 1, ctx) {
            ctx.set_training_leaf(&child, ply + 1, terminal, true);
            Ok(-terminal)
        } else {
            let child_state = child_eval_state(ctx, board, &child, eval_state, mv);
            quiescence(
                &child,
                child_alpha,
                child_beta,
                ply + 1,
                qply + 1,
                check_budget,
                ctx,
                child_state.as_ref(),
            )
            .map(|value| -value)
        };
        ctx.history.pop();
        let score = score_result?;

        let update = window.record_child(score, ctx.qsearch_soft_cap_reached);
        if update.selected {
            ctx.promote_child_training_trace(ply);
        }
        if let Some(result) = update.result {
            return Ok(result);
        }
    }

    if in_check {
        if !searched_move {
            let score = no_legal_moves_terminal_score(board, ply);
            ctx.set_training_leaf(board, ply, score, true);
            return Ok(score);
        }
        return Ok(window.alpha());
    }

    if check_budget > 0 && qply == 0 {
        let mut check_picker = QsearchMovePicker::new_quiet_checks(board);
        while let Some(picked) = check_picker.next() {
            let mv = picked.mv;
            ctx.qsearch_stats.qsearch_check_move_tries += 1;
            ctx.control.check()?;
            let mut child = board.clone();
            child.play_unchecked(mv);
            ctx.history.push(child.clone());
            let (child_alpha, child_beta) = window.child_window();
            let score_result = if let Some(terminal) = search_terminal_score(&child, ply + 1, ctx) {
                ctx.set_training_leaf(&child, ply + 1, terminal, true);
                Ok(-terminal)
            } else {
                let child_state = child_eval_state(ctx, board, &child, eval_state, mv);
                quiescence(
                    &child,
                    child_alpha,
                    child_beta,
                    ply + 1,
                    qply + 1,
                    check_budget - 1,
                    ctx,
                    child_state.as_ref(),
                )
                .map(|value| -value)
            };
            ctx.history.pop();
            let score = score_result?;

            let update = window.record_child(score, ctx.qsearch_soft_cap_reached);
            if update.selected {
                ctx.promote_child_training_trace(ply);
            }
            if let Some(result) = update.result {
                return Ok(result);
            }
        }
    }

    Ok(window.alpha())
}

#[allow(clippy::too_many_arguments)]
fn store_tt_search_result(
    ctx: &mut SearchContext<'_>,
    probe: tt::TtProbe,
    key: u64,
    depth: u8,
    ply: i32,
    score: i32,
    original_alpha: i32,
    beta: i32,
    best_move: Option<Move>,
    eval: i32,
    is_pv: bool,
) {
    if ctx.pvs_enabled() && ctx.qsearch_soft_cap_reached {
        return;
    }
    let bound = Bound::for_score(score, (original_alpha, beta));
    let stored_score = score_to_tt(score, ply);
    if i16::try_from(stored_score).is_err() || i16::try_from(eval).is_err() {
        return;
    }
    let (stored, collision) = ctx.tt.write(
        probe,
        key,
        stored_score,
        is_pv,
        bound,
        depth,
        best_move,
        eval,
    );
    if stored {
        ctx.tt_stats.tt_stores += 1;
        ctx.store_tt_training_trace(key, depth, ply);
    }
    if collision {
        ctx.tt_stats.tt_collisions += 1;
    }
}

thread_local! {
    static KEPT_ORDERING: std::cell::RefCell<Option<SearchOrdering>> =
        const { std::cell::RefCell::new(None) };
}

fn take_kept_ordering() -> SearchOrdering {
    KEPT_ORDERING
        .with(|cell| cell.borrow_mut().take())
        .map(|mut ordering| {
            ordering.age();
            ordering
        })
        .unwrap_or_default()
}

fn keep_ordering(ordering: SearchOrdering) {
    KEPT_ORDERING.with(|cell| *cell.borrow_mut() = Some(ordering));
}

/// TT key of the current position alone, plus how often it occurred before
/// (capped at 3), so transpositions share entries while repetition-sensitive
/// values stay apart.
fn position_tt_key(history: &PositionHistory) -> u64 {
    let current = history.current();
    let (&hash, earlier) = history.hashes().split_last().expect("history is non-empty");
    let repeats = earlier.iter().filter(|h| **h == hash).count().min(3) as u64;
    let side = u64::from(current.side_to_move() == Color::White);
    let key = hash ^ side.rotate_left(41) ^ (repeats + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (key ^ (key >> 31)).wrapping_mul(0x94d0_49bb_1331_11eb)
}

fn score_to_tt(score: i32, ply: i32) -> i32 {
    if score >= MATE_TT_THRESHOLD {
        score + ply
    } else if score <= -MATE_TT_THRESHOLD {
        score - ply
    } else {
        score
    }
}

fn score_from_tt(score: i32, ply: i32) -> i32 {
    if score >= MATE_TT_THRESHOLD {
        score - ply
    } else if score <= -MATE_TT_THRESHOLD {
        score + ply
    } else {
        score
    }
}

fn child_eval_state(
    ctx: &SearchContext,
    parent_board: &Board,
    child_board: &Board,
    parent_state: Option<&EvaluationState>,
    mv: Move,
) -> Option<EvaluationState> {
    if !has_both_kings(child_board) {
        return None;
    }
    match &ctx.evaluation {
        EvaluationStrategy::Nnue {
            model,
            mode: SearchEvalMode::Incremental,
        } => Some(EvaluationState::Nnue(
            model.apply_move(
                parent_board,
                child_board,
                parent_state
                    .expect("incremental search should have NNUE state")
                    .nnue(),
                mv,
            ),
        )),
        EvaluationStrategy::Sfnn {
            model,
            mode: SearchEvalMode::Incremental,
        } => Some(EvaluationState::Sfnn(
            model.apply_move(
                parent_board,
                child_board,
                parent_state
                    .expect("incremental search should have SFNN state")
                    .sfnn(),
                mv,
            ),
        )),
        _ => None,
    }
}

fn evaluate_or_mate(
    board: &Board,
    ply: i32,
    ctx: &SearchContext,
    eval_state: Option<&EvaluationState>,
) -> i32 {
    if ctx.artificial_eval_delay_micros > 0 {
        let delay_until =
            Instant::now() + std::time::Duration::from_micros(ctx.artificial_eval_delay_micros);
        while Instant::now() < delay_until {
            std::hint::spin_loop();
        }
    }
    if let Some(terminal) = search_terminal_score(board, ply, ctx) {
        return terminal;
    }
    // Only the handcrafted evaluation needs the count; the others only need
    // to know whether a legal move exists.
    let our_mobility = match &ctx.evaluation {
        EvaluationStrategy::Handcrafted => count_legal_moves(board),
        _ => usize::from(has_legal_move(board)),
    };
    if our_mobility == 0 {
        return no_legal_moves_terminal_score(board, ply);
    }
    evaluate_with_mobility(board, ctx, eval_state, our_mobility)
}

/// Static evaluation for interior-node pruning decisions: the node is not
/// terminal (already checked) and its legal moves are generated anyway, so
/// skip the terminal and legal-move checks unless the evaluator needs mobility.
fn pruning_static_eval(
    board: &Board,
    ply: i32,
    ctx: &SearchContext,
    eval_state: Option<&EvaluationState>,
) -> i32 {
    match &ctx.evaluation {
        EvaluationStrategy::Handcrafted => evaluate_or_mate(board, ply, ctx, eval_state),
        _ => evaluate_with_mobility(board, ctx, eval_state, 1),
    }
}

fn evaluate_with_mobility(
    board: &Board,
    ctx: &SearchContext,
    eval_state: Option<&EvaluationState>,
    our_mobility: usize,
) -> i32 {
    // Decided Heian endgames: the nets saw few of them and shuffle there, so
    // every evaluator judges them by material and mobility plus the mop-up term.
    #[cfg(feature = "heian")]
    if let Some(mop_up) = heian_mop_up(board) {
        let base = match &ctx.evaluation {
            EvaluationStrategy::Handcrafted => {
                handcrafted_static_eval_with_mobility(board, our_mobility)
            }
            _ => handcrafted_static_eval(board),
        };
        return (base + mop_up).clamp(-MATE_TT_THRESHOLD + 1, MATE_TT_THRESHOLD - 1);
    }

    match &ctx.evaluation {
        EvaluationStrategy::Handcrafted => {
            handcrafted_static_eval_with_mobility(board, our_mobility)
        }
        EvaluationStrategy::Nnue {
            model,
            mode: SearchEvalMode::FullRefresh,
        } => model.evaluate_full_refresh(board),
        EvaluationStrategy::Nnue {
            model,
            mode: SearchEvalMode::Incremental,
        } => model.evaluate_from_state(
            board,
            eval_state
                .expect("incremental evaluation should receive NNUE state")
                .nnue(),
        ),
        EvaluationStrategy::Sfnn { model, mode } => {
            let score = match mode {
                SearchEvalMode::FullRefresh => model.evaluate_full_refresh(board).eval_cp,
                SearchEvalMode::Incremental => {
                    model
                        .evaluate_from_state(
                            board,
                            eval_state
                                .expect("incremental evaluation should receive SFNN state")
                                .sfnn(),
                        )
                        .eval_cp
                }
            };
            // Static SFNN values must never be mistaken for search mate/TT scores.
            score.clamp(-MATE_TT_THRESHOLD + 1, MATE_TT_THRESHOLD - 1)
        }
    }
}

/// Heian endgames: without drops, the pieces run out, and a side far ahead
/// would shuffle forever (King vs King is only a draw). When the weaker side
/// has at most two pieces besides its King and the stronger side has more
/// (two more, unless the weaker King is bare), the game is decided: return a
/// bonus for the stronger side (so it heads for such endgames), plus rewards for
/// driving the weaker King to the edge and bringing the stronger King and pieces
/// next to it. Side to move's view; `None` when the endgame is not decided.
#[cfg(feature = "heian")]
fn heian_mop_up(board: &Board) -> Option<i32> {
    use haitaka::{BOARD_HEIGHT, BOARD_WIDTH};
    const DECIDED: i32 = 1000;
    const EDGE: i32 = 10;
    const KING_NEAR: i32 = 15;
    const PIECE_NEAR: i32 = 4;
    let pieces = |color: Color| (board.colors(color).len() - 1) as i32;
    let us = board.side_to_move();
    let (ours, theirs) = (pieces(us), pieces(!us));
    let (strong, weak_count, strong_count) = if ours > theirs {
        (us, theirs, ours)
    } else if theirs > ours {
        (!us, ours, theirs)
    } else {
        return None;
    };
    if weak_count > 2 || (weak_count > 0 && strong_count < weak_count + 2) {
        return None;
    }
    let (w, h) = (BOARD_WIDTH as i32, BOARD_HEIGHT as i32);
    let xy = |sq: haitaka::Square| (sq.file() as i32, sq.rank() as i32);
    let chebyshev =
        |(ax, ay): (i32, i32), (bx, by): (i32, i32)| (ax - bx).abs().max((ay - by).abs());
    let far = w.max(h) - 1;
    let weak_king = xy(board.king(!strong));
    // Twice the Manhattan distance from the centre: 0 there, w + h - 2 in a corner.
    let edge = (2 * weak_king.0 - (w - 1)).abs() + (2 * weak_king.1 - (h - 1)).abs();
    let mut bonus =
        DECIDED + EDGE * edge + KING_NEAR * (far - chebyshev(xy(board.king(strong)), weak_king));
    for sq in board.colors(strong) & !board.pieces(Piece::King) {
        bonus += PIECE_NEAR * (far - chebyshev(xy(sq), weak_king));
    }
    Some(if strong == us { bonus } else { -bonus })
}

fn has_both_kings(board: &Board) -> bool {
    board.has(Color::Black, Piece::King) && board.has(Color::White, Piece::King)
}

fn terminal_score_for_side_to_move(board: &Board, ply: i32) -> Option<i32> {
    if board.is_rule_draw() {
        return Some(0);
    }
    let us = board.side_to_move();
    if let Some(winner) = board.immediate_winner() {
        Some(terminal_score_for_winner(us, winner, ply))
    } else if !board.has(us, Piece::King) {
        Some(-MATE_SCORE + ply)
    } else if !board.has(!us, Piece::King) {
        Some(MATE_SCORE - ply)
    } else {
        None
    }
}

fn search_terminal_score(board: &Board, ply: i32, ctx: &SearchContext<'_>) -> Option<i32> {
    if let Some(score) = terminal_score_for_side_to_move(board, ply) {
        return Some(score);
    }
    match ctx.history.adjudication() {
        HistoryAdjudication::Ongoing => None,
        HistoryAdjudication::RepetitionDraw => Some(0),
        HistoryAdjudication::PerpetualCheckLoss(loser) => Some(if board.side_to_move() == loser {
            -MATE_SCORE + ply
        } else {
            MATE_SCORE - ply
        }),
    }
}

fn terminal_score_for_winner(side_to_move: Color, winner: Color, ply: i32) -> i32 {
    if winner == side_to_move {
        MATE_SCORE - ply
    } else {
        -MATE_SCORE + ply
    }
}

fn no_legal_moves_terminal_score(board: &Board, ply: i32) -> i32 {
    let winner = board
        .winner()
        .expect("a position without legal moves must have a winner");
    terminal_score_for_winner(board.side_to_move(), winner, ply)
}

fn material_score(board: &Board, color: Color) -> i64 {
    let mut score = 0i64;
    for piece in Piece::ALL {
        score +=
            i64::from(board.colored_pieces(color, piece).len()) * i64::from(piece_value(piece));
    }
    for piece in HAND_PIECES {
        score += i64::from(board.num_in_hand(color, piece)) * i64::from(piece_value(piece));
    }
    score
}

fn opponent_mobility(board: &Board) -> usize {
    board
        .null_move()
        .map(|opponent_board| count_legal_moves(&opponent_board))
        .unwrap_or(0)
}

/// Whether the side to move has a legal move; stops at the first one.
fn has_legal_move(board: &Board) -> bool {
    let found = board.generate_moves(|moves| !moves.is_empty());
    #[cfg(test)]
    assert_eq!(found, count_legal_moves(board) > 0);
    found
}

fn count_legal_moves(board: &Board) -> usize {
    let mut count = 0;
    board.generate_moves(|moves| {
        // Tenjiku Shogi previously emitted singleton legal moves. Continue
        // counting the promotion choices separately when moves are grouped.
        #[cfg(feature = "tenjiku-mate")]
        {
            count += moves.into_iter().len();
        }
        #[cfg(not(feature = "tenjiku-mate"))]
        {
            count += moves.len();
        }
        false
    });
    count
}

/// Handcrafted depth-0 score from the side-to-move perspective.
///
/// Exposed for the R1-A independent sign/orientation oracle. Search continues
/// to handle missing kings, mate-distance scores, and no-move terminals before
/// calling this ordinary-position evaluator.
pub fn handcrafted_static_eval(board: &Board) -> i32 {
    handcrafted_static_eval_with_mobility(board, count_legal_moves(board))
}

/// `handcrafted_static_eval` with the side to move's legal move count known.
fn handcrafted_static_eval_with_mobility(board: &Board, our_mobility: usize) -> i32 {
    let us = board.side_to_move();
    let them = !us;
    (material_score(board, us) - material_score(board, them)
        + i64::from(MOBILITY_WEIGHT) * (our_mobility as i64 - opponent_mobility(board) as i64))
        .clamp(-28_000, 28_000) as i32
}

fn record_move_try(ctx: &mut SearchContext<'_>, source: MoveSource) {
    match source {
        MoveSource::Hash => ctx.ordering_stats.hash_move_tries += 1,
        MoveSource::Killer => ctx.ordering_stats.killer_move_tries += 1,
        MoveSource::History => ctx.ordering_stats.history_move_tries += 1,
        MoveSource::Tactical => {}
    }
}

fn record_move_cutoff(ctx: &mut SearchContext<'_>, source: MoveSource) {
    match source {
        MoveSource::Hash => ctx.ordering_stats.hash_move_cutoffs += 1,
        MoveSource::Killer => ctx.ordering_stats.killer_move_cutoffs += 1,
        MoveSource::History => ctx.ordering_stats.history_move_cutoffs += 1,
        MoveSource::Tactical => {}
    }
}

fn perft_bulk(board: &Board, depth: u8) -> u64 {
    let mut nodes = 0;
    match depth {
        0 => nodes += 1,
        1 => {
            board.generate_board_moves(|moves| {
                nodes += moves.into_iter().len() as u64;
                false
            });
            board.generate_drops(|moves| {
                nodes += moves.into_iter().len() as u64;
                false
            });
        }
        _ => {
            board.generate_board_moves(|moves| {
                for mv in moves {
                    let mut child = board.clone();
                    child.play_unchecked(mv);
                    nodes += perft_bulk(&child, depth - 1);
                }
                false
            });
            board.generate_drops(|moves| {
                for mv in moves {
                    let mut child = board.clone();
                    child.play_unchecked(mv);
                    nodes += perft_bulk(&child, depth - 1);
                }
                false
            });
        }
    }
    nodes
}

fn piece_value(piece: Piece) -> i32 {
    match piece {
        Piece::Pawn => 100,
        Piece::Lance => 300,
        Piece::Knight => 300,
        Piece::Silver => 400,
        Piece::Gold => 500,
        Piece::Bishop => 700,
        Piece::Rook => 800,
        Piece::King => 0,
        Piece::Tokin | Piece::PLance | Piece::PKnight | Piece::PSilver => 550,
        Piece::PBishop => 900,
        Piece::PRook => 1000,
    }
}

fn evaluation_slot() -> &'static RwLock<EvaluationStrategy> {
    EVALUATION.get_or_init(|| RwLock::new(EvaluationStrategy::Handcrafted))
}

fn search_tt_slot() -> &'static RwLock<TranspositionTable> {
    SEARCH_TT.get_or_init(|| RwLock::new(TranspositionTable::default()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[cfg(not(any(feature = "variant-board", feature = "extended-json")))]
mod tests {
    use super::*;
    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    use std::cmp::Reverse;
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    use std::path::PathBuf;
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    use std::sync::Arc;

    mod search_experiment;

    #[cfg(not(feature = "tenjiku-mate"))]
    const DFPN_MATE_SFEN: &str = "8k/6G2/7B1/9/9/9/9/9/K8 b R 1";
    #[cfg(feature = "tenjiku-mate")]
    const DFPN_MATE_SFEN: &str = "8k/6G2/7K1/9/9/9/9/9/9 b G 1";
    const DFPN_NO_MATE_SFEN: &str = "4k4/9/9/9/9/9/9/9/4K4 b - 1";
    #[cfg(feature = "annan")]
    const DFPN_ANNAN_PROBLEM_SFEN: &str = "7p1/8k/5+R3/6P2/7G1/9/9/9/9 b N 1";

    #[cfg(feature = "annan")]
    fn parse_dfpn_test_board(sfen: &str) -> Board {
        Board::from_sfen(sfen)
            .or_else(|_| Board::tsume(sfen))
            .unwrap()
    }

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn load_test_nnue() -> Option<NnueModel> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shogi-878ca61334a7.nnue");
        let bytes = std::fs::read(path).ok()?;
        NnueModel::from_bytes(&bytes).ok()
    }

    fn first_checking_child(board: &Board) -> Board {
        let mut checking_move = None;
        board.generate_checks(|moves| {
            checking_move = moves.into_iter().next();
            checking_move.is_some()
        });
        let mv = checking_move.expect("expected at least one checking move");
        let mut child = board.clone();
        child.play_unchecked(mv);
        child
    }

    fn handcrafted_context<'a>(
        board: &Board,
        tt: &'a mut TranspositionTable,
        ordering: &'a mut SearchOrdering,
        qsearch_limits: QsearchLimits,
    ) -> SearchContext<'a> {
        SearchContext {
            states: 0,
            evaluation: EvaluationStrategy::Handcrafted,
            control: SearchControl::default(),
            tt,
            tt_stats: SearchTtStats::default(),
            ordering,
            ordering_stats: SearchOrderingStats::default(),
            qsearch_stats: SearchQsearchStats::default(),
            qsearch_limits,
            qsearch_soft_cap_reached: false,
            in_trial: false,
            disable_pvs: false,
            disable_lmr: false,
            node_budget: None,
            training_trace: None,
            forced_interruption: None,
            root_child_index: 0,
            artificial_eval_delay_micros: 0,
            history: PositionHistory::new(board.clone()),
            pruning: search_pruning(),
            static_evals: Vec::new(),
            null_plies: Vec::new(),
            tried_quiets: Vec::new(),
        }
    }

    fn static_handcrafted_eval(board: &Board) -> i32 {
        let mut tt = TranspositionTable::default();
        let mut ordering = SearchOrdering::default();
        let ctx = handcrafted_context(board, &mut tt, &mut ordering, qsearch_limits());
        evaluate_or_mate(board, 0, &ctx, None)
    }

    fn qsearch_handcrafted(
        board: &Board,
        qply: u8,
        check_budget: u8,
        qsearch_node_limit: u64,
    ) -> (i32, SearchQsearchStats) {
        qsearch_handcrafted_window(
            board,
            -INF_SCORE,
            INF_SCORE,
            qply,
            check_budget,
            qsearch_node_limit,
        )
    }

    fn qsearch_handcrafted_window(
        board: &Board,
        alpha: i32,
        beta: i32,
        qply: u8,
        check_budget: u8,
        qsearch_node_limit: u64,
    ) -> (i32, SearchQsearchStats) {
        let mut tt = TranspositionTable::default();
        let mut ordering = SearchOrdering::default();
        let mut ctx = handcrafted_context(
            board,
            &mut tt,
            &mut ordering,
            QsearchLimits {
                max_ply: qsearch_limits().max_ply,
                check_budget,
                node_limit: qsearch_node_limit,
                delta_margin: qsearch_limits().delta_margin,
                delta_min_qply: qsearch_limits().delta_min_qply,
            },
        );
        let score = quiescence(board, alpha, beta, 0, qply, check_budget, &mut ctx, None).unwrap();
        (score, ctx.qsearch_stats)
    }

    #[cfg(not(feature = "oute"))]
    fn qsearch_handcrafted_trace(board: &Board) -> (i32, SearchTrainingTrace) {
        let mut tt = TranspositionTable::default();
        let mut ordering = SearchOrdering::default();
        let mut ctx = handcrafted_context(board, &mut tt, &mut ordering, qsearch_limits());
        ctx.training_trace = Some(TrainingTraceCollector::default());
        let score = quiescence(
            board,
            -INF_SCORE,
            INF_SCORE,
            0,
            0,
            qsearch_limits().check_budget,
            &mut ctx,
            None,
        )
        .unwrap();
        let trace = ctx
            .training_trace
            .as_ref()
            .and_then(TrainingTraceCollector::root)
            .expect("qsearch should produce a training trace");
        (score, trace)
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn qsearch_limits_without_delta_pruning() -> QsearchLimits {
        QsearchLimits {
            delta_min_qply: u8::MAX,
            ..qsearch_limits()
        }
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn exact_fixed_depth_score(board: &Board, depth: u8, limits: QsearchLimits) -> Option<i32> {
        let mut tt = TranspositionTable::default();
        let mut ordering = SearchOrdering::default();
        let mut ctx = handcrafted_context(board, &mut tt, &mut ordering, limits);
        // This reference comparison isolates ordering and window changes from
        // the approximate search depth used by LMR.
        ctx.disable_lmr = true;
        let mut progress = RootProgress::default();
        search_best_move(board, depth, &mut ctx, None, &mut progress).unwrap();
        progress.best_score
    }

    #[cfg(feature = "tenjiku-mate")]
    #[test]
    fn tenjiku_mobility_counts_promotion_choices() {
        let board = Board::from_sfen("8k/9/5R3/9/9/9/9/9/1K7 b - 1").unwrap();
        let mut moves = Vec::new();
        let mut destinations = 0;
        board.generate_moves(|group| {
            destinations += group.len();
            moves.extend(group);
            false
        });
        assert!(moves.len() > destinations);
        assert_eq!(count_legal_moves(&board), moves.len());
    }

    #[test]
    fn usi_session_reports_id_and_ready() {
        let mut session = UsiSession::default();
        assert_eq!(
            session.handle_line("usi"),
            vec![
                "id name Haitaka Variants".to_string(),
                "option name Hash type spin default 16 min 1 max 1024".to_string(),
                "usiok".to_string()
            ]
        );
        assert_eq!(session.handle_line("isready"), vec!["readyok".to_string()]);
    }

    #[test]
    fn usi_session_applies_startpos_moves() {
        let mut session = UsiSession::default();
        let output = session.handle_line("position startpos moves 7g7f");
        assert!(output.is_empty(), "unexpected output: {output:?}");

        let mut expected = Board::from_sfen(haitaka::SFEN_STARTPOS).expect("startpos should parse");
        expected.try_play(Move::from_str("7g7f").unwrap()).unwrap();
        assert_eq!(session.board_sfen(), expected.to_string());
    }

    #[test]
    fn usi_session_rejects_bad_position_without_corrupting_board() {
        let mut session = UsiSession::default();
        let before = session.board_sfen();
        let output = session.handle_line("position startpos moves 1a1b");

        assert_eq!(session.board_sfen(), before);
        assert_eq!(output.len(), 1);
        assert!(output[0].contains("invalid position command"));
        assert!(output[0].contains("illegal move"));
    }

    #[test]
    fn usi_session_returns_legal_bestmove_for_depth_search() {
        let mut session = UsiSession::default();
        assert!(session.handle_line("position startpos").is_empty());
        let output = session.handle_line("go depth 1");

        assert_eq!(output.len(), 2);
        assert!(output[0].starts_with("info "));
        assert!(output[0].contains(" qnodes "));
        assert!(output[0].contains(" qsearchMaxPly "));
        assert!(output[0].contains(" qsearchCapHits "));
        assert!(output[0].contains(" qsearchCheckMoveTries "));
        assert!(output[0].contains(" qsearchDeltaPrunes "));
        let best_move = output[1]
            .strip_prefix("bestmove ")
            .expect("expected bestmove output");
        assert_ne!(best_move, "resign");
        let board = Board::from_sfen(haitaka::SFEN_STARTPOS).expect("startpos should parse");
        let mv = Move::from_str(best_move).expect("bestmove should parse");
        assert!(board.is_legal(mv), "{best_move} should be legal");
    }

    #[test]
    #[cfg(not(feature = "fushiyo"))]
    fn usi_timed_mate_reports_dfpn_selection_evidence() {
        let mut session = UsiSession::default();
        assert!(
            session
                .handle_line(&format!("position sfen {DFPN_MATE_SFEN}"))
                .is_empty()
        );
        let outputs = session.handle_line("go movetime 1000");
        let tokens = outputs[0].split_whitespace().collect::<Vec<_>>();
        let field = |name| {
            tokens
                .windows(2)
                .find(|pair| pair[0] == name)
                .map(|pair| pair[1])
                .unwrap()
        };
        assert_eq!(field("dfpnSelected"), "1");
        assert_eq!(field("dfpnStatus"), "mate");
        assert!(field("dfpnNodes").parse::<u64>().unwrap() > 0);
        assert_eq!(outputs[1], format!("bestmove {}", field("dfpnBestMove")));
        assert_eq!(field("playMoveWasSearched"), "1");
    }

    #[test]
    #[cfg(not(feature = "fushiyo"))]
    fn usi_session_marks_terminal_resign_as_no_legal_move() {
        // Avoid an adjacent rook in NekoNeko. In Tenjiku Shogi use a Gold
        // because a checking rook would let the King escape along a rank.
        let position = if cfg!(feature = "tenjiku-mate") {
            format!("position sfen {DFPN_MATE_SFEN} moves G*1b")
        } else {
            "position sfen 8k/6G2/9/9/9/9/9/9/K8 b R 1 moves R*1d".to_string()
        };
        let mut session = UsiSession::default();
        assert!(session.terminal_notifications().is_empty());
        assert!(session.handle_line(&position).is_empty());
        let terminal = session.terminal_notifications();
        assert_eq!(session.handle_line("go depth 1"), terminal);
        assert_eq!(session.terminal_notifications(), terminal);
        let winner = if session.board.status() == GameStatus::WonBySideToMove {
            " winner white"
        } else {
            ""
        };
        assert_eq!(
            terminal,
            vec![
                format!(
                    "info string gameover no-legal-move{winner} rules {}",
                    haitaka::HISTORY_RULES_VERSION
                ),
                "bestmove resign".to_string(),
            ]
        );
    }

    #[cfg(any(feature = "shihonkangen", feature = "ningenshogi"))]
    fn assert_usi_terminal_side_to_move_winner(start: &str, moves: &[&str]) {
        let original: Board = start.parse().unwrap();
        for swap in [false, true] {
            let root = if swap {
                original.color_swapped()
            } else {
                original.clone()
            };
            let moves = moves
                .iter()
                .map(|text| {
                    let mv: Move = text.parse().unwrap();
                    if swap {
                        match mv {
                            Move::BoardMove {
                                from,
                                to,
                                promotion,
                            } => Move::BoardMove {
                                from: from.flip(),
                                to: to.flip(),
                                promotion,
                            },
                            Move::Drop { piece, to } => Move::Drop {
                                piece,
                                to: to.flip(),
                            },
                        }
                        .to_string()
                    } else {
                        mv.to_string()
                    }
                })
                .collect::<Vec<_>>();
            let mut session = UsiSession::default();
            assert!(
                session
                    .handle_line(&format!("position sfen {root} moves {}", moves.join(" ")))
                    .is_empty()
            );
            assert_eq!(session.board.status(), GameStatus::WonBySideToMove);
            let winner = session.board.winner().unwrap();
            assert_eq!(winner, session.board.side_to_move());
            let color = if winner == Color::Black {
                "black"
            } else {
                "white"
            };
            let expected = vec![
                format!(
                    "info string gameover no-legal-move winner {color} rules {}",
                    haitaka::ANHOKU_HISTORY_RULES_VERSION
                ),
                "bestmove resign".to_string(),
            ];
            let board = session.board.clone();
            let history = session.history.positions().to_vec();
            assert_eq!(session.terminal_notifications(), expected);
            assert_eq!(session.handle_line("go depth 1"), expected);
            assert_eq!(session.handle_line("go movetime 1"), expected);
            assert_eq!(session.board, board);
            assert_eq!(session.history.positions(), history);
        }
    }

    #[test]
    #[cfg(feature = "shihonkangen")]
    fn usi_terminal_notification_names_capital_return_winner() {
        assert_usi_terminal_side_to_move_winner("4k4/9/9/Rp7/9/9/9/9/4K4 b RBGS 1", &["9d8d"]);
    }

    #[test]
    #[cfg(feature = "ningenshogi")]
    fn usi_terminal_notification_names_human_shogi_winner() {
        // Even a mating side that has moved every piece loses while the
        // defender still has original pieces waiting to move.
        assert_usi_terminal_side_to_move_winner(
            "3pkp3/R8/p8/5K3/9/9/9/9/9 b - 1",
            &["4d4c", "9c9d", "9b5b"],
        );
        assert_usi_terminal_side_to_move_winner(
            "3pkp3/R8/p8/5K3/9/9/8P/9/9 b - 1",
            &["4d4c", "9c9d", "9b5b"],
        );
    }

    #[test]
    #[cfg(all(feature = "tennouzan", not(feature = "king-constraint-category")))]
    fn tennouzan_search_reaches_center_and_stops_play() {
        let initial: Board = "4k4/9/9/9/9/4K4/8P/9/9 b - 1".parse().unwrap();
        for swap in [false, true] {
            let root = if swap {
                initial.color_swapped()
            } else {
                initial.clone()
            };
            let mv = if swap { "5d5e" } else { "5f5e" };
            let mut session = UsiSession::default();
            assert!(
                session
                    .handle_line(&format!("position sfen {root}"))
                    .is_empty()
            );
            assert_eq!(
                session.handle_line("go depth 1").last().unwrap(),
                &format!("bestmove {mv}")
            );
            assert!(
                session
                    .handle_line(&format!("position sfen {root} moves {mv}"))
                    .is_empty()
            );
            assert_eq!(session.board.winner(), Some(root.side_to_move()));
            let terminal = session.terminal_notifications();
            assert!(terminal[0].starts_with("info string gameover no-legal-move "));
            assert_eq!(terminal[1], "bestmove resign");
            assert_eq!(session.handle_line("go depth 1"), terminal);
        }
    }

    #[test]
    fn usi_session_tiny_movetime_falls_back_to_legal_move() {
        let mut session = UsiSession::default();
        assert!(session.handle_line("position startpos").is_empty());
        let output = session.handle_line("go movetime 1");

        assert!(matches!(output.len(), 1 | 2));
        let bestmove_output = output.last().expect("expected at least bestmove output");
        let best_move = bestmove_output
            .strip_prefix("bestmove ")
            .expect("expected bestmove output");
        assert_ne!(best_move, "resign");
        let board = Board::from_sfen(haitaka::SFEN_STARTPOS).expect("startpos should parse");
        let mv = Move::from_str(best_move).expect("bestmove should parse");
        assert!(board.is_legal(mv), "{best_move} should be legal");
    }

    #[test]
    fn usi_go_movetime_depth_uses_depth_as_cap() {
        assert_eq!(
            parse_usi_go("go movetime 100 depth 5", 64).expect("go should parse"),
            UsiSearchBudget::Movetime {
                max_depth: 5,
                millis: 100
            }
        );
        assert_eq!(
            parse_usi_go("go movetime 100", 64).expect("go should parse"),
            UsiSearchBudget::Movetime {
                max_depth: 64,
                millis: 100
            }
        );
    }

    #[test]
    fn usi_go_nodes_parses_and_rejects_mixed_budgets() {
        assert_eq!(
            parse_usi_go("go nodes 50000", 64).expect("go nodes should parse"),
            UsiSearchBudget::Nodes(50_000)
        );
        let error = parse_usi_go("go nodes 50000 depth 3", 64)
            .expect_err("nodes and depth should be mutually exclusive");
        assert!(error.contains("mutually exclusive"));
        let error = parse_usi_go("go nodes 0", 64).expect_err("zero nodes should fail");
        assert!(error.contains("greater than 0"));
    }

    #[test]
    fn usi_session_node_budget_returns_legal_deterministic_fallback() {
        let mut first = UsiSession::default();
        let first_output = first.handle_line("go nodes 1");
        assert_eq!(first_output.len(), 2);
        assert!(first_output[0].contains("requestedBudgetNodes 1"));
        assert!(first_output[0].contains("consumedBudgetNodes 1"));
        assert!(first_output[0].contains("alphaBetaNodes 1"));
        assert!(first_output[0].contains("incompleteIterations 1"));
        assert!(first_output[0].contains("fallback 1"));
        let first_move = first_output[1]
            .strip_prefix("bestmove ")
            .expect("expected bestmove")
            .to_string();

        let mut second = UsiSession::default();
        let second_output = second.handle_line("go nodes 1");
        assert_eq!(second_output[1], format!("bestmove {first_move}"));
        let board = Board::from_sfen(haitaka::SFEN_STARTPOS).expect("startpos should parse");
        assert!(board.is_legal(Move::from_str(&first_move).expect("fallback should be a move")));
    }

    #[test]
    fn usi_session_accepts_hash_option() {
        let mut session = UsiSession::default();
        let output = session.handle_line("setoption name Hash value 16");

        assert!(output.is_empty(), "unexpected output: {output:?}");
    }

    #[test]
    fn usi_session_reports_unsupported_setoption() {
        let mut session = UsiSession::default();
        let output = session.handle_line("setoption name Unknown value 16");

        assert_eq!(output.len(), 1);
        assert!(output[0].contains("unsupported option"));
    }

    #[cfg(any(
        feature = "annan",
        not(any(
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen"
        ))
    ))]
    fn assert_legal_best_move(sfen: &str, depth: u8) {
        let board = Board::from_sfen(sfen).unwrap();
        let best = search_impl(sfen, depth)
            .unwrap()
            .best_move
            .expect("expected a legal move");
        let mv: Move = best.parse().unwrap();
        assert!(
            board.is_legal(mv),
            "best move {best} should be legal for {sfen}"
        );
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn returns_legal_move_for_start_position() {
        assert_legal_best_move(
            "lnsgkgsnl/1r5b1/ppppppppp/9/9/9/PPPPPPPPP/1B5R1/LNSGKGSNL b - 1",
            2,
        );
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn returns_legal_move_for_handicap_position() {
        assert_legal_best_move(
            "2sgkgs2/9/ppppppppp/9/9/9/PPPPPPPPP/1B5R1/LNSGKGSNL w - 2",
            2,
        );
    }

    #[test]
    #[cfg(feature = "annan")]
    fn returns_legal_move_for_annan_start_position() {
        assert_legal_best_move(haitaka::SFEN_STARTPOS, 2);
    }

    #[test]
    #[cfg(feature = "oute")]
    fn immediate_win_is_scored_as_terminal_loss_for_side_to_move() {
        let sfen = "4k4/9/9/9/9/9/4R4/9/4K4 w - 1";
        let board: Board = sfen.parse().unwrap();
        assert_eq!(
            terminal_score_for_side_to_move(&board, 3),
            Some(-MATE_SCORE + 3)
        );
        assert_eq!(best_move_impl(sfen, 2).unwrap(), None);
    }

    #[test]
    #[cfg(feature = "shihonkangen")]
    fn capital_return_loss_is_scored_as_a_win_for_side_to_move() {
        let mut board: Board = "4k4/9/9/Rp7/9/9/9/9/4K4 b RBGS 1".parse().unwrap();
        board.play("9d8d".parse().unwrap());

        assert_eq!(
            terminal_score_for_side_to_move(&board, 3),
            Some(MATE_SCORE - 3)
        );
        #[cfg(not(target_arch = "wasm32"))]
        {
            let summary = search_board_impl_handcrafted_with_node_budget_in_workspace(
                &board,
                1,
                1,
                &mut SearchWorkspace::default(),
            )
            .unwrap();
            assert_eq!(summary.best_score, Some(MATE_SCORE));
            assert_eq!(summary.best_move, None);
            assert_eq!(summary.total_nodes, 0);
        }
    }

    #[test]
    #[cfg(feature = "ningenshogi")]
    fn human_shogi_illegal_mater_is_scored_as_a_win_for_side_to_move() {
        let mut board: Board = "3pkp3/R8/p8/5K3/9/9/8P/9/9 b - 1".parse().unwrap();
        board.play("4d4c".parse().unwrap());
        board.play("9c9d".parse().unwrap());
        board.play("9b5b".parse().unwrap());

        assert_eq!(terminal_score_for_side_to_move(&board, 3), None);
        assert_eq!(no_legal_moves_terminal_score(&board, 3), MATE_SCORE - 3);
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
    #[cfg(not(feature = "fushiyo"))]
    fn returns_none_when_side_to_move_has_no_legal_move() {
        let sfen = "lns4+Rl/1r1g5/p1p1pSp1p/1p1p1p3/8k/7NG/PPPPPPP1P/1B7/LNSGKGSNL w B2p 26";
        assert_eq!(best_move_impl(sfen, 2).unwrap(), None);
    }

    #[test]
    #[cfg(not(feature = "oute"))]
    fn prefers_capturing_a_hanging_rook_in_a_simple_tactical_position() {
        let sfen = "9/9/k8/9/4Rr3/9/9/9/4K4 b - 1";
        assert_eq!(best_move_impl(sfen, 1).unwrap().as_deref(), Some("5e4e"));
    }

    #[test]
    fn reports_search_statistics() {
        let summary = search_impl(haitaka::SFEN_STARTPOS, 1).unwrap();
        assert!(summary.states > 0);
        assert!(summary.elapsed_ms >= 0.0);
        assert!(summary.nps >= 0.0);
        assert!(summary.best_move.is_some());
        assert!(summary.tt_stats.tt_probes > 0);
        assert!(summary.tt_stats.tt_stores > 0);
        assert!(summary.tt_stats.tt_hashfull <= 1000);
        assert!(summary.ordering_stats.history_move_tries > 0);
        assert!(summary.qsearch_stats.qnodes > 0);
    }

    #[test]
    fn fixed_node_search_is_exact_and_deterministic() {
        let board = Board::startpos();
        let mut first_workspace = SearchWorkspace::default();
        let first = search_board_impl_handcrafted_with_node_budget_in_workspace(
            &board,
            5_000,
            64,
            &mut first_workspace,
        )
        .unwrap();
        let mut second_workspace = SearchWorkspace::default();
        let second = search_board_impl_handcrafted_with_node_budget_in_workspace(
            &board,
            5_000,
            64,
            &mut second_workspace,
        )
        .unwrap();

        assert!(first.exhausted);
        assert_eq!(first.total_nodes, 5_000);
        assert_eq!(
            first.total_nodes,
            first.alpha_beta_nodes + first.qsearch_nodes
        );
        assert!(first.best_move.is_some());
        assert_eq!(first.best_move, second.best_move);
        assert_eq!(first.best_score, second.best_score);
        assert_eq!(first.completed_depth, second.completed_depth);
        assert_eq!(first.alpha_beta_nodes, second.alpha_beta_nodes);
        assert_eq!(first.qsearch_nodes, second.qsearch_nodes);
        assert_eq!(first.total_nodes, second.total_nodes);
        assert_eq!(first.total_nodes, first.node_limit);
        assert!(first.cap_hits > 0);
        assert_eq!(first.incomplete_iterations, 1);
    }

    #[test]
    fn iteration_stop_factor_returns_the_last_completed_iteration_unchanged() {
        let board = Board::startpos();
        let search = |max_depth: u8, factor: Option<u32>| {
            let mut workspace = SearchWorkspace::default();
            workspace.set_iteration_stop_factor(factor);
            search_board_impl_handcrafted_with_node_budget_in_workspace(
                &board,
                20_000,
                max_depth,
                &mut workspace,
            )
            .unwrap()
        };
        let plain = search(64, None);
        for factor in [2, 5, u32::MAX] {
            let stopped = search(64, Some(factor));
            assert!(stopped.completed_depth >= 1);
            assert!(stopped.completed_depth <= plain.completed_depth);
            assert!(stopped.total_nodes <= 20_000);
            if stopped.incomplete_iterations == 0 {
                // Stopping early is the same as capping the depth at the last
                // completed iteration: same move, score and nodes.
                let capped = search(stopped.completed_depth, None);
                assert!(!stopped.exhausted);
                assert_eq!(stopped.best_move, capped.best_move);
                assert_eq!(stopped.best_score, capped.best_score);
                assert_eq!(stopped.total_nodes, capped.total_nodes);
            }
        }
        let first_only = search(64, Some(u32::MAX));
        assert_eq!(first_only.completed_depth, 1);
        assert_eq!(first_only.incomplete_iterations, 0);
    }

    #[test]
    #[cfg(not(feature = "fushiyo"))]
    fn fixed_node_search_scores_root_no_legal_move_as_completed_terminal() {
        let board = Board::from_sfen(
            "lns4+Rl/1r1g5/p1p1pSp1p/1p1p1p3/8k/7NG/PPPPPPP1P/1B7/LNSGKGSNL w B2p 26",
        )
        .unwrap();
        assert_eq!(board.status(), GameStatus::Won);
        let mut workspace = SearchWorkspace::default();
        let summary = search_board_impl_handcrafted_with_node_budget_in_workspace(
            &board,
            250_000,
            64,
            &mut workspace,
        )
        .unwrap();

        assert_eq!(summary.best_move, None);
        assert_eq!(summary.best_score, Some(-MATE_SCORE));
        assert_eq!(summary.completed_depth, 1);
        assert_eq!(summary.incomplete_iterations, 0);
        assert_eq!(summary.total_nodes, 0);
        assert_eq!(
            summary.root_result.last_completed_iteration_value,
            Some(-MATE_SCORE)
        );
    }

    #[test]
    fn fixed_node_search_reports_a_marked_emergency_move_before_any_child_finishes() {
        let board = Board::startpos();
        let mut workspace = SearchWorkspace::default();
        let summary = search_board_impl_handcrafted_with_node_budget_in_workspace(
            &board,
            1,
            SEARCH_NODE_BUDGET_MAX_DEPTH,
            &mut workspace,
        )
        .unwrap();

        assert_eq!(summary.completed_depth, 0);
        assert_eq!(summary.incomplete_iterations, 1);
        assert!(summary.cap_hits > 0);
        assert_eq!(summary.total_nodes, 1);
        assert!(summary.best_move.is_some());
        assert_eq!(summary.best_move, summary.root_result.play_move_best_so_far);
        assert!(!summary.root_result.play_move_was_searched);
        assert!(summary.root_result.emergency_fallback_used);
        assert!(!summary.root_result.missing_move);
        assert_eq!(summary.root_result.last_completed_iteration_value, None);
    }

    #[test]
    #[cfg(feature = "anhoku")]
    fn ten_thousand_node_search_completes_a_root_child_before_pathological_qsearch() {
        // This replay relies on Anhoku donor moves and is illegal under other variants.
        let mut board = Board::from_sfen(
            "l1n1k1snl/1r2gg1b1/ppsp1pp1p/2p1p2p1/8P/P5P2/1PPPPP1P1/LBGS1K1R1/1N3GSNL b - 17",
        )
        .unwrap();
        let moves = [
            "7g7f", "3c3d", "4g4f", "2b8h+", "7h8h", "B*7g", "B*9e", "7g5e+", "6g6f", "5e4f",
            "4h3h", "8c8d", "7f7e", "4f2h", "3i2h", "7d7e", "9f6c+", "7a6c", "B*7a", "R*6d",
            "P*9f", "8b7b", "9f6c+", "7b6c", "9h9f", "8d8e", "N*7b", "6d6f", "7b6c+", "5b6c",
            "9f8e", "6f3f", "3h4g", "3f9f", "9e7g", "N*5e", "4g3g", "7e7f", "7g8f", "9f9g+",
            "8e8c+", "9g8h", "7a2f+", "2d2e", "R*8a", "G*6a", "8c7c", "P*6b", "S*5b", "5a5b",
            "8f5c+", "5b4a", "7c6c", "S*4f", "3g3f", "2e2f", "8a6a+", "4a3b", "P*3c", "3b2b",
            "G*7i", "B*4g", "3f2f", "8h8g", "P*8h", "P*2e", "2f1f", "6b6c", "8h8g", "P*8a",
            "3c3b+", "2b3b",
        ];
        for usi in moves {
            let mv = Move::from_str(usi).unwrap();
            assert!(board.is_legal(mv), "illegal replay move {usi}");
            board.play_unchecked(mv);
        }

        let mut workspace = SearchWorkspace::default();
        let summary = search_board_impl_handcrafted_with_node_budget_in_workspace(
            &board,
            10_000,
            SEARCH_NODE_BUDGET_MAX_DEPTH,
            &mut workspace,
        )
        .unwrap();

        assert!(summary.root_result.play_move_was_searched);
        assert!(!summary.root_result.emergency_fallback_used);
        assert_eq!(summary.completed_depth, 0);
        assert_eq!(
            summary
                .root_result
                .completed_root_moves_in_interrupted_iteration,
            1
        );
        assert!(summary.root_result.partial_root_state);
        assert_eq!(summary.total_nodes, 10_000);
    }

    #[test]
    fn training_trace_does_not_change_fixed_node_search() {
        let board = Board::startpos();
        let mut normal_workspace = SearchWorkspace::default();
        let normal = search_board_impl_handcrafted_with_node_budget_in_workspace(
            &board,
            5_000,
            64,
            &mut normal_workspace,
        )
        .unwrap();
        let mut traced_workspace = SearchWorkspace::default();
        let (traced, trace) =
            search_board_impl_handcrafted_with_node_budget_and_training_trace_in_workspace(
                &board,
                5_000,
                64,
                &mut traced_workspace,
            )
            .unwrap();

        assert_eq!(normal.best_move, traced.best_move);
        assert_eq!(normal.best_score, traced.best_score);
        assert_eq!(normal.completed_depth, traced.completed_depth);
        assert_eq!(normal.alpha_beta_nodes, traced.alpha_beta_nodes);
        assert_eq!(normal.qsearch_nodes, traced.qsearch_nodes);
        assert_eq!(normal.total_nodes, traced.total_nodes);
        assert!(trace.is_some());
    }

    #[test]
    #[cfg(feature = "anhoku")]
    fn missing_trace_is_confined_to_rejectable_anhoku_mate_position() {
        let board = Board::from_sfen(
            "n2+Rgks1l/l1G3g2/ppp1+Sp2p/6pR1/1P7/4P4/P1PPnPP1P/5GK2/L+p1s2SNL b N3P2b 53",
        )
        .unwrap();
        let mut workspace = SearchWorkspace::default();
        let (summary, trace) =
            search_board_impl_handcrafted_with_node_budget_and_training_trace_in_workspace(
                &board,
                50_000,
                64,
                &mut workspace,
            )
            .unwrap();

        assert!(summary.completed_depth > 0);
        assert!(
            summary
                .best_score
                .is_some_and(|score| score.abs() >= SEARCH_MATE_SCORE_THRESHOLD)
        );
        assert!(trace.as_ref().is_none_or(|trace| trace.terminal));
    }

    #[test]
    fn fixed_node_search_respects_depth_cap_without_spending_the_budget() {
        let board = Board::startpos();
        let mut workspace = SearchWorkspace::default();
        let summary = search_board_impl_handcrafted_with_node_budget_in_workspace(
            &board,
            1_000_000,
            1,
            &mut workspace,
        )
        .unwrap();

        assert_eq!(summary.completed_depth, 1);
        assert!(!summary.exhausted);
        assert!(summary.total_nodes < summary.node_limit);
        assert_eq!(
            summary.total_nodes,
            summary.alpha_beta_nodes + summary.qsearch_nodes
        );
    }

    #[test]
    #[cfg(not(feature = "oute"))]
    fn qsearch_training_trace_is_deterministic() {
        let board = Board::from_sfen("9/9/k8/9/4Rr3/9/9/9/4K4 b - 1").unwrap();
        let first = qsearch_handcrafted_trace(&board);
        let second = qsearch_handcrafted_trace(&board);

        assert_eq!(first, second);
        assert!(!first.1.terminal);
        assert!(first.1.root_ply_distance > 0);
        assert!(first.1.leaf_board.checkers().is_empty());
        assert_eq!(
            first.1.static_eval,
            static_handcrafted_eval(&first.1.leaf_board)
        );
        assert!(!first.1.leaf_board.has(Color::White, Piece::Rook));
    }

    #[test]
    #[cfg(not(feature = "oute"))]
    fn qsearch_training_trace_follows_promotions_and_check_evasions() {
        let promotion = Board::from_sfen("4k4/9/4S4/9/9/9/9/9/4K4 b - 1").unwrap();
        let (_, promotion_trace) = qsearch_handcrafted_trace(&promotion);
        assert!(promotion_trace.root_ply_distance > 0);
        assert!(promotion_trace.leaf_board.has(Color::Black, Piece::PSilver));
        assert_eq!(
            promotion_trace.static_eval,
            static_handcrafted_eval(&promotion_trace.leaf_board)
        );

        let in_check = Board::from_sfen("9/9/9/9/9/9/9/8k/3rK4 b - 1").unwrap();
        assert!(!in_check.checkers().is_empty());
        let (_, evasion_trace) = qsearch_handcrafted_trace(&in_check);
        assert!(evasion_trace.root_ply_distance > 0);
        assert!(!evasion_trace.terminal);
        assert!(evasion_trace.leaf_board.checkers().is_empty());
        assert_eq!(
            evasion_trace.static_eval,
            static_handcrafted_eval(&evasion_trace.leaf_board)
        );
    }

    #[test]
    #[cfg(not(any(feature = "fushiyo", feature = "oute")))]
    fn qsearch_soft_cap_training_trace_matches_selected_score() {
        let fixtures = [
            ("evasion", "9/9/9/9/9/9/9/8k/3rK4 b - 1", true),
            ("capture", "9/9/k8/9/4Rr3/9/9/9/4K4 b - 1", true),
            ("quiet check", "9/9/4k4/9/4G4/9/9/9/4K4 b r 1", true),
            (
                "quiet check stand pat",
                "4k4/9/9/9/9/9/9/9/4K4 b R 1",
                false,
            ),
        ];
        for (name, sfen, selects_child) in fixtures {
            let board = Board::from_sfen(sfen).unwrap();
            for node_limit in 1..=16 {
                let mut tt = TranspositionTable::default();
                let mut ordering = SearchOrdering::default();
                let mut ctx = handcrafted_context(
                    &board,
                    &mut tt,
                    &mut ordering,
                    QsearchLimits {
                        node_limit,
                        check_budget: 1,
                        ..qsearch_limits()
                    },
                );
                ctx.training_trace = Some(TrainingTraceCollector::default());
                let score =
                    quiescence(&board, -INF_SCORE, INF_SCORE, 0, 0, 1, &mut ctx, None).unwrap();
                if node_limit == 1 {
                    assert!(ctx.qsearch_soft_cap_reached, "{name} at cap {node_limit}");
                }
                let trace = ctx
                    .training_trace
                    .as_ref()
                    .unwrap()
                    .root()
                    .unwrap_or_else(|| panic!("missing {name} trace at cap {node_limit}"));
                let root_score = if trace.root_ply_distance % 2 == 0 {
                    trace.static_eval
                } else {
                    -trace.static_eval
                };
                assert_eq!(score, root_score, "stale {name} trace at cap {node_limit}");
                if !trace.terminal {
                    assert_eq!(
                        trace.static_eval,
                        static_handcrafted_eval(&trace.leaf_board)
                    );
                }
                if name.starts_with("quiet check") {
                    assert!(ctx.qsearch_stats.qsearch_check_move_tries > 0);
                }
                if node_limit == 1 {
                    if selects_child {
                        assert_eq!(trace.root_ply_distance, 1, "{name} capped child");
                        let picked = if !board.checkers().is_empty() {
                            QsearchMovePicker::new_evasions(&board).next().unwrap()
                        } else if name == "capture" {
                            QsearchMovePicker::new_tactical(&board).next().unwrap()
                        } else {
                            assert!(QsearchMovePicker::new_tactical(&board).next().is_none());
                            QsearchMovePicker::new_quiet_checks(&board).next().unwrap()
                        };
                        let mut child = board.clone();
                        child.play_unchecked(picked.mv);
                        assert_eq!(
                            trace.leaf_board, child,
                            "{name} must trace the selected child"
                        );
                    } else {
                        assert_eq!(trace.root_ply_distance, 0);
                        assert_eq!(trace.leaf_board, board, "retain the better stand-pat leaf");
                    }
                }
            }
        }
    }

    #[test]
    fn qsearch_limits_match_variant_family() {
        let limits = qsearch_limits();
        if cfg!(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )) {
            assert_eq!(limits.max_ply, 6);
            assert_eq!(limits.check_budget, 0);
            assert_eq!(limits.node_limit, 250_000);
            assert_eq!(limits.delta_margin, 500);
            assert_eq!(limits.delta_min_qply, u8::MAX);
        } else if cfg!(all(
            feature = "annan",
            feature = "search-variant-experiments"
        )) {
            assert_eq!(
                limits,
                QsearchLimits {
                    delta_min_qply: u8::MAX,
                    ..DEFAULT_QSEARCH_LIMITS
                }
            );
        } else {
            assert_eq!(limits, DEFAULT_QSEARCH_LIMITS);
            assert_eq!(limits.delta_margin, 300);
            assert_eq!(limits.delta_min_qply, 1);
        }
    }

    #[test]
    fn qsearch_quiet_leaf_matches_static_eval() {
        let board = Board::from_sfen("4k4/9/9/9/9/9/9/9/4K4 b - 1").unwrap();
        let static_eval = static_handcrafted_eval(&board);
        let limits = qsearch_limits();
        let (qscore, stats) =
            qsearch_handcrafted(&board, 0, limits.check_budget, limits.node_limit);

        assert_eq!(qscore, static_eval);
        assert_eq!(stats.qnodes, 1);
        assert_eq!(stats.qsearch_max_ply, 0);
    }

    #[test]
    fn qsearch_expands_tactical_captures() {
        let board = Board::from_sfen("9/9/k8/9/4Rr3/9/9/9/4K4 b - 1").unwrap();
        let static_eval = static_handcrafted_eval(&board);
        let limits = qsearch_limits();
        let (qscore, stats) =
            qsearch_handcrafted(&board, 0, limits.check_budget, limits.node_limit);

        assert!(stats.qnodes > 1, "expected qsearch to search capture nodes");
        assert!(
            qscore > static_eval,
            "expected capture qscore {qscore} to improve on static eval {static_eval}"
        );
    }

    #[test]
    #[cfg(not(feature = "oute"))]
    fn qsearch_in_check_searches_evasions_without_stand_pat() {
        let board = Board::from_sfen("9/9/9/9/9/9/9/8k/3rK4 b - 1").unwrap();
        assert!(!board.checkers().is_empty());

        let limits = qsearch_limits();
        let (_, stats) = qsearch_handcrafted(&board, 0, limits.check_budget, limits.node_limit);
        assert!(stats.qnodes > 1, "expected qsearch to search evasions");
    }

    #[test]
    #[cfg(not(feature = "fushiyo"))]
    fn qsearch_check_budget_controls_quiet_check_search() {
        let board = Board::from_sfen("4k4/9/9/9/9/9/9/9/4K4 b R 1").unwrap();

        let limits = qsearch_limits();
        let (_, no_checks) = qsearch_handcrafted(&board, 0, 0, limits.node_limit);
        let (_, with_checks) = qsearch_handcrafted(&board, 0, 1, limits.node_limit);

        assert_eq!(no_checks.qsearch_check_move_tries, 0);
        assert!(
            with_checks.qsearch_check_move_tries > 0,
            "expected qsearch to try quiet checking moves"
        );
    }

    #[test]
    fn qsearch_caps_are_reported() {
        let board = Board::from_sfen("4k4/9/9/9/9/9/9/9/4K4 b - 1").unwrap();
        let static_eval = static_handcrafted_eval(&board);

        let limits = qsearch_limits();
        let (node_capped, node_stats) = qsearch_handcrafted(&board, 0, limits.check_budget, 0);
        assert_eq!(node_capped, static_eval);
        assert_eq!(node_stats.qsearch_cap_hits, 1);

        let (ply_capped, ply_stats) = qsearch_handcrafted(
            &board,
            limits.max_ply,
            limits.check_budget,
            limits.node_limit,
        );
        assert_eq!(ply_capped, static_eval);
        assert_eq!(ply_stats.qsearch_cap_hits, 1);
    }

    #[test]
    #[cfg(not(feature = "fushiyo"))]
    fn qsearch_delta_pruning_is_reported_for_narrow_windows() {
        let board = Board::from_sfen("9/9/k8/9/4Rr3/9/9/9/4K4 b - 1").unwrap();
        let limits = qsearch_limits();
        if limits.delta_min_qply == u8::MAX {
            let (_, stats) = qsearch_handcrafted_window(
                &board,
                INF_SCORE - 1,
                INF_SCORE,
                2,
                limits.check_budget,
                limits.node_limit,
            );
            assert_eq!(stats.qsearch_delta_prunes, 0);
            return;
        }

        let (_, stats) = qsearch_handcrafted_window(
            &board,
            INF_SCORE - 1,
            INF_SCORE,
            limits.delta_min_qply,
            limits.check_budget,
            limits.node_limit,
        );

        assert!(
            stats.qsearch_delta_prunes > 0,
            "expected narrow-window qsearch to delta-prune at min qply"
        );
    }

    #[test]
    fn qsearch_root_qply_never_delta_prunes() {
        let board = Board::from_sfen("9/9/k8/9/4Rr3/9/9/9/4K4 b - 1").unwrap();
        let limits = qsearch_limits();

        let (_, stats) =
            qsearch_handcrafted_window(&board, INF_SCORE - 1, INF_SCORE, 0, limits.check_budget, 1);

        assert_eq!(stats.qsearch_delta_prunes, 0);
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
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    #[cfg(not(any(feature = "fushiyo", feature = "oute")))]
    fn qsearch_tactical_fixture_suite_pins_best_moves_and_scores() {
        struct TacticalFixture {
            name: &'static str,
            sfen: &'static str,
            expected_best_move: &'static str,
            expected_score: i32,
            expected_qscore: i32,
            min_qnodes: u64,
        }

        let fixtures = [
            TacticalFixture {
                name: "hanging_rook_capture",
                sfen: "9/9/k8/9/4Rr3/9/9/9/4K4 b - 1",
                expected_best_move: "5e4e",
                expected_score: 1788,
                expected_qscore: 1788,
                min_qnodes: 2,
            },
            TacticalFixture {
                name: "silver_promotion",
                sfen: "4k4/9/4S4/9/9/9/9/9/4K4 b - 1",
                expected_best_move: "5c4d+",
                expected_score: 562,
                expected_qscore: 562,
                min_qnodes: 2,
            },
            TacticalFixture {
                name: "bishop_promotion",
                sfen: "4k4/9/4B4/9/9/9/9/9/4K4 b - 1",
                expected_best_move: "5c4d+",
                expected_score: 938,
                expected_qscore: 938,
                min_qnodes: 2,
            },
        ];

        let limits = qsearch_limits();
        for fixture in fixtures {
            let board = Board::from_sfen(fixture.sfen).unwrap();
            let summary = search_board_impl_handcrafted(&board, 1).unwrap();
            assert_eq!(
                summary.best_move.as_deref(),
                Some(fixture.expected_best_move),
                "{} best move changed",
                fixture.name
            );
            assert_eq!(
                summary.best_score,
                Some(fixture.expected_score),
                "{} root score changed",
                fixture.name
            );
            assert!(
                summary.qsearch_stats.qnodes >= fixture.min_qnodes,
                "{} should exercise qsearch, got {:?}",
                fixture.name,
                summary.qsearch_stats
            );

            let (qscore, qstats) =
                qsearch_handcrafted(&board, 0, limits.check_budget, limits.node_limit);
            assert_eq!(
                qscore, fixture.expected_qscore,
                "{} direct qsearch score changed",
                fixture.name
            );
            assert!(
                qstats.qnodes >= fixture.min_qnodes,
                "{} direct qsearch should search tactical leaves, got {:?}",
                fixture.name,
                qstats
            );
        }
    }

    #[test]
    fn tt_score_conversion_round_trips() {
        for ply in [0, 1, 17, 63] {
            for score in [
                0,
                123,
                -456,
                MATE_SCORE - 3,
                -MATE_SCORE + 5,
                MATE_TT_THRESHOLD,
                -MATE_TT_THRESHOLD,
            ] {
                assert_eq!(score_from_tt(score_to_tt(score, ply), ply), score);
            }
        }
    }

    #[test]
    fn tiny_hash_search_returns_legal_move() {
        let board = Board::from_sfen(haitaka::SFEN_STARTPOS).unwrap();
        let mut tt = TranspositionTable::new(1);
        let summary = search_board_with_strategy_and_tt(
            &board,
            2,
            EvaluationStrategy::Handcrafted,
            None,
            &mut tt,
        )
        .unwrap();
        let best = summary.best_move.expect("expected best move");
        let mv = Move::from_str(&best).expect("best move should parse");
        assert!(board.is_legal(mv), "{best} should be legal");
    }

    #[test]
    fn workspace_handcrafted_search_matches_global_search() {
        let board = Board::from_sfen(haitaka::SFEN_STARTPOS).unwrap();
        let global = search_board_impl_handcrafted(&board, 1).unwrap();
        let mut workspace = SearchWorkspace::default();
        let local = search_board_impl_handcrafted_in_workspace(&board, 1, &mut workspace).unwrap();

        assert_eq!(local.best_move, global.best_move);
        assert_eq!(local.best_score, global.best_score);
    }

    #[test]
    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    fn iterative_search_reuses_tt_between_depths() {
        let summary =
            search_iterative_deepening_impl_with_dfpn_mode(haitaka::SFEN_STARTPOS, 2, 0, false)
                .unwrap();
        assert_eq!(summary.completed_depth, 2);
        assert!(
            summary.tt_stats.tt_hits > 0,
            "expected TT hits from previous iteration, got {:?}",
            summary.tt_stats
        );
        assert!(
            summary.ordering_stats.hash_move_tries > 0,
            "expected hash move tries from previous iteration, got {:?}",
            summary.ordering_stats
        );
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn reference_fixed_depth_score(
        board: &Board,
        depth: u8,
        qsearch_limits: QsearchLimits,
    ) -> Option<i32> {
        if terminal_score_for_side_to_move(board, 0).is_some() {
            return None;
        }

        let moves = reference_ordered_moves(board);
        if moves.is_empty() {
            return None;
        }

        let mut alpha = -INF_SCORE;
        let beta = INF_SCORE;
        let mut best_score = -INF_SCORE;
        for mv in moves {
            let mut child = board.clone();
            child.play_unchecked(mv);
            let score = if let Some(terminal) = terminal_score_for_side_to_move(&child, 1) {
                -terminal
            } else {
                -reference_negamax(
                    &child,
                    depth.saturating_sub(1),
                    -beta,
                    -alpha,
                    1,
                    qsearch_limits,
                )
            };
            best_score = best_score.max(score);
            alpha = alpha.max(score);
        }
        Some(best_score)
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn reference_negamax(
        board: &Board,
        depth: u8,
        mut alpha: i32,
        beta: i32,
        ply: i32,
        qsearch_limits: QsearchLimits,
    ) -> i32 {
        if let Some(terminal) = terminal_score_for_side_to_move(board, ply) {
            return terminal;
        }
        if depth == 0 {
            return reference_quiescence(board, alpha, beta, ply, 0, qsearch_limits);
        }

        let moves = reference_ordered_moves(board);
        if moves.is_empty() {
            return no_legal_moves_terminal_score(board, ply);
        }

        let mut best_score = -INF_SCORE;
        for mv in moves {
            let mut child = board.clone();
            child.play_unchecked(mv);
            let score = if let Some(terminal) = terminal_score_for_side_to_move(&child, ply + 1) {
                -terminal
            } else {
                -reference_negamax(&child, depth - 1, -beta, -alpha, ply + 1, qsearch_limits)
            };
            best_score = best_score.max(score);
            alpha = alpha.max(score);
            if alpha >= beta {
                break;
            }
        }
        best_score
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn reference_quiescence(
        board: &Board,
        mut alpha: i32,
        beta: i32,
        ply: i32,
        qply: u8,
        qsearch_limits: QsearchLimits,
    ) -> i32 {
        if let Some(terminal) = terminal_score_for_side_to_move(board, ply) {
            return terminal;
        }
        if qply >= qsearch_limits.max_ply {
            return reference_handcrafted_eval(board, ply);
        }

        let in_check = !haitaka::hand_rules::allows_ignored_check() && !board.checkers().is_empty();
        let mut stand_pat_for_delta = None;
        if !in_check {
            let stand_pat = reference_handcrafted_eval(board, ply);
            if stand_pat >= beta {
                return stand_pat;
            }
            alpha = alpha.max(stand_pat);
            stand_pat_for_delta = Some(stand_pat);
        }

        let mut searched_move = false;
        let mut tactical_picker = if in_check {
            QsearchMovePicker::new_evasions(board)
        } else {
            QsearchMovePicker::new_tactical(board)
        };
        while let Some(picked) = tactical_picker.next() {
            let mv = picked.mv;
            if let Some(stand_pat) = stand_pat_for_delta {
                if qply >= qsearch_limits.delta_min_qply
                    && stand_pat
                        .saturating_add(picked.tactical_score.optimistic_delta)
                        .saturating_add(qsearch_limits.delta_margin)
                        <= alpha
                {
                    continue;
                }
            }
            searched_move = true;
            let mut child = board.clone();
            child.play_unchecked(mv);
            let score = if let Some(terminal) = terminal_score_for_side_to_move(&child, ply + 1) {
                -terminal
            } else {
                -reference_quiescence(&child, -beta, -alpha, ply + 1, qply + 1, qsearch_limits)
            };
            if score >= beta {
                return score;
            }
            alpha = alpha.max(score);
        }

        if in_check {
            return if searched_move {
                alpha
            } else {
                no_legal_moves_terminal_score(board, ply)
            };
        }

        if qsearch_limits.check_budget > 0 && qply == 0 {
            let mut check_picker = QsearchMovePicker::new_quiet_checks(board);
            while let Some(picked) = check_picker.next() {
                let mv = picked.mv;
                let mut child = board.clone();
                child.play_unchecked(mv);
                let score = if let Some(terminal) = terminal_score_for_side_to_move(&child, ply + 1)
                {
                    -terminal
                } else {
                    -reference_quiescence(
                        &child,
                        -beta,
                        -alpha,
                        ply + 1,
                        qply + 1,
                        QsearchLimits {
                            check_budget: qsearch_limits.check_budget - 1,
                            ..qsearch_limits
                        },
                    )
                };
                if score >= beta {
                    return score;
                }
                alpha = alpha.max(score);
            }
        }

        alpha
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn reference_handcrafted_eval(board: &Board, ply: i32) -> i32 {
        if let Some(terminal) = terminal_score_for_side_to_move(board, ply) {
            return terminal;
        }
        let us = board.side_to_move();
        let our_mobility = count_legal_moves(board) as i32;
        if our_mobility == 0 {
            return no_legal_moves_terminal_score(board, ply);
        }
        let them = !us;
        (material_score(board, us) - material_score(board, them)
            + i64::from(MOBILITY_WEIGHT)
                * i64::from(our_mobility - opponent_mobility(board) as i32))
        .clamp(-28_000, 28_000) as i32
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn reference_ordered_moves(board: &Board) -> Vec<Move> {
        let mut moves = Vec::new();
        board.generate_moves(|piece_moves| {
            moves.extend(piece_moves);
            false
        });
        moves.sort_unstable_by_key(|mv| reference_move_order_key(board, *mv));
        moves
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn reference_move_order_key(
        board: &Board,
        mv: Move,
    ) -> (Reverse<i32>, Reverse<u8>, u8, u8, u8) {
        (
            Reverse(reference_capture_value(board, mv)),
            Reverse(u8::from(mv.is_promotion())),
            u8::from(mv.is_drop()),
            mv.to() as u8,
            reference_from_or_piece_index(mv),
        )
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn reference_capture_value(board: &Board, mv: Move) -> i32 {
        match mv {
            Move::BoardMove { to, .. } => board
                .color_on(to)
                .filter(|color| *color != board.side_to_move())
                .and_then(|_| board.piece_on(to))
                .map(piece_value)
                .unwrap_or(0),
            Move::Drop { .. } => 0,
        }
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    const fn reference_from_or_piece_index(mv: Move) -> u8 {
        match mv {
            Move::BoardMove { from, .. } => from as u8,
            Move::Drop { piece, .. } => piece as u8,
        }
    }

    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    const ORDERING_TEST_OPENINGS: [&str; 4] = [
        "lnsg1gsnl/1r2k2b1/1ppppp+Bpp/p8/9/2P6/PP1PPPPPP/7R1/LNSGKGSNL b P 5",
        "lnsgkgsnl/2r4b1/ppppp1ppp/5p3/7P1/9/PPPPPPP1P/1B5R1/LNSGKGSNL b - 5",
        "lnsgk1snl/1r4gb1/pp1pppppp/2p6/9/9/PPPPPPPPP/1B2GK1R1/LNSG2SNL b - 5",
        "lns1k1snl/1r1g1g1b1/ppppppppp/9/9/9/PPPPPPPPP/1B1RK4/LNSG1GSNL b - 5",
    ];

    #[test]
    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn fixed_depth_ordering_matches_reference_scores_on_representative_openings() {
        let depths: &[u8] = if cfg!(feature = "tenjiku-mate") {
            &[2]
        } else if cfg!(any(
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen"
        )) {
            &[3]
        } else {
            &[4, 5]
        };

        for sfen in ORDERING_TEST_OPENINGS {
            let board = Board::from_sfen(sfen).unwrap();
            let qsearch_limits = qsearch_limits_without_delta_pruning();
            for &depth in depths {
                let actual = exact_fixed_depth_score(&board, depth, qsearch_limits);
                let reference = reference_fixed_depth_score(&board, depth, qsearch_limits);
                assert_eq!(
                    actual, reference,
                    "fixed-depth score diverged at depth {depth} for {sfen}",
                );
            }
        }
    }

    #[test]
    #[cfg(not(feature = "fushiyo"))]
    fn board_native_handcrafted_search_handles_live_check_positions() {
        let board = Board::from_sfen(DFPN_MATE_SFEN).unwrap();
        let checking_child = first_checking_child(&board);
        let strict_sfen = checking_child.to_string();

        let summary = search_board_impl_handcrafted(&checking_child, 1).unwrap();
        assert!(summary.states > 0);
        if let Ok(roundtripped) = search_impl_handcrafted(&strict_sfen, 1) {
            assert_eq!(summary.best_move, roundtripped.best_move);
            assert_eq!(summary.best_score, roundtripped.best_score);
        }
    }

    // The neko run-reflection variants verify king safety by cloning and
    // recomputing for every candidate move, which is correct but far slower, so a
    // fixed 5s budget is not enough to complete depth 3 from the start position.
    // (Performance optimization is deferred; see docs/supported-rules.md.)
    #[test]
    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    fn iterative_search_reaches_requested_depth_when_time_allows() {
        let summary =
            search_iterative_deepening_impl_with_dfpn_mode(haitaka::SFEN_STARTPOS, 3, 0, false)
                .unwrap();
        assert_eq!(summary.completed_depth, 3);
        assert!(!summary.timed_out);
        assert_eq!(summary.iterations.len(), 3);
        assert_eq!(
            summary.best_move,
            summary
                .iterations
                .last()
                .and_then(|it| it.best_move.clone())
        );
        assert!(summary.states > 0);
        assert!(summary.nps >= 0.0);
        assert!(summary.dfpn.is_none());
    }

    #[test]
    fn iterative_search_times_out_before_any_completed_iteration() {
        let summary = search_iterative_deepening_impl_with_deadline(
            haitaka::SFEN_STARTPOS,
            3,
            1,
            Instant::now(),
        )
        .unwrap();

        assert_eq!(summary.completed_depth, 0);
        assert!(summary.timed_out);
        assert!(summary.best_move.is_some());
        assert_eq!(summary.best_move, summary.root_result.play_move_best_so_far);
        assert!(!summary.root_result.play_move_was_searched);
        assert!(summary.root_result.emergency_fallback_used);
        assert!(!summary.root_result.missing_move);
        assert_eq!(summary.root_result.last_completed_iteration_value, None);
        assert!(summary.iterations.is_empty());
        assert_eq!(summary.states, 0);
        assert_eq!(summary.nps, 0.0);
    }

    #[test]
    // In the enemy-donor variants (taimen/haimen) an enemy piece adjacent in the
    // donor axis changes the defender's effective movement, so this standard-shogi
    // mate has a different (still valid) solution and the asserted line no longer
    // matches. The any-color neko variants (nekoneko/yokonekoneko) likewise dissolve
    // the mate via run re-segmentation. The mate-solving itself is exercised by the
    // variant tests elsewhere.
    #[cfg(not(any(
        feature = "taimen",
        feature = "haimen",
        feature = "nekoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    #[cfg(not(feature = "ningenshogi"))]
    #[cfg(not(feature = "fushiyo"))]
    fn iterative_search_uses_dfpn_for_standard_mate() {
        let summary =
            search_iterative_deepening_impl_with_dfpn_mode(DFPN_MATE_SFEN, 4, 0, true).unwrap();

        assert_eq!(summary.completed_depth, 0);
        assert!(!summary.timed_out);
        assert!(summary.iterations.is_empty());
        assert_eq!(summary.best_move.as_deref(), Some("R*1b"));
        let dfpn = summary.dfpn.expect("expected DFPN telemetry");
        assert_eq!(dfpn.status, "mate");
        assert!(dfpn.selected);
        assert_eq!(dfpn.best_move.as_deref(), Some("R*1b"));
    }

    #[test]
    #[cfg(feature = "ningenshogi")]
    fn iterative_search_does_not_select_dfpn_mate_that_loses_human_shogi() {
        let summary =
            search_iterative_deepening_impl_with_dfpn_mode(DFPN_MATE_SFEN, 1, 5_000, true).unwrap();

        assert!(summary.completed_depth > 0);
        assert_ne!(summary.best_move.as_deref(), Some("R*1b"));
        let dfpn = summary.dfpn.expect("expected rejected DFPN telemetry");
        assert_eq!(dfpn.status, "unknown");
        assert!(!dfpn.selected);
    }

    #[test]
    #[cfg(feature = "shihonkangen")]
    fn iterative_search_does_not_select_dfpn_mate_that_loses_capital_return() {
        let board: Board = "3pkp3/4s4/4RK3/9/9/9/9/9/9 b RBGS 1".parse().unwrap();
        let history = PositionHistory::new(board.clone());
        let summary =
            search_board_iterative_deepening_impl_with_history(&board, &history, 1, 5_000).unwrap();

        assert!(summary.completed_depth > 0);
        assert_ne!(summary.best_move.as_deref(), Some("5c5b"));
        assert_ne!(summary.best_move.as_deref(), Some("5c5b+"));
        let dfpn = summary.dfpn.expect("expected rejected DFPN telemetry");
        assert_eq!(dfpn.status, "no_mate");
        assert!(!dfpn.selected);
    }

    #[test]
    #[cfg(feature = "ningenshogi")]
    fn usi_movetime_search_preserves_human_shogi_move_history() {
        let initial = "4k4/R8/9/5K3/9/9/8G/9/9 b 2p 1";
        let moves = [
            "4d4c", "5a6a", "1g1f", "6a5a", "1f1g", "P*6a", "1g1f", "P*4a",
        ];
        let mut session = UsiSession::default();
        let position = format!("position sfen {initial} moves {}", moves.join(" "));
        assert!(session.handle_line(&position).is_empty());

        let output = session.handle_line("go movetime 0 depth 1");

        let mv = output.last().unwrap().strip_prefix("bestmove ").unwrap();
        let mut child = session.board.clone();
        child.play(mv.parse().unwrap());
        assert!(child.unmoved_pieces().is_empty());
        assert_eq!(child.winner(), Some(Color::Black));
    }

    #[test]
    #[cfg(not(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    #[cfg(not(feature = "fushiyo"))]
    fn iterative_search_can_disable_dfpn_short_circuiting() {
        let summary =
            search_iterative_deepening_impl_with_dfpn_mode(DFPN_MATE_SFEN, 1, 5_000, false)
                .unwrap();

        assert!(summary.completed_depth > 0);
        assert!(!summary.timed_out);
        assert!(summary.dfpn.is_none());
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
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    #[cfg(not(any(feature = "shihonkangen", feature = "ningenshogi")))]
    #[cfg(not(feature = "fushiyo"))]
    fn iterative_search_uses_dfpn_tsume_fallback_for_invalid_strict_sfen() {
        let summary =
            search_iterative_deepening_impl("8k/6G2/7B1/9/9/9/9/9/9 b R 1", 4, 5_000).unwrap();

        assert_eq!(summary.completed_depth, 0);
        assert_eq!(
            summary.dfpn.as_ref().map(|dfpn| dfpn.status.as_str()),
            Some("mate")
        );
        assert!(summary.dfpn.as_ref().is_some_and(|dfpn| dfpn.selected));
        assert_eq!(summary.best_move.as_deref(), Some("R*1b"));
    }

    #[test]
    fn iterative_search_preserves_parse_error_when_dfpn_cannot_help() {
        let err = search_iterative_deepening_impl("invalid", 4, 5_000).unwrap_err();
        assert!(err.contains("failed to parse SFEN"));
    }

    #[test]
    #[cfg(not(feature = "fushiyo"))]
    fn dfpn_matches_core_mate_result() {
        let board = Board::from_sfen(DFPN_MATE_SFEN).unwrap();
        let expected = board.dfpn(&DfpnOptions::default());
        let actual = dfpn_impl(DFPN_MATE_SFEN, None, None, 16, 256).unwrap();
        assert_eq!(actual.status, expected.status);
        assert_eq!(actual.pv.first(), expected.pv.first());
    }

    #[test]
    fn dfpn_matches_core_no_mate_result() {
        let board = Board::from_sfen(DFPN_NO_MATE_SFEN).unwrap();
        let expected = board.dfpn(&DfpnOptions::default());
        let actual = dfpn_impl(DFPN_NO_MATE_SFEN, None, None, 16, 256).unwrap();
        assert_eq!(actual.status, expected.status);
        assert_eq!(actual.pv, expected.pv);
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
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    #[cfg(not(any(feature = "shihonkangen", feature = "ningenshogi")))]
    #[cfg(not(feature = "fushiyo"))]
    fn dfpn_parses_tsume_sfens() {
        let result = dfpn_impl(
            "lpg6/3s2R2/1kpppp3/p8/9/P8/2N6/9/9 b BGN 1",
            None,
            None,
            16,
            256,
        )
        .unwrap();
        assert_eq!(result.status.as_str(), "mate");
    }

    #[test]
    fn dfpn_rejects_invalid_sfen() {
        let err = dfpn_impl("invalid", None, None, 16, 256).unwrap_err();
        assert!(err.contains("failed to parse SFEN"));
    }

    #[test]
    #[cfg(feature = "annan")]
    fn dfpn_matches_core_on_specific_annan_problem() {
        let board = parse_dfpn_test_board(DFPN_ANNAN_PROBLEM_SFEN);
        let expected = board.dfpn(&DfpnOptions::default());
        let actual = dfpn_impl(DFPN_ANNAN_PROBLEM_SFEN, None, None, 16, 256).unwrap();
        assert_eq!(actual.status, expected.status);
        assert_eq!(actual.pv.first(), expected.pv.first());
    }

    #[test]
    #[cfg(feature = "annan")]
    fn iterative_search_uses_dfpn_for_annan_mate() {
        let summary = search_iterative_deepening_impl(DFPN_ANNAN_PROBLEM_SFEN, 4, 0).unwrap();

        assert_eq!(summary.completed_depth, 0);
        assert!(!summary.timed_out);
        assert_eq!(summary.best_move.as_deref(), Some("4c1c"));
        assert_eq!(
            summary.dfpn.as_ref().map(|dfpn| dfpn.status.as_str()),
            Some("mate")
        );
        assert!(summary.dfpn.as_ref().is_some_and(|dfpn| dfpn.selected));
    }

    #[test]
    #[cfg(feature = "annan")]
    fn iterative_search_does_not_false_mate_shared_backer_double_check_position() {
        let summary = search_iterative_deepening_impl(
            "1nsgkgs+Bl/1r5b1/2pp2p1p/1p5P1/2n6/1P1Pl4/2P2PP1P/5K3/1+lS+rpGSN+l w N4Pgp 1",
            6,
            5_000,
        )
        .unwrap();

        assert!(
            !summary.dfpn.as_ref().is_some_and(|dfpn| dfpn.selected),
            "DFPN should not short-circuit this position as mate"
        );
    }

    #[test]
    #[cfg(feature = "annan")]
    fn iterative_search_does_not_choose_illegal_pawn_drop_mate() {
        let summary = search_iterative_deepening_impl(
            "1nsg1gb1+B/1r1k5/2pp2p1p/1p4gp1/2n3n2/1P1PP2P1/2P1LKP1P/2+r6/2+l2GS+l1 w SL3Psn2p 1",
            6,
            5_000,
        )
        .unwrap();

        assert_ne!(summary.best_move.as_deref(), Some("P*4f"));
        assert!(
            !summary
                .dfpn
                .as_ref()
                .is_some_and(|dfpn| dfpn.best_move.as_deref() == Some("P*4f")),
            "DFPN should not treat the illegal pawn-drop mate as a candidate"
        );
    }

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn assert_search_modes_match(sfen: &str, depth: u8) {
        let Some(model) = load_test_nnue() else {
            return;
        };
        let model = Arc::new(model);
        let full_refresh =
            search_impl_with_eval_mode(sfen, depth, model.clone(), SearchEvalMode::FullRefresh)
                .unwrap();
        let incremental =
            search_impl_with_eval_mode(sfen, depth, model, SearchEvalMode::Incremental).unwrap();

        assert_eq!(incremental.best_move, full_refresh.best_move);
        assert_eq!(incremental.best_score, full_refresh.best_score);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn nnue_search_modes_match_on_start_position() {
        assert_search_modes_match(haitaka::SFEN_STARTPOS, 3);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn nnue_search_modes_match_on_handicap_position() {
        assert_search_modes_match(haitaka::SFEN_6PIECE_HANDICAP, 3);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn nnue_search_modes_match_on_tactical_position() {
        assert_search_modes_match("9/9/k8/9/4Rr3/9/9/9/4K4 b - 1", 3);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn loads_test_nnue_when_available() {
        let Some(model) = load_test_nnue() else {
            return;
        };
        assert!(!model.description().is_empty());
        let score = model.evaluate(&Board::startpos());
        assert!(score.abs() < INF_SCORE);
    }

    #[test]
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    )))]
    fn board_native_nnue_search_handles_live_check_positions() {
        let Some(model) = load_test_nnue() else {
            return;
        };
        let model = Arc::new(model);

        let board = Board::from_sfen(DFPN_MATE_SFEN).unwrap();
        let checking_child = first_checking_child(&board);
        let strict_sfen = checking_child.to_string();

        let summary = search_board_impl_with_eval_mode(
            &checking_child,
            1,
            model.clone(),
            SearchEvalMode::Incremental,
        )
        .unwrap();
        assert!(summary.states > 0);
        if let Ok(roundtripped) =
            search_impl_with_eval_mode(&strict_sfen, 1, model, SearchEvalMode::Incremental)
        {
            assert_eq!(summary.best_move, roundtripped.best_move);
            assert_eq!(summary.best_score, roundtripped.best_score);
        }
    }

    #[test]
    #[cfg(feature = "anhoku")]
    fn r1d1_forced_interruptions_preserve_typed_root_contract() {
        let observations = r1d1_forced_interruption_observations().unwrap();
        let by_id = observations
            .iter()
            .map(|observation| (observation.id, observation))
            .collect::<HashMap<_, _>>();

        let before = by_id["before-any-root-child"];
        assert!(!before.root_result.play_move_was_searched);
        assert!(before.root_result.emergency_fallback_used);
        assert_eq!(before.root_result.last_completed_iteration_value, None);

        for id in ["after-one-root-child", "during-later-root-child"] {
            let observation = by_id[id];
            assert!(observation.root_result.play_move_was_searched);
            assert!(!observation.root_result.emergency_fallback_used);
            assert!(observation.root_result.partial_root_state);
            assert_eq!(
                observation
                    .root_result
                    .completed_root_moves_in_interrupted_iteration,
                1
            );
            assert_eq!(observation.root_result.last_completed_iteration_value, None);
        }

        let between = by_id["between-completed-iterations"];
        let control = search_impl_handcrafted(haitaka::SFEN_STARTPOS, 1).unwrap();
        assert_eq!(between.root_result.completed_iteration_depth, 1);
        assert_eq!(
            between.root_result.last_completed_iteration_value,
            control.best_score
        );

        let qsearch = by_id["inside-qsearch"];
        assert_eq!(qsearch.qsearch_stats.qnodes, 1);
        assert_eq!(qsearch.qsearch_stats.qsearch_max_ply, 0);
        assert_eq!(qsearch.root_result.last_completed_iteration_value, None);
    }

    #[test]
    #[cfg(feature = "anhoku")]
    fn r1d1_combined_node_budget_is_exact_and_never_overruns() {
        let observations = r1d1_forced_interruption_observations().unwrap();
        let node_cases = observations
            .iter()
            .filter(|observation| observation.requested_nodes.is_some());
        for observation in node_cases {
            let requested = observation.requested_nodes.unwrap();
            assert_eq!(observation.consumed_nodes, requested);
            assert_eq!(
                observation.consumed_nodes,
                observation.alpha_beta_nodes + observation.qsearch_stats.qnodes
            );
            assert!(!observation.training_trace_present);
        }

        let after_one = observations
            .iter()
            .find(|observation| observation.id == "node-budget-after-one-root-child")
            .unwrap();
        assert_eq!(after_one.alpha_beta_nodes, 2);
        assert_eq!(after_one.qsearch_stats.qnodes, 1);
        assert_eq!(
            after_one
                .root_result
                .completed_root_moves_in_interrupted_iteration,
            1
        );
        assert!(after_one.root_result.play_move_was_searched);
    }

    #[test]
    #[cfg(feature = "annan")]
    fn perft_matches_annan_start_position_depth_four() {
        assert_eq!(perft_bulk(&Board::startpos(), 4), 605_424);
    }
}

#[cfg(all(test, feature = "minishogi", not(target_arch = "wasm32")))]
mod minishogi_tests;

#[cfg(all(test, feature = "small-board", not(target_arch = "wasm32")))]
mod small_shogi_tests;

#[cfg(all(test, feature = "heian", not(target_arch = "wasm32")))]
mod heian_tests;

#[cfg(feature = "extended-json")]
mod extended;
