//! Shoshogi's JSON v1 API (the wire format Shogitter uses) on the classical
//! engine. Requests, responses and hashes match the original `ShoGame`.
use super::*;
use crate::extended::search::{SearchResult, search_position};

pub use crate::extended::PROTOCOL;
pub const NAME: &str = "shoshogi";
pub const RULE_ID: u32 = 43;

type Pos = Position<ShoClassical>;

#[derive(Clone)]
pub struct ShoV1Game {
    pub game: ClassicalGame<ShoClassical>,
}
pub type CompiledGame = ShoV1Game;

fn to_classical(w: &WirePosition) -> Result<Pos, String> {
    Pos::from_wire(&WirePosition {
        side_to_move: w.side_to_move,
        pieces: w
            .pieces
            .iter()
            .map(|p| ClassicalPiece::make(p.at, &p.piece, p.color, None))
            .collect(),
        hands: w.hands.clone(),
        state: ClassicalState {},
    })
}
fn to_v1(p: &Pos) -> WirePosition {
    let w = p.to_wire();
    WirePosition {
        side_to_move: w.side_to_move,
        pieces: w
            .pieces
            .into_iter()
            .map(|c| PlacedPiece {
                at: c.at,
                piece: c.piece,
                color: c.color,
            })
            .collect(),
        hands: w.hands,
        state: RuleState {},
    }
}
fn to_classical_move(mv: JsonMove) -> ClassicalMove<ShoClassical> {
    ClassicalMove::board(mv.from, Path::one(mv.to), mv.promotion)
}
fn to_v1_move(mv: ClassicalMove<ShoClassical>) -> JsonMove {
    match mv {
        ClassicalMove::Move {
            from,
            path,
            promotion,
            ..
        } => JsonMove {
            schema_version: 1,
            from,
            to: *path.last().expect("a board move has a destination"),
            promotion,
        },
        _ => unreachable!("Shoshogi only has board moves"),
    }
}

impl ShoV1Game {
    pub fn start() -> Self {
        let p = Pos::from_wire(&WirePosition {
            side_to_move: 0,
            pieces: ShoClassical::initial(),
            hands: Default::default(),
            state: ClassicalState {},
        })
        .unwrap();
        Self {
            game: ClassicalGame::root(p),
        }
    }
    pub fn parse(json: &str) -> Result<Self, String> {
        let req: PositionRequest = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if req.schema_version != 1 || req.rule_id != RULE_ID {
            return Err("unsupported schemaVersion or ruleId".into());
        }
        let current = to_classical(&req.position)?;
        let mut game: Option<ClassicalGame<ShoClassical>> = None;
        for wire in &req.history {
            let next = to_classical(wire)?;
            let Some(g) = game.as_mut() else {
                game = Some(ClassicalGame::root(next));
                continue;
            };
            if g.outcome() != Outcome::ONGOING {
                return Err("history continues after game end".into());
            }
            // Infer the sole ordinary move from its two changed cells.
            let prev = g.current();
            let changed: Vec<_> = prev
                .cells
                .iter()
                .zip(&next.cells)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, _)| i)
                .collect();
            if changed.len() != 2 {
                return Err("history is not an ordinary move".into());
            }
            let from = changed
                .iter()
                .copied()
                .find(|&i| next.cells[i].is_none())
                .ok_or("history has no vacated square")?;
            let to = changed.iter().copied().find(|&i| i != from).unwrap();
            let mv = JsonMove {
                schema_version: 1,
                from: Pos::at(from),
                to: Pos::at(to),
                promotion: prev.cells[from].map(|c| c.piece) != next.cells[to].map(|c| c.piece),
            };
            let mv = to_classical_move(mv);
            if !g.moves().contains(&mv) {
                return Err("illegal history transition".into());
            }
            g.play(mv)?;
            if g.current() != &next {
                return Err("illegal history transition".into());
            }
        }
        let game = match game {
            None => ClassicalGame::root(current),
            Some(g) if g.current() == &current => g,
            Some(_) => return Err("history must end at position".into()),
        };
        Ok(Self { game })
    }
    pub fn current(&self) -> &Pos {
        self.game.current()
    }
    pub fn position_hash(&self) -> u64 {
        self.current().hash()
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(&PositionRequest {
            schema_version: 1,
            rule_id: RULE_ID,
            position: to_v1(self.current()),
            history: self.game.history.iter().map(to_v1).collect(),
        })
        .unwrap()
    }
    pub fn outcome(&self) -> Outcome {
        self.game.outcome()
    }
    pub fn moves(&self) -> Vec<JsonMove> {
        if self.outcome() != Outcome::ONGOING {
            return vec![];
        }
        let mut out: Vec<_> = self.game.moves().into_iter().map(to_v1_move).collect();
        out.sort();
        out
    }
    pub fn play(&mut self, mv: JsonMove) -> Result<(), String> {
        if mv.schema_version != 1 || !self.moves().contains(&mv) {
            return Err("illegal move or unsupported schemaVersion".into());
        }
        self.game.play(to_classical_move(mv))
    }
    /// The original v1 search-table key over the whole history.
    pub fn context_key(&self) -> u64 {
        self.game.history.iter().fold(0x6a09e667f3bcc909, |h, p| {
            h.rotate_left(7) ^ p.search_key().wrapping_mul(0x9e3779b97f4a7c15)
        })
    }
}

pub fn start_position_json() -> String {
    ShoV1Game::start().to_json()
}
pub fn validate_position_json(json: &str) -> Result<String, String> {
    Ok(ShoV1Game::parse(json)?.to_json())
}
pub fn legal_moves_json(json: &str) -> Result<String, String> {
    serde_json::to_string(&ShoV1Game::parse(json)?.moves()).map_err(|e| e.to_string())
}
pub fn apply_move_json(json: &str, mv: &str) -> Result<String, String> {
    let mut game = ShoV1Game::parse(json)?;
    let mv = serde_json::from_str(mv).map_err(|e| e.to_string())?;
    game.play(mv)?;
    Ok(game.to_json())
}
pub fn inspect_json(json: &str) -> Result<String, String> {
    let g = ShoV1Game::parse(json)?;
    Ok(serde_json::json!({"schemaVersion":1,"positionHash":format!("{:016x}",g.current().hash()),"contextHash":format!("{:016x}",g.context_key()),"outcome":g.outcome()}).to_string())
}
pub fn perft_json(json: &str, depth: u8) -> Result<String, String> {
    if depth > 6 {
        return Err("perft depth must be <= 6".into());
    }
    let mut g = ShoV1Game::parse(json)?;
    let start = Instant::now();
    let nodes = g.game.perft(depth);
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    Ok(serde_json::json!({"nodes":nodes,"elapsedMs":elapsed,"nps":(nodes as f64*1000./elapsed.max(0.001)) as u64}).to_string())
}
/// Searches with the classical engine and reports the move in v1 form.
pub fn search_json(
    json: &str,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<String, String> {
    let mut g = ShoV1Game::parse(json)?;
    let r = search_position(&mut g.game, max_depth, timeout_ms, node_budget, None)?;
    to_v1_result(r).to_json()
}

fn to_v1_result(r: SearchResult<ClassicalMove<ShoClassical>>) -> SearchResult<JsonMove> {
    SearchResult {
        schema_version: 1,
        best_move: r.best_move.map(to_v1_move),
        best_turn: r.best_turn.into_iter().map(to_v1_move).collect(),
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

#[cfg(feature = "classical-nnue")]
impl ShoV1Game {
    /// NNUE search on a v1 position, answering with a v1 move.
    pub fn search_with_nnue<N: super::nnue::Network<ShoClassical>>(
        &mut self,
        max_depth: u8,
        timeout_ms: u32,
        node_budget: u32,
        model: &N,
    ) -> Result<SearchResult<JsonMove>, String> {
        let r = self
            .game
            .search_with_nnue(max_depth, timeout_ms, node_budget, model)?;
        Ok(to_v1_result(r))
    }
}
pub use v3::Selected;

/// The classical engine underneath, in JSON v3, for the NNUE tools.
pub mod v3 {
    use super::*;
    pub type Selected = ShoClassical;
    pub type CompiledGame = ClassicalGame<Selected>;
    pub fn start_position_json() -> String {
        ShoV1Game::start().game.to_json()
    }
}
