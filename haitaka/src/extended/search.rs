//! Search over rule-local actions, shared by the JSON v1–v5 rule backends.
use super::{Game, JsonMove, MATE, Outcome, Position, Shoshogi};
use crate::search::{
    Bound, ChildResult, ChildSearchPhase, ChildTrial, QuiescenceWindow, search_child,
    search_moves_from, select_root_move,
};
use core::sync::atomic::{AtomicBool, Ordering};
use instant::Instant;
use serde::Serialize;
use std::cell::Cell;

/// Search tables key by hashes or small indices; SipHash is wasted work there.
#[derive(Clone, Copy, Default)]
struct MixHasher(u64);
impl core::hash::Hasher for MixHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}
type HashMap<K, V> = std::collections::HashMap<K, V, core::hash::BuildHasherDefault<MixHasher>>;

thread_local! {
    static ITERATION_STOP_FACTOR: Cell<u32> = const { Cell::new(0) };
}
/// Node-budget searches on this thread stop before an iteration that is
/// unlikely to finish: after depth `d` completes, depth `d + 1` starts only if
/// the nodes used so far plus `factor` times the nodes depth `d` took fit in the
/// budget. An unfinished iteration never changes the score, so self-play
/// generation saves those nodes. 0 (the default) searches until the budget runs out.
pub fn set_iteration_stop_factor(factor: u32) {
    ITERATION_STOP_FACTOR.with(|c| c.set(factor));
}

pub(super) fn iteration_stop_factor() -> u32 {
    ITERATION_STOP_FACTOR.with(Cell::get)
}

/// Runtime-selectable search options for the JSON engines. Everything is off
/// by default, so the default search is unchanged. A spec is a comma-separated
/// list of names (`none`, `all`, or [`JsonPruning::NAMES`]); `-name` removes one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JsonPruning {
    /// Key the table by the current position and its repetition count instead
    /// of the whole history, so transpositions share entries.
    pub poskey: bool,
    /// Keep the table between searches on this thread.
    pub keeptt: bool,
    /// Killer and history ordering of quiet moves.
    pub order: bool,
    /// Logarithmic late move reductions of quiet moves.
    pub lmr: bool,
    /// Reverse futility pruning (static null move) near the leaves.
    pub rfp: bool,
    /// Null move pruning where the game supports a null move. Not in `all`
    /// (the bundle screened first); name it to add it.
    pub nmp: bool,
    /// Play a root move that beat the first move in an interrupted
    /// iteration instead of the last completed iteration's move. Not in `all`.
    pub partial: bool,
    /// In multi-action turns, skip an action that only swaps the order of two
    /// independent actions of the same turn (`SearchGame::reorders_turn`).
    pub reorder: bool,
    /// Four-player singles: search with alpha-beta as if the three other seats
    /// played together against the mover, instead of MaxN. The other options
    /// only act in singles together with this one. No effect elsewhere.
    pub paranoid: bool,
    /// Quiescence skips a capture that cannot raise alpha even if the captured
    /// pieces are never paid for. Not in `all`.
    pub qdelta: bool,
    /// Quiescence reads only recaptures on the last landing square from its
    /// third ply on. Not in `all`.
    pub qrecap: bool,
    /// Zero-window searches of every move after the first, re-searched when
    /// they fail high. Makes the other options act near the root. Not in `all`.
    pub zw: bool,
    /// Try only captures and promotions near the leaves when the static score
    /// is far below alpha. Not in `all`.
    pub fut: bool,
    /// Among captures of equal value, try the cheapest capturer first. Not in
    /// `all`.
    pub lva: bool,
    /// Quiescence skips a capture that gives a piece for a cheaper one on a
    /// protected square (rules with a lion, the ancient and the large rules). Not in `all`.
    pub qsee: bool,
    /// Late move pruning: up to depth 4, skip quiet moves other than the best
    /// and killer moves once enough moves were searched. Not in `all`.
    pub lmp: bool,
    /// `qsee` in the main search near the leaves: skip captures that lose the
    /// exchange (the same rules). Not in `all`.
    pub see: bool,
}

/// Slack of `qdelta` for what a capture gains beyond the captured pieces.
const QDELTA_MARGIN: i32 = 200;
/// `fut` acts up to this depth, below alpha by this margin per depth.
const FUTILITY_DEPTH: u8 = 2;
const FUTILITY_MARGIN: i32 = 300;
/// `qsee` keeps captures that lose less than this.
const QSEE_MARGIN: i32 = 50;
/// `lmp` acts up to this depth, after this many moves at depth 1, and twice as
/// many for every further depth.
const LMP_DEPTH: u8 = 4;
const LMP_MOVES: u32 = 16;
/// `see` acts up to this depth and keeps captures that lose less than
/// `QSEE_MARGIN` per depth.
const SEE_DEPTH: u8 = 3;

impl JsonPruning {
    pub const NAMES: [&'static str; 17] = [
        "poskey", "keeptt", "order", "lmr", "rfp", "nmp", "partial", "reorder", "paranoid",
        "qdelta", "qrecap", "zw", "fut", "lva", "qsee", "lmp", "see",
    ];
    pub const ALL: Self = Self {
        poskey: true,
        keeptt: true,
        order: true,
        lmr: true,
        rfp: true,
        nmp: false,
        partial: false,
        reorder: false,
        paranoid: false,
        qdelta: false,
        qrecap: false,
        zw: false,
        fut: false,
        lva: false,
        qsee: false,
        lmp: false,
        see: false,
    };
    fn flag(&mut self, name: &str) -> Option<&mut bool> {
        Some(match name {
            "poskey" => &mut self.poskey,
            "keeptt" => &mut self.keeptt,
            "order" => &mut self.order,
            "lmr" => &mut self.lmr,
            "rfp" => &mut self.rfp,
            "nmp" => &mut self.nmp,
            "partial" => &mut self.partial,
            "reorder" => &mut self.reorder,
            "paranoid" => &mut self.paranoid,
            "qdelta" => &mut self.qdelta,
            "qrecap" => &mut self.qrecap,
            "zw" => &mut self.zw,
            "fut" => &mut self.fut,
            "lva" => &mut self.lva,
            "qsee" => &mut self.qsee,
            "lmp" => &mut self.lmp,
            "see" => &mut self.see,
            _ => return None,
        })
    }
    /// The options measured not to hurt `rule` (a compiled rule's `NAME`) in
    /// paired self-play; `none` for rules not measured.
    pub fn recommended(rule: &str) -> Self {
        let extra = RECOMMENDED_EXTRA
            .iter()
            .find(|(name, _)| *name == rule)
            .map(|&(_, options)| options);
        if extra.is_none() && !RECOMMENDED.contains(&rule) {
            return Self::default();
        }
        let mut result = Self {
            partial: true,
            ..Self::ALL
        };
        for name in extra.unwrap_or_default() {
            *result.flag(name).expect("known option") = true;
        }
        result
    }
    pub fn parse(spec: &str) -> Result<Self, String> {
        Self::parse_for(spec, None)
    }
    /// `parse`, where `recommended` stands for `recommended(rule)`.
    pub fn parse_for(spec: &str, rule: Option<&str>) -> Result<Self, String> {
        let mut result = Self::default();
        for token in spec.split([',', ' ', '+']).map(str::trim) {
            match token {
                "" | "none" | "off" => {}
                "all" => result = Self::ALL,
                "recommended" => {
                    result = Self::recommended(rule.ok_or("recommended needs a compiled rule")?)
                }
                _ => {
                    let (name, value) = match token.strip_prefix('-') {
                        Some(name) => (name, false),
                        None => (token, true),
                    };
                    *result.flag(name).ok_or_else(|| {
                        format!(
                            "unknown JSON pruning '{name}' (expected none, all or {})",
                            Self::NAMES.join(", ")
                        )
                    })? = value;
                }
            }
        }
        Ok(result)
    }
    /// Mate scores depend on the distance from the root; a table shared
    /// across plies or searches stores them relative to the node.
    fn ply_relative_mates(self) -> bool {
        self.poskey || self.keeptt
    }
}

/// What a rule uses on top of `all,partial`, as measured against the set
/// without it (see plans/search-pruning/json.md). The same option helps one
/// rule and hurts another, so every rule has its own list.
const RECOMMENDED_EXTRA: &[(&str, &[&str])] = &[
    (
        "chushogi",
        &["nmp", "qrecap", "zw", "fut", "lva", "qsee", "lmp", "see"],
    ),
    // Quiescence would read captures without end on the large boards.
    ("tenjiku-dai", &["qdelta", "qrecap"]),
    ("dai-dai", &["qdelta", "qrecap"]),
    ("maka-dai-dai", &["qdelta", "qrecap"]),
    ("taishogi", &["qdelta", "qrecap"]),
    ("taikyoku", &["qdelta", "qrecap"]),
    (
        "daishogi",
        &["nmp", "qrecap", "zw", "fut", "lva", "qsee", "lmp", "see"],
    ),
    ("torishogi", &["zw", "fut", "lva", "lmp"]),
    ("shoshogi", &["zw", "fut", "lva", "lmp"]),
    ("heian-dai", &["zw", "fut", "lva", "lmp"]),
    ("minishogi-3d", &["zw", "fut", "lva"]),
    // `all,partial` alone lost to no pruning; with the other four the search
    // gets past depth 1.
    ("shogi-3d", &["qdelta", "zw", "fut", "lva"]),
    // A Volleyball turn is three actions, mostly in any order.
    ("volleyball", &["reorder"]),
    // Four-player singles: without `paranoid` they search with MaxN, where the
    // other options do nothing.
    ("goban-yonin-shogi", &["paranoid"]),
    ("yonin-medamagaeru", &["paranoid"]),
    ("yonin-shogi", &["paranoid"]),
];

/// Rules where `all` measured not significantly worse than `none` and
/// `all,partial` not worse than `all` (paired self-play, 100 ms per move; see
/// plans/search-pruning/json.md). They get `all,partial`, and what
/// `RECOMMENDED_EXTRA` adds.
const RECOMMENDED: &[&str] = &[
    "ai-happokei",
    "ai-torazu-gin",
    "alice",
    "all-in",
    "anti-kiruke",
    "atomic",
    "checker-shogi",
    "coin",
    "cylinder",
    "daishogi",
    "diamond",
    "dobutsu",
    "donden-gaeshi",
    "donut",
    "doukin",
    "duck",
    "epoxy",
    "footwork",
    "fuseki",
    "gravity",
    "gyaku",
    "hanno",
    "happokei",
    "hasami-tenbin-hashiotoshi",
    "hasamishogi",
    "heian-dai",
    "hiroi",
    "hisha",
    "hono-shishi",
    "kaku",
    "kanashibari",
    "kerorinmura",
    "kinkei-mai",
    "kiruke",
    "kokose",
    "kyo-left",
    "kyo-right",
    "kyoto",
    "kyoto-minishogi",
    "lortap",
    "madrasi",
    "medamagaeru",
    "microshogi",
    "mini-xiangqi-1",
    "mini-xiangqi-2",
    "mini-xiangqi-3",
    "nakodo",
    "naname",
    "narazu",
    "nifu-ari",
    "nigyoku",
    "nitesashishogi",
    "nuclear",
    "patrol",
    "queen-king",
    "reflect",
    "rensa",
    "reversi",
    "rokuroku",
    "seireigi",
    "semai",
    "semmai",
    "shibori",
    "shishi",
    "shishio",
    "sho-kyo-left",
    "sho-kyo-right",
    "shogi-vs-chess",
    "shogi-vs-go",
    "shoshogi",
    "speed",
    "taihou",
    "tokoyo",
    "torazu-gin",
    "torishogi",
    "toruichi",
    "totsugeki",
    "underwater",
    "volleyball",
    "washogi",
    "xiangqi",
    "yonin-doubles",
    "yonin-true-doubles",
    "zarikani",
    "zarikani-tonbo",
];

impl core::fmt::Display for JsonPruning {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut copy = *self;
        let names: Vec<_> = Self::NAMES
            .iter()
            .copied()
            .filter(|name| *copy.flag(name).unwrap())
            .collect();
        f.write_str(&if names.is_empty() {
            "none".into()
        } else {
            names.join(",")
        })
    }
}

thread_local! {
    static JSON_PRUNING: Cell<JsonPruning> = Cell::new(
        std::env::var("HAITAKA_JSON_PRUNING")
            .ok()
            .and_then(|spec| JsonPruning::parse(&spec).ok())
            .unwrap_or_default(),
    );
    static KEPT_TT: core::cell::RefCell<Option<Box<dyn core::any::Any>>> =
        const { core::cell::RefCell::new(None) };
}

/// Select the JSON search options for later searches on this thread.
pub fn set_json_pruning(pruning: JsonPruning) {
    JSON_PRUNING.with(|cell| cell.set(pruning));
}

pub fn json_pruning() -> JsonPruning {
    JSON_PRUNING.with(Cell::get)
}

/// The table kept by `keeptt` on this thread, taken out (for example to keep
/// one per player in self-play). `None` forgets it.
pub fn take_kept_table() -> Option<Box<dyn core::any::Any>> {
    KEPT_TT.with(|cell| cell.borrow_mut().take())
}

/// Install a table taken by `take_kept_table` for the next search.
pub fn put_kept_table(table: Option<Box<dyn core::any::Any>>) {
    KEPT_TT.with(|cell| *cell.borrow_mut() = table);
}

/// `moves` stably sorted by descending priority: the hash move, then
/// captures by value, then promotions. Most moves score zero, so only the
/// scored ones are sorted and the rest keep their generated order.
fn by_priority<G: SearchGame>(
    g: &G,
    moves: Vec<G::Move>,
    best: Option<G::Move>,
    lva: bool,
) -> Vec<G::Move> {
    by_priority_inner(g, moves, best, lva, None::<fn(G::Move) -> i32>)
}

/// `by_priority`, with the unscored (quiet) moves sorted by `quiet`, highest
/// first, keeping generation order on ties.
fn by_priority_with<G: SearchGame>(
    g: &G,
    moves: Vec<G::Move>,
    best: Option<G::Move>,
    lva: bool,
    quiet: impl Fn(G::Move) -> i32,
) -> Vec<G::Move> {
    by_priority_inner(g, moves, best, lva, Some(quiet))
}

fn by_priority_inner<G: SearchGame>(
    g: &G,
    mut moves: Vec<G::Move>,
    best: Option<G::Move>,
    lva: bool,
    quiet: Option<impl Fn(G::Move) -> i32>,
) -> Vec<G::Move> {
    if quiet.is_none() && g.all_moves_quiet() {
        if let Some(index) = best.and_then(|best| moves.iter().position(|&m| m == best)) {
            moves[..=index].rotate_right(1);
        }
        return moves;
    }
    let mut scored = Vec::new();
    let mut zeros = 0;
    for i in 0..moves.len() {
        let m = moves[i];
        let capture = g.capture_value(m);
        let mut priority = if Some(m) == best { 100000 } else { 0 }
            + capture * 10
            + if G::promotion(m) { 500 } else { 0 };
        if lva && capture > 0 {
            priority -= g.mover_value(m);
        }
        if priority == 0 {
            moves[zeros] = m;
            zeros += 1;
        } else {
            scored.push((priority, m));
        }
    }
    if let Some(quiet) = quiet {
        let mut keyed: Vec<_> = moves[..zeros].iter().map(|&m| (quiet(m), m)).collect();
        if keyed.iter().any(|&(k, _)| k != 0) {
            keyed.sort_by_key(|&(k, _)| core::cmp::Reverse(k));
            for (slot, (_, m)) in moves[..zeros].iter_mut().zip(keyed) {
                *slot = m;
            }
        }
    }
    scored.sort_by_key(|&(priority, _)| core::cmp::Reverse(priority));
    let positives = scored.partition_point(|&(priority, _)| priority > 0);
    if positives != 0 {
        moves.copy_within(..zeros, positives);
    }
    let (before, after) = scored.split_at(positives);
    for (slot, &(_, mv)) in moves[..positives].iter_mut().zip(before) {
        *slot = mv;
    }
    for (slot, &(_, mv)) in moves[positives + zeros..].iter_mut().zip(after) {
        *slot = mv;
    }
    moves
}
pub(super) trait SearchGame {
    type Move: Copy + Eq + Serialize + 'static;
    const SCHEMA: u8;
    const REDUCE_QUIET_MOVES: bool = false;
    /// An available capture must be played, so quiescence cannot stand pat
    /// while one exists.
    const FORCES_CAPTURE: bool = false;
    const MAY_FORCE_TACTICS: bool = false;
    /// A position without legal moves is lost for the side to move.
    const NO_MOVE_LOSES: bool = false;
    const MAY_KEEP_SIDE: bool = false;
    fn must_evade_check(&self) -> bool {
        false
    }
    fn finish_turn_in_quiescence(&self, _left: u8) -> bool {
        false
    }
    /// After one action here the side still has two or more to play, and
    /// quiescence may stand pat before the opponent's reply. Depth 1 then
    /// overrates captures of protected pieces, even by the king.
    fn depth_one_ends_mid_turn(&self) -> bool {
        false
    }
    fn quiescence_turn_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        self.moves(usize::MAX, stop)
    }
    /// Within a turn of several actions: a key of the previous action, when
    /// `reorders_turn` may skip moves here.
    fn turn_previous(&self) -> Option<u32> {
        None
    }
    /// `mv` and the previous action of this turn are independent and `mv`
    /// sorts first: the other order reaches the same position, so a search
    /// that expanded every action at the previous ply can skip `mv`.
    fn reorders_turn(&self, _mv: Self::Move) -> bool {
        false
    }
    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>>;
    /// The actions a root move of `moves` stands for, in order: just `mv`
    /// unless the search takes several actions as one move.
    fn root_turn(&self, mv: Self::Move) -> Vec<Self::Move> {
        vec![mv]
    }
    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome>;
    /// The mover's score of an outcome without a winner.
    fn draw_score(&self) -> i32 {
        0
    }
    fn side(&self) -> u8;
    fn evaluate(&self) -> i32;
    fn push(&mut self, mv: Self::Move);
    fn pop(&mut self);
    fn key(&self) -> u64;
    fn capture_value(&self, mv: Self::Move) -> i32;
    fn promotion(mv: Self::Move) -> bool;
    /// The legal captures and promotions, in `moves` order: quiescence
    /// candidates. Overriding this can skip validating quiet moves.
    fn tactical_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        let mut moves = self.moves(usize::MAX, stop)?;
        moves.retain(|&m| self.capture_value(m) != 0 || Self::promotion(m));
        Some(moves)
    }
    /// `tactical_moves` that land on `landing` or capture a royal piece. May
    /// return more.
    fn tactical_moves_onto(
        &self,
        _landing: [u16; 2],
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<Self::Move>> {
        self.tactical_moves(stop)
    }
    fn requires_tactical_move(&self) -> bool {
        false
    }
    fn all_moves_quiet(&self) -> bool {
        false
    }
    fn quiet_for_reduction(&self, _mv: Self::Move) -> bool {
        false
    }
    /// A stored best move may be searched before the others are generated:
    /// equal `position_key`s have equal legal moves.
    const STAGED_MOVES: bool = false;
    fn royal_threatened(&self, _side: u8) -> bool {
        true
    }
    /// The table key with `poskey`: the current position (and any pending
    /// prefix) plus how often it occurred before. Defaults to `key`.
    fn position_key(&self) -> u64 {
        self.key()
    }
    /// A small index of a quiet move for the history table, or `None`.
    fn history_key(&self, _mv: Self::Move) -> Option<u32> {
        None
    }
    /// The value of the capturing piece, for `lva`.
    fn mover_value(&self, _mv: Self::Move) -> i32 {
        0
    }
    /// A capture on a protected square that gives up more than `margin` over
    /// what it takes, for `qsee`.
    fn loses_exchange(&self, _mv: Self::Move, _margin: i32) -> bool {
        false
    }
    /// The square `mv` ends on, for `qrecap`; `None` keeps every capture.
    fn landing(&self, _mv: Self::Move) -> Option<[u16; 2]> {
        None
    }
    /// `mv` captures a royal piece, which `qdelta` never skips.
    fn captures_royal(&self, _mv: Self::Move) -> bool {
        true
    }
    /// A move that `lmr` may reduce: not a capture, promotion or lion turn.
    fn reducible(&self, mv: Self::Move) -> bool {
        self.quiet_for_reduction(mv)
    }
    /// Pass the turn for null move pruning; `false` (the default) when the
    /// game has no sound null move here. `pop_null` undoes a `true`.
    fn push_null(&mut self) -> bool {
        false
    }
    fn pop_null(&mut self) {}
}

/// Mix a position key with its repetition count (0..=3).
pub(super) fn repetition_key(position: u64, earlier: usize) -> u64 {
    let key = position ^ (earlier.min(3) as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (key ^ (key >> 31)).wrapping_mul(0x94d0_49bb_1331_11eb)
}
impl SearchGame for Game<Shoshogi> {
    type Move = JsonMove;
    const SCHEMA: u8 = 1;
    const REDUCE_QUIET_MOVES: bool = true;
    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<JsonMove>> {
        if stop() {
            return None;
        }
        let mut moves = self.current().moves();
        moves.truncate(limit);
        Some(moves)
    }
    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        if stop() { None } else { Some(self.outcome()) }
    }
    fn side(&self) -> u8 {
        self.current().side
    }
    fn evaluate(&self) -> i32 {
        self.current().evaluate()
    }
    fn push(&mut self, mv: JsonMove) {
        Game::push(self, mv);
    }
    fn pop(&mut self) {
        self.history.pop();
    }
    fn key(&self) -> u64 {
        self.context_key()
    }
    fn capture_value(&self, mv: JsonMove) -> i32 {
        self.current().cells[Position::<Shoshogi>::index(mv.to).unwrap()]
            .map_or(0, |c| Position::<Shoshogi>::def(c).value)
    }
    fn promotion(mv: JsonMove) -> bool {
        mv.promotion
    }
    fn quiet_for_reduction(&self, mv: JsonMove) -> bool {
        let position = self.current();
        !mv.promotion && position.cells[Position::<Shoshogi>::index(mv.to).unwrap()].is_none()
    }
    fn royal_threatened(&self, side: u8) -> bool {
        self.current().attacked(side)
    }
}
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult<M = JsonMove> {
    pub schema_version: u8,
    pub best_move: Option<M>,
    /// Every action of the turn that `best_move` starts, when the search chose
    /// more than one. Play them all instead of searching again after each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub best_turn: Vec<M>,
    pub completed_depth: u8,
    pub timed_out: bool,
    pub node_limit_reached: bool,
    pub elapsed_ms: f64,
    pub states: u64,
    pub nps: u64,
    pub score: i32,
    pub outcome: Outcome,
    #[serde(skip)]
    pub stats: SearchStats,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchStats {
    pub pvs_probes: u64,
    pub pvs_researches: u64,
    pub lmr_reductions: u64,
    pub lmr_researches: u64,
    pub nmp_cuts: u64,
}

const PVS: bool = cfg!(all(
    feature = "search-pvs",
    feature = "search-variant-experiments"
));
const LMR: bool = PVS && cfg!(feature = "search-lmr");

fn is_mate_score(score: i32) -> bool {
    score.abs() > MATE - 1000
}
fn score_to_tt(score: i32, ply: i32) -> i32 {
    if score > MATE - 1000 {
        score + ply
    } else if score < -(MATE - 1000) {
        score - ply
    } else {
        score
    }
}
fn score_from_tt(score: i32, ply: i32) -> i32 {
    if score > MATE - 1000 {
        score - ply
    } else if score < -(MATE - 1000) {
        score + ply
    } else {
        score
    }
}

impl<M: Serialize> SearchResult<M> {
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy)]
struct Entry<M> {
    depth: u8,
    score: i32,
    bound: Bound,
    best: Option<M>,
}
struct Search<'a, M> {
    start: Instant,
    timeout_ms: u32,
    limit: u64,
    nodes: u64,
    stopped: bool,
    /// Polls since the clock was last read; see `expired`.
    polls: u32,
    cancel: Option<&'a AtomicBool>,
    stats: SearchStats,
    tt: HashMap<u64, Entry<M>>,
    pruning: JsonPruning,
    killers: Vec<[Option<M>; 2]>,
    history: HashMap<u32, i32>,
    /// `null_plies[ply]`: the move into `ply` was a null move.
    null_plies: Vec<bool>,
    /// With `partial`: the root move that beat the first one in this iteration.
    /// In the first iteration: the best root move searched so far.
    root_partial: Option<M>,
    /// `wide[ply]`: the node at `ply` expands every legal move, so with
    /// `reorder` its children may skip reordered actions.
    wide: Vec<bool>,
    /// `checks[ply]`: whether the side to move at `ply` is in check, when its
    /// parent already looked.
    checks: Vec<Option<bool>>,
    /// No iteration has completed yet (searching depth 1), and a move that is
    /// best so far at depth 1 is worth playing (`depth_one_ends_mid_turn`).
    first_iteration: bool,
}

fn new_search<M>(
    start: Instant,
    timeout_ms: u32,
    limit: u64,
    cancel: Option<&AtomicBool>,
    pruning: JsonPruning,
) -> Search<'_, M> {
    Search {
        start,
        timeout_ms,
        limit,
        nodes: 0,
        stopped: false,
        polls: 0,
        cancel,
        stats: SearchStats::default(),
        tt: HashMap::default(),
        pruning,
        killers: Vec::new(),
        history: HashMap::default(),
        null_plies: Vec::new(),
        root_partial: None,
        wide: Vec::new(),
        checks: Vec::new(),
        first_iteration: false,
    }
}

/// Late move reduction for a quiet move: 0.75 + ln(depth) ln(number) / 2.25.
fn lmr_reduction(depth: u8, number: u32) -> i32 {
    let d = f64::from(depth.max(1)).ln();
    let n = f64::from(number.max(1)).ln();
    (0.75 + d * n / 2.25) as i32
}

/// Capture plies read beyond the nominal depth.
const QSEARCH_PLIES: u8 = 4;
const TT_CAPACITY: usize = 65536;
const KEPT_TT_CAPACITY: usize = 1 << 18;

impl<M: Copy + Eq + Serialize> Search<'_, M> {
    fn eval<G: SearchGame<Move = M>>(&self, g: &G) -> i32 {
        g.evaluate()
    }

    /// Move generation polls this for every candidate, so the clock is read
    /// only every `CLOCK_POLLS` polls. Node limits and cancellation stay exact.
    fn expired(&mut self) -> bool {
        const CLOCK_POLLS: u32 = 64;
        self.polls += 1;
        let clock = self.polls >= CLOCK_POLLS;
        if clock {
            self.polls = 0;
        }
        if self.nodes >= self.limit
            || (clock && self.start.elapsed().as_millis() >= u128::from(self.timeout_ms))
            || self.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            self.stopped = true;
        }
        self.stopped
    }
    fn ordered<G: SearchGame<Move = M>>(
        &mut self,
        g: &G,
        best: Option<M>,
        ply: i32,
    ) -> Option<Vec<M>> {
        let moves = g.moves(usize::MAX, &mut || self.expired())?;
        if !self.pruning.order {
            return Some(by_priority(g, moves, best, self.pruning.lva));
        }
        let killers = self.killers.get(ply as usize).copied().unwrap_or_default();
        let history = &self.history;
        let moves = by_priority_with(g, moves, best, self.pruning.lva, |m: M| {
            if killers[0] == Some(m) {
                1 << 30
            } else if killers[1] == Some(m) {
                1 << 29
            } else {
                g.history_key(m)
                    .and_then(|k| history.get(&k).copied())
                    .unwrap_or(0)
            }
        });
        Some(moves)
    }
    /// Remember a quiet move that failed high.
    fn reward<G: SearchGame<Move = M>>(&mut self, g: &G, mv: M, depth: u8, ply: i32) {
        if g.capture_value(mv) != 0 || G::promotion(mv) {
            return;
        }
        let ply = ply as usize;
        if self.killers.len() <= ply {
            self.killers.resize(ply + 1, [None, None]);
        }
        let slot = &mut self.killers[ply];
        if slot[0] != Some(mv) {
            slot[1] = slot[0];
            slot[0] = Some(mv);
        }
        if let Some(key) = g.history_key(mv) {
            let entry = self.history.entry(key).or_insert(0);
            *entry += i32::from(depth) * i32::from(depth);
            if *entry > 1 << 20 {
                for value in self.history.values_mut() {
                    *value /= 2;
                }
            }
        }
    }
    fn is_killer(&self, mv: M, ply: i32) -> bool {
        self.killers
            .get(ply as usize)
            .is_some_and(|k| k.contains(&Some(mv)))
    }
    fn set_check(&mut self, ply: i32, check: Option<bool>) {
        let ply = ply as usize;
        if self.checks.len() <= ply {
            self.checks.resize(ply + 1, None);
        }
        self.checks[ply] = check;
    }
    fn set_wide(&mut self, ply: i32, wide: bool) {
        let ply = ply as usize;
        if self.wide.len() <= ply {
            self.wide.resize(ply + 1, false);
        }
        self.wide[ply] = wide;
    }
    /// With `reorder`: the previous action of this turn, when the parent
    /// expanded every action, so a reordered action here can be skipped.
    fn reorder_previous<G: SearchGame<Move = M>>(&self, g: &G, ply: i32) -> Option<u32> {
        if !self.pruning.reorder || !G::MAY_KEEP_SIDE || ply == 0 {
            return None;
        }
        if !self.wide.get(ply as usize - 1).copied().unwrap_or(false) {
            return None;
        }
        g.turn_previous()
    }
    fn terminal<G: SearchGame<Move = M>>(&mut self, g: &G, ply: i32) -> Option<i32> {
        let outcome = g.outcome(&mut || self.expired())?;
        if outcome == Outcome::ONGOING {
            None
        } else {
            Some(outcome.winner.map_or_else(
                || g.draw_score(),
                |w| {
                    if w == g.side() {
                        MATE - ply
                    } else {
                        -MATE + ply
                    }
                },
            ))
        }
    }
    fn qsearch<G: SearchGame<Move = M>>(
        &mut self,
        g: &mut G,
        alpha: i32,
        beta: i32,
        left: u8,
        ply: i32,
        last: Option<[u16; 2]>,
    ) -> i32 {
        if self.expired() {
            return 0;
        }
        self.nodes += 1;
        if let Some(v) = self.terminal(g, ply) {
            return v;
        }
        if self.stopped {
            return 0;
        }
        let mut generated = None;
        if G::FORCES_CAPTURE {
            let Some(moves) = g.tactical_moves(&mut || self.expired()) else {
                return 0;
            };
            if moves.iter().any(|&m| g.capture_value(m) != 0) {
                // Every legal move is a capture: search them all, no stand pat,
                // so the evaluation only sees positions without a capture.
                if left == 0 {
                    return self.eval(g);
                }
                let (mut best, mut alpha) = (-MATE - 1, alpha);
                for mv in by_priority(g, moves, None, self.pruning.lva) {
                    g.push(mv);
                    let v = -self.qsearch(g, -beta, -alpha, left - 1, ply + 1, None);
                    g.pop();
                    if self.stopped {
                        return 0;
                    }
                    best = best.max(v);
                    alpha = alpha.max(v);
                    if alpha >= beta {
                        break;
                    }
                }
                return best;
            }
            generated = Some(moves);
        }
        let full_width = (G::MAY_KEEP_SIDE && g.finish_turn_in_quiescence(left))
            || (left > 0 && g.must_evade_check());
        let mut window = QuiescenceWindow::new(alpha, beta, false);
        // The static score where captures are optional, so `qdelta` and
        // `qrecap` may skip some.
        let mut optional = None;
        if !full_width {
            let stand_pat = self.eval(g);
            // If the static score cannot raise alpha, the obligation does not
            // affect the window and the normal tactical generation suffices.
            let forced =
                G::MAY_FORCE_TACTICS && left > 0 && stand_pat > alpha && g.requires_tactical_move();
            if !forced && let Some(score) = window.stand_pat(stand_pat) {
                return score;
            }
            if left == 0 {
                return window.alpha();
            }
            optional = (!forced).then_some(stand_pat);
        }
        // Only the landing square of the previous capture stays contested.
        let recapture = last.filter(|_| self.pruning.qrecap && left <= QSEARCH_PLIES - 2);
        let mut only = recapture.filter(|_| {
            optional.is_some()
                && !G::FORCES_CAPTURE
                && !G::MAY_KEEP_SIDE
                && !is_mate_score(window.alpha())
        });
        let moves = match generated {
            _ if full_width => match g.quiescence_turn_moves(&mut || self.expired()) {
                Some(mut moves) => {
                    if self.reorder_previous(g, ply).is_some() {
                        let all = moves.len();
                        moves.retain(|&m| !g.reorders_turn(m));
                        if moves.is_empty() && all > 0 {
                            return -MATE - 1;
                        }
                    }
                    moves
                }
                None => return 0,
            },
            Some(moves) => moves,
            None => match match only {
                Some(landing) => g.tactical_moves_onto(landing, &mut || self.expired()),
                None => g.tactical_moves(&mut || self.expired()),
            } {
                Some(moves) => moves,
                None => return 0,
            },
        };
        if full_width && moves.is_empty() {
            return if G::NO_MOVE_LOSES {
                -MATE + ply
            } else {
                self.eval(g)
            };
        }
        self.set_wide(ply, full_width);
        let side = g.side();
        let mut moves = by_priority(g, moves, None, self.pruning.lva).into_iter();
        while let Some(mv) = moves.next() {
            if self.pruning.qsee
                && optional.is_some()
                && !is_mate_score(window.alpha())
                && g.loses_exchange(mv, QSEE_MARGIN)
            {
                continue;
            }
            let landing = g.landing(mv);
            if let Some(stand_pat) = optional
                && !is_mate_score(window.alpha())
                && ((recapture.is_some() && landing.is_some() && landing != recapture)
                    || (self.pruning.qdelta
                        && !G::promotion(mv)
                        && stand_pat + g.capture_value(mv) + QDELTA_MARGIN <= window.alpha()))
                && !g.captures_royal(mv)
            {
                continue;
            }
            g.push(mv);
            let (child_alpha, child_beta) = window.child_window();
            let next_left = left.saturating_sub(1);
            let v = if G::MAY_KEEP_SIDE && g.side() == side {
                self.qsearch(g, -child_beta, -child_alpha, next_left, ply + 1, landing)
            } else {
                -self.qsearch(g, child_alpha, child_beta, next_left, ply + 1, landing)
            };
            g.pop();
            if self.stopped {
                return 0;
            }
            if let Some(score) = window.record_child(v, false).result {
                return score;
            }
            if only.is_some() && is_mate_score(window.alpha()) {
                // The other captures count again: continue with all of them.
                only = None;
                let Some(all) = g.tactical_moves(&mut || self.expired()) else {
                    return 0;
                };
                moves = by_priority(g, all, None, self.pruning.lva).into_iter();
                moves.find(|&m| m == mv);
            }
        }
        window.alpha()
    }
    fn negamax<G: SearchGame<Move = M>>(
        &mut self,
        g: &mut G,
        depth: u8,
        alpha: i32,
        beta: i32,
        ply: i32,
    ) -> (i32, Option<M>) {
        if self.expired() {
            return (0, None);
        }
        self.nodes += 1;
        if let Some(v) = self.terminal(g, ply) {
            return (v, None);
        }
        if self.stopped {
            return (0, None);
        }
        if depth == 0 {
            return (self.qsearch(g, alpha, beta, QSEARCH_PLIES, ply, None), None);
        }
        let pruning = self.pruning;
        let relative = pruning.ply_relative_mates();
        let mut key = if pruning.poskey {
            g.position_key()
        } else {
            g.key()
        };
        // Skipped reorders make the result depend on the previous action.
        let reorder = self.reorder_previous(g, ply);
        if let Some(previous) = reorder {
            key ^= u64::from(previous)
                .wrapping_add(1)
                .wrapping_mul(0xd6e8feb86659fd93);
        }
        let entry = self.tt.get(&key).copied().map(|mut e| {
            if relative {
                e.score = score_from_tt(e.score, ply);
            }
            e
        });
        if let Some(e) = entry
            && e.depth >= depth
            && e.bound.can_cutoff(e.score, (alpha, beta))
        {
            return (e.score, e.best);
        }
        let side = g.side();
        let pv_node = beta > alpha + 1;
        let in_check = (pruning.rfp || pruning.lmr || pruning.nmp)
            && self
                .checks
                .get(ply as usize)
                .copied()
                .flatten()
                .unwrap_or_else(|| g.royal_threatened(side));
        let prunable = !pv_node
            && !in_check
            && !G::FORCES_CAPTURE
            && ply > 0
            && !is_mate_score(alpha)
            && !is_mate_score(beta);
        let static_eval = (prunable
            && ((pruning.rfp && depth <= 6)
                || (pruning.nmp && depth >= 3)
                || (pruning.fut && depth <= FUTILITY_DEPTH)))
            .then(|| self.eval(g))
            .filter(|eval| !is_mate_score(*eval));
        if pruning.rfp
            && depth <= 6
            && let Some(eval) = static_eval
            && eval - 120 * i32::from(depth) >= beta
        {
            return (eval, None);
        }
        if pruning.nmp
            && depth >= 3
            && let Some(eval) = static_eval
            && eval >= beta
            && !self.null_plies.get(ply as usize).copied().unwrap_or(false)
            && g.push_null()
        {
            let reduction = 3 + i32::from(depth) / 4 + ((eval - beta) / 200).clamp(0, 3);
            let null_depth = (i32::from(depth) - 1 - reduction).max(0) as u8;
            let child = ply as usize + 1;
            if self.null_plies.len() <= child {
                self.null_plies.resize(child + 1, false);
            }
            self.null_plies[child] = true;
            self.set_check(ply + 1, None);
            let score = if null_depth == 0 {
                -self.qsearch(g, -beta, -beta + 1, QSEARCH_PLIES, ply + 1, None)
            } else {
                -self.negamax(g, null_depth, -beta, -beta + 1, ply + 1).0
            };
            self.null_plies[child] = false;
            g.pop_null();
            if self.stopped {
                return (0, None);
            }
            self.stats.nmp_cuts += u64::from(score >= beta);
            if score >= beta {
                return (if is_mate_score(score) { beta } else { score }, None);
            }
        }
        let best = entry.and_then(|e| e.best);
        // With `fut`: the most a skipped quiet move is taken to score.
        let futile = static_eval
            .filter(|_| pruning.fut && depth <= FUTILITY_DEPTH)
            .map(|eval| eval + FUTILITY_MARGIN * i32::from(depth))
            .filter(|&bound| bound <= alpha);
        let first = best.filter(|_| {
            G::STAGED_MOVES
                && pruning.poskey
                && futile.is_none()
                && reorder.is_none()
                && !(LMR && G::REDUCE_QUIET_MOVES)
        });
        let moves = if first.is_some() {
            Some(Vec::new())
        } else if futile.is_some() {
            g.tactical_moves(&mut || self.expired()).map(|mut moves| {
                if let Some(best) = best
                    && !moves.contains(&best)
                {
                    moves.push(best);
                }
                by_priority(g, moves, best, pruning.lva)
            })
        } else {
            self.ordered(g, best, ply)
        };
        let Some(mut moves) = moves else {
            return (0, None);
        };
        if let Some(bound) = futile
            && moves.is_empty()
        {
            return (bound, None);
        }
        if reorder.is_some() {
            let all = moves.len();
            moves.retain(|&m| !g.reorders_turn(m));
            if moves.is_empty() && all > 0 {
                // Every action here is searched in another order.
                return (-MATE - 1, None);
            }
        }
        self.set_wide(ply, true);
        if moves.is_empty() && first.is_none() {
            return (
                if G::NO_MOVE_LOSES {
                    -MATE + ply
                } else {
                    g.evaluate()
                },
                None,
            );
        }
        let can_reduce = LMR
            && G::REDUCE_QUIET_MOVES
            && ply > 0
            && depth >= 3
            && moves.len() >= 5
            && beta == alpha + 1
            && !is_mate_score(alpha)
            && !is_mate_score(beta)
            && !g.royal_threatened(side);
        // The number of searched moves after which quiet moves are skipped.
        let late = (pruning.lmp && prunable && depth <= LMP_DEPTH && futile.is_none())
            .then(|| LMP_MOVES << (depth - 1));
        let skip_losing = pruning.see && prunable && depth <= SEE_DEPTH;
        let (mut searched, mut skipped) = (0u32, false);
        let mut hash_move = first;
        let mut generated = first.is_none();
        let mut moves = moves.into_iter();
        let result = search_moves_from(
            &mut (&mut *self, &mut *g),
            |(search, g)| {
                if let Some(mv) = hash_move.take() {
                    searched += 1;
                    return Ok(Some(mv));
                }
                if !generated {
                    generated = true;
                    moves = search.ordered(&**g, first, ply).ok_or(())?.into_iter();
                    let repeated = moves.next();
                    debug_assert!(repeated == first);
                }
                let next = moves.find(|&mv| {
                    let skip = searched > 0
                        && Some(mv) != best
                        && ((late.is_some_and(|late| searched >= late)
                            && g.reducible(mv)
                            && !search.is_killer(mv, ply))
                            || (skip_losing
                                && g.capture_value(mv) != 0
                                && g.loses_exchange(mv, QSEE_MARGIN * i32::from(depth))));
                    skipped |= skip;
                    !skip
                });
                searched += u32::from(next.is_some());
                Ok(next)
            },
            (alpha, beta),
            -MATE - 1,
            |(search, g), mv, node| {
                let quiet_late = can_reduce
                    && node.number >= 5
                    && !is_mate_score(node.best_score)
                    && entry.is_none_or(|entry| entry.best != Some(mv))
                    && g.quiet_for_reduction(mv);
                let reducible = pruning.lmr
                    && !in_check
                    && depth >= 2
                    && node.number > 1 + u32::from(pv_node)
                    && entry.is_none_or(|entry| entry.best != Some(mv))
                    && g.reducible(mv);
                let killer = search.is_killer(mv, ply);
                g.push(mv);
                let same_side = G::MAY_KEEP_SIDE && g.side() == side;
                // A turn of several actions may keep the side to move.
                let check = (reducible || quiet_late).then(|| g.royal_threatened(side ^ 1));
                search.set_check(ply + 1, check.filter(|_| !G::MAY_KEEP_SIDE));
                let reduction = if reducible && check == Some(false) {
                    (lmr_reduction(depth, node.number) - i32::from(pv_node) - i32::from(killer))
                        .clamp(0, i32::from(depth) - 2)
                } else {
                    0
                };
                let trial = if reduction > 0 {
                    search.stats.lmr_reductions += 1;
                    ChildTrial::Reduced(reduction as u8)
                } else if quiet_late && check == Some(false) {
                    ChildTrial::Lmr
                } else if pruning.zw && node.number > 1 && node.window.0 + 1 < node.window.1 {
                    ChildTrial::Pvs
                } else {
                    ChildTrial::pvs(PVS, depth, node.window, node.number == 1)
                };
                let result = search_child(
                    depth - 1,
                    node.window,
                    trial,
                    is_mate_score,
                    |depth, (alpha, beta), phase| {
                        match (phase, trial) {
                            (ChildSearchPhase::Trial, ChildTrial::Pvs) => {
                                search.stats.pvs_probes += 1
                            }
                            (ChildSearchPhase::Research, ChildTrial::Pvs) => {
                                search.stats.pvs_researches += 1
                            }
                            (ChildSearchPhase::Trial, ChildTrial::Lmr) => {
                                search.stats.lmr_reductions += 1
                            }
                            (ChildSearchPhase::Research, ChildTrial::Lmr) => {
                                search.stats.lmr_researches += 1
                            }
                            _ => {}
                        }
                        // search_child uses negated child windows and scores.
                        let value = if same_side {
                            -search.negamax(&mut **g, depth, -beta, -alpha, ply + 1).0
                        } else {
                            search.negamax(&mut **g, depth, alpha, beta, ply + 1).0
                        };
                        if search.stopped {
                            Err(())
                        } else {
                            Ok(ChildResult::Score(value))
                        }
                    },
                );
                g.pop();
                result
            },
            |(search, _), mv, update| {
                if ply == 0
                    && update.improved
                    && (search.first_iteration || (pruning.partial && update.number > 1))
                {
                    search.root_partial = Some(mv);
                }
                Ok(())
            },
        );
        let Ok(mut result) = result else {
            return (0, None);
        };
        if let Some(bound) = futile {
            result.score = result.score.max(bound);
        }
        if skipped && result.score < alpha && is_mate_score(result.score) {
            // A skipped move may still escape the mate.
            result.score = alpha;
        }
        if pruning.order
            && result.score >= beta
            && let Some(mv) = result.best_move
        {
            self.reward(g, mv, depth, ply);
        }
        if result.may_store && result.score > -MATE - 1 {
            let capacity = if pruning.keeptt {
                KEPT_TT_CAPACITY
            } else {
                TT_CAPACITY
            };
            if self.tt.len() >= capacity {
                self.tt.clear();
            }
            self.tt.insert(
                key,
                Entry {
                    depth,
                    score: if relative {
                        score_to_tt(result.score, ply)
                    } else {
                        result.score
                    },
                    bound: Bound::for_score(result.score, (alpha, beta)),
                    best: result.best_move,
                },
            );
        }
        (result.score, result.best_move)
    }
}
pub(super) fn search_json<G: SearchGame>(
    game: &mut G,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<String, String> {
    search_position(game, max_depth, timeout_ms, node_budget, None)?.to_json()
}

pub(super) fn search_position<G: SearchGame>(
    game: &mut G,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
    cancel: Option<&AtomicBool>,
) -> Result<SearchResult<G::Move>, String> {
    if max_depth == 0 || max_depth > 100 || timeout_ms == 0 {
        return Err("depth must be 1..100 and timeoutMs must be positive".into());
    }
    let start = Instant::now();
    let outcome = game.outcome(&mut || false).unwrap();
    let fallback = if outcome == Outcome::ONGOING {
        game.moves(1, &mut || false).unwrap().first().copied()
    } else {
        None
    };
    let pruning = json_pruning();
    let mut search = new_search(
        start,
        timeout_ms,
        if node_budget == 0 {
            u64::MAX
        } else {
            u64::from(node_budget)
        },
        cancel,
        pruning,
    );
    if pruning.keeptt
        && let Some(tt) = KEPT_TT
            .with(|cell| cell.borrow_mut().take())
            .and_then(|kept| kept.downcast::<HashMap<u64, Entry<G::Move>>>().ok())
    {
        search.tt = *tt;
    }
    let mut completed_move = None;
    let mut completed_depth = 0;
    let mut score = search.terminal(game, 0).unwrap_or_else(|| game.evaluate());
    let stop_factor = iteration_stop_factor();
    // Nodes used after the previous completed iteration and that iteration's cost.
    let (mut used_after_completed, mut last_iteration_nodes) = (0u64, 0u64);
    if outcome == Outcome::ONGOING && fallback.is_some() {
        for depth in 1..=max_depth {
            if stop_factor > 0
                && completed_depth > 0
                && u128::from(used_after_completed)
                    + u128::from(last_iteration_nodes) * u128::from(stop_factor)
                    > u128::from(search.limit)
            {
                break;
            }
            search.root_partial = None;
            search.first_iteration = completed_depth == 0 && !game.depth_one_ends_mid_turn();
            let (v, mv) = search.negamax(game, depth, -MATE - 1, MATE + 1, 0);
            if search.stopped {
                // Without a completed iteration, play the best fully searched
                // root move rather than the first generated one.
                if let Some(mv) = search.root_partial
                    && (pruning.partial || search.first_iteration)
                {
                    completed_move = Some(mv);
                }
                break;
            }
            score = v;
            completed_move = mv;
            completed_depth = depth;
            last_iteration_nodes = search.nodes - used_after_completed;
            used_after_completed = search.nodes;
            if score.abs() >= MATE - i32::from(depth) {
                break;
            }
        }
    }
    if pruning.keeptt {
        let tt = core::mem::take(&mut search.tt);
        KEPT_TT.with(|cell| *cell.borrow_mut() = Some(Box::new(tt)));
    }
    let elapsed_ms = search.start.elapsed().as_secs_f64() * 1000.;
    let (best_move, _) = select_root_move(None, completed_move, || fallback);
    let mut best_turn = best_move.map_or(vec![], |mv| game.root_turn(mv));
    let best_move = best_turn.first().copied();
    if best_turn.len() == 1 {
        best_turn.clear();
    }
    Ok(SearchResult {
        schema_version: G::SCHEMA,
        best_move,
        best_turn,
        completed_depth,
        timed_out: search.stopped && elapsed_ms >= f64::from(timeout_ms),
        node_limit_reached: search.stopped && search.nodes >= search.limit,
        elapsed_ms,
        states: search.nodes,
        nps: (search.nodes as f64 * 1000. / elapsed_ms.max(0.001)) as u64,
        score,
        outcome,
        stats: search.stats,
    })
}

#[cfg(all(test, feature = "chushogi"))]
#[test]
fn chu_node_budget_restores_completed_turn_history() {
    use super::chu::{ChuGame, start_position_json};

    let mut game = ChuGame::parse(&start_position_json()).unwrap();
    let before = game.to_json();
    // Enter the first child, then interrupt before it settles.
    let mut search = new_search(Instant::now(), 10_000, 2, None, JsonPruning::default());
    let result = search.negamax(&mut game.game, 2, -MATE - 1, MATE + 1, 0);
    assert!(search.stopped);
    assert_eq!(search.nodes, 2);
    assert_eq!(result, (0, None));
    assert!(search.tt.is_empty());
    assert_eq!(game.to_json(), before);
}

#[cfg(all(
    test,
    feature = "chushogi",
    feature = "search-variant-experiments",
    feature = "search-lmr"
))]
#[test]
fn chu_late_quiet_moves_are_reduced_and_the_fail_low_is_not_cached() {
    use super::chu::{ChuGame, ChuState};
    use super::{PlacedPiece, WirePosition};
    let mut game = ChuGame::from_wire(WirePosition {
        side_to_move: 0,
        pieces: [
            ([1, 12], "ah", 0),
            ([12, 1], "ah", 1),
            ([3, 8], "ae", 0),
            ([9, 8], "ae", 0),
            ([3, 4], "ae", 1),
            ([9, 4], "ae", 1),
        ]
        .map(|(at, piece, color)| PlacedPiece {
            at,
            piece: piece.to_owned(),
            color,
        })
        .to_vec(),
        hands: Default::default(),
        state: ChuState::default(),
    })
    .unwrap();
    let before = game.to_json();
    let key = game.game.key();
    let mut search = new_search(
        Instant::now(),
        10_000,
        100_000,
        None,
        JsonPruning::default(),
    );
    assert_eq!(
        search.negamax(&mut game.game, 3, 10_000, 10_001, 1).0,
        10_000
    );
    assert!(!search.stopped);
    assert!(search.stats.lmr_reductions > 0);
    assert_eq!(search.stats.lmr_researches, 0);
    assert!(!search.tt.contains_key(&key));
    assert_eq!(game.to_json(), before);
}

#[test]
fn recommended_json_pruning_by_rule() {
    let spec = |rule| JsonPruning::recommended(rule).to_string();
    let all = "poskey,keeptt,order,lmr,rfp,partial";
    assert_eq!(
        spec("chushogi"),
        "poskey,keeptt,order,lmr,rfp,nmp,partial,qrecap,zw,fut,lva,qsee,lmp,see"
    );
    assert_eq!(spec("daishogi"), spec("chushogi"));
    assert_eq!(spec("washogi"), all);
    for rule in ["heian-dai", "torishogi"] {
        assert_eq!(spec(rule), format!("{all},zw,fut,lva,lmp"));
    }
    assert_eq!(spec("minishogi-3d"), format!("{all},zw,fut,lva"));
    assert_eq!(spec("shogi-3d"), format!("{all},qdelta,zw,fut,lva"));
    assert_eq!(spec("coin"), all);
    assert_eq!(spec("kiruke"), all);
    assert_eq!(spec("tenjiku-dai"), format!("{all},qdelta,qrecap"));
    assert_eq!(spec("dai-dai"), format!("{all},qdelta,qrecap"));
    assert_eq!(spec("maka-dai-dai"), format!("{all},qdelta,qrecap"));
    assert_eq!(spec("taishogi"), format!("{all},qdelta,qrecap"));
    assert_eq!(spec("taikyoku"), format!("{all},qdelta,qrecap"));
    assert_eq!(spec("shoshogi"), format!("{all},zw,fut,lva,lmp"));
    assert_eq!(
        spec("volleyball"),
        "poskey,keeptt,order,lmr,rfp,partial,reorder"
    );
    assert_eq!(
        spec("yonin-shogi"),
        "poskey,keeptt,order,lmr,rfp,partial,paranoid"
    );
    assert_eq!(spec("unmeasured"), "none");
}

/// A short game with every option on: the test builds of the engines compare
/// each generated list, key and accumulator with its reference.
#[test]
#[cfg(any(
    feature = "torishogi",
    feature = "washogi",
    feature = "heian-dai",
    feature = "daishogi",
    feature = "shoshogi",
    feature = "tenjiku-dai",
    feature = "dai-dai",
    feature = "maka-dai-dai",
    feature = "taishogi",
    feature = "taikyoku",
    feature = "shogi-3d",
    feature = "minishogi-3d"
))]
fn every_option_plays_a_legal_game() {
    use crate::extended::compiled;
    let spec = "all,nmp,partial,qdelta,qrecap,zw,fut,lva,qsee,lmp,see";
    set_json_pruning(JsonPruning::parse(spec).unwrap());
    let mut game = compiled::start_position_json();
    for _ in 0..12 {
        let found = compiled::search_json(&game, 4, 60_000, 400).unwrap();
        let found: serde_json::Value = serde_json::from_str(&found).unwrap();
        // Taikyoku Shogi can lose its king within twelve plies.
        if found["outcome"]["kind"] != "ongoing" {
            break;
        }
        assert!(!found["bestMove"].is_null());
        let mv = found["bestMove"].to_string();
        game = compiled::apply_move_json(&game, &mv).unwrap();
    }
    set_json_pruning(JsonPruning::default());
}
