use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as ProcessCommand, Stdio};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use haitaka::{
    Board, Color, GameStatus, HISTORY_RULES_VERSION, HistoryAdjudication, Move, Piece,
    PositionHistory, RuleSpec, SFEN_STARTPOS, SelectedRule,
};
#[cfg(not(feature = "chushogi"))]
use haitaka_wasm::UsiSession;
use haitaka_wasm::{
    NnueModel, SEARCH_NODE_BUDGET_MAX_DEPTH, SEARCH_NODE_COUNTING_VERSION, SearchEvalMode,
    SearchWorkspace,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const ENGINE_ID: &str = "haitaka-variants";
const ENGINE_NAME: &str = "Haitaka Variants";
const MANIFEST_FILE: &str = "shogitter-engine.json";
const ENGINE_DIR: &str = "engine";
const WASM_BINDGEN_MODULE: &str = "engine/haitaka_wasm.js";
const WASM_BINDGEN_WASM: &str = "engine/haitaka_wasm_bg.wasm";
const NNUE_ARTIFACT_PATH: &str = "engine/model.nnue";
const ENGINE_ARCHIVE_MANIFEST_FILE: &str = "haitaka-engine-archive.json";
const ENGINE_ARCHIVE_BIN_PATH: &str = "bin/haitaka_cli";
const ENGINE_ARCHIVE_NNUE_PATH: &str = "nnue/model.nnue";
const SELF_PLAY_REPORT_FILE: &str = "self-play-report.json";
const SELF_PLAY_GAMES_FILE: &str = "self-play-games.jsonl";
const REQUIRED_WASM_FILES: [&str; 2] = ["haitaka_wasm.js", "haitaka_wasm_bg.wasm"];
const OPTIONAL_WASM_FILES: [&str; 4] = [
    "haitaka_wasm.d.ts",
    "haitaka_wasm_bg.wasm.d.ts",
    "package.json",
    "README.md",
];
const USI_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const USI_DEPTH_SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const USI_SEARCH_TIMEOUT_GRACE: Duration = Duration::from_secs(5);
const USI_STDERR_LIMIT: usize = 50;

static SELF_PLAY_INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Parser)]
#[command(name = "haitaka")]
#[command(about = "Launch tools for local play, self-play, and Shogitter packaging")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Versioned JSON API for extended rules (stdin input; no SFEN/USI).
    #[cfg(feature = "extended-json")]
    Json(extended::JsonArgs),
    /// Play or debug one side against the built-in search.
    Play(PlayArgs),
    /// Run the engine as a minimal USI subprocess.
    Usi(UsiArgs),
    /// Run engine-vs-engine games and report a small-sample rating estimate.
    SelfPlay(SelfPlayArgs),
    /// Create a Shogitter-consumable engine package archive.
    Package(PackageArgs),
    /// Create a native USI engine archive for reproducible self-play.
    ArchiveEngine(ArchiveEngineArgs),
}

#[derive(Debug, Parser)]
struct PlayArgs {
    /// Starting SFEN. Defaults to the ruleset start position.
    #[arg(long)]
    sfen: Option<String>,
    /// Human side. Use "none" to let the engine play one move and exit.
    #[arg(long, default_value = "black")]
    human: HumanSide,
    /// Fixed search depth.
    #[arg(long, default_value_t = 3)]
    depth: u8,
    /// Maximum plies before the session stops.
    #[arg(long, default_value_t = 200)]
    max_plies: u16,
}

#[derive(Debug, Parser)]
struct UsiArgs {
    /// Diagnostic NNUE score multiplier (1 or 2).
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(i32).range(1..=2))]
    nnue_multiplier: i32,
    /// Evaluator used by the USI engine.
    #[arg(long = "eval", value_enum, default_value = "handcrafted")]
    eval: EngineEvalKind,
    /// NNUE file used when --eval nnue is selected.
    #[arg(long)]
    nnue: Option<PathBuf>,
    /// Maximum depth used for `go movetime`.
    #[arg(long, default_value_t = 64)]
    movetime_max_depth: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum HumanSide {
    Black,
    White,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum EngineEvalKind {
    Handcrafted,
    Nnue,
}

#[derive(Debug, Parser)]
struct SelfPlayArgs {
    /// Number of games to run.
    #[arg(long, default_value_t = 2)]
    games: u32,
    /// Number of worker threads. Set to 0 to use available parallelism.
    #[arg(long, default_value_t = 0)]
    threads: usize,
    /// Engine A fixed search depth, or movetime depth cap when --movetime-ms is set.
    #[arg(long = "a-depth")]
    a_depth: Option<u8>,
    /// Engine B fixed search depth, or movetime depth cap when --movetime-ms is set.
    #[arg(long = "b-depth")]
    b_depth: Option<u8>,
    /// Engine A evaluator.
    #[arg(long = "a-eval", value_enum, default_value = "handcrafted")]
    a_eval: EngineEvalKind,
    /// Engine B evaluator.
    #[arg(long = "b-eval", value_enum, default_value = "handcrafted")]
    b_eval: EngineEvalKind,
    /// Shared NNUE file for any side using NNUE without a side-specific override.
    #[arg(long)]
    nnue: Option<PathBuf>,
    /// Engine A NNUE file override.
    #[arg(long = "a-nnue")]
    a_nnue: Option<PathBuf>,
    /// Engine B NNUE file override.
    #[arg(long = "b-nnue")]
    b_nnue: Option<PathBuf>,
    /// External USI engine executable for side A.
    #[arg(long = "a-engine")]
    a_engine: Option<PathBuf>,
    /// Native engine archive for side A.
    #[arg(long = "a-engine-archive")]
    a_engine_archive: Option<PathBuf>,
    /// Argument appended when launching side A's external engine.
    #[arg(long = "a-engine-arg", action = clap::ArgAction::Append, allow_hyphen_values = true)]
    a_engine_args: Vec<String>,
    /// External USI engine executable for side B.
    #[arg(long = "b-engine")]
    b_engine: Option<PathBuf>,
    /// Native engine archive for side B.
    #[arg(long = "b-engine-archive")]
    b_engine_archive: Option<PathBuf>,
    /// Argument appended when launching side B's external engine.
    #[arg(long = "b-engine-arg", action = clap::ArgAction::Append, allow_hyphen_values = true)]
    b_engine_args: Vec<String>,
    /// Selective search of in-process engine A (e.g. `all`, `pvs,lmr`, `all,-nmp`).
    #[arg(long = "a-pruning", default_value = "none")]
    a_pruning: String,
    /// Selective search of in-process engine B.
    #[arg(long = "b-pruning", default_value = "none")]
    b_pruning: String,
    /// Shared movetime budget in milliseconds. If set, both sides use movetime.
    #[arg(long)]
    movetime_ms: Option<u32>,
    /// Engine B movetime override (time-odds matches); requires --movetime-ms.
    #[arg(long = "b-movetime-ms", requires = "movetime_ms")]
    b_movetime_ms: Option<u32>,
    /// Shared combined alpha-beta plus qsearch node budget for every move.
    #[arg(
        long,
        conflicts_with_all = ["a_depth", "b_depth", "movetime_ms"]
    )]
    nodes_per_move: Option<u64>,
    /// Starting SFEN. Defaults to the ruleset start position.
    #[arg(long)]
    sfen: Option<String>,
    /// Opening suite file. One SFEN per line; blank lines and # comments are ignored.
    #[arg(long)]
    openings: Option<PathBuf>,
    /// Opening suite selection policy.
    #[arg(long = "opening-order", value_enum, default_value = "sequential")]
    opening_order: OpeningOrder,
    /// Opening suite unit. Pair mode reuses one opening for both seats; game
    /// mode consumes one supplied SFEN for each game.
    #[arg(long = "opening-unit", value_enum, default_value = "pair")]
    opening_unit: OpeningUnit,
    /// Number of random plies applied before each paired game to diversify openings.
    #[arg(long, default_value_t = 0)]
    opening_random_plies: u16,
    /// Seed for random opening generation.
    #[arg(long, default_value_t = 0)]
    seed: u64,
    /// Maximum plies per game before declaring a draw.
    #[arg(long, default_value_t = 200)]
    max_plies: u16,
    /// Directory where self-play-report.json and self-play-games.jsonl are written.
    #[arg(long = "report-dir")]
    report_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
enum OpeningOrder {
    Sequential,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
enum OpeningUnit {
    Pair,
    Game,
}

#[derive(Debug, Parser)]
struct PackageArgs {
    /// Package output path.
    #[arg(long, default_value = "target/haitaka-variants.tgz")]
    output: PathBuf,
    /// Directory containing wasm-bindgen or wasm-pack output.
    #[arg(long, default_value = "haitaka_wasm/pkg")]
    wasm_dir: PathBuf,
    /// Ruleset name written into metadata.
    #[arg(long, default_value_t = active_rule_profile())]
    ruleset: String,
    /// Shogitter rule ID written into metadata.
    #[arg(long)]
    rule_id: Option<u32>,
    /// Optional NNUE file to include in the package.
    #[arg(long)]
    nnue: Option<PathBuf>,
    /// Allow metadata-only packages when wasm artifacts are not built yet.
    #[arg(long)]
    allow_missing_wasm: bool,
}

#[derive(Debug, Parser)]
struct ArchiveEngineArgs {
    /// Archive output path.
    #[arg(long)]
    output: PathBuf,
    /// Native USI-capable haitaka_cli binary to archive.
    #[arg(long)]
    binary: PathBuf,
    /// Optional NNUE file to include in the archive.
    #[arg(long)]
    nnue: Option<PathBuf>,
    /// Ruleset name written into metadata.
    #[arg(long, default_value_t = active_rule_profile())]
    ruleset: String,
    /// Engine display name written into metadata.
    #[arg(long = "engine-name", default_value = ENGINE_NAME)]
    engine_name: String,
    /// Build profile written into metadata.
    #[arg(long, value_enum)]
    profile: Option<ArchiveBuildProfile>,
    /// Target triple or platform identifier written into metadata.
    #[arg(long)]
    target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ArchiveBuildProfile {
    Debug,
    Release,
    Custom,
    Unknown,
}

impl ArchiveBuildProfile {
    fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Release => "release",
            Self::Custom => "custom",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Serialize)]
struct EnginePackageManifest {
    schema: &'static str,
    #[serde(rename = "schemaVersion")]
    schema_version: u8,
    engine: ManifestEngine,
    runtime: ManifestRuntime,
    capabilities: ManifestCapabilities,
    profiles: Vec<ManifestProfile>,
}

#[derive(Debug, Serialize)]
struct ManifestEngine {
    id: &'static str,
    name: String,
    version: &'static str,
    commit: String,
}

#[derive(Debug, Serialize)]
struct ManifestRuntime {
    kind: &'static str,
    module: &'static str,
    wasm: &'static str,
}

#[derive(Debug, Serialize)]
struct ManifestCapabilities {
    protocols: Vec<&'static str>,
    commands: Vec<&'static str>,
    #[serde(rename = "supportsPonder")]
    supports_ponder: bool,
    #[serde(rename = "supportsMovetime")]
    supports_movetime: bool,
    #[serde(rename = "supportsDepth")]
    supports_depth: bool,
}

#[derive(Debug, Serialize)]
struct ManifestRule {
    #[serde(rename = "ruleId")]
    rule_id: u32,
    variant: String,
    #[serde(rename = "positionFormat")]
    position_format: &'static str,
    #[serde(rename = "moveFormat")]
    move_format: &'static str,
    startpos: String,
}

#[derive(Debug, Serialize)]
struct ManifestProfile {
    id: String,
    name: String,
    rules: Vec<ManifestRule>,
    nnue: Option<NnueArtifact>,
}

#[derive(Debug, Serialize)]
struct NnueArtifact {
    path: &'static str,
    format: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NativeEngineArchiveManifest {
    schema: String,
    #[serde(rename = "schemaVersion")]
    schema_version: u8,
    engine: NativeArchiveEngine,
    runtime: NativeArchiveRuntime,
    nnue: Option<NativeArchiveNnue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NativeArchiveEngine {
    name: String,
    version: String,
    commit: String,
    dirty: bool,
    ruleset: String,
    features: Vec<String>,
    #[serde(rename = "buildProfile")]
    build_profile: String,
    target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NativeArchiveRuntime {
    protocol: String,
    #[serde(rename = "protocolVersion")]
    protocol_version: String,
    executable: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NativeArchiveNnue {
    path: String,
    sha256: String,
}

#[derive(Debug)]
struct ArchiveLaunch {
    engine_path: PathBuf,
    engine_args: Vec<String>,
    report_engine_args: Vec<String>,
    extraction_dir: PathBuf,
    source_archive_path: PathBuf,
    manifest: NativeEngineArchiveManifest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seat {
    A,
    B,
}

#[derive(Debug, Clone)]
struct EngineConfig {
    label: &'static str,
    budget: SearchBudget,
    evaluator: EngineEvaluator,
    /// Selective search of an in-process engine.
    pruning: haitaka_wasm::SearchPruning,
}

#[derive(Debug, Clone)]
enum EngineEvaluator {
    Handcrafted,
    Nnue {
        path: PathBuf,
        model: Arc<NnueModel>,
    },
    External {
        path: PathBuf,
        args: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchBudget {
    Depth(u8),
    Movetime { max_depth: Option<u8>, millis: u32 },
    Nodes(u64),
}

#[derive(Debug, Clone, PartialEq)]
struct EngineSearchResult {
    best_move: Option<String>,
    play_move_was_searched: bool,
    last_completed_iteration_value: Option<i32>,
    completed_root_moves_in_interrupted_iteration: u32,
    partial_root_state: bool,
    interruption_reason: String,
    emergency_fallback_used: bool,
    missing_move: bool,
    total_nodes: u64,
    requested_budget_nodes: u64,
    consumed_budget_nodes: u64,
    alpha_beta_nodes: u64,
    completed_depth: u8,
    incomplete_iterations: u64,
    node_budget_cap_hits: u64,
    fallback_used: bool,
    elapsed_ms: f64,
    qsearch: QsearchTelemetry,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct QsearchTelemetry {
    #[serde(rename = "qnodes", default)]
    qnodes: u64,
    #[serde(rename = "qsearchMaxPly", default)]
    qsearch_max_ply: u8,
    #[serde(rename = "qsearchCapHits", default)]
    qsearch_cap_hits: u64,
    #[serde(rename = "qsearchCheckMoveTries", default)]
    qsearch_check_move_tries: u64,
    #[serde(rename = "qsearchDeltaPrunes", default)]
    qsearch_delta_prunes: u64,
}

impl QsearchTelemetry {
    fn add(&mut self, other: Self) {
        self.qnodes += other.qnodes;
        self.qsearch_max_ply = self.qsearch_max_ply.max(other.qsearch_max_ply);
        self.qsearch_cap_hits += other.qsearch_cap_hits;
        self.qsearch_check_move_tries += other.qsearch_check_move_tries;
        self.qsearch_delta_prunes += other.qsearch_delta_prunes;
    }
}

impl From<haitaka_wasm::SearchQsearchStats> for QsearchTelemetry {
    fn from(stats: haitaka_wasm::SearchQsearchStats) -> Self {
        Self {
            qnodes: stats.qnodes,
            qsearch_max_ply: stats.qsearch_max_ply,
            qsearch_cap_hits: stats.qsearch_cap_hits,
            qsearch_check_move_tries: stats.qsearch_check_move_tries,
            qsearch_delta_prunes: stats.qsearch_delta_prunes,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
struct SearchBreakdown {
    #[serde(rename = "totalNodes", default)]
    total_nodes: u64,
    #[serde(rename = "requestedBudgetNodes", default)]
    requested_budget_nodes: u64,
    #[serde(rename = "consumedBudgetNodes", default)]
    consumed_budget_nodes: u64,
    #[serde(rename = "alphaBetaNodes", default)]
    alpha_beta_nodes: u64,
    #[serde(rename = "completedDepth", default)]
    completed_depth: u8,
    #[serde(rename = "incompleteIterations", default)]
    incomplete_iterations: u64,
    #[serde(rename = "nodeBudgetCapHits", default)]
    node_budget_cap_hits: u64,
    #[serde(rename = "fallbacks", default)]
    fallbacks: u64,
    #[serde(rename = "totalElapsedMs", default)]
    total_elapsed_ms: f64,
    #[serde(rename = "aggregateNps", default)]
    aggregate_nps: f64,
    #[serde(rename = "qnodes", default)]
    qnodes: u64,
    #[serde(rename = "aggregateQnps", default)]
    aggregate_qnps: f64,
    #[serde(rename = "qsearchMaxPly", default)]
    qsearch_max_ply: u8,
    #[serde(rename = "qsearchCapHits", default)]
    qsearch_cap_hits: u64,
    #[serde(rename = "qsearchCheckMoveTries", default)]
    qsearch_check_move_tries: u64,
    #[serde(rename = "qsearchDeltaPrunes", default)]
    qsearch_delta_prunes: u64,
}

impl SearchBreakdown {
    fn add(&mut self, other: Self) {
        self.total_nodes += other.total_nodes;
        self.requested_budget_nodes += other.requested_budget_nodes;
        self.consumed_budget_nodes += other.consumed_budget_nodes;
        self.completed_depth = self.completed_depth.max(other.completed_depth);
        self.incomplete_iterations += other.incomplete_iterations;
        self.node_budget_cap_hits += other.node_budget_cap_hits;
        self.fallbacks += other.fallbacks;
        self.total_elapsed_ms += other.total_elapsed_ms;
        let mut qsearch = self.qsearch();
        qsearch.add(other.qsearch());
        let requested_budget_nodes = self.requested_budget_nodes;
        let consumed_budget_nodes = self.consumed_budget_nodes;
        let completed_depth = self.completed_depth;
        let incomplete_iterations = self.incomplete_iterations;
        let node_budget_cap_hits = self.node_budget_cap_hits;
        let fallbacks = self.fallbacks;
        *self = search_breakdown(self.total_nodes, self.total_elapsed_ms, qsearch);
        self.requested_budget_nodes = requested_budget_nodes;
        self.consumed_budget_nodes = consumed_budget_nodes;
        self.completed_depth = completed_depth;
        self.incomplete_iterations = incomplete_iterations;
        self.node_budget_cap_hits = node_budget_cap_hits;
        self.fallbacks = fallbacks;
    }

    fn qsearch(&self) -> QsearchTelemetry {
        QsearchTelemetry {
            qnodes: self.qnodes,
            qsearch_max_ply: self.qsearch_max_ply,
            qsearch_cap_hits: self.qsearch_cap_hits,
            qsearch_check_move_tries: self.qsearch_check_move_tries,
            qsearch_delta_prunes: self.qsearch_delta_prunes,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct MatchStats {
    a_wins: u32,
    b_wins: u32,
    draws: u32,
    total_nodes: u64,
    total_elapsed_ms: f64,
    total_qsearch: QsearchTelemetry,
    total_plies: u64,
    a_breakdown: SearchBreakdown,
    b_breakdown: SearchBreakdown,
    pair_score_bins: [u32; 5],
    pending_pair_scores: BTreeMap<u32, Vec<f64>>,
}

#[derive(Debug, Clone)]
struct GameResult {
    a_color: Color,
    winner: Option<Seat>,
    termination_reason: GameTerminationReason,
    plies: u16,
    total_nodes: u64,
    requested_budget_nodes: u64,
    consumed_budget_nodes: u64,
    alpha_beta_nodes: u64,
    completed_depth: u8,
    incomplete_iterations: u64,
    node_budget_cap_hits: u64,
    fallbacks: u64,
    total_elapsed_ms: f64,
    total_qsearch: QsearchTelemetry,
    a_breakdown: SearchBreakdown,
    b_breakdown: SearchBreakdown,
    start_sfen: String,
    opening: OpeningRecord,
    moves: Vec<String>,
}

#[derive(Debug, Clone)]
struct OpeningPosition {
    suite_index: usize,
    sfen: String,
}

#[derive(Debug, Clone, Serialize)]
struct OpeningRecord {
    source: String,
    #[serde(rename = "suiteIndex", skip_serializing_if = "Option::is_none")]
    suite_index: Option<usize>,
    #[serde(rename = "baseSfen")]
    base_sfen: String,
    #[serde(rename = "randomPlies")]
    random_plies: u16,
    #[serde(rename = "randomSeed", skip_serializing_if = "Option::is_none")]
    random_seed: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct GameJsonRecord {
    #[serde(rename = "schema")]
    schema: &'static str,
    #[serde(rename = "schemaVersion")]
    schema_version: u8,
    #[serde(rename = "gameIndex")]
    game_index: u32,
    #[serde(rename = "pairIndex")]
    pair_index: u32,
    #[serde(rename = "aColor")]
    a_color: String,
    #[serde(rename = "bColor")]
    b_color: String,
    opening: OpeningRecord,
    #[serde(rename = "startSfen")]
    start_sfen: String,
    moves: Vec<String>,
    result: String,
    winner: Option<String>,
    #[serde(rename = "terminationSchema")]
    termination_schema: &'static str,
    #[serde(rename = "terminationReason")]
    termination_reason: &'static str,
    #[serde(rename = "historyRulesVersion")]
    history_rules_version: &'static str,
    plies: u16,
    #[serde(rename = "totalNodes")]
    total_nodes: u64,
    #[serde(rename = "requestedBudgetNodes")]
    requested_budget_nodes: u64,
    #[serde(rename = "consumedBudgetNodes")]
    consumed_budget_nodes: u64,
    #[serde(rename = "alphaBetaNodes")]
    alpha_beta_nodes: u64,
    #[serde(rename = "completedDepth")]
    completed_depth: u8,
    #[serde(rename = "incompleteIterations")]
    incomplete_iterations: u64,
    #[serde(rename = "nodeBudgetCapHits")]
    node_budget_cap_hits: u64,
    #[serde(rename = "fallbacks")]
    fallbacks: u64,
    #[serde(rename = "totalElapsedMs")]
    total_elapsed_ms: f64,
    #[serde(rename = "aggregateNps")]
    aggregate_nps: f64,
    #[serde(rename = "qnodes")]
    qnodes: u64,
    #[serde(rename = "aggregateQnps")]
    aggregate_qnps: f64,
    #[serde(rename = "qsearchMaxPly")]
    qsearch_max_ply: u8,
    #[serde(rename = "qsearchCapHits")]
    qsearch_cap_hits: u64,
    #[serde(rename = "qsearchCheckMoveTries")]
    qsearch_check_move_tries: u64,
    #[serde(rename = "qsearchDeltaPrunes")]
    qsearch_delta_prunes: u64,
    #[serde(rename = "aBreakdown")]
    a_breakdown: SearchBreakdown,
    #[serde(rename = "bBreakdown")]
    b_breakdown: SearchBreakdown,
    #[serde(rename = "failureState")]
    failure_state: Option<String>,
}

const SELF_PLAY_TERMINATION_SCHEMA: &str = "haitaka-self-play-termination-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GameTerminationReason {
    KingCaptured,
    NoLegalMove,
    RepetitionDraw,
    PerpetualCheckLoss,
    #[allow(dead_code)] // Reserved for an explicit adjudicator; no automatic declaration exists.
    JishogiDraw,
    MaximumPlyCapped,
    Unfinished,
}

impl GameTerminationReason {
    const fn as_str(self) -> &'static str {
        match self {
            Self::KingCaptured => "king-captured",
            Self::NoLegalMove => "no-legal-move",
            Self::RepetitionDraw => "repetition-draw",
            Self::PerpetualCheckLoss => "perpetual-check-loss",
            Self::JishogiDraw => "jishogi-draw",
            Self::MaximumPlyCapped => "maximum-ply-capped",
            Self::Unfinished => "unfinished",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct SelfPlayReport {
    schema: &'static str,
    #[serde(rename = "schemaVersion")]
    schema_version: u8,
    #[serde(rename = "generatedAtUnixSeconds")]
    generated_at_unix_seconds: u64,
    package: ReportPackage,
    git: ReportGit,
    ruleset: String,
    command: ReportCommand,
    engines: Vec<ReportEngine>,
    summary: RatingSummary,
}

#[derive(Debug, Clone, Serialize)]
struct ReportPackage {
    name: &'static str,
    version: &'static str,
}

#[derive(Debug, Clone, Serialize)]
struct ReportGit {
    commit: String,
    dirty: bool,
    #[serde(rename = "executableSha256")]
    executable_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
struct ReportCommand {
    games: u32,
    threads: usize,
    #[serde(rename = "aDepth")]
    a_depth: Option<u8>,
    #[serde(rename = "bDepth")]
    b_depth: Option<u8>,
    #[serde(rename = "movetimeMs")]
    movetime_ms: Option<u32>,
    #[serde(rename = "nodesPerMove")]
    nodes_per_move: Option<u64>,
    #[serde(
        rename = "nodeCountingVersion",
        skip_serializing_if = "Option::is_none"
    )]
    node_counting_version: Option<String>,
    sfen: Option<String>,
    openings: Option<String>,
    #[serde(rename = "openingOrder")]
    opening_order: OpeningOrder,
    #[serde(rename = "openingUnit")]
    opening_unit: OpeningUnit,
    #[serde(rename = "openingRandomPlies")]
    opening_random_plies: u16,
    seed: u64,
    #[serde(rename = "maxPlies")]
    max_plies: u16,
}

#[derive(Debug, Clone, Serialize)]
struct ReportEngine {
    label: &'static str,
    kind: String,
    budget: String,
    command: Option<String>,
    args: Vec<String>,
    nnue: Option<String>,
    #[serde(rename = "nnueSha256", skip_serializing_if = "Option::is_none")]
    nnue_sha256: Option<String>,
    #[serde(rename = "archivePath", skip_serializing_if = "Option::is_none")]
    archive_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive: Option<NativeEngineArchiveManifest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct RatingSummary {
    games: u32,
    #[serde(rename = "aWins")]
    a_wins: u32,
    #[serde(rename = "bWins")]
    b_wins: u32,
    draws: u32,
    #[serde(rename = "decidedGames")]
    decided_games: u32,
    #[serde(rename = "aScore")]
    a_score: f64,
    #[serde(rename = "scoreRate")]
    score_rate: f64,
    #[serde(rename = "approxElo")]
    approx_elo: f64,
    #[serde(rename = "approxElo95Ci")]
    approx_elo_95_ci: [f64; 2],
    #[serde(rename = "pairCount", default)]
    pair_count: u32,
    #[serde(rename = "pairScoreBins", default)]
    pair_score_bins: [u32; 5],
    #[serde(rename = "pairedElo", default)]
    paired_elo: f64,
    #[serde(rename = "pairedElo95Ci", default)]
    paired_elo_95_ci: [f64; 2],
    #[serde(rename = "avgPlies")]
    avg_plies: f64,
    #[serde(rename = "totalNodes")]
    total_nodes: u64,
    #[serde(rename = "requestedBudgetNodes", default)]
    requested_budget_nodes: u64,
    #[serde(rename = "consumedBudgetNodes", default)]
    consumed_budget_nodes: u64,
    #[serde(rename = "alphaBetaNodes", default)]
    alpha_beta_nodes: u64,
    #[serde(rename = "completedDepth", default)]
    completed_depth: u8,
    #[serde(rename = "incompleteIterations", default)]
    incomplete_iterations: u64,
    #[serde(rename = "nodeBudgetCapHits", default)]
    node_budget_cap_hits: u64,
    #[serde(rename = "fallbacks", default)]
    fallbacks: u64,
    #[serde(rename = "totalElapsedMs", default)]
    total_elapsed_ms: f64,
    #[serde(rename = "aggregateNps")]
    aggregate_nps: f64,
    #[serde(rename = "qnodes", default)]
    qnodes: u64,
    #[serde(rename = "aggregateQnps", default)]
    aggregate_qnps: f64,
    #[serde(rename = "qsearchMaxPly", default)]
    qsearch_max_ply: u8,
    #[serde(rename = "qsearchCapHits", default)]
    qsearch_cap_hits: u64,
    #[serde(rename = "qsearchCheckMoveTries", default)]
    qsearch_check_move_tries: u64,
    #[serde(rename = "qsearchDeltaPrunes", default)]
    qsearch_delta_prunes: u64,
    #[serde(rename = "aBreakdown", default)]
    a_breakdown: SearchBreakdown,
    #[serde(rename = "bBreakdown", default)]
    b_breakdown: SearchBreakdown,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportConflictAction {
    Abort,
    Merge,
    Overwrite,
}

#[derive(Debug)]
struct SelfPlayReportOutput {
    games_writer: fs::File,
    report_path: PathBuf,
    existing_stats: MatchStats,
    game_index_offset: u32,
}

fn main() -> Result<()> {
    let command = Cli::parse().command;
    #[cfg(feature = "chushogi")]
    let command = match command {
        Command::Usi(args) => return chu_usi::run(args),
        other => other,
    };
    #[cfg(feature = "extended-json")]
    if !matches!(command, Command::Json(_) | Command::Package(_)) {
        bail!("extended rules support only json and package; SFEN/USI commands are unavailable");
    }
    match command {
        #[cfg(feature = "extended-json")]
        Command::Json(args) => extended::run(args),
        Command::Play(args) => play(args),
        #[cfg(not(feature = "chushogi"))]
        Command::Usi(args) => usi(args),
        #[cfg(feature = "chushogi")]
        Command::Usi(_) => unreachable!("Chu USI is dispatched before the JSON feature gate"),
        Command::SelfPlay(args) => self_play(args),
        Command::Package(args) => package(args),
        Command::ArchiveEngine(args) => archive_engine(args),
    }
}

fn default_ruleset() -> &'static str {
    #[cfg(feature = "extended-json")]
    {
        haitaka::extended::compiled::NAME
    }
    #[cfg(not(feature = "extended-json"))]
    {
        SelectedRule::NAME
    }
}

fn active_rule_profile() -> String {
    let mut profile = default_ruleset().to_string();
    for (enabled, name) in [
        (cfg!(feature = "oute"), "oute"),
        (cfg!(feature = "sanmaime"), "sanmaime"),
        (cfg!(feature = "inochinotokin"), "inochinotokin"),
        (cfg!(feature = "shihonkangen"), "shihonkangen"),
        (cfg!(feature = "ningenshogi"), "ningenshogi"),
        (cfg!(feature = "tennouzan"), "tennouzan"),
        (cfg!(feature = "tesushogi"), "tesushogi"),
        (cfg!(feature = "tensuu"), "tensuu"),
        (cfg!(feature = "suika"), "suika"),
        (cfg!(feature = "igyoku"), "igyoku"),
        (cfg!(feature = "hitomasuou"), "hitomasuou"),
        (cfg!(feature = "nakamaware"), "nakamaware"),
        (cfg!(feature = "fushiyo"), "fushiyo"),
        (cfg!(feature = "share"), "share"),
        (cfg!(feature = "zoshoku"), "zoshoku"),
        (cfg!(feature = "babanuki"), "babanuki"),
    ] {
        if enabled {
            profile.push('+');
            profile.push_str(name);
        }
    }
    profile
}

fn has_auxiliary_rules() -> bool {
    cfg!(feature = "win-condition-category")
        || cfg!(feature = "king-constraint-category")
        || cfg!(feature = "hand-category")
}

fn default_rule_id() -> u32 {
    #[cfg(feature = "extended-json")]
    {
        haitaka::extended::compiled::RULE_ID
    }
    #[cfg(not(feature = "extended-json"))]
    {
        SelectedRule::RULE_ID
    }
}
fn default_position_format() -> &'static str {
    #[cfg(feature = "extended-json")]
    {
        haitaka::extended::compiled::PROTOCOL
    }
    #[cfg(not(feature = "extended-json"))]
    {
        "sfen"
    }
}
fn profile_display_ruleset(ruleset: &str) -> String {
    match ruleset {
        "standard" => "Standard".to_string(),
        "minishogi" => "Minishogi".to_string(),
        "annan" => "Annan".to_string(),
        "anhoku" => "Anhoku".to_string(),
        "antouzai" => "Antouzai".to_string(),
        "taimen" => "Taimen".to_string(),
        "haimen" => "Haimen".to_string(),
        "tenkyo" => "Tenkyo".to_string(),
        "tenjiku" => "Kanan".to_string(),
        "tenjiku-mate" => "Tenjiku".to_string(),
        "anki" => "Anki".to_string(),
        other => {
            let mut chars = other.chars();
            let Some(first) = chars.next() else {
                return String::new();
            };
            let mut display = first.to_ascii_uppercase().to_string();
            display.push_str(chars.as_str());
            display
        }
    }
}

fn package_manifest(
    args: &PackageArgs,
    nnue: Option<NnueArtifact>,
) -> Result<EnginePackageManifest> {
    let rule_id = match args.rule_id {
        Some(rule_id) => rule_id,
        None if args.ruleset == active_rule_profile()
            && haitaka::hand_rules::single_rule_id(&args.ruleset).is_some() =>
        {
            u32::from(haitaka::hand_rules::single_rule_id(&active_rule_profile()).unwrap())
        }
        None if !has_auxiliary_rules() && args.ruleset == default_ruleset() => default_rule_id(),
        None => bail!(
            "--rule-id is required for composite or auxiliary rule profile {}",
            args.ruleset
        ),
    };
    Ok(EnginePackageManifest {
        schema: "shogitter-engine-package",
        schema_version: 1,
        engine: ManifestEngine {
            id: ENGINE_ID,
            name: format!("{ENGINE_NAME} ({})", args.ruleset),
            version: env!("CARGO_PKG_VERSION"),
            commit: git_commit(),
        },
        runtime: ManifestRuntime {
            kind: "wasm-bindgen",
            module: WASM_BINDGEN_MODULE,
            wasm: WASM_BINDGEN_WASM,
        },
        capabilities: ManifestCapabilities {
            protocols: if cfg!(feature = "extended-json") {
                vec![default_position_format()]
            } else {
                vec!["shogitter-direct-v1", "usi-wasm-v1"]
            },
            commands: if !cfg!(feature = "extended-json") && SelectedRule::ALLOW_DFPN {
                vec!["search", "iterative-search", "perft", "dfpn"]
            } else {
                vec!["search", "iterative-search", "perft"]
            },
            supports_ponder: false,
            supports_movetime: true,
            supports_depth: true,
        },
        profiles: vec![ManifestProfile {
            id: format!("{}-default", args.ruleset),
            name: format!("{} default", profile_display_ruleset(&args.ruleset)),
            rules: vec![ManifestRule {
                rule_id,
                variant: args.ruleset.clone(),
                position_format: default_position_format(),
                move_format: if cfg!(feature = "extended-json") {
                    default_position_format()
                } else {
                    "usi"
                },
                startpos: default_startpos(),
            }],
            nnue,
        }],
    })
}

fn parse_board(sfen: Option<&str>) -> Result<Board> {
    let sfen = sfen.unwrap_or(SFEN_STARTPOS);
    Board::from_sfen(sfen).map_err(|err| anyhow!("failed to parse SFEN: {err}"))
}

fn load_nnue_model(path: &Path) -> Result<Arc<NnueModel>> {
    let bytes =
        fs::read(path).with_context(|| format!("failed to read NNUE {}", path.display()))?;
    let model = NnueModel::from_bytes(&bytes)
        .map_err(|err| anyhow!("failed to load NNUE {}: {err}", path.display()))?;
    Ok(Arc::new(model))
}

fn engine_config(
    label: &'static str,
    budget: SearchBudget,
    evaluator: EngineEvalKind,
    shared_nnue: Option<&Path>,
    side_nnue: Option<&Path>,
    external_engine: Option<&Path>,
    external_args: &[String],
) -> Result<EngineConfig> {
    let evaluator = if let Some(path) = external_engine {
        EngineEvaluator::External {
            path: path.to_path_buf(),
            args: external_args.to_vec(),
        }
    } else {
        match evaluator {
            EngineEvalKind::Handcrafted => EngineEvaluator::Handcrafted,
            EngineEvalKind::Nnue => {
                let path = side_nnue
                    .or(shared_nnue)
                    .ok_or_else(|| anyhow!("{label} uses NNUE but no NNUE path was provided"))?;
                EngineEvaluator::Nnue {
                    path: path.to_path_buf(),
                    model: load_nnue_model(path)?,
                }
            }
        }
    };

    Ok(EngineConfig {
        label,
        budget,
        evaluator,
        pruning: haitaka_wasm::SearchPruning::default(),
    })
}

fn search_with_engine(
    board: &Board,
    history: &PositionHistory,
    engine: &EngineConfig,
) -> Result<EngineSearchResult> {
    haitaka_wasm::set_search_pruning(engine.pruning);
    match &engine.evaluator {
        EngineEvaluator::Handcrafted => {
            search_in_process_handcrafted(board, history, engine.budget)
                .map_err(|err| anyhow!("{} search failed: {err}", engine.label))
        }
        EngineEvaluator::Nnue { model, .. } => {
            search_in_process_nnue(board, history, engine.budget, model.clone())
                .map_err(|err| anyhow!("{} NNUE search failed: {err}", engine.label))
        }
        EngineEvaluator::External { .. } => {
            bail!("external engine must be started before searching")
        }
    }
}

fn search_in_process_handcrafted(
    board: &Board,
    history: &PositionHistory,
    budget: SearchBudget,
) -> Result<EngineSearchResult, String> {
    match budget {
        SearchBudget::Depth(depth) => {
            let summary =
                haitaka_wasm::search_board_impl_handcrafted_with_history(board, history, depth)?;
            Ok(EngineSearchResult {
                best_move: summary.best_move,
                play_move_was_searched: summary.root_result.play_move_was_searched,
                last_completed_iteration_value: summary.root_result.last_completed_iteration_value,
                completed_root_moves_in_interrupted_iteration: summary
                    .root_result
                    .completed_root_moves_in_interrupted_iteration,
                partial_root_state: summary.root_result.partial_root_state,
                interruption_reason: summary.root_result.interruption_reason.as_str().to_string(),
                emergency_fallback_used: summary.root_result.emergency_fallback_used,
                missing_move: summary.root_result.missing_move,
                total_nodes: summary.states,
                requested_budget_nodes: 0,
                consumed_budget_nodes: 0,
                alpha_beta_nodes: summary.states,
                completed_depth: depth,
                incomplete_iterations: 0,
                node_budget_cap_hits: 0,
                fallback_used: summary.root_result.emergency_fallback_used,
                elapsed_ms: summary.elapsed_ms,
                qsearch: summary.qsearch_stats.into(),
            })
        }
        SearchBudget::Movetime { max_depth, millis } => {
            let summary = haitaka_wasm::search_board_iterative_deepening_impl_with_history(
                board,
                history,
                max_depth.unwrap_or(u8::MAX),
                millis,
            )?;
            Ok(EngineSearchResult {
                best_move: summary.best_move,
                play_move_was_searched: summary.root_result.play_move_was_searched,
                last_completed_iteration_value: summary.root_result.last_completed_iteration_value,
                completed_root_moves_in_interrupted_iteration: summary
                    .root_result
                    .completed_root_moves_in_interrupted_iteration,
                partial_root_state: summary.root_result.partial_root_state,
                interruption_reason: summary.root_result.interruption_reason.as_str().to_string(),
                emergency_fallback_used: summary.root_result.emergency_fallback_used,
                missing_move: summary.root_result.missing_move,
                total_nodes: summary.states,
                requested_budget_nodes: 0,
                consumed_budget_nodes: 0,
                alpha_beta_nodes: summary.states,
                completed_depth: summary.completed_depth,
                incomplete_iterations: u64::from(summary.timed_out),
                node_budget_cap_hits: 0,
                fallback_used: summary.root_result.emergency_fallback_used,
                elapsed_ms: summary.elapsed_ms,
                qsearch: summary.qsearch_stats.into(),
            })
        }
        SearchBudget::Nodes(nodes) => {
            let mut workspace = SearchWorkspace::default();
            let summary =
                haitaka_wasm::search_board_impl_handcrafted_with_node_budget_and_history_in_workspace(
                    board,
                    history,
                    nodes,
                    SEARCH_NODE_BUDGET_MAX_DEPTH,
                    &mut workspace,
                )?;
            Ok(node_budget_engine_result(summary))
        }
    }
}

fn search_in_process_nnue(
    board: &Board,
    history: &PositionHistory,
    budget: SearchBudget,
    model: Arc<NnueModel>,
) -> Result<EngineSearchResult, String> {
    match budget {
        SearchBudget::Depth(depth) => {
            let summary = haitaka_wasm::search_board_impl_with_eval_mode_and_history(
                board,
                history,
                depth,
                model,
                SearchEvalMode::Incremental,
            )?;
            Ok(EngineSearchResult {
                best_move: summary.best_move,
                play_move_was_searched: summary.root_result.play_move_was_searched,
                last_completed_iteration_value: summary.root_result.last_completed_iteration_value,
                completed_root_moves_in_interrupted_iteration: summary
                    .root_result
                    .completed_root_moves_in_interrupted_iteration,
                partial_root_state: summary.root_result.partial_root_state,
                interruption_reason: summary.root_result.interruption_reason.as_str().to_string(),
                emergency_fallback_used: summary.root_result.emergency_fallback_used,
                missing_move: summary.root_result.missing_move,
                total_nodes: summary.states,
                requested_budget_nodes: 0,
                consumed_budget_nodes: 0,
                alpha_beta_nodes: summary.states,
                completed_depth: depth,
                incomplete_iterations: 0,
                node_budget_cap_hits: 0,
                fallback_used: summary.root_result.emergency_fallback_used,
                elapsed_ms: summary.elapsed_ms,
                qsearch: summary.qsearch_stats.into(),
            })
        }
        SearchBudget::Movetime { max_depth, millis } => {
            let summary =
                haitaka_wasm::search_board_iterative_deepening_impl_with_eval_mode_and_history(
                    board,
                    history,
                    max_depth.unwrap_or(u8::MAX),
                    millis,
                    model,
                    SearchEvalMode::Incremental,
                )?;
            Ok(EngineSearchResult {
                best_move: summary.best_move,
                play_move_was_searched: summary.root_result.play_move_was_searched,
                last_completed_iteration_value: summary.root_result.last_completed_iteration_value,
                completed_root_moves_in_interrupted_iteration: summary
                    .root_result
                    .completed_root_moves_in_interrupted_iteration,
                partial_root_state: summary.root_result.partial_root_state,
                interruption_reason: summary.root_result.interruption_reason.as_str().to_string(),
                emergency_fallback_used: summary.root_result.emergency_fallback_used,
                missing_move: summary.root_result.missing_move,
                total_nodes: summary.states,
                requested_budget_nodes: 0,
                consumed_budget_nodes: 0,
                alpha_beta_nodes: summary.states,
                completed_depth: summary.completed_depth,
                incomplete_iterations: u64::from(summary.timed_out),
                node_budget_cap_hits: 0,
                fallback_used: summary.root_result.emergency_fallback_used,
                elapsed_ms: summary.elapsed_ms,
                qsearch: summary.qsearch_stats.into(),
            })
        }
        SearchBudget::Nodes(nodes) => {
            let mut workspace = SearchWorkspace::default();
            let summary =
                haitaka_wasm::search_board_impl_with_eval_mode_and_node_budget_and_history_in_workspace(
                    board,
                    history,
                    nodes,
                    SEARCH_NODE_BUDGET_MAX_DEPTH,
                    model,
                    SearchEvalMode::Incremental,
                    &mut workspace,
                )?;
            Ok(node_budget_engine_result(summary))
        }
    }
}

fn node_budget_engine_result(summary: haitaka_wasm::NodeBudgetSearchSummary) -> EngineSearchResult {
    let fallback_used = summary.root_result.emergency_fallback_used;
    let best_move = summary.best_move;
    EngineSearchResult {
        best_move,
        play_move_was_searched: summary.root_result.play_move_was_searched,
        last_completed_iteration_value: summary.root_result.last_completed_iteration_value,
        completed_root_moves_in_interrupted_iteration: summary
            .root_result
            .completed_root_moves_in_interrupted_iteration,
        partial_root_state: summary.root_result.partial_root_state,
        interruption_reason: summary.root_result.interruption_reason.as_str().to_string(),
        emergency_fallback_used: summary.root_result.emergency_fallback_used,
        missing_move: summary.root_result.missing_move,
        total_nodes: summary.alpha_beta_nodes,
        requested_budget_nodes: summary.node_limit,
        consumed_budget_nodes: summary.total_nodes,
        alpha_beta_nodes: summary.alpha_beta_nodes,
        completed_depth: summary.completed_depth,
        incomplete_iterations: u64::from(summary.incomplete_iterations),
        node_budget_cap_hits: summary.cap_hits,
        fallback_used,
        elapsed_ms: summary.elapsed_ms,
        qsearch: summary.qsearch_stats.into(),
    }
}

fn describe_engine(engine: &EngineConfig) -> String {
    match &engine.evaluator {
        EngineEvaluator::Handcrafted => {
            format!(
                "{}: handcrafted {}",
                engine.label,
                describe_budget(engine.budget)
            )
        }
        EngineEvaluator::Nnue { path, .. } => {
            format!(
                "{}: nnue {} model={}",
                engine.label,
                describe_budget(engine.budget),
                path.display()
            )
        }
        EngineEvaluator::External { path, args } => {
            let rendered_args = if args.is_empty() {
                String::new()
            } else {
                format!(" args={}", args.join(" "))
            };
            format!(
                "{}: external {} command={} usi{}",
                engine.label,
                describe_budget(engine.budget),
                path.display(),
                rendered_args
            )
        }
    }
}

fn describe_budget(budget: SearchBudget) -> String {
    match budget {
        SearchBudget::Depth(depth) => format!("depth={depth}"),
        SearchBudget::Movetime { max_depth, millis } => match max_depth {
            Some(max_depth) => format!("movetime_ms={millis} max_depth={max_depth}"),
            None => format!("movetime_ms={millis} max_depth=unlimited"),
        },
        SearchBudget::Nodes(nodes) => format!(
            "nodes_per_move={nodes} max_depth={SEARCH_NODE_BUDGET_MAX_DEPTH} counting={SEARCH_NODE_COUNTING_VERSION}"
        ),
    }
}

const DEFAULT_SELF_PLAY_A_DEPTH: u8 = 3;
const DEFAULT_SELF_PLAY_B_DEPTH: u8 = 2;

fn self_play_budget(
    default_depth: u8,
    depth: Option<u8>,
    movetime_ms: Option<u32>,
    nodes_per_move: Option<u64>,
) -> Result<SearchBudget> {
    if let Some(nodes) = nodes_per_move {
        if depth.is_some() || movetime_ms.is_some() {
            bail!(
                "--nodes-per-move is mutually exclusive with --a-depth/--b-depth and --movetime-ms"
            );
        }
        if nodes == 0 {
            bail!("--nodes-per-move must be greater than 0");
        }
        return Ok(SearchBudget::Nodes(nodes));
    }

    match movetime_ms {
        Some(0) => bail!("--movetime-ms must be greater than 0"),
        Some(millis) => Ok(SearchBudget::Movetime {
            max_depth: depth.map(|depth| depth.max(1)),
            millis,
        }),
        None => Ok(SearchBudget::Depth(depth.unwrap_or(default_depth).max(1))),
    }
}

fn resolve_self_play_threads(requested: usize, games: u32) -> usize {
    let available = thread::available_parallelism()
        .map(|parallelism| parallelism.get())
        .unwrap_or(1);
    let threads = if requested == 0 { available } else { requested };
    threads.max(1).min(games.max(1) as usize)
}

fn format_eta(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "0s".to_string();
    }

    let total = seconds.ceil() as u64;
    let hours = total / 3_600;
    let minutes = (total % 3_600) / 60;
    let secs = total % 60;

    if hours > 0 {
        format!("{hours}h{minutes:02}m{secs:02}s")
    } else if minutes > 0 {
        format!("{minutes}m{secs:02}s")
    } else {
        format!("{secs}s")
    }
}

fn opening_seed(seed: u64, pair_index: u32, attempt: u32) -> u64 {
    seed ^ (u64::from(pair_index) << 32) ^ u64::from(attempt).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn load_opening_suite(path: &Path) -> Result<Vec<OpeningPosition>> {
    let contents =
        fs::read_to_string(path).with_context(|| format!("read openings {}", path.display()))?;
    let mut openings = Vec::new();
    for (line_index, raw_line) in contents.lines().enumerate() {
        let line = raw_line.split_once('#').map_or(raw_line, |(sfen, _)| sfen);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        Board::from_sfen(line).map_err(|err| {
            anyhow!(
                "failed to parse opening SFEN in {} line {}: {err}",
                path.display(),
                line_index + 1
            )
        })?;
        openings.push(OpeningPosition {
            suite_index: openings.len(),
            sfen: line.to_string(),
        });
    }
    if openings.is_empty() {
        bail!(
            "opening suite {} contains no SFEN positions",
            path.display()
        );
    }
    Ok(openings)
}

fn select_suite_opening<'a>(
    openings: &'a [OpeningPosition],
    order: OpeningOrder,
    seed: u64,
    pair_index: u32,
) -> &'a OpeningPosition {
    match order {
        OpeningOrder::Sequential => &openings[pair_index as usize % openings.len()],
        OpeningOrder::Random => {
            let mut rng = StdRng::seed_from_u64(opening_seed(seed, pair_index, 0));
            &openings[rng.random_range(0..openings.len())]
        }
    }
}

fn generate_opening_board(
    base: &Board,
    opening_random_plies: u16,
    seed: u64,
    pair_index: u32,
) -> Result<(Board, Vec<String>)> {
    if opening_random_plies == 0 {
        return Ok((base.clone(), Vec::new()));
    }

    for attempt in 0..16 {
        let mut board = base.clone();
        let mut rng = StdRng::seed_from_u64(opening_seed(seed, pair_index, attempt));
        let mut completed = 0;
        let mut played_moves = Vec::with_capacity(opening_random_plies as usize);

        while completed < opening_random_plies && board.status() == GameStatus::Ongoing {
            let moves = legal_moves(&board);
            if moves.is_empty() {
                break;
            }
            let mv = moves[rng.random_range(0..moves.len())];
            board.play(mv);
            played_moves.push(mv.to_string());
            completed += 1;
        }

        if completed == opening_random_plies && board.status() == GameStatus::Ongoing {
            return Ok((board, played_moves));
        }
    }

    bail!(
        "failed to generate a non-terminal opening after {} random plies; try reducing --opening-random-plies",
        opening_random_plies
    )
}

fn game_opening(
    base_board: &Board,
    openings: Option<&[OpeningPosition]>,
    args: &SelfPlayArgs,
    game_index: u32,
) -> Result<(Board, OpeningRecord, Vec<String>)> {
    let (base, mut record) = if let Some(openings) = openings {
        let selection_index = match args.opening_unit {
            OpeningUnit::Pair => game_index / 2,
            OpeningUnit::Game => game_index,
        };
        if args.opening_unit == OpeningUnit::Game && selection_index as usize >= openings.len() {
            bail!(
                "opening suite has {} positions, but game index {} requires one",
                openings.len(),
                selection_index
            );
        }
        let opening = if args.opening_unit == OpeningUnit::Game {
            &openings[selection_index as usize]
        } else {
            select_suite_opening(openings, args.opening_order, args.seed, selection_index)
        };
        let board = Board::from_sfen(&opening.sfen).map_err(|err| {
            anyhow!(
                "failed to parse selected opening SFEN at suite index {}: {}: {err}",
                opening.suite_index,
                opening.sfen
            )
        })?;
        (
            board,
            OpeningRecord {
                source: "suite".to_string(),
                suite_index: Some(opening.suite_index),
                base_sfen: opening.sfen.clone(),
                random_plies: args.opening_random_plies,
                random_seed: None,
            },
        )
    } else {
        (
            base_board.clone(),
            OpeningRecord {
                source: "sfen".to_string(),
                suite_index: None,
                base_sfen: base_board.to_string(),
                random_plies: args.opening_random_plies,
                random_seed: None,
            },
        )
    };
    if args.opening_random_plies > 0 {
        let pair_index = game_index / 2;
        let random_seed = opening_seed(args.seed, pair_index, 0);
        record.random_seed = Some(random_seed);
        let (board, moves) =
            generate_opening_board(&base, args.opening_random_plies, args.seed, pair_index)?;
        Ok((board, record, moves))
    } else {
        Ok((base, record, Vec::new()))
    }
}

enum GameEngine<'a> {
    InProcess(&'a EngineConfig),
    External(UsiEngineClient),
}

impl<'a> GameEngine<'a> {
    fn start(config: &'a EngineConfig) -> Result<Self> {
        match &config.evaluator {
            EngineEvaluator::External { path, args } => {
                Ok(Self::External(UsiEngineClient::spawn(path, args)?))
            }
            EngineEvaluator::Handcrafted | EngineEvaluator::Nnue { .. } => {
                Ok(Self::InProcess(config))
            }
        }
    }

    fn search(
        &mut self,
        board: &Board,
        history: &PositionHistory,
        start_sfen: &str,
        moves: &[String],
        budget: SearchBudget,
    ) -> Result<EngineSearchResult> {
        match self {
            Self::InProcess(config) => search_with_engine(board, history, config),
            Self::External(client) => client.search(board, start_sfen, moves, budget),
        }
    }
}

/// Spawns a process, retrying briefly on `ETXTBSY` ("text file busy").
///
/// A just-written executable can transiently fail to launch on Unix with
/// `ETXTBSY`: when another thread in this process `fork()`s (any concurrent
/// `Command::spawn`) it inherits an open write handle to the file until that
/// child `exec`s, and the kernel refuses to `exec` a target that is still open
/// for writing anywhere. This race is common under the parallel test harness and
/// can also occur right after writing/installing an engine binary, so retry a few
/// times before giving up. On non-Unix targets this error does not arise, so we
/// spawn once.
fn spawn_retrying_text_file_busy(command: &mut ProcessCommand) -> std::io::Result<Child> {
    #[cfg(unix)]
    {
        // ETXTBSY is 26 on Linux/macOS/BSD.
        const ETXTBSY: i32 = 26;
        const MAX_ATTEMPTS: u32 = 50;
        const RETRY_DELAY: Duration = Duration::from_millis(10);
        let mut attempts = 0;
        loop {
            match command.spawn() {
                Err(err) if err.raw_os_error() == Some(ETXTBSY) && attempts < MAX_ATTEMPTS => {
                    attempts += 1;
                    thread::sleep(RETRY_DELAY);
                }
                result => return result,
            }
        }
    }
    #[cfg(not(unix))]
    {
        command.spawn()
    }
}

struct UsiEngineClient {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    stderr_lines: Arc<Mutex<Vec<String>>>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct UsiInfoTelemetry {
    total_nodes: u64,
    requested_budget_nodes: u64,
    consumed_budget_nodes: u64,
    alpha_beta_nodes: u64,
    completed_depth: u8,
    incomplete_iterations: u64,
    node_budget_cap_hits: u64,
    fallback_used: bool,
    play_move_was_searched: bool,
    last_completed_iteration_value: Option<i32>,
    completed_root_moves_in_interrupted_iteration: u32,
    partial_root_state: bool,
    interruption_reason: Option<String>,
    emergency_fallback_used: bool,
    missing_move: bool,
    node_counting_version: Option<String>,
    qsearch: QsearchTelemetry,
}

impl UsiEngineClient {
    fn spawn(path: &Path, args: &[String]) -> Result<Self> {
        Self::spawn_with_startup_timeout(path, args, USI_STARTUP_TIMEOUT)
    }

    fn spawn_with_startup_timeout(
        path: &Path,
        args: &[String],
        startup_timeout: Duration,
    ) -> Result<Self> {
        let mut command = ProcessCommand::new(path);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn_retrying_text_file_busy(&mut command)
            .with_context(|| format!("failed to launch external engine {}", path.display()))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("external engine stdin was not piped"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("external engine stdout was not piped"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow!("external engine stderr was not piped"))?;

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });

        let stderr_lines = Arc::new(Mutex::new(Vec::new()));
        let stderr_slot = Arc::clone(&stderr_lines);
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                let Ok(mut lines) = stderr_slot.lock() else {
                    break;
                };
                if lines.len() == USI_STDERR_LIMIT {
                    lines.remove(0);
                }
                lines.push(line);
            }
        });

        let mut client = Self {
            child,
            stdin,
            lines: rx,
            stderr_lines,
        };
        client.send_command("usi")?;
        client.read_until_exact("usiok", startup_timeout)?;
        client.send_command("isready")?;
        client.read_until_exact("readyok", startup_timeout)?;
        client.send_command("usinewgame")?;
        Ok(client)
    }

    fn search(
        &mut self,
        _board: &Board,
        start_sfen: &str,
        moves: &[String],
        budget: SearchBudget,
    ) -> Result<EngineSearchResult> {
        let started_at = Instant::now();
        self.send_command(&usi_position_command(start_sfen, moves))?;
        self.send_command(&go_command(budget))?;
        let timeout = search_timeout(budget);
        let (bestmove, telemetry) = self.read_bestmove(timeout)?;
        if let SearchBudget::Nodes(nodes) = budget {
            if telemetry.node_counting_version.as_deref() != Some(SEARCH_NODE_COUNTING_VERSION) {
                bail!(
                    "external engine did not report node counting version {SEARCH_NODE_COUNTING_VERSION}"
                );
            }
            if telemetry.requested_budget_nodes != nodes {
                bail!(
                    "external engine reported requested node budget {}, expected {nodes}",
                    telemetry.requested_budget_nodes
                );
            }
            let expected_consumed = telemetry.alpha_beta_nodes + telemetry.qsearch.qnodes;
            if telemetry.consumed_budget_nodes != expected_consumed {
                bail!(
                    "external engine reported consumed node budget {}, but alpha-beta plus qsearch counters total {expected_consumed}",
                    telemetry.consumed_budget_nodes
                );
            }
        }
        let alpha_beta_nodes = if telemetry.alpha_beta_nodes == 0 {
            telemetry.total_nodes
        } else {
            telemetry.alpha_beta_nodes
        };
        Ok(EngineSearchResult {
            best_move: bestmove,
            play_move_was_searched: telemetry.play_move_was_searched,
            last_completed_iteration_value: telemetry.last_completed_iteration_value,
            completed_root_moves_in_interrupted_iteration: telemetry
                .completed_root_moves_in_interrupted_iteration,
            partial_root_state: telemetry.partial_root_state,
            interruption_reason: telemetry
                .interruption_reason
                .unwrap_or_else(|| "unspecified".to_string()),
            emergency_fallback_used: telemetry.emergency_fallback_used,
            missing_move: telemetry.missing_move,
            total_nodes: alpha_beta_nodes,
            requested_budget_nodes: telemetry.requested_budget_nodes,
            consumed_budget_nodes: telemetry.consumed_budget_nodes,
            alpha_beta_nodes,
            completed_depth: telemetry.completed_depth,
            incomplete_iterations: telemetry.incomplete_iterations,
            node_budget_cap_hits: telemetry.node_budget_cap_hits,
            fallback_used: telemetry.fallback_used || telemetry.emergency_fallback_used,
            elapsed_ms: started_at.elapsed().as_secs_f64() * 1_000.0,
            qsearch: telemetry.qsearch,
        })
    }

    fn send_command(&mut self, command: &str) -> Result<()> {
        writeln!(self.stdin, "{command}").context("failed to write to external engine")?;
        self.stdin
            .flush()
            .context("failed to flush external engine stdin")
    }

    fn read_until_exact(&mut self, expected: &str, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            let line = self.recv_line_until(deadline)?;
            if line == expected {
                return Ok(());
            }
        }
    }

    fn read_bestmove(&mut self, timeout: Duration) -> Result<(Option<String>, UsiInfoTelemetry)> {
        let deadline = Instant::now() + timeout;
        let mut telemetry = UsiInfoTelemetry::default();
        loop {
            let line = self.recv_line_until(deadline)?;
            if let Some(rest) = line.strip_prefix("bestmove ") {
                let move_text = rest.split_whitespace().next().unwrap_or_default();
                if move_text.is_empty() {
                    bail!("external engine returned empty bestmove");
                }
                if move_text == "resign" {
                    return Ok((None, telemetry));
                }
                return Ok((Some(move_text.to_string()), telemetry));
            }
            if line.starts_with("info string invalid position command:")
                || line.starts_with("info string invalid go command:")
            {
                bail!("external engine reported search setup error: {line}");
            }
            if line.starts_with("info ") {
                merge_usi_info_telemetry(&mut telemetry, &line);
                continue;
            }
        }
    }

    fn recv_line_until(&mut self, deadline: Instant) -> Result<String> {
        let now = Instant::now();
        if now >= deadline {
            self.check_child_status()?;
            bail!("external engine timed out{}", self.stderr_context());
        }
        match self.lines.recv_timeout(deadline - now) {
            Ok(line) => Ok(line),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.check_child_status()?;
                bail!("external engine timed out{}", self.stderr_context())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.check_child_status()?;
                bail!("external engine closed stdout{}", self.stderr_context())
            }
        }
    }

    fn check_child_status(&mut self) -> Result<()> {
        if let Some(status) = self
            .child
            .try_wait()
            .context("check external engine status")?
        {
            bail!(
                "external engine exited with status {status}{}",
                self.stderr_context()
            );
        }
        Ok(())
    }

    fn stderr_context(&self) -> String {
        let Ok(lines) = self.stderr_lines.lock() else {
            return String::new();
        };
        if lines.is_empty() {
            String::new()
        } else {
            format!("; recent stderr: {}", lines.join(" | "))
        }
    }
}

fn usi_position_command(base_sfen: &str, moves: &[String]) -> String {
    let mut command = format!("position sfen {base_sfen}");
    if !moves.is_empty() {
        command.push_str(" moves ");
        command.push_str(&moves.join(" "));
    }
    command
}

impl Drop for UsiEngineClient {
    fn drop(&mut self) {
        let _ = self.send_command("quit");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(test, not(feature = "extended-json")))]
fn parse_usi_info_telemetry(line: &str) -> UsiInfoTelemetry {
    let mut telemetry = UsiInfoTelemetry::default();
    merge_usi_info_telemetry(&mut telemetry, line);
    telemetry
}

fn merge_usi_info_telemetry(telemetry: &mut UsiInfoTelemetry, line: &str) {
    let mut tokens = line
        .strip_prefix("info ")
        .unwrap_or(line)
        .split_whitespace();
    while let Some(token) = tokens.next() {
        match token {
            "string" => break,
            "depth" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.completed_depth = value;
                }
            }
            "nodes" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.total_nodes = value;
                    telemetry.alpha_beta_nodes = value;
                }
            }
            "requestedBudgetNodes" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.requested_budget_nodes = value;
                }
            }
            "consumedBudgetNodes" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.consumed_budget_nodes = value;
                }
            }
            "alphaBetaNodes" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.alpha_beta_nodes = value;
                }
            }
            "completedDepth" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.completed_depth = value;
                }
            }
            "incompleteIterations" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.incomplete_iterations = value;
                }
            }
            "nodeBudgetCapHits" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.node_budget_cap_hits = value;
                }
            }
            "fallback" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.fallback_used = value != 0;
                }
            }
            "rootResultSchema" => {
                let _ = tokens.next();
            }
            "playMoveWasSearched" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.play_move_was_searched = value != 0;
                }
            }
            "lastCompletedIterationValue" => {
                telemetry.last_completed_iteration_value = tokens
                    .next()
                    .filter(|value| *value != "null")
                    .and_then(|value| value.parse::<i32>().ok());
            }
            "completedIterationDepth" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.completed_depth = value;
                }
            }
            "completedRootMovesInInterruptedIteration" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u32>().ok()) {
                    telemetry.completed_root_moves_in_interrupted_iteration = value;
                }
            }
            "partialRootState" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.partial_root_state = value != 0;
                }
            }
            "interruptionReason" => {
                telemetry.interruption_reason = tokens.next().map(str::to_string);
            }
            "emergencyFallbackUsed" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.emergency_fallback_used = value != 0;
                }
            }
            "missingMove" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.missing_move = value != 0;
                }
            }
            "nodeCountingVersion" => {
                telemetry.node_counting_version = tokens.next().map(str::to_string);
            }
            "qnodes" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.qsearch.qnodes = value;
                }
            }
            "qsearchMaxPly" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u8>().ok()) {
                    telemetry.qsearch.qsearch_max_ply = value;
                }
            }
            "qsearchCapHits" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.qsearch.qsearch_cap_hits = value;
                }
            }
            "qsearchCheckMoveTries" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.qsearch.qsearch_check_move_tries = value;
                }
            }
            "qsearchDeltaPrunes" => {
                if let Some(value) = tokens.next().and_then(|value| value.parse::<u64>().ok()) {
                    telemetry.qsearch.qsearch_delta_prunes = value;
                }
            }
            _ => {}
        }
    }
}

fn go_command(budget: SearchBudget) -> String {
    match budget {
        SearchBudget::Depth(depth) => format!("go depth {}", depth.max(1)),
        SearchBudget::Movetime {
            max_depth: Some(max_depth),
            millis,
        } => {
            format!("go movetime {millis} depth {}", max_depth.max(1))
        }
        SearchBudget::Movetime {
            max_depth: None,
            millis,
        } => format!("go movetime {millis}"),
        SearchBudget::Nodes(nodes) => format!("go nodes {nodes}"),
    }
}

fn search_timeout(budget: SearchBudget) -> Duration {
    match budget {
        SearchBudget::Depth(_) => USI_DEPTH_SEARCH_TIMEOUT,
        SearchBudget::Movetime { millis, .. } => {
            Duration::from_millis(u64::from(millis)) + USI_SEARCH_TIMEOUT_GRACE
        }
        SearchBudget::Nodes(_) => USI_DEPTH_SEARCH_TIMEOUT,
    }
}

fn seat_for_color(color: Color, a_color: Color) -> Seat {
    if color == a_color { Seat::A } else { Seat::B }
}

fn terminal_adjudication(
    board: &Board,
    history: &PositionHistory,
    a_color: Color,
) -> Option<(Option<Seat>, GameTerminationReason)> {
    debug_assert!(history.matches_current(board));
    let black_king = board.has(Color::Black, Piece::King);
    let white_king = board.has(Color::White, Piece::King);
    if !black_king || !white_king {
        let winner = match (black_king, white_king) {
            (true, false) => Some(seat_for_color(Color::Black, a_color)),
            (false, true) => Some(seat_for_color(Color::White, a_color)),
            (false, false) => None,
            (true, true) => unreachable!(),
        };
        let winner = board
            .immediate_winner()
            .map(|color| seat_for_color(color, a_color))
            .or(winner);
        return Some((winner, GameTerminationReason::KingCaptured));
    }

    if let Some(winner) = board.immediate_winner() {
        return Some((
            Some(seat_for_color(winner, a_color)),
            GameTerminationReason::NoLegalMove,
        ));
    }

    match history.adjudication() {
        HistoryAdjudication::RepetitionDraw => {
            return Some((None, GameTerminationReason::RepetitionDraw));
        }
        HistoryAdjudication::PerpetualCheckLoss(loser) => {
            return Some((
                Some(seat_for_color(!loser, a_color)),
                GameTerminationReason::PerpetualCheckLoss,
            ));
        }
        HistoryAdjudication::Ongoing => {}
    }

    (board.status() != GameStatus::Ongoing).then(|| {
        (
            terminal_winner(board, a_color),
            GameTerminationReason::NoLegalMove,
        )
    })
}

fn terminal_winner(board: &Board, a_color: Color) -> Option<Seat> {
    board
        .winner()
        .map(|winner| if winner == a_color { Seat::A } else { Seat::B })
}

fn play_self_play_game(
    game_index: u32,
    args: &SelfPlayArgs,
    base_board: &Board,
    openings: Option<&[OpeningPosition]>,
    engine_a: &EngineConfig,
    engine_b: &EngineConfig,
) -> Result<GameResult> {
    let (mut board, opening, mut position_moves) =
        game_opening(base_board, openings, args, game_index)?;
    let start_sfen = board.to_string();
    let mut history = PositionHistory::new(board.clone());
    let a_color = game_a_color(game_index);
    let mut winner = None;
    let mut termination_reason = GameTerminationReason::Unfinished;
    let mut plies = 0;
    let mut total_nodes = 0;
    let mut requested_budget_nodes = 0;
    let mut consumed_budget_nodes = 0;
    let mut alpha_beta_nodes = 0;
    let mut completed_depth = 0;
    let mut incomplete_iterations = 0;
    let mut node_budget_cap_hits = 0;
    let mut fallbacks = 0;
    let mut total_elapsed_ms = 0.0;
    let mut total_qsearch = QsearchTelemetry::default();
    let mut a_total_nodes = 0;
    let mut a_requested_budget_nodes = 0;
    let mut a_consumed_budget_nodes = 0;
    let mut a_alpha_beta_nodes = 0;
    let mut a_completed_depth = 0;
    let mut a_incomplete_iterations = 0;
    let mut a_node_budget_cap_hits = 0;
    let mut a_fallbacks = 0;
    let mut a_total_elapsed_ms = 0.0;
    let mut a_qsearch = QsearchTelemetry::default();
    let mut b_total_nodes = 0;
    let mut b_requested_budget_nodes = 0;
    let mut b_consumed_budget_nodes = 0;
    let mut b_alpha_beta_nodes = 0;
    let mut b_completed_depth = 0;
    let mut b_incomplete_iterations = 0;
    let mut b_node_budget_cap_hits = 0;
    let mut b_fallbacks = 0;
    let mut b_total_elapsed_ms = 0.0;
    let mut b_qsearch = QsearchTelemetry::default();
    let mut moves = Vec::new();
    let mut runtime_a = GameEngine::start(engine_a)
        .map_err(|err| anyhow!("failed to start engine A in game {}: {err}", game_index + 1))?;
    let mut runtime_b = GameEngine::start(engine_b)
        .map_err(|err| anyhow!("failed to start engine B in game {}: {err}", game_index + 1))?;

    for ply in 0..args.max_plies {
        if let Some((terminal_winner, reason)) = terminal_adjudication(&board, &history, a_color) {
            winner = terminal_winner;
            termination_reason = reason;
            break;
        }

        let config = if board.side_to_move() == a_color {
            engine_a
        } else {
            engine_b
        };
        let runtime = if board.side_to_move() == a_color {
            &mut runtime_a
        } else {
            &mut runtime_b
        };
        let current_sfen = board.to_string();
        let summary = runtime
            .search(&board, &history, &opening.base_sfen, &position_moves, config.budget)
            .map_err(|err| {
            anyhow!(
                "search failed in game {} on ply {} with {} to move (engine {}, sfen: {}, moves: {}): {err}",
                game_index + 1,
                ply + 1,
                color_name(board.side_to_move()),
                config.label,
                current_sfen,
                moves.join(" ")
            )
            })?;
        total_nodes += summary.total_nodes;
        requested_budget_nodes += summary.requested_budget_nodes;
        consumed_budget_nodes += summary.consumed_budget_nodes;
        alpha_beta_nodes += summary.alpha_beta_nodes;
        completed_depth = completed_depth.max(summary.completed_depth);
        incomplete_iterations += summary.incomplete_iterations;
        node_budget_cap_hits += summary.node_budget_cap_hits;
        fallbacks += u64::from(summary.fallback_used);
        total_elapsed_ms += summary.elapsed_ms;
        total_qsearch.add(summary.qsearch);
        if board.side_to_move() == a_color {
            a_total_nodes += summary.total_nodes;
            a_requested_budget_nodes += summary.requested_budget_nodes;
            a_consumed_budget_nodes += summary.consumed_budget_nodes;
            a_alpha_beta_nodes += summary.alpha_beta_nodes;
            a_completed_depth = a_completed_depth.max(summary.completed_depth);
            a_incomplete_iterations += summary.incomplete_iterations;
            a_node_budget_cap_hits += summary.node_budget_cap_hits;
            a_fallbacks += u64::from(summary.fallback_used);
            a_total_elapsed_ms += summary.elapsed_ms;
            a_qsearch.add(summary.qsearch);
        } else {
            b_total_nodes += summary.total_nodes;
            b_requested_budget_nodes += summary.requested_budget_nodes;
            b_consumed_budget_nodes += summary.consumed_budget_nodes;
            b_alpha_beta_nodes += summary.alpha_beta_nodes;
            b_completed_depth = b_completed_depth.max(summary.completed_depth);
            b_incomplete_iterations += summary.incomplete_iterations;
            b_node_budget_cap_hits += summary.node_budget_cap_hits;
            b_fallbacks += u64::from(summary.fallback_used);
            b_total_elapsed_ms += summary.elapsed_ms;
            b_qsearch.add(summary.qsearch);
        }
        let Some(best_move) = summary.best_move else {
            bail!(
                "nonterminal engine-missing-move is a match harness error in game {} on ply {} \
                 (engine {}, searched={}, emergency={}, interruption={}, sfen: {}, moves: {})",
                game_index + 1,
                ply + 1,
                config.label,
                summary.play_move_was_searched,
                summary.emergency_fallback_used,
                summary.interruption_reason,
                current_sfen,
                moves.join(" ")
            );
        };
        let mv = Move::from_str(&best_move)
            .map_err(|err| anyhow!("engine returned invalid move {best_move}: {err}"))?;
        board.try_play(mv).map_err(|_| {
            anyhow!(
                "engine {} returned illegal move {} in game {} on ply {} with {} to move (sfen: {}, moves: {})",
                config.label,
                best_move,
                game_index + 1,
                ply + 1,
                color_name(board.side_to_move()),
                current_sfen,
                moves.join(" ")
            )
        })?;
        position_moves.push(best_move.clone());
        moves.push(best_move);
        history.push(board.clone());
        plies = ply + 1;
        if let Some((terminal_winner, reason)) = terminal_adjudication(&board, &history, a_color) {
            winner = terminal_winner;
            termination_reason = reason;
            break;
        }
    }
    if termination_reason == GameTerminationReason::Unfinished {
        if let Some((terminal_winner, reason)) = terminal_adjudication(&board, &history, a_color) {
            winner = terminal_winner;
            termination_reason = reason;
        } else if plies >= args.max_plies {
            termination_reason = GameTerminationReason::MaximumPlyCapped;
        }
    }

    Ok(GameResult {
        a_color,
        winner,
        termination_reason,
        plies,
        total_nodes,
        requested_budget_nodes,
        consumed_budget_nodes,
        alpha_beta_nodes,
        completed_depth,
        incomplete_iterations,
        node_budget_cap_hits,
        fallbacks,
        total_elapsed_ms,
        total_qsearch,
        a_breakdown: search_breakdown_with_budget(
            a_total_nodes,
            a_total_elapsed_ms,
            a_qsearch,
            a_requested_budget_nodes,
            a_consumed_budget_nodes,
            a_alpha_beta_nodes,
            a_completed_depth,
            a_incomplete_iterations,
            a_node_budget_cap_hits,
            a_fallbacks,
        ),
        b_breakdown: search_breakdown_with_budget(
            b_total_nodes,
            b_total_elapsed_ms,
            b_qsearch,
            b_requested_budget_nodes,
            b_consumed_budget_nodes,
            b_alpha_beta_nodes,
            b_completed_depth,
            b_incomplete_iterations,
            b_node_budget_cap_hits,
            b_fallbacks,
        ),
        start_sfen,
        opening,
        moves,
    })
}

fn legal_moves(board: &Board) -> Vec<Move> {
    let mut moves = Vec::new();
    board.generate_moves(|piece_moves| {
        moves.extend(piece_moves);
        false
    });
    moves.sort_unstable_by_key(ToString::to_string);
    moves
}

fn color_name(color: Color) -> &'static str {
    match color {
        Color::Black => "black",
        Color::White => "white",
    }
}

fn game_a_color(game_index: u32) -> Color {
    if game_index % 2 == 0 {
        Color::Black
    } else {
        Color::White
    }
}

fn seat_name(seat: Seat) -> &'static str {
    match seat {
        Seat::A => "A",
        Seat::B => "B",
    }
}

fn result_name(winner: Option<Seat>, termination_reason: GameTerminationReason) -> &'static str {
    match winner {
        Some(Seat::A) => "a-win",
        Some(Seat::B) => "b-win",
        None => match termination_reason {
            GameTerminationReason::RepetitionDraw | GameTerminationReason::JishogiDraw => "draw",
            GameTerminationReason::MaximumPlyCapped => "capped",
            GameTerminationReason::Unfinished => "unfinished",
            _ => "draw",
        },
    }
}

fn score_rate_to_elo(score_rate: f64) -> f64 {
    let score_rate = score_rate.clamp(0.01, 0.99);
    400.0 * (score_rate / (1.0 - score_rate)).log10()
}

fn search_breakdown(
    total_nodes: u64,
    total_elapsed_ms: f64,
    qsearch: QsearchTelemetry,
) -> SearchBreakdown {
    let aggregate_nps = if total_elapsed_ms > 0.0 {
        total_nodes as f64 / (total_elapsed_ms / 1_000.0)
    } else {
        0.0
    };
    let aggregate_qnps = if total_elapsed_ms > 0.0 {
        qsearch.qnodes as f64 / (total_elapsed_ms / 1_000.0)
    } else {
        0.0
    };

    SearchBreakdown {
        total_nodes,
        alpha_beta_nodes: total_nodes,
        total_elapsed_ms,
        aggregate_nps,
        qnodes: qsearch.qnodes,
        aggregate_qnps,
        qsearch_max_ply: qsearch.qsearch_max_ply,
        qsearch_cap_hits: qsearch.qsearch_cap_hits,
        qsearch_check_move_tries: qsearch.qsearch_check_move_tries,
        qsearch_delta_prunes: qsearch.qsearch_delta_prunes,
        ..SearchBreakdown::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn search_breakdown_with_budget(
    total_nodes: u64,
    total_elapsed_ms: f64,
    qsearch: QsearchTelemetry,
    requested_budget_nodes: u64,
    consumed_budget_nodes: u64,
    alpha_beta_nodes: u64,
    completed_depth: u8,
    incomplete_iterations: u64,
    node_budget_cap_hits: u64,
    fallbacks: u64,
) -> SearchBreakdown {
    SearchBreakdown {
        requested_budget_nodes,
        consumed_budget_nodes,
        alpha_beta_nodes,
        completed_depth,
        incomplete_iterations,
        node_budget_cap_hits,
        fallbacks,
        ..search_breakdown(total_nodes, total_elapsed_ms, qsearch)
    }
}

fn rating_summary(stats: &MatchStats, games: u32) -> RatingSummary {
    let a_score = stats.a_wins as f64 + 0.5 * stats.draws as f64;
    let denom = f64::from(games.max(1));
    let score_rate = (a_score / denom).clamp(0.0, 1.0);
    let bounded_rate = score_rate.clamp(0.01, 0.99);
    let se = (bounded_rate * (1.0 - bounded_rate) / denom).sqrt();
    let lower_rate = (bounded_rate - 1.96 * se).clamp(0.01, 0.99);
    let upper_rate = (bounded_rate + 1.96 * se).clamp(0.01, 0.99);
    let total_breakdown = search_breakdown(
        stats.total_nodes,
        stats.total_elapsed_ms,
        stats.total_qsearch,
    );
    let mut warnings = Vec::new();
    if games < 30 {
        warnings.push("low sample: Elo and confidence interval are approximate".to_string());
    }
    if stats.draws == games && games > 0 {
        warnings.push("all games were drawn; estimate is uninformative".to_string());
    }
    let (pair_count, paired_elo, paired_elo_95_ci) = paired_rating(stats.pair_score_bins);
    if games > pair_count * 2 {
        warnings.push(format!(
            "{} game(s) are not part of a complete color-swapped pair and are excluded from paired statistics",
            games - pair_count * 2
        ));
    }

    RatingSummary {
        games,
        a_wins: stats.a_wins,
        b_wins: stats.b_wins,
        draws: stats.draws,
        decided_games: stats.a_wins + stats.b_wins,
        a_score,
        score_rate,
        approx_elo: score_rate_to_elo(bounded_rate),
        approx_elo_95_ci: [score_rate_to_elo(lower_rate), score_rate_to_elo(upper_rate)],
        pair_count,
        pair_score_bins: stats.pair_score_bins,
        paired_elo,
        paired_elo_95_ci,
        avg_plies: stats.total_plies as f64 / denom,
        total_nodes: stats.total_nodes,
        requested_budget_nodes: stats.a_breakdown.requested_budget_nodes
            + stats.b_breakdown.requested_budget_nodes,
        consumed_budget_nodes: stats.a_breakdown.consumed_budget_nodes
            + stats.b_breakdown.consumed_budget_nodes,
        alpha_beta_nodes: stats.total_nodes,
        completed_depth: stats
            .a_breakdown
            .completed_depth
            .max(stats.b_breakdown.completed_depth),
        incomplete_iterations: stats.a_breakdown.incomplete_iterations
            + stats.b_breakdown.incomplete_iterations,
        node_budget_cap_hits: stats.a_breakdown.node_budget_cap_hits
            + stats.b_breakdown.node_budget_cap_hits,
        fallbacks: stats.a_breakdown.fallbacks + stats.b_breakdown.fallbacks,
        total_elapsed_ms: stats.total_elapsed_ms,
        aggregate_nps: total_breakdown.aggregate_nps,
        qnodes: total_breakdown.qnodes,
        aggregate_qnps: total_breakdown.aggregate_qnps,
        qsearch_max_ply: total_breakdown.qsearch_max_ply,
        qsearch_cap_hits: total_breakdown.qsearch_cap_hits,
        qsearch_check_move_tries: total_breakdown.qsearch_check_move_tries,
        qsearch_delta_prunes: total_breakdown.qsearch_delta_prunes,
        a_breakdown: normalized_search_breakdown(stats.a_breakdown),
        b_breakdown: normalized_search_breakdown(stats.b_breakdown),
        warnings,
    }
}

fn stats_from_summary(summary: &RatingSummary) -> MatchStats {
    let a_breakdown = normalized_search_breakdown(summary.a_breakdown);
    let b_breakdown = normalized_search_breakdown(summary.b_breakdown);
    MatchStats {
        a_wins: summary.a_wins,
        b_wins: summary.b_wins,
        draws: summary.draws,
        total_nodes: summary.total_nodes,
        total_elapsed_ms: summary.total_elapsed_ms,
        total_qsearch: QsearchTelemetry {
            qnodes: summary.qnodes,
            qsearch_max_ply: summary.qsearch_max_ply,
            qsearch_cap_hits: summary.qsearch_cap_hits,
            qsearch_check_move_tries: summary.qsearch_check_move_tries,
            qsearch_delta_prunes: summary.qsearch_delta_prunes,
        },
        total_plies: (summary.avg_plies * f64::from(summary.games)).round() as u64,
        a_breakdown,
        b_breakdown,
        pair_score_bins: summary.pair_score_bins,
        pending_pair_scores: BTreeMap::new(),
    }
}

fn normalized_search_breakdown(mut breakdown: SearchBreakdown) -> SearchBreakdown {
    let requested_budget_nodes = breakdown.requested_budget_nodes;
    let consumed_budget_nodes = breakdown.consumed_budget_nodes;
    let alpha_beta_nodes = if breakdown.alpha_beta_nodes == 0 {
        breakdown.total_nodes
    } else {
        breakdown.alpha_beta_nodes
    };
    let completed_depth = breakdown.completed_depth;
    let incomplete_iterations = breakdown.incomplete_iterations;
    let node_budget_cap_hits = breakdown.node_budget_cap_hits;
    let fallbacks = breakdown.fallbacks;
    breakdown = search_breakdown(
        breakdown.total_nodes,
        breakdown.total_elapsed_ms,
        breakdown.qsearch(),
    );
    breakdown.requested_budget_nodes = requested_budget_nodes;
    breakdown.consumed_budget_nodes = consumed_budget_nodes;
    breakdown.alpha_beta_nodes = alpha_beta_nodes;
    breakdown.completed_depth = completed_depth;
    breakdown.incomplete_iterations = incomplete_iterations;
    breakdown.node_budget_cap_hits = node_budget_cap_hits;
    breakdown.fallbacks = fallbacks;
    breakdown
}

fn paired_rating(bins: [u32; 5]) -> (u32, f64, [f64; 2]) {
    let pairs: u32 = bins.iter().sum();
    if pairs == 0 {
        return (0, 0.0, [0.0, 0.0]);
    }
    let n = f64::from(pairs);
    let mean = bins
        .iter()
        .enumerate()
        .map(|(bin, count)| bin as f64 / 4.0 * f64::from(*count))
        .sum::<f64>()
        / n;
    let bounded = mean.clamp(0.001, 0.999);
    let variance = if pairs > 1 {
        bins.iter()
            .enumerate()
            .map(|(bin, count)| {
                let delta = bin as f64 / 4.0 - mean;
                delta * delta * f64::from(*count)
            })
            .sum::<f64>()
            / (n - 1.0)
    } else {
        0.25
    };
    let score_se = (variance / n).sqrt();
    let derivative = 400.0 / std::f64::consts::LN_10 / (bounded * (1.0 - bounded));
    let elo = score_rate_to_elo(bounded);
    let elo_se = derivative * score_se;
    (pairs, elo, [elo - 1.96 * elo_se, elo + 1.96 * elo_se])
}

fn normalized_report_command_value(command: serde_json::Value) -> Result<serde_json::Value> {
    let mut object = command
        .as_object()
        .cloned()
        .ok_or_else(|| anyhow!("report command is not a JSON object"))?;
    object.remove("games");
    object.remove("threads");
    Ok(serde_json::Value::Object(object))
}

fn compare_existing_report_field(
    report_path: &Path,
    field_name: &str,
    existing: &serde_json::Value,
    expected: &serde_json::Value,
) -> Result<()> {
    if existing == expected {
        return Ok(());
    }
    let existing_json =
        serde_json::to_string(existing).context("serialize existing report field for error")?;
    let expected_json =
        serde_json::to_string(expected).context("serialize expected report field for error")?;
    bail!(
        "cannot merge {} because existing report {} does not match current self-play configuration (existing={}, current={})",
        report_path.display(),
        field_name,
        existing_json,
        expected_json
    );
}

fn validate_existing_report_merge_compatibility(
    report_path: &Path,
    value: &serde_json::Value,
    expected_ruleset: &str,
    expected_command: &ReportCommand,
    expected_engines: &[ReportEngine],
) -> Result<()> {
    let existing_ruleset = value
        .get("ruleset")
        .ok_or_else(|| anyhow!("existing report {} has no ruleset", report_path.display()))?;
    compare_existing_report_field(
        report_path,
        "ruleset",
        existing_ruleset,
        &serde_json::Value::String(expected_ruleset.to_string()),
    )?;

    let existing_command = value
        .get("command")
        .ok_or_else(|| anyhow!("existing report {} has no command", report_path.display()))?
        .clone();
    let expected_command = normalized_report_command_value(
        serde_json::to_value(expected_command).context("serialize expected report command")?,
    )?;
    let existing_command = normalized_report_command_value(existing_command)?;
    compare_existing_report_field(report_path, "command", &existing_command, &expected_command)?;

    let existing_engines = value
        .get("engines")
        .ok_or_else(|| anyhow!("existing report {} has no engines", report_path.display()))?;
    let expected_engines =
        serde_json::to_value(expected_engines).context("serialize expected report engines")?;
    compare_existing_report_field(report_path, "engines", existing_engines, &expected_engines)?;

    Ok(())
}

fn load_existing_report_stats(
    report_path: &Path,
    expected_ruleset: &str,
    expected_command: &ReportCommand,
    expected_engines: &[ReportEngine],
) -> Result<(MatchStats, u32)> {
    let bytes = fs::read(report_path).with_context(|| format!("read {}", report_path.display()))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("parse {}", report_path.display()))?;
    validate_existing_report_merge_compatibility(
        report_path,
        &value,
        expected_ruleset,
        expected_command,
        expected_engines,
    )?;
    let summary_value = value
        .get("summary")
        .ok_or_else(|| anyhow!("existing report {} has no summary", report_path.display()))?;
    let summary: RatingSummary = serde_json::from_value(summary_value.clone())
        .with_context(|| format!("parse summary in {}", report_path.display()))?;
    Ok((stats_from_summary(&summary), summary.games))
}

fn prompt_report_conflict_action(report_dir: &Path) -> Result<ReportConflictAction> {
    loop {
        println!(
            "{} already contains a self-play report. What to do?",
            report_dir.display()
        );
        println!("1. Abort");
        println!("2. Self-play more and merge result");
        println!("3. Discard saved and override with new result");
        print!("choice [1/2/3]> ");
        io::stdout().flush()?;

        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            bail!("self-play report already exists and no conflict choice was provided");
        }
        match line.trim() {
            "1" | "abort" | "Abort" => return Ok(ReportConflictAction::Abort),
            "2" | "merge" | "Merge" => return Ok(ReportConflictAction::Merge),
            "3" | "overwrite" | "override" | "Overwrite" | "Override" => {
                return Ok(ReportConflictAction::Overwrite);
            }
            _ => println!("enter 1, 2, or 3"),
        }
    }
}

fn prepare_self_play_report_output(
    report_dir: Option<&Path>,
    expected_ruleset: &str,
    expected_command: &ReportCommand,
    expected_engines: &[ReportEngine],
) -> Result<Option<SelfPlayReportOutput>> {
    let Some(report_dir) = report_dir else {
        return Ok(None);
    };

    let report_path = report_dir.join(SELF_PLAY_REPORT_FILE);
    let games_path = report_dir.join(SELF_PLAY_GAMES_FILE);
    let has_existing_report = report_path.exists();
    let has_existing_games = games_path.exists();
    let action = if has_existing_report || has_existing_games {
        prompt_report_conflict_action(report_dir)?
    } else {
        ReportConflictAction::Overwrite
    };

    match action {
        ReportConflictAction::Abort => bail!("self-play report already exists"),
        ReportConflictAction::Merge => Ok(Some(prepare_self_play_report_merge_output(
            report_dir,
            &report_path,
            &games_path,
            has_existing_report,
            has_existing_games,
            expected_ruleset,
            expected_command,
            expected_engines,
        )?)),
        ReportConflictAction::Overwrite => {
            fs::create_dir_all(report_dir)?;
            let games_writer = fs::File::create(&games_path)
                .with_context(|| format!("create {}", games_path.display()))?;
            Ok(Some(SelfPlayReportOutput {
                games_writer,
                report_path,
                existing_stats: MatchStats::default(),
                game_index_offset: 0,
            }))
        }
    }
}

fn prepare_self_play_report_merge_output(
    report_dir: &Path,
    report_path: &Path,
    games_path: &Path,
    has_existing_report: bool,
    has_existing_games: bool,
    expected_ruleset: &str,
    expected_command: &ReportCommand,
    expected_engines: &[ReportEngine],
) -> Result<SelfPlayReportOutput> {
    if !has_existing_report {
        bail!(
            "cannot merge {} because {} is missing",
            report_dir.display(),
            SELF_PLAY_REPORT_FILE
        );
    }
    if !has_existing_games {
        bail!(
            "cannot merge {} because {} is missing",
            report_dir.display(),
            SELF_PLAY_GAMES_FILE
        );
    }

    fs::create_dir_all(report_dir)?;
    let (mut existing_stats, game_index_offset) = load_existing_report_stats(
        report_path,
        expected_ruleset,
        expected_command,
        expected_engines,
    )?;
    restore_pair_scores(&mut existing_stats, games_path, game_index_offset)?;
    let games_writer = fs::OpenOptions::new()
        .append(true)
        .open(games_path)
        .with_context(|| format!("open {}", games_path.display()))?;
    Ok(SelfPlayReportOutput {
        games_writer,
        report_path: report_path.to_path_buf(),
        existing_stats,
        game_index_offset,
    })
}

// Rebuild paired statistics from the log, including pairs split across runs and
// results delivered out of order by self-play workers. Older reports did not
// persist their pending scores and may also have undercounted completed pairs.
fn restore_pair_scores(stats: &mut MatchStats, games_path: &Path, games: u32) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PairResult {
        pair_index: u32,
        winner: Option<String>,
    }

    let reader = BufReader::new(
        fs::File::open(games_path).with_context(|| format!("open {}", games_path.display()))?,
    );
    let mut pairs = BTreeMap::<u32, Vec<f64>>::new();
    let mut records = 0u32;
    for (line_index, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let record: PairResult = serde_json::from_str(&line)
            .with_context(|| format!("parse {} line {}", games_path.display(), line_index + 1))?;
        let score = match record.winner.as_deref() {
            Some("A") => 1.0,
            Some("B") => 0.0,
            None => 0.5,
            Some(winner) => bail!("invalid winner `{winner}` in {}", games_path.display()),
        };
        pairs.entry(record.pair_index).or_default().push(score);
        records += 1;
    }
    if records != games {
        bail!(
            "cannot merge: {} contains {records} games but the report summary contains {games}",
            games_path.display()
        );
    }
    stats.pair_score_bins = [0; 5];
    stats.pending_pair_scores.clear();
    for (pair_index, scores) in pairs {
        match scores.as_slice() {
            [first, second] => {
                let bin = ((first + second) * 2.0).round() as usize;
                stats.pair_score_bins[bin] += 1;
            }
            [_] => {
                stats.pending_pair_scores.insert(pair_index, scores);
            }
            _ => bail!(
                "pair {pair_index} in {} has more than two games",
                games_path.display()
            ),
        }
    }
    Ok(())
}

fn game_json_record(game_index: u32, result: &GameResult) -> GameJsonRecord {
    GameJsonRecord {
        schema: "haitaka-self-play-game",
        schema_version: 3,
        game_index: game_index + 1,
        pair_index: game_index / 2,
        a_color: color_name(result.a_color).to_string(),
        b_color: color_name(!result.a_color).to_string(),
        opening: result.opening.clone(),
        start_sfen: result.start_sfen.clone(),
        moves: result.moves.clone(),
        result: result_name(result.winner, result.termination_reason).to_string(),
        winner: result.winner.map(seat_name).map(str::to_string),
        termination_schema: SELF_PLAY_TERMINATION_SCHEMA,
        termination_reason: result.termination_reason.as_str(),
        history_rules_version: HISTORY_RULES_VERSION,
        plies: result.plies,
        total_nodes: result.total_nodes,
        requested_budget_nodes: result.requested_budget_nodes,
        consumed_budget_nodes: result.consumed_budget_nodes,
        alpha_beta_nodes: result.alpha_beta_nodes,
        completed_depth: result.completed_depth,
        incomplete_iterations: result.incomplete_iterations,
        node_budget_cap_hits: result.node_budget_cap_hits,
        fallbacks: result.fallbacks,
        total_elapsed_ms: result.total_elapsed_ms,
        aggregate_nps: search_breakdown(
            result.total_nodes,
            result.total_elapsed_ms,
            result.total_qsearch,
        )
        .aggregate_nps,
        qnodes: result.total_qsearch.qnodes,
        aggregate_qnps: search_breakdown(
            result.total_nodes,
            result.total_elapsed_ms,
            result.total_qsearch,
        )
        .aggregate_qnps,
        qsearch_max_ply: result.total_qsearch.qsearch_max_ply,
        qsearch_cap_hits: result.total_qsearch.qsearch_cap_hits,
        qsearch_check_move_tries: result.total_qsearch.qsearch_check_move_tries,
        qsearch_delta_prunes: result.total_qsearch.qsearch_delta_prunes,
        a_breakdown: result.a_breakdown,
        b_breakdown: result.b_breakdown,
        failure_state: None,
    }
}

fn report_engine(engine: &EngineConfig, archive: Option<&ArchiveLaunch>) -> ReportEngine {
    match &engine.evaluator {
        EngineEvaluator::Handcrafted => ReportEngine {
            label: engine.label,
            kind: "handcrafted".to_string(),
            budget: describe_budget(engine.budget),
            command: None,
            args: Vec::new(),
            nnue: None,
            nnue_sha256: None,
            archive_path: None,
            archive: None,
        },
        EngineEvaluator::Nnue { path, .. } => ReportEngine {
            label: engine.label,
            kind: "nnue".to_string(),
            budget: describe_budget(engine.budget),
            command: None,
            args: Vec::new(),
            nnue: Some(path.display().to_string()),
            nnue_sha256: file_sha256(path).ok(),
            archive_path: None,
            archive: None,
        },
        EngineEvaluator::External { path, args } => {
            if let Some(archive) = archive {
                ReportEngine {
                    label: engine.label,
                    kind: "archive-usi".to_string(),
                    budget: describe_budget(engine.budget),
                    command: Some(archive.manifest.runtime.executable.clone()),
                    args: archive_report_args(archive, args),
                    nnue: None,
                    nnue_sha256: None,
                    archive_path: Some(archive.source_archive_path.display().to_string()),
                    archive: Some(archive.manifest.clone()),
                }
            } else {
                ReportEngine {
                    label: engine.label,
                    kind: "external-usi".to_string(),
                    budget: describe_budget(engine.budget),
                    command: Some(path.display().to_string()),
                    args: args.clone(),
                    nnue: None,
                    nnue_sha256: None,
                    archive_path: None,
                    archive: None,
                }
            }
        }
    }
}

fn archive_report_args(archive: &ArchiveLaunch, launch_args: &[String]) -> Vec<String> {
    let user_args = launch_args
        .strip_prefix(archive.engine_args.as_slice())
        .unwrap_or_default();
    archive
        .report_engine_args
        .iter()
        .chain(user_args)
        .cloned()
        .collect()
}

fn report_command(args: &SelfPlayArgs, threads: usize) -> ReportCommand {
    ReportCommand {
        games: args.games,
        threads,
        a_depth: args.a_depth,
        b_depth: args.b_depth,
        movetime_ms: args.movetime_ms,
        nodes_per_move: args.nodes_per_move,
        node_counting_version: args
            .nodes_per_move
            .map(|_| SEARCH_NODE_COUNTING_VERSION.to_string()),
        sfen: args.sfen.clone(),
        openings: args
            .openings
            .as_ref()
            .map(|path| path.display().to_string()),
        opening_order: args.opening_order,
        opening_unit: args.opening_unit,
        opening_random_plies: args.opening_random_plies,
        seed: args.seed,
        max_plies: args.max_plies,
    }
}

fn unix_timestamp_seconds() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before unix epoch")?
        .as_secs())
}

fn self_play_report(
    args: &SelfPlayArgs,
    threads: usize,
    engines: Vec<ReportEngine>,
    summary: RatingSummary,
) -> Result<SelfPlayReport> {
    Ok(SelfPlayReport {
        schema: "haitaka-self-play-report",
        schema_version: 3,
        generated_at_unix_seconds: unix_timestamp_seconds()?,
        package: ReportPackage {
            name: env!("CARGO_PKG_NAME"),
            version: env!("CARGO_PKG_VERSION"),
        },
        git: ReportGit {
            commit: git_commit(),
            dirty: git_dirty(),
            executable_sha256: file_sha256(&std::env::current_exe()?)?,
        },
        ruleset: active_rule_profile(),
        command: report_command(args, threads),
        engines,
        summary,
    })
}

fn write_json_file<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut file = fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    serde_json::to_writer_pretty(&mut file, value)
        .with_context(|| format!("write {}", path.display()))?;
    writeln!(file).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

fn append_jsonl<T: Serialize>(writer: &mut impl Write, value: &T) -> Result<()> {
    serde_json::to_writer(&mut *writer, value).context("write game JSONL record")?;
    writeln!(writer).context("write game JSONL newline")?;
    Ok(())
}

fn play(args: PlayArgs) -> Result<()> {
    let mut board = parse_board(args.sfen.as_deref())?;
    for ply in 0..args.max_plies {
        println!();
        println!("ply: {} side: {:?}", ply + 1, board.side_to_move());
        println!("sfen: {board}");

        if board.status() != GameStatus::Ongoing {
            println!("game over: side to move has no legal moves");
            return Ok(());
        }

        let human_to_move = match args.human {
            HumanSide::Black => board.side_to_move() == Color::Black,
            HumanSide::White => board.side_to_move() == Color::White,
            HumanSide::None => false,
        };

        if human_to_move {
            let mv = read_human_move(&board)?;
            board
                .try_play(mv)
                .map_err(|_| anyhow!("illegal move: {mv}"))?;
        } else {
            let summary = haitaka_wasm::search_board_impl_handcrafted(&board, args.depth)
                .map_err(|err| anyhow!("search failed: {err}"))?;
            let Some(best_move) = summary.best_move else {
                println!("engine has no legal move");
                return Ok(());
            };
            println!(
                "engine: move={} score={:?} depth={} nodes={} nps={:.0} elapsed_ms={:.3} qnodes={} qnps={:.0} qmax={} qcap={} qchecks={} qdelta={}",
                best_move,
                summary.best_score,
                args.depth,
                summary.states,
                summary.nps,
                summary.elapsed_ms,
                summary.qsearch_stats.qnodes,
                if summary.elapsed_ms > 0.0 {
                    summary.qsearch_stats.qnodes as f64 / (summary.elapsed_ms / 1_000.0)
                } else {
                    0.0
                },
                summary.qsearch_stats.qsearch_max_ply,
                summary.qsearch_stats.qsearch_cap_hits,
                summary.qsearch_stats.qsearch_check_move_tries,
                summary.qsearch_stats.qsearch_delta_prunes,
            );
            let mv = Move::from_str(&best_move)
                .map_err(|err| anyhow!("engine returned invalid move {best_move}: {err}"))?;
            board.play(mv);
            if args.human == HumanSide::None {
                println!("sfen: {board}");
                return Ok(());
            }
        }
    }

    println!("stopped after {} plies", args.max_plies);
    Ok(())
}

fn read_human_move(board: &Board) -> Result<Move> {
    let moves = legal_moves(board);
    println!(
        "legal moves: {}",
        moves
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    );
    loop {
        print!("move> ");
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        let line = line.trim();
        if line == "quit" || line == "exit" {
            bail!("session stopped by user");
        }
        let Ok(mv) = Move::from_str(line) else {
            println!("enter a USI move such as 7g7f or P*5e");
            continue;
        };
        if board.is_legal(mv) {
            return Ok(mv);
        }
        println!("illegal move: {mv}");
    }
}

#[cfg(not(feature = "chushogi"))]
fn usi(args: UsiArgs) -> Result<()> {
    let mut session = UsiSession::new(ENGINE_NAME, args.movetime_max_depth);
    if args.eval == EngineEvalKind::Nnue {
        let path = args
            .nnue
            .as_ref()
            .ok_or_else(|| anyhow!("USI engine uses NNUE but no NNUE path was provided"))?;
        let bytes =
            fs::read(path).with_context(|| format!("failed to read NNUE {}", path.display()))?;
        session
            .load_nnue_with_multiplier(&bytes, args.nnue_multiplier)
            .map_err(|err| anyhow!("failed to load NNUE {}: {err}", path.display()))?;
    }
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let line = line.context("failed to read USI command")?;
        let command = line.trim();
        if command == "quit" {
            break;
        }
        for output in session.handle_line(command) {
            writeln!(stdout, "{output}")?;
        }
        stdout.flush()?;
    }

    Ok(())
}

/// Number of lines in the live status block, used to move the cursor back up.
const STATUS_LINES: usize = 11;

/// Redraw the status block in place. On every call after the first, the cursor
/// is moved up over the previous block so the same lines are overwritten.
///
/// When stdout is not a terminal (redirected to a file or running under CI), the
/// in-place redraw is skipped and the block is printed as plain lines, so logs
/// stay readable and are not corrupted by ANSI cursor/clear escapes.
fn render_status(block: &str, first: bool) {
    if !io::stdout().is_terminal() {
        println!("{block}");
        return;
    }
    let mut out = String::new();
    if !first {
        out.push_str(&format!("\x1b[{STATUS_LINES}A"));
    }
    for line in block.lines() {
        // Clear the whole line before rewriting so shorter lines don't leave
        // stale characters behind.
        out.push_str("\x1b[2K");
        out.push_str(line);
        out.push('\n');
    }
    print!("{out}");
    let _ = io::stdout().flush();
}

fn self_play(args: SelfPlayArgs) -> Result<()> {
    let mut cleanup_dirs = Vec::new();
    let result = self_play_inner(args, &mut cleanup_dirs);
    let cleanup = cleanup_archive_dirs(&cleanup_dirs);
    if result.is_ok() {
        cleanup?;
    } else {
        let _ = cleanup;
    }
    result
}

#[cfg(unix)]
extern "C" fn handle_sigint(_: libc::c_int) {
    SELF_PLAY_INTERRUPTED.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_self_play_interrupt_handler() -> Result<()> {
    SELF_PLAY_INTERRUPTED.store(false, Ordering::SeqCst);
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handle_sigint as *const () as libc::sighandler_t;
        action.sa_flags = 0;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut()) != 0 {
            bail!("failed to install SIGINT handler");
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn install_self_play_interrupt_handler() -> Result<()> {
    SELF_PLAY_INTERRUPTED.store(false, Ordering::SeqCst);
    Ok(())
}

fn self_play_inner(args: SelfPlayArgs, cleanup_dirs: &mut Vec<PathBuf>) -> Result<()> {
    let base_board = parse_board(args.sfen.as_deref())?;
    let openings = args
        .openings
        .as_ref()
        .map(|path| load_opening_suite(path))
        .transpose()?;
    if args.opening_unit == OpeningUnit::Game {
        if args.openings.is_none() {
            bail!("--opening-unit game requires --openings");
        }
        if args.opening_order != OpeningOrder::Sequential {
            bail!("--opening-unit game requires --opening-order sequential");
        }
        if args.opening_random_plies != 0 {
            bail!("--opening-unit game requires --opening-random-plies 0");
        }
        let supplied = openings.as_ref().map_or(0, Vec::len);
        if supplied != args.games as usize {
            bail!(
                "--opening-unit game requires exactly one opening per requested game (got {}, expected {})",
                supplied,
                args.games
            );
        }
    }
    validate_engine_source("A", args.a_engine.as_ref(), args.a_engine_archive.as_ref())?;
    validate_engine_source("B", args.b_engine.as_ref(), args.b_engine_archive.as_ref())?;
    let a_archive = args
        .a_engine_archive
        .as_ref()
        .map(|path| extract_engine_archive(path))
        .transpose()?;
    let b_archive = args
        .b_engine_archive
        .as_ref()
        .map(|path| extract_engine_archive(path))
        .transpose()?;
    if let Some(archive) = a_archive.as_ref() {
        cleanup_dirs.push(archive.extraction_dir.clone());
    }
    if let Some(archive) = b_archive.as_ref() {
        cleanup_dirs.push(archive.extraction_dir.clone());
    }
    let mut a_engine_args = args.a_engine_args.clone();
    let a_engine_path = if let Some(archive) = a_archive.as_ref() {
        let mut archive_args = archive.engine_args.clone();
        archive_args.extend(a_engine_args);
        a_engine_args = archive_args;
        Some(archive.engine_path.as_path())
    } else {
        args.a_engine.as_deref()
    };
    let mut b_engine_args = args.b_engine_args.clone();
    let b_engine_path = if let Some(archive) = b_archive.as_ref() {
        let mut archive_args = archive.engine_args.clone();
        archive_args.extend(b_engine_args);
        b_engine_args = archive_args;
        Some(archive.engine_path.as_path())
    } else {
        args.b_engine.as_deref()
    };
    let a_budget = self_play_budget(
        DEFAULT_SELF_PLAY_A_DEPTH,
        args.a_depth,
        args.movetime_ms,
        args.nodes_per_move,
    )?;
    let b_budget = self_play_budget(
        DEFAULT_SELF_PLAY_B_DEPTH,
        args.b_depth,
        args.b_movetime_ms.or(args.movetime_ms),
        args.nodes_per_move,
    )?;
    let mut engine_a = engine_config(
        "A",
        a_budget,
        args.a_eval,
        args.nnue.as_deref(),
        args.a_nnue.as_deref(),
        a_engine_path,
        &a_engine_args,
    )?;
    let mut engine_b = engine_config(
        "B",
        b_budget,
        args.b_eval,
        args.nnue.as_deref(),
        args.b_nnue.as_deref(),
        b_engine_path,
        &b_engine_args,
    )?;
    engine_a.pruning =
        haitaka_wasm::SearchPruning::parse(&args.a_pruning).map_err(|err| anyhow!(err))?;
    engine_b.pruning =
        haitaka_wasm::SearchPruning::parse(&args.b_pruning).map_err(|err| anyhow!(err))?;
    let report_engines = vec![
        report_engine(&engine_a, a_archive.as_ref()),
        report_engine(&engine_b, b_archive.as_ref()),
    ];
    let threads = resolve_self_play_threads(args.threads, args.games);
    let expected_report_command = report_command(&args, threads);
    let expected_ruleset = active_rule_profile();
    let mut report_output = prepare_self_play_report_output(
        args.report_dir.as_deref(),
        &expected_ruleset,
        &expected_report_command,
        &report_engines,
    )?;
    let game_index_offset = report_output
        .as_ref()
        .map_or(0, |output| output.game_index_offset);
    if game_index_offset > u32::MAX - args.games {
        bail!("merged game count would overflow u32");
    }
    let total_target_games = game_index_offset + args.games;
    let mut stats = report_output
        .as_ref()
        .map_or_else(MatchStats::default, |output| output.existing_stats.clone());
    let start = Instant::now();

    println!("{}", describe_engine(&engine_a));
    println!("{}", describe_engine(&engine_b));
    println!("self-play threads={threads}");
    if let Some(path) = args.report_dir.as_ref() {
        println!(
            "report dir={} files={}, {}",
            path.display(),
            SELF_PLAY_REPORT_FILE,
            SELF_PLAY_GAMES_FILE
        );
        if game_index_offset > 0 {
            println!("merging with existing games={game_index_offset}");
        }
    }
    if let Some(path) = args.openings.as_ref() {
        println!(
            "opening suite={} positions={} order={:?}",
            path.display(),
            openings.as_ref().map_or(0, Vec::len),
            args.opening_order
        );
        println!("opening unit={:?}", args.opening_unit);
    }
    if args.opening_random_plies > 0 {
        println!(
            "paired random opening plies={} seed={}",
            args.opening_random_plies, args.seed
        );
    }

    install_self_play_interrupt_handler()?;
    let next_game = AtomicU32::new(0);
    let (tx, rx) = mpsc::channel();
    let mut completed = 0_u32;

    thread::scope(|scope| -> Result<()> {
        for _ in 0..threads {
            let tx = tx.clone();
            let args = &args;
            let base_board = &base_board;
            let openings = openings.as_deref();
            let engine_a = &engine_a;
            let engine_b = &engine_b;
            let next_game = &next_game;
            let game_index_offset = game_index_offset;

            scope.spawn(move || {
                loop {
                    if SELF_PLAY_INTERRUPTED.load(Ordering::SeqCst) {
                        break;
                    }
                    let game_index = next_game.fetch_add(1, Ordering::Relaxed);
                    if game_index >= args.games {
                        break;
                    }
                    let effective_game_index = game_index_offset + game_index;
                    let result = play_self_play_game(
                        effective_game_index,
                        args,
                        base_board,
                        openings,
                        engine_a,
                        engine_b,
                    );
                    if tx.send((effective_game_index, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);

        while completed < args.games {
            let (game_index, result) = match rx.recv() {
                Ok(message) => message,
                Err(err) => {
                    if SELF_PLAY_INTERRUPTED.load(Ordering::SeqCst) {
                        break;
                    }
                    return Err(anyhow!(
                        "self-play worker exited before reporting all games: {err}"
                    ));
                }
            };
            let result = match result {
                Ok(result) => result,
                Err(err) => {
                    SELF_PLAY_INTERRUPTED.store(true, Ordering::SeqCst);
                    return Err(err);
                }
            };
            let outcome = match result.winner {
                Some(Seat::A) => "A win",
                Some(Seat::B) => "B win",
                None => "draw",
            };

            completed += 1;
            stats.total_nodes += result.total_nodes;
            stats.total_elapsed_ms += result.total_elapsed_ms;
            stats.total_qsearch.add(result.total_qsearch);
            stats.total_plies += u64::from(result.plies);
            stats.a_breakdown.add(result.a_breakdown);
            stats.b_breakdown.add(result.b_breakdown);
            match result.winner {
                Some(Seat::A) => stats.a_wins += 1,
                Some(Seat::B) => stats.b_wins += 1,
                None => stats.draws += 1,
            }
            let pair_index = game_index / 2;
            let score = match result.winner {
                Some(Seat::A) => 1.0,
                Some(Seat::B) => 0.0,
                None => 0.5,
            };
            let pair = stats.pending_pair_scores.entry(pair_index).or_default();
            pair.push(score);
            if pair.len() == 2 {
                let bin = ((pair[0] + pair[1]) * 2.0).round() as usize;
                stats.pair_score_bins[bin.min(4)] += 1;
                stats.pending_pair_scores.remove(&pair_index);
            }
            if let Some(output) = report_output.as_mut() {
                append_jsonl(
                    &mut output.games_writer,
                    &game_json_record(game_index, &result),
                )?;
            }

            let elapsed = start.elapsed().as_secs_f64();
            let remaining = args.games.saturating_sub(completed);
            let eta = if completed == 0 {
                0.0
            } else {
                elapsed * f64::from(remaining) / f64::from(completed)
            };

            let total_completed = game_index_offset + completed;
            let summary = rating_summary(&stats, total_completed);

            let block = format!(
                "game ({game}) done (new {completed}/{new_total}): A({a_color:?}) vs B({b_color:?}) \
                 plies={plies} result={outcome} eta={eta}\n\
                 games: {total_completed}/{total_target} (new {completed}/{new_total})\n\
                 score: A {a_wins} - B {b_wins} - draws {draws}\n\
                 decided games: {decided}\n\
                 approx elo A-B: {elo:.1} (95% CI {elo_low:.1}..{elo_high:.1})\n\
                 avg plies: {avg:.1}\n\
                total nodes: {nodes} (A {a_nodes}, B {b_nodes})\n\
                aggregate nps: {nps:.0} (A {a_nps:.0}, B {b_nps:.0})\n\
                 qnodes: {qnodes} (A {a_qnodes}, B {b_qnodes})\n\
                 aggregate qnps: {qnps:.0} (A {a_qnps:.0}, B {b_qnps:.0})\n\
                 qsearch caps/checks/delta: caps {qcaps} (A {a_qcaps}, B {b_qcaps}) checks {qchecks} (A {a_qchecks}, B {b_qchecks}) delta {qdelta} (A {a_qdelta}, B {b_qdelta})",
                game = game_index + 1,
                a_color = result.a_color,
                b_color = !result.a_color,
                plies = result.plies,
                eta = format_eta(eta),
                total_completed = total_completed,
                total_target = total_target_games,
                new_total = args.games,
                a_wins = stats.a_wins,
                b_wins = stats.b_wins,
                draws = stats.draws,
                decided = summary.decided_games,
                elo = summary.approx_elo,
                elo_low = summary.approx_elo_95_ci[0],
                elo_high = summary.approx_elo_95_ci[1],
                avg = summary.avg_plies,
                nodes = summary.total_nodes,
                nps = summary.aggregate_nps,
                a_nodes = summary.a_breakdown.total_nodes,
                b_nodes = summary.b_breakdown.total_nodes,
                a_nps = summary.a_breakdown.aggregate_nps,
                b_nps = summary.b_breakdown.aggregate_nps,
                qnodes = summary.qnodes,
                qnps = summary.aggregate_qnps,
                a_qnodes = summary.a_breakdown.qnodes,
                b_qnodes = summary.b_breakdown.qnodes,
                a_qnps = summary.a_breakdown.aggregate_qnps,
                b_qnps = summary.b_breakdown.aggregate_qnps,
                qcaps = summary.qsearch_cap_hits,
                a_qcaps = summary.a_breakdown.qsearch_cap_hits,
                b_qcaps = summary.b_breakdown.qsearch_cap_hits,
                qchecks = summary.qsearch_check_move_tries,
                a_qchecks = summary.a_breakdown.qsearch_check_move_tries,
                b_qchecks = summary.b_breakdown.qsearch_check_move_tries,
                qdelta = summary.qsearch_delta_prunes,
                a_qdelta = summary.a_breakdown.qsearch_delta_prunes,
                b_qdelta = summary.b_breakdown.qsearch_delta_prunes,
            );
            render_status(&block, completed == 1);
        }

        Ok(())
    })?;

    let final_completed = game_index_offset + completed;
    if let Some(output) = report_output.as_mut() {
        output.games_writer.flush().context("flush game JSONL")?;
        let mut summary = rating_summary(&stats, final_completed);
        if SELF_PLAY_INTERRUPTED.load(Ordering::SeqCst) {
            summary.warnings.push(format!(
                "self-play interrupted after {completed} newly completed games; requested {}",
                args.games
            ));
        }
        let report = self_play_report(&args, threads, report_engines, summary)?;
        write_json_file(&output.report_path, &report)?;
    }
    if SELF_PLAY_INTERRUPTED.load(Ordering::SeqCst) {
        bail!(
            "self-play interrupted after {completed}/{} newly requested games; wrote partial report when --report-dir was set",
            args.games
        );
    }

    Ok(())
}

fn archive_engine(args: ArchiveEngineArgs) -> Result<()> {
    let staging = unique_target_dir("engine-archive-staging")?;
    let result = archive_engine_in_staging(args, &staging);
    if staging.exists() {
        let cleanup =
            fs::remove_dir_all(&staging).with_context(|| format!("remove {}", staging.display()));
        if result.is_ok() {
            cleanup?;
        }
    }
    result
}

fn archive_engine_in_staging(args: ArchiveEngineArgs, staging: &Path) -> Result<()> {
    if staging.exists() {
        fs::remove_dir_all(staging).with_context(|| format!("remove {}", staging.display()))?;
    }
    fs::create_dir_all(staging.join("bin"))?;

    let archive_binary = staging.join(ENGINE_ARCHIVE_BIN_PATH);
    fs::copy(&args.binary, &archive_binary)
        .with_context(|| format!("copy {}", args.binary.display()))?;
    if let Ok(metadata) = fs::metadata(&args.binary) {
        let _ = fs::set_permissions(&archive_binary, metadata.permissions());
    }
    let executable_sha256 = file_sha256(&archive_binary)?;

    let nnue = if let Some(path) = args.nnue.as_ref() {
        fs::create_dir_all(staging.join("nnue"))?;
        fs::copy(path, staging.join(ENGINE_ARCHIVE_NNUE_PATH))
            .with_context(|| format!("copy {}", path.display()))?;
        Some(NativeArchiveNnue {
            path: ENGINE_ARCHIVE_NNUE_PATH.to_string(),
            sha256: file_sha256(path)?,
        })
    } else {
        None
    };

    let manifest = archive_engine_manifest(&args, executable_sha256, nnue);
    fs::write(
        staging.join(ENGINE_ARCHIVE_MANIFEST_FILE),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    fs::write(
        staging.join("README.txt"),
        "Haitaka native USI engine archive. See haitaka-engine-archive.json for metadata.\n",
    )?;

    if let Some(parent) = args.output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let output = args.output.canonicalize().unwrap_or(args.output);
    let status = ProcessCommand::new("tar")
        .arg("-czf")
        .arg(&output)
        .arg("-C")
        .arg(staging)
        .arg(".")
        .status()
        .context("failed to run tar")?;
    if !status.success() {
        bail!("tar failed with status {status}");
    }

    println!("wrote {}", output.display());
    Ok(())
}

fn archive_engine_manifest(
    args: &ArchiveEngineArgs,
    executable_sha256: String,
    nnue: Option<NativeArchiveNnue>,
) -> NativeEngineArchiveManifest {
    NativeEngineArchiveManifest {
        schema: "haitaka-engine-archive".to_string(),
        schema_version: 1,
        engine: NativeArchiveEngine {
            name: args.engine_name.clone(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit: git_commit(),
            dirty: git_dirty(),
            ruleset: args.ruleset.clone(),
            features: active_feature_names(),
            build_profile: args
                .profile
                .unwrap_or_else(|| infer_build_profile(&args.binary))
                .as_str()
                .to_string(),
            target: args
                .target
                .clone()
                .unwrap_or_else(default_target_identifier),
        },
        runtime: NativeArchiveRuntime {
            protocol: "usi".to_string(),
            protocol_version: "minimal-v1".to_string(),
            executable: ENGINE_ARCHIVE_BIN_PATH.to_string(),
            sha256: Some(executable_sha256),
        },
        nnue,
    }
}

fn extract_engine_archive(path: &Path) -> Result<ArchiveLaunch> {
    let extraction_dir = unique_target_dir("engine-archive-extract")?;
    let result = extract_engine_archive_in_dir(path, &extraction_dir);
    if result.is_err() && extraction_dir.exists() {
        let _ = fs::remove_dir_all(&extraction_dir);
    }
    result
}

fn extract_engine_archive_in_dir(path: &Path, extraction_dir: &Path) -> Result<ArchiveLaunch> {
    fs::create_dir_all(extraction_dir)?;
    let status = ProcessCommand::new("tar")
        .arg("-xzf")
        .arg(path)
        .arg("-C")
        .arg(extraction_dir)
        .status()
        .with_context(|| format!("failed to extract engine archive {}", path.display()))?;
    if !status.success() {
        bail!(
            "tar failed extracting {} with status {status}",
            path.display()
        );
    }

    let manifest_path = extraction_dir.join(ENGINE_ARCHIVE_MANIFEST_FILE);
    let manifest_bytes = fs::read(&manifest_path)
        .with_context(|| format!("read archive manifest {}", manifest_path.display()))?;
    let manifest: NativeEngineArchiveManifest = serde_json::from_slice(&manifest_bytes)
        .with_context(|| format!("parse archive manifest {}", manifest_path.display()))?;
    if manifest.schema != "haitaka-engine-archive" || manifest.schema_version != 1 {
        bail!(
            "unsupported engine archive schema {} v{}",
            manifest.schema,
            manifest.schema_version
        );
    }
    if manifest.runtime.protocol != "usi" {
        bail!(
            "unsupported engine archive protocol {}",
            manifest.runtime.protocol
        );
    }

    let engine_path = extraction_dir.join(&manifest.runtime.executable);
    if !engine_path.is_file() {
        bail!(
            "archive executable {} does not exist",
            manifest.runtime.executable
        );
    }
    let expected_executable_sha256 = manifest.runtime.sha256.as_deref().ok_or_else(|| {
        anyhow!(
            "archive executable {} has no sha256 in manifest",
            manifest.runtime.executable
        )
    })?;
    let actual_executable_sha256 = file_sha256(&engine_path)?;
    if actual_executable_sha256 != expected_executable_sha256 {
        bail!(
            "archive executable {} sha256 mismatch: manifest has {}, extracted file has {}",
            manifest.runtime.executable,
            expected_executable_sha256,
            actual_executable_sha256
        );
    }

    let mut engine_args = vec!["usi".to_string()];
    let mut report_engine_args = vec!["usi".to_string()];
    if let Some(nnue) = manifest.nnue.as_ref() {
        let nnue_path = extraction_dir.join(&nnue.path);
        if !nnue_path.is_file() {
            bail!("archive NNUE {} does not exist", nnue.path);
        }
        let actual_sha256 = file_sha256(&nnue_path)?;
        if actual_sha256 != nnue.sha256 {
            bail!(
                "archive NNUE {} sha256 mismatch: manifest has {}, extracted file has {}",
                nnue.path,
                nnue.sha256,
                actual_sha256
            );
        }
        engine_args.extend([
            "--eval".to_string(),
            "nnue".to_string(),
            "--nnue".to_string(),
            nnue_path.display().to_string(),
        ]);
        report_engine_args.extend([
            "--eval".to_string(),
            "nnue".to_string(),
            "--nnue".to_string(),
            nnue.path.clone(),
        ]);
    }

    Ok(ArchiveLaunch {
        engine_path,
        engine_args,
        report_engine_args,
        extraction_dir: extraction_dir.to_path_buf(),
        source_archive_path: path.to_path_buf(),
        manifest,
    })
}

fn validate_engine_source(
    label: &str,
    raw_engine: Option<&PathBuf>,
    archive: Option<&PathBuf>,
) -> Result<()> {
    if raw_engine.is_some() && archive.is_some() {
        bail!(
            "{label} cannot use both --{label_lower}-engine and --{label_lower}-engine-archive",
            label_lower = label.to_ascii_lowercase()
        );
    }
    Ok(())
}

fn cleanup_archive_dirs(dirs: &[PathBuf]) -> Result<()> {
    for dir in dirs {
        if dir.exists() {
            fs::remove_dir_all(dir).with_context(|| format!("remove {}", dir.display()))?;
        }
    }
    Ok(())
}

fn unique_target_dir(prefix: &str) -> Result<PathBuf> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before unix epoch")?
        .as_nanos();
    Ok(PathBuf::from(format!(
        "target/haitaka_cli/{}-{}-{nonce}",
        prefix,
        std::process::id()
    )))
}

fn file_sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("read {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn git_dirty() -> bool {
    ProcessCommand::new("git")
        .arg("status")
        .arg("--porcelain")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .is_some_and(|output| !output.stdout.is_empty())
}

fn active_feature_names() -> Vec<String> {
    active_rule_profile()
        .split('+')
        .map(str::to_string)
        .collect()
}

fn infer_build_profile(binary: &Path) -> ArchiveBuildProfile {
    if binary
        .components()
        .any(|component| component.as_os_str() == "release")
    {
        ArchiveBuildProfile::Release
    } else if binary
        .components()
        .any(|component| component.as_os_str() == "debug")
    {
        ArchiveBuildProfile::Debug
    } else {
        ArchiveBuildProfile::Unknown
    }
}

fn default_target_identifier() -> String {
    format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
}

fn package(args: PackageArgs) -> Result<()> {
    if (cfg!(feature = "variant-board") || cfg!(feature = "extended-json"))
        && args.ruleset != active_rule_profile()
    {
        bail!(
            "package ruleset {} does not match compiled ruleset {}",
            args.ruleset,
            active_rule_profile()
        );
    }
    if !cfg!(any(feature = "classical-nnue", feature = "four-player"))
        && (cfg!(feature = "extended-json") || !SelectedRule::ALLOW_STANDARD_MODELS)
        && args.nnue.is_some()
    {
        bail!("{} does not support 9x9 NNUE models", default_ruleset());
    }
    if cfg!(feature = "extended-json") && args.rule_id.is_some_and(|id| id != default_rule_id()) {
        bail!(
            "{} package requires rule ID {}",
            default_ruleset(),
            default_rule_id()
        );
    }
    let staging = package_staging_dir()?;
    let result = package_in_staging(args, &staging);
    if staging.exists() {
        let cleanup =
            fs::remove_dir_all(&staging).with_context(|| format!("remove {}", staging.display()));
        if result.is_ok() {
            cleanup?;
        }
    }
    result
}

fn package_in_staging(args: PackageArgs, staging: &Path) -> Result<()> {
    if cfg!(feature = "zoshoku") && args.nnue.is_some() {
        bail!("zoshoku NNUE packages are not supported");
    }
    if staging.exists() {
        fs::remove_dir_all(&staging).with_context(|| format!("remove {}", staging.display()))?;
    }
    fs::create_dir_all(staging.join(ENGINE_DIR))?;

    copy_wasm_pack_artifacts(
        &args.wasm_dir,
        &staging.join(ENGINE_DIR),
        args.allow_missing_wasm,
    )?;

    let nnue = if let Some(path) = args.nnue.as_ref() {
        #[cfg(any(feature = "classical-nnue", feature = "four-player"))]
        {
            let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
            haitaka_wasm::ClassicalNnue::from_bytes(&bytes)
                .map_err(|err| anyhow!("failed to load NNUE {}: {err}", path.display()))?;
            fs::write(staging.join(NNUE_ARTIFACT_PATH), bytes)?;
        }
        #[cfg(not(any(feature = "classical-nnue", feature = "four-player")))]
        fs::copy(path, staging.join(NNUE_ARTIFACT_PATH))
            .with_context(|| format!("copy {}", path.display()))?;
        Some(NnueArtifact {
            path: NNUE_ARTIFACT_PATH,
            format: "nnue",
        })
    } else {
        None
    };

    let manifest = package_manifest(&args, nnue)?;
    fs::write(
        staging.join(MANIFEST_FILE),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    fs::write(
        staging.join("README.txt"),
        "Haitaka Variants Shogitter Engine Package v1. See shogitter-engine.json for metadata.\n",
    )?;

    if let Some(parent) = args.output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let output = args.output.canonicalize().unwrap_or(args.output);
    let status = ProcessCommand::new("tar")
        .arg("-czf")
        .arg(&output)
        .arg("-C")
        .arg(&staging)
        .arg(".")
        .status()
        .context("failed to run tar")?;
    if !status.success() {
        bail!("tar failed with status {status}");
    }

    println!("wrote {}", output.display());
    Ok(())
}

fn package_staging_dir() -> Result<PathBuf> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before unix epoch")?
        .as_nanos();
    Ok(PathBuf::from(format!(
        "target/haitaka_cli/package-staging-{}-{nonce}",
        std::process::id()
    )))
}

fn copy_wasm_pack_artifacts(
    wasm_dir: &Path,
    engine_dir: &Path,
    allow_missing_wasm: bool,
) -> Result<()> {
    let missing_required = REQUIRED_WASM_FILES
        .iter()
        .filter(|file| !wasm_dir.join(file).is_file())
        .copied()
        .collect::<Vec<_>>();

    if !missing_required.is_empty() {
        if allow_missing_wasm {
            eprintln!(
                "warning: creating metadata-only package; missing required wasm artifacts in {}: {}",
                wasm_dir.display(),
                missing_required.join(", ")
            );
            return Ok(());
        }
        bail!(
            "missing required wasm artifacts in {}: {}; run wasm-pack build haitaka_wasm --target web --out-dir pkg --release",
            wasm_dir.display(),
            missing_required.join(", ")
        );
    }

    for file in REQUIRED_WASM_FILES.into_iter().chain(OPTIONAL_WASM_FILES) {
        let source = wasm_dir.join(file);
        if source.is_file() {
            fs::copy(&source, engine_dir.join(file))
                .with_context(|| format!("copy {}", source.display()))?;
        }
    }
    Ok(())
}

fn git_commit() -> String {
    ProcessCommand::new("git")
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|commit| commit.trim().to_string())
        .filter(|commit| !commit.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(all(test, not(feature = "extended-json")))]
#[cfg(not(feature = "variant-board"))]
mod tests {
    use super::*;
    use serde_json::Value;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_package_args(wasm_dir: PathBuf, output: PathBuf) -> PackageArgs {
        PackageArgs {
            output,
            wasm_dir,
            ruleset: active_rule_profile(),
            rule_id: Some(default_rule_id()),
            nnue: None,
            allow_missing_wasm: false,
        }
    }

    fn test_archive_args(
        binary: PathBuf,
        output: PathBuf,
        nnue: Option<PathBuf>,
    ) -> ArchiveEngineArgs {
        ArchiveEngineArgs {
            output,
            binary,
            nnue,
            ruleset: active_rule_profile(),
            engine_name: ENGINE_NAME.to_string(),
            profile: Some(ArchiveBuildProfile::Debug),
            target: Some("test-target".to_string()),
        }
    }

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("haitaka-cli-{name}-{}-{nonce}", std::process::id()))
    }

    fn test_report_command() -> ReportCommand {
        ReportCommand {
            games: 8,
            threads: 4,
            a_depth: Some(2),
            b_depth: Some(3),
            movetime_ms: None,
            nodes_per_move: None,
            node_counting_version: None,
            sfen: Some(SFEN_STARTPOS.to_string()),
            openings: Some("fixtures/openings.sfen".to_string()),
            opening_order: OpeningOrder::Random,
            opening_unit: OpeningUnit::Pair,
            opening_random_plies: 2,
            seed: 123,
            max_plies: 200,
        }
    }

    fn test_report_engines() -> Vec<ReportEngine> {
        vec![
            ReportEngine {
                label: "A",
                kind: "handcrafted".to_string(),
                budget: "depth=2".to_string(),
                command: None,
                args: Vec::new(),
                nnue: None,
                nnue_sha256: None,
                archive_path: None,
                archive: None,
            },
            ReportEngine {
                label: "B",
                kind: "external-usi".to_string(),
                budget: "depth=3".to_string(),
                command: Some("/tmp/engine-b".to_string()),
                args: vec!["--fast".to_string()],
                nnue: None,
                nnue_sha256: None,
                archive_path: None,
                archive: None,
            },
        ]
    }

    fn test_native_archive_manifest() -> NativeEngineArchiveManifest {
        NativeEngineArchiveManifest {
            schema: "haitaka-engine-archive".to_string(),
            schema_version: 1,
            engine: NativeArchiveEngine {
                name: "Haitaka Test".to_string(),
                version: "0.1.0".to_string(),
                commit: "abc123".to_string(),
                dirty: false,
                ruleset: default_ruleset().to_string(),
                features: active_feature_names(),
                build_profile: "debug".to_string(),
                target: "test-target".to_string(),
            },
            runtime: NativeArchiveRuntime {
                protocol: "usi".to_string(),
                protocol_version: "minimal-v1".to_string(),
                executable: ENGINE_ARCHIVE_BIN_PATH.to_string(),
                sha256: Some("binary-sha256".to_string()),
            },
            nnue: Some(NativeArchiveNnue {
                path: ENGINE_ARCHIVE_NNUE_PATH.to_string(),
                sha256: "abc".to_string(),
            }),
        }
    }

    fn write_existing_self_play_report(
        report_path: &Path,
        ruleset: &str,
        command: &ReportCommand,
        engines: &[ReportEngine],
    ) {
        let report = serde_json::json!({
            "schema": "haitaka-self-play-report",
            "schemaVersion": 1,
            "ruleset": ruleset,
            "command": serde_json::to_value(command).expect("serialize report command"),
            "engines": serde_json::to_value(engines).expect("serialize report engines"),
            "summary": {
                "games": 4,
                "aWins": 2,
                "bWins": 1,
                "draws": 1,
                "decidedGames": 3,
                "aScore": 2.5,
                "scoreRate": 0.625,
                "approxElo": 66.7,
                "approxElo95Ci": [-100.0, 200.0],
                "avgPlies": 10.0,
                "totalNodes": 1000,
                "totalElapsedMs": 500.0,
                "aggregateNps": 2000.0,
                "warnings": []
            }
        });
        fs::write(
            report_path,
            serde_json::to_vec_pretty(&report).expect("serialize report"),
        )
        .expect("write report");
    }

    #[test]
    fn default_variant_metadata_matches_active_build_feature() {
        let (expected_ruleset, expected_rule_id) = if cfg!(feature = "annan") {
            ("annan", 26)
        } else if cfg!(feature = "anhoku") {
            ("anhoku", 55)
        } else if cfg!(feature = "antouzai") {
            ("antouzai", 95)
        } else if cfg!(feature = "taimen") {
            ("taimen", 72)
        } else if cfg!(feature = "haimen") {
            ("haimen", 74)
        } else if cfg!(feature = "neko") {
            ("neko", 130)
        } else if cfg!(feature = "nekoneko") {
            ("nekoneko", 131)
        } else if cfg!(feature = "yokoneko") {
            ("yokoneko", 132)
        } else if cfg!(feature = "yokonekoneko") {
            ("yokonekoneko", 133)
        } else if cfg!(feature = "tenkyo") {
            ("tenkyo", 151)
        } else if cfg!(feature = "tenjiku") {
            ("tenjiku", 56)
        } else if cfg!(feature = "tenjiku-mate") {
            ("tenjiku-mate", 176)
        } else if cfg!(feature = "anki") {
            ("anki", 94)
        } else {
            ("standard", 0)
        };

        assert_eq!(default_ruleset(), expected_ruleset);
        assert_eq!(default_rule_id(), expected_rule_id);
        let features = active_feature_names();
        assert_eq!(features.first().map(String::as_str), Some(expected_ruleset));
        assert_eq!(features.join("+"), active_rule_profile());
    }

    fn write_fake_wasm_pack_output(dir: &Path) {
        fs::create_dir_all(dir).expect("create fake wasm-pack dir");
        fs::write(
            dir.join("haitaka_wasm.js"),
            "export default function init() {}\n",
        )
        .expect("write fake js");
        fs::write(dir.join("haitaka_wasm_bg.wasm"), b"\0asm").expect("write fake wasm");
        fs::write(
            dir.join("haitaka_wasm.d.ts"),
            "export default function init(): void;\n",
        )
        .expect("write fake d.ts");
        fs::write(
            dir.join("haitaka_wasm_bg.wasm.d.ts"),
            "export const memory: WebAssembly.Memory;\n",
        )
        .expect("write fake wasm d.ts");
        fs::write(dir.join("package.json"), "{}\n").expect("write fake package.json");
        fs::write(dir.join("README.md"), "# fake wasm package\n").expect("write fake README");
    }

    #[cfg(unix)]
    fn write_executable_script(path: &Path, body: &str) {
        let temp_path = path.with_extension("tmp");
        {
            let mut file = fs::File::create(&temp_path).expect("create executable script temp");
            file.write_all(body.as_bytes())
                .expect("write executable script temp");
            file.flush().expect("flush executable script temp");
            file.sync_all().expect("sync executable script temp");
        }
        let mut permissions = fs::metadata(&temp_path)
            .expect("script temp metadata")
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&temp_path, permissions).expect("set script executable");
        fs::rename(&temp_path, path).expect("rename executable script into place");
    }

    #[test]
    fn manifest_serializes_shogitter_engine_package_v1() {
        let args = test_package_args(PathBuf::from("haitaka_wasm/pkg"), PathBuf::from("out.tgz"));
        let manifest = package_manifest(&args, None).unwrap();
        let json = serde_json::to_value(&manifest).expect("serialize manifest");

        assert_eq!(json["schema"], "shogitter-engine-package");
        assert_eq!(json["schemaVersion"], 1);
        assert_eq!(json["engine"]["id"], ENGINE_ID);
        assert_eq!(
            json["engine"]["name"],
            format!("{ENGINE_NAME} ({})", active_rule_profile())
        );
        assert_eq!(json["engine"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(json["runtime"]["kind"], "wasm-bindgen");
        assert_eq!(json["runtime"]["module"], WASM_BINDGEN_MODULE);
        assert_eq!(json["runtime"]["wasm"], WASM_BINDGEN_WASM);
        assert_eq!(json["capabilities"]["protocols"][0], "shogitter-direct-v1");
        assert_eq!(json["capabilities"]["protocols"][1], "usi-wasm-v1");
        assert_eq!(json["capabilities"]["commands"][0], "search");
        assert_eq!(json["capabilities"]["supportsPonder"], false);
        assert_eq!(json["capabilities"]["supportsMovetime"], true);
        assert_eq!(json["capabilities"]["supportsDepth"], true);
        assert!(json.get("rules").is_none());
        assert!(json.get("artifacts").is_none());
        assert_eq!(json["profiles"].as_array().unwrap().len(), 1);
        assert_eq!(
            json["profiles"][0]["id"],
            format!("{}-default", active_rule_profile())
        );
        assert_eq!(
            json["profiles"][0]["name"],
            format!(
                "{} default",
                profile_display_ruleset(&active_rule_profile())
            )
        );
        assert_eq!(json["profiles"][0]["rules"][0]["ruleId"], default_rule_id());
        assert_eq!(
            json["profiles"][0]["rules"][0]["variant"],
            active_rule_profile()
        );
        assert_eq!(json["profiles"][0]["rules"][0]["positionFormat"], "sfen");
        assert_eq!(json["profiles"][0]["rules"][0]["moveFormat"], "usi");
        assert_eq!(json["profiles"][0]["rules"][0]["startpos"], SFEN_STARTPOS);
        assert!(json["profiles"][0]["nnue"].is_null());
    }

    #[test]
    fn manifest_serializes_nnue_artifact() {
        let args = test_package_args(PathBuf::from("haitaka_wasm/pkg"), PathBuf::from("out.tgz"));
        let manifest = package_manifest(
            &args,
            Some(NnueArtifact {
                path: NNUE_ARTIFACT_PATH,
                format: "nnue",
            }),
        )
        .unwrap();
        let json = serde_json::to_value(&manifest).expect("serialize manifest");

        assert_eq!(json["profiles"][0]["nnue"]["path"], NNUE_ARTIFACT_PATH);
        assert_eq!(json["profiles"][0]["nnue"]["format"], "nnue");
    }

    #[test]
    #[cfg(feature = "tennouzan")]
    fn tennouzan_package_records_rule_172_and_feature_profile() {
        let mut args = test_package_args(PathBuf::from("pkg"), PathBuf::from("out.tgz"));
        args.rule_id = Some(172);
        let json = serde_json::to_value(package_manifest(&args, None).unwrap()).unwrap();
        assert_eq!(json["profiles"][0]["rules"][0]["ruleId"], 172);
        assert_eq!(
            json["profiles"][0]["rules"][0]["variant"],
            active_rule_profile()
        );
        assert!(
            active_feature_names()
                .iter()
                .any(|feature| feature == "tennouzan")
        );
    }

    #[test]
    fn auxiliary_package_profile_requires_explicit_rule_id() {
        let args = PackageArgs {
            output: PathBuf::from("out.tgz"),
            wasm_dir: PathBuf::from("haitaka_wasm/pkg"),
            ruleset: "standard+oute".to_string(),
            rule_id: None,
            nnue: None,
            allow_missing_wasm: true,
        };
        let error = package_manifest(&args, None).unwrap_err().to_string();
        assert!(error.contains("--rule-id is required"));
    }

    #[test]
    fn manifest_serializes_explicit_anhoku_profile() {
        let mut args =
            test_package_args(PathBuf::from("haitaka_wasm/pkg"), PathBuf::from("out.tgz"));
        args.ruleset = "anhoku".to_string();
        args.rule_id = Some(55);

        let manifest = package_manifest(&args, None).unwrap();
        let json = serde_json::to_value(&manifest).expect("serialize manifest");

        assert_eq!(json["profiles"][0]["id"], "anhoku-default");
        assert_eq!(json["profiles"][0]["name"], "Anhoku default");
        assert_eq!(json["profiles"][0]["rules"][0]["ruleId"], 55);
        assert_eq!(json["profiles"][0]["rules"][0]["variant"], "anhoku");
    }

    #[test]
    fn archive_manifest_serializes_native_engine_archive_v1() {
        let args = test_archive_args(
            PathBuf::from("target/debug/haitaka_cli"),
            PathBuf::from("out.tgz"),
            None,
        );
        let manifest = archive_engine_manifest(
            &args,
            "def456".to_string(),
            Some(NativeArchiveNnue {
                path: ENGINE_ARCHIVE_NNUE_PATH.to_string(),
                sha256: "abc123".to_string(),
            }),
        );
        let json = serde_json::to_value(&manifest).expect("serialize manifest");

        assert_eq!(json["schema"], "haitaka-engine-archive");
        assert_eq!(json["schemaVersion"], 1);
        assert_eq!(json["engine"]["name"], ENGINE_NAME);
        assert_eq!(json["engine"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(json["engine"]["ruleset"], active_rule_profile());
        assert_eq!(json["engine"]["buildProfile"], "debug");
        assert_eq!(json["engine"]["target"], "test-target");
        assert_eq!(json["runtime"]["protocol"], "usi");
        assert_eq!(json["runtime"]["protocolVersion"], "minimal-v1");
        assert_eq!(json["runtime"]["executable"], ENGINE_ARCHIVE_BIN_PATH);
        assert_eq!(json["runtime"]["sha256"], "def456");
        assert_eq!(json["nnue"]["path"], ENGINE_ARCHIVE_NNUE_PATH);
        assert_eq!(json["nnue"]["sha256"], "abc123");
    }

    #[test]
    fn file_sha256_hashes_small_file() {
        let temp = unique_temp_dir("sha256");
        fs::create_dir_all(&temp).expect("create temp dir");
        let path = temp.join("tiny.txt");
        fs::write(&path, b"abc").expect("write test file");

        assert_eq!(
            file_sha256(&path).expect("hash file"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[test]
    fn git_helpers_return_fallback_safe_values() {
        assert!(!git_commit().is_empty());
        let _ = git_dirty();
    }

    #[test]
    fn self_play_requires_nnue_path_for_nnue_side() {
        let err = engine_config(
            "A",
            SearchBudget::Depth(3),
            EngineEvalKind::Nnue,
            None,
            None,
            None,
            &[],
        )
        .expect_err("NNUE side should require a model path");
        assert!(
            err.to_string()
                .contains("A uses NNUE but no NNUE path was provided"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn cli_parses_self_play_nnue_flags() {
        let cli = Cli::try_parse_from([
            "haitaka",
            "self-play",
            "--games",
            "8",
            "--a-depth",
            "4",
            "--b-depth",
            "4",
            "--a-eval",
            "nnue",
            "--b-eval",
            "handcrafted",
            "--nnue",
            "model.nnue",
            "--b-nnue",
            "other.nnue",
            "--a-engine",
            "old-haitaka",
            "--b-engine-archive",
            "new-haitaka.tgz",
            "--a-engine-arg=--eval",
            "--a-engine-arg=nnue",
            "--movetime-ms",
            "100",
            "--opening-random-plies",
            "4",
            "--openings",
            "openings.sfen",
            "--opening-order",
            "random",
            "--seed",
            "7",
            "--report-dir",
            "reports/run-1",
        ])
        .expect("CLI args should parse");

        match cli.command {
            Command::SelfPlay(args) => {
                assert_eq!(args.games, 8);
                assert_eq!(args.threads, 0);
                assert_eq!(args.a_depth, Some(4));
                assert_eq!(args.b_depth, Some(4));
                assert_eq!(args.a_eval, EngineEvalKind::Nnue);
                assert_eq!(args.b_eval, EngineEvalKind::Handcrafted);
                assert_eq!(args.nnue, Some(PathBuf::from("model.nnue")));
                assert_eq!(args.b_nnue, Some(PathBuf::from("other.nnue")));
                assert_eq!(args.a_engine, Some(PathBuf::from("old-haitaka")));
                assert_eq!(
                    args.b_engine_archive,
                    Some(PathBuf::from("new-haitaka.tgz"))
                );
                assert_eq!(args.a_engine_args, ["--eval", "nnue"]);
                assert_eq!(args.movetime_ms, Some(100));
                assert_eq!(args.openings, Some(PathBuf::from("openings.sfen")));
                assert_eq!(args.opening_order, OpeningOrder::Random);
                assert_eq!(args.opening_unit, OpeningUnit::Pair);
                assert_eq!(args.opening_random_plies, 4);
                assert_eq!(args.seed, 7);
                assert_eq!(args.report_dir, Some(PathBuf::from("reports/run-1")));
            }
            other => panic!("expected self-play command, got {other:?}"),
        }
    }

    #[test]
    fn cli_parses_archive_engine_flags() {
        let cli = Cli::try_parse_from([
            "haitaka",
            "archive-engine",
            "--output",
            "engine.tgz",
            "--binary",
            "target/release/haitaka_cli",
            "--nnue",
            "model.nnue",
            "--ruleset",
            "annan",
            "--engine-name",
            "Archived Haitaka",
            "--profile",
            "release",
            "--target",
            "aarch64-apple-darwin",
        ])
        .expect("CLI args should parse");

        match cli.command {
            Command::ArchiveEngine(args) => {
                assert_eq!(args.output, PathBuf::from("engine.tgz"));
                assert_eq!(args.binary, PathBuf::from("target/release/haitaka_cli"));
                assert_eq!(args.nnue, Some(PathBuf::from("model.nnue")));
                assert_eq!(args.ruleset, "annan");
                assert_eq!(args.engine_name, "Archived Haitaka");
                assert_eq!(args.profile, Some(ArchiveBuildProfile::Release));
                assert_eq!(args.target.as_deref(), Some("aarch64-apple-darwin"));
            }
            other => panic!("expected archive-engine command, got {other:?}"),
        }
    }

    #[test]
    fn cli_parses_self_play_threads_flag() {
        let cli = Cli::try_parse_from(["haitaka", "self-play", "--threads", "6"])
            .expect("CLI args should parse");

        match cli.command {
            Command::SelfPlay(args) => assert_eq!(args.threads, 6),
            other => panic!("expected self-play command, got {other:?}"),
        }
    }

    #[test]
    fn cli_leaves_self_play_depths_unset_when_omitted() {
        let cli = Cli::try_parse_from(["haitaka", "self-play", "--movetime-ms", "100"])
            .expect("CLI args should parse");

        match cli.command {
            Command::SelfPlay(args) => {
                assert_eq!(args.a_depth, None);
                assert_eq!(args.b_depth, None);
                assert_eq!(args.movetime_ms, Some(100));
            }
            other => panic!("expected self-play command, got {other:?}"),
        }
    }

    #[test]
    fn cli_parses_nodes_per_move_and_rejects_mixed_search_budgets() {
        let cli = Cli::try_parse_from([
            "haitaka",
            "self-play",
            "--nodes-per-move",
            "50000",
            "--a-eval",
            "handcrafted",
            "--b-eval",
            "handcrafted",
        ])
        .expect("node-budget CLI args should parse");

        match cli.command {
            Command::SelfPlay(args) => {
                assert_eq!(args.nodes_per_move, Some(50_000));
                assert_eq!(args.a_depth, None);
                assert_eq!(args.b_depth, None);
                assert_eq!(args.movetime_ms, None);
            }
            other => panic!("expected self-play command, got {other:?}"),
        }

        assert!(
            Cli::try_parse_from([
                "haitaka",
                "self-play",
                "--nodes-per-move",
                "50000",
                "--a-depth",
                "3",
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "haitaka",
                "self-play",
                "--nodes-per-move",
                "50000",
                "--movetime-ms",
                "100",
            ])
            .is_err()
        );
    }

    #[test]
    fn cli_parses_usi_flags() {
        let cli = Cli::try_parse_from([
            "haitaka",
            "usi",
            "--eval",
            "nnue",
            "--nnue",
            "model.nnue",
            "--movetime-max-depth",
            "8",
        ])
        .expect("CLI args should parse");

        match cli.command {
            Command::Usi(args) => {
                assert_eq!(args.eval, EngineEvalKind::Nnue);
                assert_eq!(args.nnue, Some(PathBuf::from("model.nnue")));
                assert_eq!(args.movetime_max_depth, 8);
            }
            other => panic!("expected usi command, got {other:?}"),
        }
    }

    #[test]
    fn self_play_budget_prefers_movetime_when_set() {
        assert_eq!(
            self_play_budget(DEFAULT_SELF_PLAY_A_DEPTH, None, None, None).expect("depth budget"),
            SearchBudget::Depth(DEFAULT_SELF_PLAY_A_DEPTH)
        );
        assert_eq!(
            self_play_budget(DEFAULT_SELF_PLAY_A_DEPTH, Some(3), Some(100), None)
                .expect("movetime budget with cap"),
            SearchBudget::Movetime {
                max_depth: Some(3),
                millis: 100
            }
        );
        assert_eq!(
            self_play_budget(DEFAULT_SELF_PLAY_A_DEPTH, None, Some(100), None)
                .expect("movetime budget without cap"),
            SearchBudget::Movetime {
                max_depth: None,
                millis: 100
            }
        );
    }

    #[test]
    fn self_play_budget_rejects_zero_movetime() {
        let err = self_play_budget(DEFAULT_SELF_PLAY_A_DEPTH, None, Some(0), None)
            .expect_err("zero movetime should be rejected");
        assert!(
            err.to_string()
                .contains("--movetime-ms must be greater than 0")
        );
    }

    #[test]
    fn self_play_budget_validates_node_budget_and_conflicts() {
        assert_eq!(
            self_play_budget(DEFAULT_SELF_PLAY_A_DEPTH, None, None, Some(50_000))
                .expect("node budget"),
            SearchBudget::Nodes(50_000)
        );
        let zero = self_play_budget(DEFAULT_SELF_PLAY_A_DEPTH, None, None, Some(0))
            .expect_err("zero node budget should be rejected");
        assert!(
            zero.to_string()
                .contains("--nodes-per-move must be greater than 0")
        );
        let mixed = self_play_budget(DEFAULT_SELF_PLAY_A_DEPTH, Some(3), None, Some(50_000))
            .expect_err("node and depth budgets should conflict");
        assert!(mixed.to_string().contains("mutually exclusive"));
    }

    #[test]
    fn go_command_includes_movetime_depth_cap_when_set() {
        assert_eq!(
            go_command(SearchBudget::Movetime {
                max_depth: Some(5),
                millis: 100
            }),
            "go movetime 100 depth 5"
        );
        assert_eq!(
            go_command(SearchBudget::Movetime {
                max_depth: None,
                millis: 100
            }),
            "go movetime 100"
        );
        assert_eq!(go_command(SearchBudget::Nodes(50_000)), "go nodes 50000");
    }

    #[test]
    fn in_process_node_search_has_exact_budget_accounting_and_repeats_deterministically() {
        let board = Board::startpos();
        let history = PositionHistory::new(board.clone());
        let first = search_in_process_handcrafted(&board, &history, SearchBudget::Nodes(5_000))
            .expect("handcrafted node search should succeed");
        let second = search_in_process_handcrafted(&board, &history, SearchBudget::Nodes(5_000))
            .expect("repeated handcrafted node search should succeed");

        assert_eq!(first.requested_budget_nodes, 5_000);
        assert_eq!(
            first.consumed_budget_nodes,
            first.alpha_beta_nodes + first.qsearch.qnodes
        );
        assert_eq!(first.total_nodes, first.alpha_beta_nodes);
        assert_eq!(first.best_move, second.best_move);
        assert_eq!(first.completed_depth, second.completed_depth);
        assert_eq!(first.incomplete_iterations, second.incomplete_iterations);
        assert_eq!(first.node_budget_cap_hits, second.node_budget_cap_hits);
        assert_eq!(first.consumed_budget_nodes, second.consumed_budget_nodes);
    }

    #[test]
    fn in_process_node_search_uses_a_legal_fallback_at_low_budget() {
        let board = Board::startpos();
        let history = PositionHistory::new(board.clone());
        let result = search_in_process_handcrafted(&board, &history, SearchBudget::Nodes(1))
            .expect("low-budget handcrafted search should return a fallback");

        let best_move = result.best_move.as_deref().expect("fallback move");
        let mv = Move::from_str(best_move).expect("fallback should be a USI move");
        assert!(board.is_legal(mv));
        assert!(result.fallback_used);
        assert!(result.emergency_fallback_used);
        assert!(!result.play_move_was_searched);
        assert_eq!(result.last_completed_iteration_value, None);
        assert_eq!(result.completed_root_moves_in_interrupted_iteration, 0);
        assert!(!result.partial_root_state);
        assert_eq!(result.interruption_reason, "node-budget");
        assert!(!result.missing_move);
        assert_eq!(result.requested_budget_nodes, 1);
        assert_eq!(result.consumed_budget_nodes, 1);
        assert_eq!(
            result.consumed_budget_nodes,
            result.alpha_beta_nodes + result.qsearch.qnodes
        );
        assert_eq!(result.completed_depth, 0);
        assert_eq!(result.incomplete_iterations, 1);
        assert!(result.node_budget_cap_hits > 0);
    }

    #[test]
    fn paired_game_indices_swap_engine_a_colors() {
        assert_eq!(game_a_color(0), Color::Black);
        assert_eq!(game_a_color(1), Color::White);
        assert_eq!(game_a_color(2), Color::Black);
        assert_eq!(game_a_color(3), Color::White);
    }

    #[test]
    fn external_usi_position_replays_the_full_move_history() {
        let moves = vec!["4d4c".to_string(), "9c9d".to_string(), "1g1f".to_string()];
        assert_eq!(
            usi_position_command("4k4/9/9/9/9/9/9/9/4K4 b - 1", &moves),
            "position sfen 4k4/9/9/9/9/9/9/9/4K4 b - 1 moves 4d4c 9c9d 1g1f"
        );
    }

    #[test]
    fn self_play_report_records_the_active_composite_profile() {
        let cli = Cli::try_parse_from(["haitaka", "self-play"]).unwrap();
        let Command::SelfPlay(args) = cli.command else {
            unreachable!();
        };
        let report = self_play_report(
            &args,
            1,
            Vec::new(),
            rating_summary(&MatchStats::default(), args.games),
        )
        .unwrap();

        assert_eq!(report.ruleset, active_rule_profile());
    }

    #[test]
    fn self_play_thread_count_uses_available_parallelism_when_zero() {
        let available = thread::available_parallelism()
            .map(|parallelism| parallelism.get())
            .unwrap_or(1);

        assert_eq!(resolve_self_play_threads(0, 2), available.min(2));
        assert_eq!(resolve_self_play_threads(99, 2), 2);
        assert_eq!(resolve_self_play_threads(0, 0), 1);
    }

    #[test]
    fn format_eta_renders_compact_durations() {
        assert_eq!(format_eta(-1.0), "0s");
        assert_eq!(format_eta(0.4), "1s");
        assert_eq!(format_eta(65.0), "1m05s");
        assert_eq!(format_eta(3_661.0), "1h01m01s");
    }

    #[test]
    fn random_opening_generation_is_reproducible() {
        let base = Board::from_sfen(SFEN_STARTPOS).expect("startpos should parse");
        let (opening_a, moves_a) =
            generate_opening_board(&base, 2, 123, 0).expect("opening generation should succeed");
        let (opening_b, moves_b) =
            generate_opening_board(&base, 2, 123, 0).expect("opening generation should succeed");

        assert_eq!(opening_a.to_string(), opening_b.to_string());
        assert_eq!(moves_a, moves_b);
        assert_ne!(opening_a.to_string(), base.to_string());

        let mut replayed = base.clone();
        for move_text in moves_a {
            replayed.play(move_text.parse().unwrap());
        }
        assert_eq!(replayed, opening_a);
    }

    #[test]
    fn opening_suite_parser_ignores_comments_and_blanks() {
        let temp = unique_temp_dir("openings");
        fs::create_dir_all(&temp).expect("create temp dir");
        let path = temp.join("suite.sfen");
        fs::write(
            &path,
            format!(
                "\n# comment\n{} # inline comment\n\n",
                haitaka::SFEN_STARTPOS
            ),
        )
        .expect("write suite");

        let openings = load_opening_suite(&path).expect("openings should parse");

        assert_eq!(openings.len(), 1);
        assert_eq!(openings[0].suite_index, 0);
        assert_eq!(openings[0].sfen, haitaka::SFEN_STARTPOS);

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[test]
    fn opening_suite_parser_rejects_empty_files() {
        let temp = unique_temp_dir("empty-openings");
        fs::create_dir_all(&temp).expect("create temp dir");
        let path = temp.join("suite.sfen");
        fs::write(&path, "# no openings\n\n").expect("write suite");

        let err = load_opening_suite(&path).expect_err("empty suite should fail");
        assert!(err.to_string().contains("contains no SFEN positions"));

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[test]
    fn rating_summary_reports_score_elo_and_low_sample_warning() {
        let stats = MatchStats {
            a_wins: 2,
            b_wins: 1,
            draws: 1,
            total_nodes: 1_000,
            total_elapsed_ms: 500.0,
            total_qsearch: QsearchTelemetry {
                qnodes: 250,
                qsearch_max_ply: 3,
                qsearch_cap_hits: 4,
                qsearch_check_move_tries: 5,
                qsearch_delta_prunes: 7,
            },
            total_plies: 40,
            a_breakdown: search_breakdown(
                600,
                200.0,
                QsearchTelemetry {
                    qnodes: 100,
                    qsearch_max_ply: 2,
                    qsearch_cap_hits: 1,
                    qsearch_check_move_tries: 2,
                    qsearch_delta_prunes: 3,
                },
            ),
            b_breakdown: search_breakdown(
                400,
                300.0,
                QsearchTelemetry {
                    qnodes: 150,
                    qsearch_max_ply: 3,
                    qsearch_cap_hits: 3,
                    qsearch_check_move_tries: 3,
                    qsearch_delta_prunes: 4,
                },
            ),
            pair_score_bins: [0, 0, 1, 1, 0],
            pending_pair_scores: BTreeMap::new(),
        };

        let summary = rating_summary(&stats, 4);

        assert_eq!(summary.games, 4);
        assert_eq!(summary.decided_games, 3);
        assert_eq!(summary.a_score, 2.5);
        assert_eq!(summary.score_rate, 0.625);
        assert!(summary.approx_elo > 0.0);
        assert_eq!(summary.pair_count, 2);
        assert_eq!(summary.pair_score_bins, [0, 0, 1, 1, 0]);
        assert!(summary.paired_elo > 0.0);
        assert_eq!(summary.avg_plies, 10.0);
        assert_eq!(summary.total_elapsed_ms, 500.0);
        assert_eq!(summary.aggregate_nps, 2_000.0);
        assert_eq!(summary.qnodes, 250);
        assert_eq!(summary.aggregate_qnps, 500.0);
        assert_eq!(summary.qsearch_max_ply, 3);
        assert_eq!(summary.qsearch_cap_hits, 4);
        assert_eq!(summary.qsearch_check_move_tries, 5);
        assert_eq!(summary.qsearch_delta_prunes, 7);
        assert_eq!(summary.a_breakdown.total_nodes, 600);
        assert_eq!(summary.a_breakdown.aggregate_nps, 3_000.0);
        assert_eq!(summary.a_breakdown.qnodes, 100);
        assert_eq!(summary.a_breakdown.qsearch_delta_prunes, 3);
        assert_eq!(summary.a_breakdown.aggregate_qnps, 500.0);
        assert_eq!(summary.b_breakdown.total_nodes, 400);
        assert!((summary.b_breakdown.aggregate_nps - 1_333.3333333333335).abs() < 1e-9);
        assert_eq!(summary.b_breakdown.qnodes, 150);
        assert_eq!(summary.b_breakdown.qsearch_delta_prunes, 4);
        assert_eq!(summary.b_breakdown.aggregate_qnps, 500.0);
        assert!(
            summary
                .warnings
                .iter()
                .any(|warning| warning.contains("low sample"))
        );
    }

    #[test]
    fn existing_report_stats_loads_summary_for_merge() {
        let temp = unique_temp_dir("existing-report");
        fs::create_dir_all(&temp).expect("create temp dir");
        let report_path = temp.join(SELF_PLAY_REPORT_FILE);
        let expected_command = test_report_command();
        let expected_engines = test_report_engines();
        let mut existing_command = expected_command.clone();
        existing_command.games = 4;
        existing_command.threads = 1;
        write_existing_self_play_report(
            &report_path,
            default_ruleset(),
            &existing_command,
            &expected_engines,
        );

        let (stats, games) = load_existing_report_stats(
            &report_path,
            default_ruleset(),
            &expected_command,
            &expected_engines,
        )
        .expect("load summary");

        assert_eq!(games, 4);
        assert_eq!(stats.a_wins, 2);
        assert_eq!(stats.b_wins, 1);
        assert_eq!(stats.draws, 1);
        assert_eq!(stats.total_nodes, 1000);
        assert_eq!(stats.total_elapsed_ms, 500.0);
        assert_eq!(stats.total_qsearch, QsearchTelemetry::default());
        assert_eq!(stats.total_plies, 40);

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[test]
    fn existing_report_stats_rejects_incompatible_engine_metadata_for_merge() {
        let temp = unique_temp_dir("existing-report-mismatch");
        fs::create_dir_all(&temp).expect("create temp dir");
        let report_path = temp.join(SELF_PLAY_REPORT_FILE);
        let expected_command = test_report_command();
        let expected_engines = test_report_engines();
        let mut incompatible_engines = expected_engines.clone();
        incompatible_engines[1].command = Some("/tmp/other-engine".to_string());
        write_existing_self_play_report(
            &report_path,
            default_ruleset(),
            &expected_command,
            &incompatible_engines,
        );

        let err = load_existing_report_stats(
            &report_path,
            default_ruleset(),
            &expected_command,
            &expected_engines,
        )
        .expect_err("merge should reject mismatched engine metadata");

        assert!(
            err.to_string()
                .contains("existing report engines does not match"),
            "unexpected error: {err}"
        );

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[test]
    fn report_identity_serializes_node_policy_and_rejects_budget_changes() {
        let mut command = test_report_command();
        command.nodes_per_move = Some(50_000);
        command.node_counting_version = Some(SEARCH_NODE_COUNTING_VERSION.to_string());
        let json = serde_json::to_value(&command).expect("serialize node report command");
        assert_eq!(json["nodesPerMove"], 50_000);
        assert_eq!(json["nodeCountingVersion"], SEARCH_NODE_COUNTING_VERSION);

        let temp = unique_temp_dir("node-report-mismatch");
        fs::create_dir_all(&temp).expect("create temp dir");
        let report_path = temp.join(SELF_PLAY_REPORT_FILE);
        let engines = test_report_engines();
        write_existing_self_play_report(&report_path, default_ruleset(), &command, &engines);

        let mut changed = command.clone();
        changed.nodes_per_move = Some(100_000);
        let error = load_existing_report_stats(&report_path, default_ruleset(), &changed, &engines)
            .expect_err("changed node policy should reject merge");
        assert!(
            error
                .to_string()
                .contains("existing report command does not match")
        );

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[test]
    fn usi_info_parser_captures_qsearch_telemetry() {
        let telemetry = parse_usi_info_telemetry(
            "info depth 5 score cp 12 nodes 12345 nps 999 hashfull 7 qnodes 456 qsearchMaxPly 3 qsearchCapHits 2 qsearchCheckMoveTries 8 qsearchDeltaPrunes 9 rootResultSchema haitaka-search-root-result-v1 playMoveWasSearched 1 lastCompletedIterationValue 12 completedIterationDepth 4 completedRootMovesInInterruptedIteration 3 partialRootState 1 interruptionReason deadline emergencyFallbackUsed 0 missingMove 0 string ignored",
        );

        assert_eq!(telemetry.total_nodes, 12_345);
        assert_eq!(telemetry.qsearch.qnodes, 456);
        assert_eq!(telemetry.qsearch.qsearch_max_ply, 3);
        assert_eq!(telemetry.qsearch.qsearch_cap_hits, 2);
        assert_eq!(telemetry.qsearch.qsearch_check_move_tries, 8);
        assert_eq!(telemetry.qsearch.qsearch_delta_prunes, 9);
        assert!(telemetry.play_move_was_searched);
        assert_eq!(telemetry.last_completed_iteration_value, Some(12));
        assert_eq!(telemetry.completed_depth, 4);
        assert_eq!(telemetry.completed_root_moves_in_interrupted_iteration, 3);
        assert!(telemetry.partial_root_state);
        assert_eq!(telemetry.interruption_reason.as_deref(), Some("deadline"));
        assert!(!telemetry.emergency_fallback_used);
        assert!(!telemetry.missing_move);

        let missing = parse_usi_info_telemetry("info depth 1 nodes 9 nps 1000");
        assert_eq!(missing.total_nodes, 9);
        assert_eq!(missing.qsearch, QsearchTelemetry::default());
    }

    #[test]
    fn usi_info_telemetry_merges_split_lines_and_preserves_string_stats() {
        let mut telemetry = UsiInfoTelemetry::default();

        merge_usi_info_telemetry(
            &mut telemetry,
            "info depth 5 nodes 12345 qnodes 456 qsearchMaxPly 3",
        );
        merge_usi_info_telemetry(
            &mut telemetry,
            "info string searched move 7g7f nodes 0 qnodes 0 qsearchDeltaPrunes 0",
        );
        merge_usi_info_telemetry(
            &mut telemetry,
            "info qsearchCapHits 2 qsearchCheckMoveTries 8 qsearchDeltaPrunes 9",
        );

        assert_eq!(telemetry.total_nodes, 12_345);
        assert_eq!(telemetry.qsearch.qnodes, 456);
        assert_eq!(telemetry.qsearch.qsearch_max_ply, 3);
        assert_eq!(telemetry.qsearch.qsearch_cap_hits, 2);
        assert_eq!(telemetry.qsearch.qsearch_check_move_tries, 8);
        assert_eq!(telemetry.qsearch.qsearch_delta_prunes, 9);
    }

    #[test]
    fn archive_report_engine_uses_stable_archive_metadata() {
        let extraction_dir = PathBuf::from("/tmp/extracted-engine-123");
        let archive_path = PathBuf::from("target/engines/haitaka-native.tgz");
        let manifest = test_native_archive_manifest();
        let archive = ArchiveLaunch {
            engine_path: extraction_dir.join(ENGINE_ARCHIVE_BIN_PATH),
            engine_args: vec![
                "usi".to_string(),
                "--eval".to_string(),
                "nnue".to_string(),
                "--nnue".to_string(),
                extraction_dir
                    .join(ENGINE_ARCHIVE_NNUE_PATH)
                    .display()
                    .to_string(),
            ],
            report_engine_args: vec![
                "usi".to_string(),
                "--eval".to_string(),
                "nnue".to_string(),
                "--nnue".to_string(),
                ENGINE_ARCHIVE_NNUE_PATH.to_string(),
            ],
            extraction_dir,
            source_archive_path: archive_path.clone(),
            manifest,
        };
        let mut launch_args = archive.engine_args.clone();
        launch_args.extend(["--movetime-max-depth".to_string(), "8".to_string()]);
        let engine = EngineConfig {
            label: "A",
            pruning: haitaka_wasm::SearchPruning::default(),
            budget: SearchBudget::Movetime {
                max_depth: None,
                millis: 100,
            },
            evaluator: EngineEvaluator::External {
                path: archive.engine_path.clone(),
                args: launch_args,
            },
        };

        let report = report_engine(&engine, Some(&archive));

        assert_eq!(report.kind, "archive-usi");
        assert_eq!(report.command.as_deref(), Some(ENGINE_ARCHIVE_BIN_PATH));
        assert_eq!(
            report.archive_path,
            Some(archive_path.display().to_string())
        );
        assert_eq!(
            report.args,
            vec![
                "usi",
                "--eval",
                "nnue",
                "--nnue",
                ENGINE_ARCHIVE_NNUE_PATH,
                "--movetime-max-depth",
                "8"
            ]
        );
        let encoded = serde_json::to_string(&report).expect("serialize report engine");
        assert!(
            !encoded.contains("/tmp/extracted-engine-123"),
            "report should not contain transient extraction paths: {encoded}"
        );
    }

    #[test]
    fn restored_pairs_include_pending_results_and_repair_legacy_bins() {
        let temp = unique_temp_dir("restore-pairs");
        fs::create_dir_all(&temp).unwrap();
        let games_path = temp.join(SELF_PLAY_GAMES_FILE);
        fs::write(
            &games_path,
            concat!(
                "{\"pairIndex\":0,\"winner\":\"A\"}\n",
                "{\"pairIndex\":1,\"winner\":null}\n",
                "{\"pairIndex\":0,\"winner\":\"B\"}\n",
                "{\"pairIndex\":2,\"winner\":\"A\"}\n",
            ),
        )
        .unwrap();
        let mut stats = MatchStats::default();
        restore_pair_scores(&mut stats, &games_path, 4).unwrap();
        assert_eq!(stats.pair_score_bins, [0, 0, 1, 0, 0]);
        assert_eq!(stats.pending_pair_scores.get(&1), Some(&vec![0.5]));
        assert_eq!(stats.pending_pair_scores.get(&2), Some(&vec![1.0]));
        assert!(restore_pair_scores(&mut stats, &games_path, 3).is_err());
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn merge_rejects_missing_existing_game_log() {
        let temp = unique_temp_dir("existing-report-missing-games");
        fs::create_dir_all(&temp).expect("create temp dir");
        let report_path = temp.join(SELF_PLAY_REPORT_FILE);
        let games_path = temp.join(SELF_PLAY_GAMES_FILE);
        let expected_command = test_report_command();
        let expected_engines = test_report_engines();
        write_existing_self_play_report(
            &report_path,
            default_ruleset(),
            &expected_command,
            &expected_engines,
        );

        let err = prepare_self_play_report_merge_output(
            &temp,
            &report_path,
            &games_path,
            true,
            false,
            default_ruleset(),
            &expected_command,
            &expected_engines,
        )
        .expect_err("merge should reject a missing game log");

        assert!(
            err.to_string()
                .contains(&format!("{SELF_PLAY_GAMES_FILE} is missing")),
            "unexpected error: {err}"
        );

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[test]
    fn terminal_adjudication_handles_repetition_and_final_ply_terminal() {
        let mut board: Board = "4k4/9/9/9/9/9/9/9/4K4 b - 1".parse().unwrap();
        let mut history = PositionHistory::new(board.clone());
        for text in ["5i4i", "5a4a", "4i5i", "4a5a"].repeat(3) {
            board.try_play(text.parse().unwrap()).unwrap();
            history.push(board.clone());
        }
        assert_eq!(
            terminal_adjudication(&board, &history, Color::Black),
            Some((None, GameTerminationReason::RepetitionDraw))
        );

        let (sfen, mating_move) = if cfg!(feature = "tenjiku-mate") {
            ("8k/6G2/7K1/9/9/9/9/9/9 b G 1", "G*1b")
        } else {
            ("8k/6G2/7B1/9/9/9/9/9/K8 b R 1", "R*1b")
        };
        let mut mate: Board = sfen.parse().unwrap();
        let mut mate_history = PositionHistory::new(mate.clone());
        mate.try_play(mating_move.parse().unwrap()).unwrap();
        mate_history.push(mate.clone());
        assert_eq!(
            terminal_adjudication(&mate, &mate_history, Color::Black),
            Some((Some(Seat::A), GameTerminationReason::NoLegalMove))
        );
    }

    #[test]
    fn capped_unfinished_and_draw_results_are_distinct() {
        assert_eq!(
            result_name(None, GameTerminationReason::RepetitionDraw),
            "draw"
        );
        assert_eq!(
            result_name(None, GameTerminationReason::MaximumPlyCapped),
            "capped"
        );
        assert_eq!(
            result_name(None, GameTerminationReason::Unfinished),
            "unfinished"
        );
    }

    #[test]
    fn game_json_record_serializes_opening_and_moves() {
        let result = GameResult {
            a_color: Color::Black,
            winner: Some(Seat::A),
            termination_reason: GameTerminationReason::KingCaptured,
            plies: 2,
            total_nodes: 10,
            requested_budget_nodes: 20,
            consumed_budget_nodes: 18,
            alpha_beta_nodes: 10,
            completed_depth: 4,
            incomplete_iterations: 1,
            node_budget_cap_hits: 1,
            fallbacks: 1,
            total_elapsed_ms: 1.5,
            total_qsearch: QsearchTelemetry {
                qnodes: 12,
                qsearch_max_ply: 2,
                qsearch_cap_hits: 1,
                qsearch_check_move_tries: 3,
                qsearch_delta_prunes: 4,
            },
            a_breakdown: search_breakdown_with_budget(
                6,
                0.5,
                QsearchTelemetry {
                    qnodes: 7,
                    qsearch_max_ply: 2,
                    qsearch_cap_hits: 1,
                    qsearch_check_move_tries: 2,
                    qsearch_delta_prunes: 1,
                },
                10,
                9,
                6,
                3,
                1,
                1,
                1,
            ),
            b_breakdown: search_breakdown_with_budget(
                4,
                1.0,
                QsearchTelemetry {
                    qnodes: 5,
                    qsearch_max_ply: 1,
                    qsearch_cap_hits: 0,
                    qsearch_check_move_tries: 1,
                    qsearch_delta_prunes: 3,
                },
                10,
                9,
                4,
                2,
                0,
                0,
                0,
            ),
            start_sfen: haitaka::SFEN_STARTPOS.to_string(),
            opening: OpeningRecord {
                source: "suite".to_string(),
                suite_index: Some(3),
                base_sfen: haitaka::SFEN_STARTPOS.to_string(),
                random_plies: 0,
                random_seed: None,
            },
            moves: vec!["7g7f".to_string(), "3c3d".to_string()],
        };

        let json = serde_json::to_value(game_json_record(6, &result)).expect("serialize record");

        assert_eq!(json["schema"], "haitaka-self-play-game");
        assert_eq!(json["schemaVersion"], 3);
        assert_eq!(json["terminationSchema"], SELF_PLAY_TERMINATION_SCHEMA);
        assert_eq!(json["terminationReason"], "king-captured");
        assert_eq!(json["historyRulesVersion"], HISTORY_RULES_VERSION);
        assert_eq!(json["gameIndex"], 7);
        assert_eq!(json["pairIndex"], 3);
        assert_eq!(json["aColor"], "black");
        assert_eq!(json["bColor"], "white");
        assert_eq!(json["opening"]["suiteIndex"], 3);
        assert_eq!(json["moves"][0], "7g7f");
        assert_eq!(json["result"], "a-win");
        assert_eq!(json["winner"], "A");
        assert_eq!(json["qnodes"], 12);
        assert_eq!(json["qsearchMaxPly"], 2);
        assert_eq!(json["qsearchCapHits"], 1);
        assert_eq!(json["qsearchCheckMoveTries"], 3);
        assert_eq!(json["qsearchDeltaPrunes"], 4);
        assert!((json["aggregateNps"].as_f64().unwrap() - 6_666.666_666_666_667).abs() < 1e-9);
        assert_eq!(json["aBreakdown"]["totalNodes"], 6);
        assert_eq!(json["requestedBudgetNodes"], 20);
        assert_eq!(json["consumedBudgetNodes"], 18);
        assert_eq!(json["alphaBetaNodes"], 10);
        assert_eq!(json["completedDepth"], 4);
        assert_eq!(json["incompleteIterations"], 1);
        assert_eq!(json["nodeBudgetCapHits"], 1);
        assert_eq!(json["fallbacks"], 1);
        assert_eq!(json["aBreakdown"]["requestedBudgetNodes"], 10);
        assert_eq!(json["aBreakdown"]["consumedBudgetNodes"], 9);
        assert_eq!(json["aBreakdown"]["alphaBetaNodes"], 6);
        assert_eq!(json["aBreakdown"]["completedDepth"], 3);
        assert_eq!(json["aBreakdown"]["incompleteIterations"], 1);
        assert_eq!(json["aBreakdown"]["nodeBudgetCapHits"], 1);
        assert_eq!(json["aBreakdown"]["fallbacks"], 1);
        assert_eq!(json["aBreakdown"]["qnodes"], 7);
        assert_eq!(json["aBreakdown"]["qsearchDeltaPrunes"], 1);
        assert_eq!(json["bBreakdown"]["totalNodes"], 4);
        assert_eq!(json["bBreakdown"]["requestedBudgetNodes"], 10);
        assert_eq!(json["bBreakdown"]["consumedBudgetNodes"], 9);
        assert_eq!(json["bBreakdown"]["qnodes"], 5);
        assert_eq!(json["bBreakdown"]["qsearchDeltaPrunes"], 3);
        assert!(json["failureState"].is_null());
    }

    #[test]
    fn package_command_writes_v1_archive_from_fake_wasm_pack_output() {
        let temp = unique_temp_dir("package");
        let wasm_dir = temp.join("pkg");
        let output = temp.join("haitaka-variants.tgz");
        write_fake_wasm_pack_output(&wasm_dir);

        package(test_package_args(wasm_dir, output.clone())).expect("package should succeed");

        let list_output = ProcessCommand::new("tar")
            .arg("-tzf")
            .arg(&output)
            .output()
            .expect("run tar list");
        assert!(
            list_output.status.success(),
            "tar list failed: {}",
            String::from_utf8_lossy(&list_output.stderr)
        );
        let listing = String::from_utf8(list_output.stdout).expect("tar listing should be utf-8");
        assert!(listing.contains("./shogitter-engine.json"));
        assert!(listing.contains("./engine/haitaka_wasm.js"));
        assert!(listing.contains("./engine/haitaka_wasm_bg.wasm"));
        assert!(listing.contains("./engine/haitaka_wasm.d.ts"));
        assert!(!listing.contains("haitaka-package.json"));
        assert!(!listing.contains("engine/wasm"));

        let manifest_output = ProcessCommand::new("tar")
            .arg("-xOzf")
            .arg(&output)
            .arg("./shogitter-engine.json")
            .output()
            .expect("run tar extract manifest");
        assert!(
            manifest_output.status.success(),
            "tar manifest extract failed: {}",
            String::from_utf8_lossy(&manifest_output.stderr)
        );
        let manifest: Value =
            serde_json::from_slice(&manifest_output.stdout).expect("manifest should parse");
        assert_eq!(manifest["runtime"]["kind"], "wasm-bindgen");
        assert_eq!(manifest["runtime"]["module"], WASM_BINDGEN_MODULE);
        assert_eq!(manifest["runtime"]["wasm"], WASM_BINDGEN_WASM);
        assert_eq!(
            manifest["profiles"][0]["rules"][0]["positionFormat"],
            "sfen"
        );
        assert_eq!(manifest["profiles"][0]["rules"][0]["moveFormat"], "usi");
        assert!(manifest.get("rules").is_none());
        assert!(manifest.get("artifacts").is_none());

        fs::remove_dir_all(temp).expect("clean temp package dir");
    }

    #[test]
    fn archive_engine_command_writes_native_engine_archive() {
        let temp = unique_temp_dir("engine-archive");
        fs::create_dir_all(&temp).expect("create temp dir");
        let binary = temp.join("haitaka_cli");
        let nnue = temp.join("model.nnue");
        let output = temp.join("haitaka-native.tgz");
        fs::write(&binary, b"fake executable").expect("write fake binary");
        fs::write(&nnue, b"abc").expect("write fake nnue");
        let expected_binary_sha256 = file_sha256(&binary).expect("hash fake binary");

        archive_engine(test_archive_args(binary, output.clone(), Some(nnue)))
            .expect("archive should succeed");

        let list_output = ProcessCommand::new("tar")
            .arg("-tzf")
            .arg(&output)
            .output()
            .expect("run tar list");
        assert!(
            list_output.status.success(),
            "tar list failed: {}",
            String::from_utf8_lossy(&list_output.stderr)
        );
        let listing = String::from_utf8(list_output.stdout).expect("tar listing should be utf-8");
        assert!(listing.contains("./haitaka-engine-archive.json"));
        assert!(listing.contains("./bin/haitaka_cli"));
        assert!(listing.contains("./nnue/model.nnue"));
        assert!(listing.contains("./README.txt"));

        let manifest_output = ProcessCommand::new("tar")
            .arg("-xOzf")
            .arg(&output)
            .arg("./haitaka-engine-archive.json")
            .output()
            .expect("run tar extract manifest");
        assert!(
            manifest_output.status.success(),
            "tar manifest extract failed: {}",
            String::from_utf8_lossy(&manifest_output.stderr)
        );
        let manifest: Value =
            serde_json::from_slice(&manifest_output.stdout).expect("manifest should parse");
        assert_eq!(manifest["schema"], "haitaka-engine-archive");
        assert_eq!(manifest["runtime"]["protocol"], "usi");
        assert_eq!(manifest["runtime"]["executable"], ENGINE_ARCHIVE_BIN_PATH);
        assert_eq!(manifest["runtime"]["sha256"], expected_binary_sha256);
        assert_eq!(manifest["nnue"]["path"], ENGINE_ARCHIVE_NNUE_PATH);
        assert_eq!(
            manifest["nnue"]["sha256"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        fs::remove_dir_all(temp).expect("clean temp archive dir");
    }

    #[test]
    fn extract_engine_archive_rejects_executable_sha256_mismatch() {
        let temp = unique_temp_dir("engine-archive-binary-mismatch");
        fs::create_dir_all(&temp).expect("create temp dir");
        let binary = temp.join("haitaka_cli");
        let archive = temp.join("haitaka-native.tgz");
        let unpacked = temp.join("unpacked");
        let extraction_dir = temp.join("extracted");
        let repacked = temp.join("tampered.tgz");
        fs::write(&binary, b"fake executable").expect("write fake binary");
        let original_sha256 = file_sha256(&binary).expect("hash original binary");

        archive_engine(test_archive_args(binary, archive.clone(), None))
            .expect("archive should succeed");

        fs::create_dir_all(&unpacked).expect("create unpacked dir");
        let status = ProcessCommand::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&unpacked)
            .status()
            .expect("extract original archive");
        assert!(status.success(), "archive extract failed: {status}");

        let tampered_binary = unpacked.join(ENGINE_ARCHIVE_BIN_PATH);
        fs::write(&tampered_binary, b"tampered executable")
            .expect("overwrite executable with tampered bytes");
        let tampered_sha256 = file_sha256(&tampered_binary).expect("hash tampered binary");

        let status = ProcessCommand::new("tar")
            .arg("-czf")
            .arg(&repacked)
            .arg("-C")
            .arg(&unpacked)
            .arg(".")
            .status()
            .expect("create tampered archive");
        assert!(status.success(), "archive repack failed: {status}");

        let err = extract_engine_archive_in_dir(&repacked, &extraction_dir)
            .expect_err("tampered archive should fail");
        let message = err.to_string();
        assert!(
            message.contains("archive executable bin/haitaka_cli sha256 mismatch"),
            "unexpected error: {message}"
        );
        assert!(
            message.contains(&original_sha256),
            "unexpected error: {message}"
        );
        assert!(
            message.contains(&tampered_sha256),
            "unexpected error: {message}"
        );

        fs::remove_dir_all(temp).expect("clean temp archive dir");
    }

    #[test]
    fn extract_engine_archive_rejects_nnue_sha256_mismatch() {
        let temp = unique_temp_dir("engine-archive-nnue-mismatch");
        fs::create_dir_all(&temp).expect("create temp dir");
        let binary = temp.join("haitaka_cli");
        let nnue = temp.join("model.nnue");
        let archive = temp.join("haitaka-native.tgz");
        let unpacked = temp.join("unpacked");
        let extraction_dir = temp.join("extracted");
        let repacked = temp.join("tampered.tgz");
        fs::write(&binary, b"fake executable").expect("write fake binary");
        fs::write(&nnue, b"abc").expect("write fake nnue");

        archive_engine(test_archive_args(binary, archive.clone(), Some(nnue)))
            .expect("archive should succeed");

        fs::create_dir_all(&unpacked).expect("create unpacked dir");
        let status = ProcessCommand::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&unpacked)
            .status()
            .expect("extract original archive");
        assert!(status.success(), "archive extract failed: {status}");

        let tampered_nnue = unpacked.join(ENGINE_ARCHIVE_NNUE_PATH);
        fs::write(&tampered_nnue, b"xyz").expect("overwrite nnue with tampered bytes");
        let tampered_sha256 = file_sha256(&tampered_nnue).expect("hash tampered nnue");

        let status = ProcessCommand::new("tar")
            .arg("-czf")
            .arg(&repacked)
            .arg("-C")
            .arg(&unpacked)
            .arg(".")
            .status()
            .expect("create tampered archive");
        assert!(status.success(), "archive repack failed: {status}");

        let err = extract_engine_archive_in_dir(&repacked, &extraction_dir)
            .expect_err("tampered archive should fail");
        let message = err.to_string();
        assert!(
            message.contains("archive NNUE nnue/model.nnue sha256 mismatch"),
            "unexpected error: {message}"
        );
        assert!(
            message.contains("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            "unexpected error: {message}"
        );
        assert!(
            message.contains(&tampered_sha256),
            "unexpected error: {message}"
        );

        fs::remove_dir_all(temp).expect("clean temp archive dir");
    }

    #[test]
    fn raw_and_archive_engine_sources_conflict() {
        let err = validate_engine_source(
            "A",
            Some(&PathBuf::from("engine")),
            Some(&PathBuf::from("engine.tgz")),
        )
        .expect_err("raw and archive source should conflict");
        assert!(err.to_string().contains("--a-engine"));
        assert!(err.to_string().contains("--a-engine-archive"));
    }

    #[test]
    fn missing_external_engine_path_fails_clearly() {
        let err = match UsiEngineClient::spawn(Path::new("/definitely/missing/haitaka"), &[]) {
            Ok(_) => panic!("missing engine should fail"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("failed to launch external engine"));
    }

    #[cfg(unix)]
    #[test]
    fn external_engine_launches_with_exact_user_args() {
        let temp = unique_temp_dir("exact-argv");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        fs::write(
            &script,
            "#!/bin/sh\nif [ \"$#\" -ne 1 ] || [ \"$1\" != \"--expected\" ]; then echo \"bad argv: $*\" >&2; exit 7; fi\nwhile IFS= read -r line; do\ncase \"$line\" in\n  usi) echo usiok ;;\n  isready) echo readyok ;;\nesac\ndone\n",
        )
        .expect("write engine script");

        let mut client = UsiEngineClient::spawn_with_startup_timeout(
            Path::new("/bin/sh"),
            &[script.display().to_string(), "--expected".to_string()],
            Duration::from_secs(5),
        )
        .expect("engine should receive exact args and start");
        client.send_command("quit").expect("send quit");

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(unix)]
    #[test]
    fn external_engine_receives_the_full_position_history() {
        let temp = unique_temp_dir("external-position-history");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        let position_log = temp.join("position.txt");
        write_executable_script(
            &script,
            &format!(
                "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\n  usi) echo usiok ;;\n  isready) echo readyok ;;\n  position*) printf '%s\\n' \"$line\" > '{}' ;;\n  go*) echo 'bestmove 5i5h' ;;\nesac\ndone\n",
                position_log.display()
            ),
        );
        let mut client =
            UsiEngineClient::spawn_with_startup_timeout(&script, &[], Duration::from_secs(5))
                .expect("engine should start");
        let base_sfen = "4k4/9/9/9/9/9/9/9/4K4 b - 1";
        let moves = vec!["5i5h".to_string(), "5a5b".to_string()];

        client
            .search(
                &Board::from_sfen(base_sfen).unwrap(),
                base_sfen,
                &moves,
                SearchBudget::Depth(1),
            )
            .expect("external search should complete");

        assert_eq!(
            fs::read_to_string(&position_log).unwrap().trim(),
            "position sfen 4k4/9/9/9/9/9/9/9/4K4 b - 1 moves 5i5h 5a5b"
        );
        client.send_command("quit").expect("send quit");
        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(unix)]
    #[test]
    fn external_engine_startup_timeout_fails_clearly() {
        let temp = unique_temp_dir("startup-timeout");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        fs::write(&script, "sleep 2\n").expect("write silent engine script");

        let err = match UsiEngineClient::spawn_with_startup_timeout(
            Path::new("/bin/sh"),
            &[script.display().to_string()],
            Duration::from_millis(50),
        ) {
            Ok(_) => panic!("silent engine should time out"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("external engine timed out"));

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(unix)]
    #[test]
    fn external_engine_closed_stdout_fails_clearly() {
        let temp = unique_temp_dir("closed-stdout");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        write_executable_script(&script, "#!/bin/sh\nexec 1>&-\nsleep 1\n");

        let err = match UsiEngineClient::spawn_with_startup_timeout(
            Path::new("/bin/sh"),
            &[script.display().to_string()],
            Duration::from_millis(500),
        ) {
            Ok(_) => panic!("exited engine should fail"),
            Err(err) => err,
        };
        let message = err.to_string();
        assert!(
            message.contains("external engine closed stdout")
                || message.contains("external engine exited")
                || message.contains("external engine timed out"),
            "unexpected error: {message}"
        );

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(unix)]
    #[test]
    fn external_engine_search_timeout_fails_clearly() {
        let temp = unique_temp_dir("search-timeout");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        write_executable_script(
            &script,
            "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\n  usi) echo usiok ;;\n  isready) echo readyok ;;\n  go*) sleep 2 ;;\nesac\ndone\n",
        );
        let mut client =
            UsiEngineClient::spawn_with_startup_timeout(&script, &[], Duration::from_secs(5))
                .expect("engine should start");

        client
            .send_command(&format!("position sfen {}", haitaka::SFEN_STARTPOS))
            .expect("send position");
        client.send_command("go depth 1").expect("send go");
        let err = client
            .read_bestmove(Duration::from_millis(50))
            .expect_err("search should time out");
        assert!(err.to_string().contains("external engine timed out"));

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(unix)]
    #[test]
    fn malformed_bestmove_fails_clearly() {
        let temp = unique_temp_dir("malformed-bestmove");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        write_executable_script(
            &script,
            "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\n  usi) echo usiok ;;\n  isready) echo readyok ;;\n  go*) printf 'bestmove \\n' ;;\nesac\ndone\n",
        );
        let mut client =
            UsiEngineClient::spawn_with_startup_timeout(&script, &[], Duration::from_secs(5))
                .expect("engine should start");
        client
            .send_command(&format!("position sfen {}", haitaka::SFEN_STARTPOS))
            .expect("send position");
        client.send_command("go depth 1").expect("send go");

        let err = client
            .read_bestmove(Duration::from_millis(500))
            .expect_err("empty bestmove should fail");
        assert!(
            err.to_string().contains("empty bestmove"),
            "unexpected error: {err}"
        );

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(unix)]
    #[test]
    fn illegal_bestmove_fails_clearly() {
        let temp = unique_temp_dir("illegal-bestmove");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        write_executable_script(
            &script,
            "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\n  usi) echo usiok ;;\n  isready) echo readyok ;;\n  go*) echo 'bestmove 1a1b' ;;\nesac\ndone\n",
        );
        let args = SelfPlayArgs {
            b_movetime_ms: None,
            a_pruning: "none".to_string(),
            b_pruning: "none".to_string(),
            games: 1,
            threads: 1,
            a_depth: Some(1),
            b_depth: Some(1),
            a_eval: EngineEvalKind::Handcrafted,
            b_eval: EngineEvalKind::Handcrafted,
            nnue: None,
            a_nnue: None,
            b_nnue: None,
            a_engine: None,
            a_engine_archive: None,
            a_engine_args: Vec::new(),
            b_engine: None,
            b_engine_archive: None,
            b_engine_args: Vec::new(),
            movetime_ms: None,
            nodes_per_move: None,
            sfen: None,
            openings: None,
            opening_order: OpeningOrder::Sequential,
            opening_unit: OpeningUnit::Pair,
            opening_random_plies: 0,
            seed: 0,
            max_plies: 4,
            report_dir: None,
        };
        let base = Board::from_sfen(haitaka::SFEN_STARTPOS).expect("startpos should parse");
        let engine_a = EngineConfig {
            label: "A",
            pruning: haitaka_wasm::SearchPruning::default(),
            budget: SearchBudget::Depth(1),
            evaluator: EngineEvaluator::External {
                path: script,
                args: Vec::new(),
            },
        };
        let engine_b = EngineConfig {
            label: "B",
            pruning: haitaka_wasm::SearchPruning::default(),
            budget: SearchBudget::Depth(1),
            evaluator: EngineEvaluator::Handcrafted,
        };

        let err = play_self_play_game(0, &args, &base, None, &engine_a, &engine_b)
            .expect_err("illegal bestmove should fail");
        assert!(err.to_string().contains("illegal move"));

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(unix)]
    #[test]
    fn terminal_position_on_last_allowed_ply_is_reported_as_a_win() {
        let temp = unique_temp_dir("last-ply-terminal");
        fs::create_dir_all(&temp).expect("create temp dir");
        let script = temp.join("engine.sh");
        let base = Board::from_sfen("8k/6G2/7B1/9/9/9/9/9/K8 b R 1")
            .expect("one-ply mate position should parse");
        let mating_move = legal_moves(&base)
            .into_iter()
            .find(|mv| {
                let mut next = base.clone();
                next.try_play(*mv).is_ok() && next.status() != GameStatus::Ongoing
            })
            .expect("position should contain a terminal move")
            .to_string();
        write_executable_script(
            &script,
            &format!(
                "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\n  usi) echo usiok ;;\n  isready) echo readyok ;;\n  go*) echo 'bestmove {mating_move}' ;;\nesac\ndone\n"
            ),
        );

        let args = SelfPlayArgs {
            b_movetime_ms: None,
            a_pruning: "none".to_string(),
            b_pruning: "none".to_string(),
            games: 1,
            threads: 1,
            a_depth: Some(1),
            b_depth: Some(1),
            a_eval: EngineEvalKind::Handcrafted,
            b_eval: EngineEvalKind::Handcrafted,
            nnue: None,
            a_nnue: None,
            b_nnue: None,
            a_engine: None,
            a_engine_archive: None,
            a_engine_args: Vec::new(),
            b_engine: None,
            b_engine_archive: None,
            b_engine_args: Vec::new(),
            movetime_ms: None,
            nodes_per_move: None,
            sfen: Some(base.to_string()),
            openings: None,
            opening_order: OpeningOrder::Sequential,
            opening_unit: OpeningUnit::Pair,
            opening_random_plies: 0,
            seed: 0,
            max_plies: 1,
            report_dir: None,
        };
        let engine_a = EngineConfig {
            label: "A",
            pruning: haitaka_wasm::SearchPruning::default(),
            budget: SearchBudget::Depth(1),
            evaluator: EngineEvaluator::External {
                path: PathBuf::from("/bin/sh"),
                args: vec![script.display().to_string()],
            },
        };
        let engine_b = EngineConfig {
            label: "B",
            pruning: haitaka_wasm::SearchPruning::default(),
            budget: SearchBudget::Depth(1),
            evaluator: EngineEvaluator::Handcrafted,
        };

        let result =
            play_self_play_game(0, &args, &base, None, &engine_a, &engine_b).expect("game");
        assert_eq!(result.plies, 1);
        assert_eq!(result.winner, Some(Seat::A));

        fs::remove_dir_all(temp).expect("clean temp dir");
    }

    #[cfg(feature = "ningenshogi")]
    #[test]
    fn human_shogi_terminal_adjudication_waits_for_both_players() {
        let mut board: Board = "3pkp3/R8/p8/5K3/9/9/9/9/9 b - 1".parse().unwrap();
        for mv in ["4d4c", "9c9d", "9b5b"] {
            board.play(mv.parse().unwrap());
        }
        for board in [board.clone(), board.color_swapped()] {
            let mater = !board.side_to_move();
            let history = PositionHistory::new(board.clone());
            assert_eq!(
                terminal_adjudication(&board, &history, mater),
                Some((Some(Seat::B), GameTerminationReason::NoLegalMove))
            );
        }
    }

    #[cfg(feature = "shihonkangen")]
    #[test]
    fn terminal_winner_reports_the_opponent_of_the_losing_previous_mover() {
        let mut board: Board = "4k4/9/9/Rp7/9/9/9/9/4K4 b RBGS 1".parse().unwrap();
        board.play("9d8d".parse().unwrap());

        assert_eq!(terminal_winner(&board, Color::Black), Some(Seat::B));
        assert_eq!(terminal_winner(&board, Color::White), Some(Seat::A));
        let history = PositionHistory::new(board.clone());
        assert_eq!(
            terminal_adjudication(&board, &history, Color::Black),
            Some((Some(Seat::B), GameTerminationReason::NoLegalMove))
        );
    }

    #[test]
    fn package_requires_wasm_bindgen_artifacts_by_default() {
        let temp = unique_temp_dir("missing-wasm");
        let wasm_dir = temp.join("pkg");
        fs::create_dir_all(&wasm_dir).expect("create fake wasm-pack dir");
        fs::write(
            wasm_dir.join("haitaka_wasm.js"),
            "export default function init() {}\n",
        )
        .expect("write fake js");

        let err = package(test_package_args(wasm_dir, temp.join("out.tgz")))
            .expect_err("missing wasm should fail");
        assert!(
            err.to_string().contains("haitaka_wasm_bg.wasm"),
            "error should name missing wasm file: {err}"
        );

        fs::remove_dir_all(temp).expect("clean temp package dir");
    }

    #[test]
    fn wasm_usi_future_work_plan_documents_deferred_items() {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plans/wasm-usi-future-work.md");
        let contents = fs::read_to_string(path).expect("future work plan should exist");

        for expected in [
            "Async search and `stop`",
            "Ponder",
            "Full time controls",
            "Multi-PV",
            "USI options",
            "Web Worker harness",
            "Browser self-play UI",
            "Native archive workflow",
            "Rating and report improvements",
            "Cross-runtime rating policy",
        ] {
            assert!(
                contents.contains(expected),
                "future work plan should mention {expected}"
            );
        }
    }

    #[test]
    fn strength_measurement_future_work_plan_documents_deferred_items() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../plans/strength-measurement-future-work.md");
        let contents = fs::read_to_string(path).expect("future work plan should exist");

        for expected in [
            "SPRT",
            "STC/LTC",
            "Distributed workers",
            "PGN or CSA",
            "Engine crash forfeits",
            "Multi-engine tournaments",
            "Cross-runtime rating pools",
            "Browser rating webapp",
            "Resumable matches",
        ] {
            assert!(
                contents
                    .to_ascii_lowercase()
                    .contains(&expected.to_ascii_lowercase()),
                "future work plan should mention {expected}"
            );
        }
    }

    #[cfg(all(
        feature = "annan",
        not(feature = "win-condition-category"),
        not(feature = "king-constraint-category")
    ))]
    #[test]
    fn annan_manifest_defaults_to_rule_26_usi_sfen() {
        let args = test_package_args(PathBuf::from("haitaka_wasm/pkg"), PathBuf::from("out.tgz"));
        let manifest = package_manifest(&args, None).unwrap();
        let json = serde_json::to_value(&manifest).expect("serialize manifest");

        assert_eq!(json["runtime"]["kind"], "wasm-bindgen");
        assert_eq!(json["engine"]["name"], "Haitaka Variants (annan)");
        assert_eq!(json["profiles"][0]["id"], "annan-default");
        assert_eq!(json["profiles"][0]["name"], "Annan default");
        assert_eq!(json["profiles"][0]["rules"][0]["ruleId"], 26);
        assert_eq!(json["profiles"][0]["rules"][0]["variant"], "annan");
        assert_eq!(json["profiles"][0]["rules"][0]["positionFormat"], "sfen");
        assert_eq!(json["profiles"][0]["rules"][0]["moveFormat"], "usi");
        assert_eq!(
            json["profiles"][0]["rules"][0]["startpos"],
            "lnsgkgsnl/1r5b1/p1ppppp1p/1p5p1/9/1P5P1/P1PPPPP1P/1B5R1/LNSGKGSNL b - 1"
        );
    }
}

#[cfg(feature = "extended-json")]
mod extended;
#[cfg(feature = "quantum")]
mod extended_quantum;
fn default_startpos() -> String {
    #[cfg(feature = "extended-json")]
    {
        haitaka::extended::compiled::start_position_json()
    }
    #[cfg(not(feature = "extended-json"))]
    {
        SFEN_STARTPOS.to_string()
    }
}

#[cfg(test)]
mod hand_rule_tests {
    use super::*;
    #[test]
    fn hand_rules_package_preserves_profile_and_default_identity() {
        if let Some(id) = haitaka::hand_rules::single_rule_id(&active_rule_profile()) {
            let args = PackageArgs {
                output: PathBuf::from("out.tgz"),
                wasm_dir: PathBuf::from("pkg"),
                ruleset: active_rule_profile(),
                rule_id: None,
                nnue: None,
                allow_missing_wasm: true,
            };
            let value = serde_json::to_value(package_manifest(&args, None).unwrap()).unwrap();
            assert_eq!(value["profiles"][0]["rules"][0]["ruleId"], id);
            assert_eq!(
                value["profiles"][0]["rules"][0]["variant"],
                active_rule_profile()
            );
        }
    }
    #[test]
    #[cfg(all(
        feature = "nakamaware",
        feature = "shihonkangen",
        not(feature = "suika")
    ))]
    fn hand_rules_cli_uses_variant_winner_after_king_capture() {
        let mut b = Board::from_sfen("9/9/9/4k4/4R4/9/9/9/K8 b RBGS 1").unwrap();
        b.play("5e5d".parse().unwrap());
        let history = PositionHistory::new(b.clone());
        assert_eq!(
            terminal_adjudication(&b, &history, Color::Black).unwrap().0,
            Some(Seat::B)
        );
    }
}

#[cfg(feature = "chushogi")]
mod chu_usi;
