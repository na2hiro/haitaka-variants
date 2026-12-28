//! Chu shogi (48) on the classical engine, behind its JSON v2 API (the wire
//! format Shogitter uses). Requests, responses and hashes match the first
//! Chu engine, which `legacy` keeps as the test oracle.
use super::*;
use crate::extended::search::{SearchResult, search_position as search_game};

#[cfg(test)]
mod legacy;
mod minase_nnue;
#[cfg(test)]
mod tests;
pub use crate::extended::path::{LionState as ChuState, Path, Prefix};
pub use minase_nnue::MinaseNnue;
include!("chu/defs.rs");

pub const PROTOCOL: &str = "haitaka-json-v2";
pub const NAME: &str = "chushogi";
pub const RULE_ID: u32 = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chushogi;
impl CaptureRoyalRule for Chushogi {
    type Geometry = Rect<12, 12>;
    type State = ChuState;
    type Hands = NoHands;
    type Placement = ClassicalPiece;
    atom_tables!(12, 12, false);
    const ID: u32 = RULE_ID;
    const PIECES: &'static [PieceDef] = CHU_PIECES;
    const INVENTORY: &'static [usize] = CHU_INVENTORY;
    const PROMOTION_RANKS: usize = 4;
    const CACHE_ROYALS: bool = true;
    const OPEN_REACH: bool = true;
    fn initial() -> Vec<ClassicalPiece> {
        INITIAL
            .iter()
            .map(|&(at, id, color)| {
                ClassicalPiece::make(at, CHU_PIECES[id as usize].id, color, None)
            })
            .collect()
    }
}
/// The lions, the horned falcon and the soaring eagle.
const CONTINUES: [bool; CHU_PIECES.len()] = {
    let mut out = [false; CHU_PIECES.len()];
    let mut i = 0;
    while i < out.len() {
        out[i] = matches!(CHU_PIECES[i].id.as_bytes(), b"bl" | b"dh" | b"cz" | b"db");
        i += 1;
    }
    out
};
impl ClassicalRule for Chushogi {
    const NAME: &'static str = NAME;
    const FORCED: bool = false;
    const CHECK: bool = false;
    // No legal move loses, but `NO_MOVE_LOSES` already says so.
    const STALEMATE: bool = false;
    const ONLY_KINGS: bool = false;
    const LION: bool = true;
    const UCHIFU: Option<PieceId> = None;
    const BITBOARD_MOVEGEN: bool = true;
    const REDUCE_QUIET_MOVES: bool = true;
    const CAREFUL_LIONS: bool = true;
    const SORTED_MOVES: bool = true;
    fn promotion_options(
        id: PieceId,
        from_rank: usize,
        to_rank: usize,
        captured: bool,
    ) -> (bool, bool) {
        let def = &CHU_PIECES[id.0 as usize];
        let can = def.promotion.is_some()
            && (from_rank >= 4 && to_rank < 4
                || matches!(def.id, "aa" | "ab") && to_rank == 0
                || captured && from_rank < 4);
        (can, false)
    }
    fn continuation(id: PieceId, delta: (isize, isize)) -> Option<&'static [(isize, isize)]> {
        if Self::continues(id) {
            continuation(CHU_PIECES[id.0 as usize].id, delta)
        } else {
            None
        }
    }
    fn continues(id: PieceId) -> bool {
        CONTINUES[id.0 as usize]
    }
}
/// The classical engine underneath, in JSON v3, for the NNUE tools.
#[cfg(feature = "classical-nnue")]
pub mod v3 {
    use super::*;
    pub type Selected = Chushogi;
    pub type CompiledGame = ClassicalGame<Selected>;
    pub fn start_position_json() -> String {
        CompiledGame::start().to_json()
    }
}
#[cfg(feature = "classical-nnue")]
pub use v3::Selected;
#[cfg(feature = "classical-nnue")]
impl ChuGame {
    /// Search with a small network on a v2 position, answering with a v2 move.
    pub fn search_with_nnue<N: super::nnue::Network<Chushogi>>(
        &mut self,
        max_depth: u8,
        timeout_ms: u32,
        node_budget: u32,
        model: &N,
    ) -> Result<SearchResult<PathMove>, String> {
        self.game
            .search_with_nnue(max_depth, timeout_ms, node_budget, model)
            .map(to_v2_result)
    }
}
pub type ChuPosition = Position<Chushogi>;
pub type ChuMove = ClassicalMove<Chushogi>;

/// A completed turn in JSON v2.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PathMove {
    pub schema_version: u8,
    pub from: [u16; 2],
    pub path: Path,
    pub promotion: bool,
}
impl PathMove {
    fn new(from: [u16; 2], path: Path, promotion: bool) -> Self {
        Self {
            schema_version: 2,
            from,
            path,
            promotion,
        }
    }
}
fn to_classical_move(mv: PathMove) -> ChuMove {
    ClassicalMove::board(mv.from, mv.path, mv.promotion)
}
fn to_v2_move(mv: ChuMove) -> PathMove {
    match mv {
        ClassicalMove::Move {
            from,
            path,
            promotion,
            ..
        } => PathMove::new(from, path, promotion),
        _ => unreachable!("Chu shogi only has board moves"),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct History {
    pub initial: WirePosition<ChuState>,
    pub moves: Vec<PathMove>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub schema_version: u8,
    pub rule_id: u32,
    pub position: WirePosition<ChuState>,
    pub history: Option<History>,
    pub pending: Option<Prefix>,
}
fn to_classical(w: WirePosition<ChuState>) -> WirePosition<ChuState, ClassicalPiece> {
    WirePosition {
        side_to_move: w.side_to_move,
        pieces: w
            .pieces
            .into_iter()
            .map(|p| ClassicalPiece::make(p.at, &p.piece, p.color, None))
            .collect(),
        hands: w.hands,
        state: w.state,
    }
}
fn to_v2(position: &ChuPosition) -> WirePosition<ChuState> {
    let w = position.to_wire();
    WirePosition {
        side_to_move: w.side_to_move,
        pieces: w
            .pieces
            .into_iter()
            .map(|p| PlacedPiece {
                at: p.at,
                piece: p.piece,
                color: p.color,
            })
            .collect(),
        hands: w.hands,
        state: w.state,
    }
}

/// A Chu game with the v2 wire format around the classical one.
#[derive(Clone)]
pub struct ChuGame {
    pub game: ClassicalGame<Chushogi>,
}
pub type CompiledGame = ChuGame;
impl ChuGame {
    pub fn start() -> Self {
        Self {
            game: ClassicalGame::start(),
        }
    }
    /// An analysis root without history.
    pub fn from_wire(position: WirePosition<ChuState>) -> Result<Self, String> {
        Ok(Self {
            game: ClassicalGame::root(ChuPosition::from_wire(&to_classical(position))?),
        })
    }
    pub fn parse(json: &str) -> Result<Self, String> {
        let req: Request = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if req.schema_version != 2 || req.rule_id != RULE_ID {
            return Err("unsupported schemaVersion or ruleId".into());
        }
        let game = if let Some(history) = req.history {
            let current = ChuPosition::from_wire(&to_classical(req.position))?;
            let mut game = Self::from_wire(history.initial)?;
            for mv in history.moves {
                game.play(mv)?;
            }
            if game.current() != &current {
                return Err("history must end at position, including rule state".into());
            }
            game
        } else {
            Self::from_wire(req.position)?
        };
        Ok(Self {
            game: game.game.with_pending(req.pending)?,
        })
    }
    pub fn current(&self) -> &ChuPosition {
        self.game.current()
    }
    pub fn side_to_move(&self) -> u8 {
        self.current().side
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(&Request {
            schema_version: 2,
            rule_id: RULE_ID,
            position: to_v2(self.current()),
            pending: self.game.pending(),
            history: Some(History {
                initial: to_v2(&self.game.history[0]),
                moves: self.moves_played(),
            }),
        })
        .unwrap()
    }
    pub fn position_hash(&self) -> u64 {
        self.game.position_hash()
    }
    pub fn outcome(&self) -> Outcome {
        self.game.outcome()
    }
    pub fn moves(&self) -> Vec<PathMove> {
        self.game.moves().into_iter().map(to_v2_move).collect()
    }
    pub fn moves_played(&self) -> Vec<PathMove> {
        self.game.played.iter().map(|&mv| to_v2_move(mv)).collect()
    }
    pub fn play(&mut self, mv: PathMove) -> Result<(), String> {
        if mv.schema_version != 2 {
            return Err("illegal completed path or unsupported schemaVersion".into());
        }
        self.game.play(to_classical_move(mv))
    }
    pub fn perft(&mut self, depth: u8) -> u64 {
        self.game.perft(depth)
    }
}

pub fn start_position_json() -> String {
    ChuGame::start().to_json()
}
pub fn validate_position_json(json: &str) -> Result<String, String> {
    Ok(ChuGame::parse(json)?.to_json())
}
pub fn legal_moves_json(json: &str) -> Result<String, String> {
    serde_json::to_string(&ChuGame::parse(json)?.moves()).map_err(|e| e.to_string())
}
pub fn apply_move_json(json: &str, mv: &str) -> Result<String, String> {
    let mut game = ChuGame::parse(json)?;
    let mv = serde_json::from_str(mv).map_err(|e| e.to_string())?;
    game.play(mv)?;
    Ok(game.to_json())
}
pub fn inspect_json(json: &str) -> Result<String, String> {
    let g = ChuGame::parse(json)?;
    Ok(serde_json::json!({"schemaVersion":2,"positionHash":format!("{:016x}",g.position_hash()),"contextHash":format!("{:016x}",g.game.context_key()),"outcome":g.outcome()}).to_string())
}
pub fn perft_json(json: &str, depth: u8) -> Result<String, String> {
    if depth > 4 {
        return Err("Chu perft depth must be <= 4".into());
    }
    let mut g = ChuGame::parse(json)?;
    let start = Instant::now();
    let nodes = g.perft(depth);
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    Ok(serde_json::json!({"nodes":nodes,"elapsedMs":elapsed,"nps":(nodes as f64*1000./elapsed.max(0.001))as u64}).to_string())
}

fn to_v2_result(r: SearchResult<ChuMove>) -> SearchResult<PathMove> {
    SearchResult {
        schema_version: 2,
        best_move: r.best_move.map(to_v2_move),
        best_turn: r.best_turn.into_iter().map(to_v2_move).collect(),
        completed_depth: r.completed_depth,
        timed_out: r.timed_out,
        node_limit_reached: r.node_limit_reached,
        elapsed_ms: r.elapsed_ms,
        states: r.states,
        nps: r.nps,
        score: r.score,
        outcome: r.outcome,
        stats: r.stats,
    }
}
/// Search a validated position over complete turns.
pub fn search_position(
    game: &mut ChuGame,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<SearchResult<PathMove>, String> {
    search_game(&mut game.game, max_depth, timeout_ms, node_budget, None).map(to_v2_result)
}
/// The same search with a native caller's stop flag.
pub fn search_position_cancellable(
    game: &mut ChuGame,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
    stop: &core::sync::atomic::AtomicBool,
) -> Result<SearchResult<PathMove>, String> {
    search_game(
        &mut game.game,
        max_depth,
        timeout_ms,
        node_budget,
        Some(stop),
    )
    .map(to_v2_result)
}
pub fn search_json(
    json: &str,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<String, String> {
    let mut game = ChuGame::parse(json)?;
    search_position(&mut game, max_depth, timeout_ms, node_budget)?.to_json()
}
pub fn search_json_with_nnue(
    json: &str,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
    model: &MinaseNnue,
) -> Result<String, String> {
    let game = ChuGame::parse(json)?;
    let result = model.search(game.game, max_depth, timeout_ms, node_budget)?;
    to_v2_result(result).to_json()
}
