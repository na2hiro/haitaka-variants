//! A game of four seats: replayed history, repetitions and the JSON protocol.
use super::{Move, Outcome, Position, RULE_ID, TEAMS, WireMove, WirePosition, mix64};
use instant::Instant;
use serde::{Deserialize, Serialize};

/// Seats play south, east, north, west; the IDs are Shogitter's directions.
pub(super) const NEXT: [u8; 4] = [2, 3, 1, 0];

pub(super) const fn seat_bit(seat: u8) -> u8 {
    1 << seat
}

/// The seats of `mask` in turn order after `seat`, which comes last.
pub(super) fn clockwise(seat: u8, mask: u8) -> impl Iterator<Item = u8> {
    let a = NEXT[seat as usize];
    let b = seat ^ 1;
    let c = a ^ 1;
    [a, b, c, seat]
        .into_iter()
        .filter(move |&s| mask & seat_bit(s) != 0)
}

/// The current position's repetitions.
#[derive(Clone, Copy)]
pub(super) struct Repetition {
    /// How often it has occurred, this time included.
    pub count: usize,
    /// Plies since it first occurred, for rules that judge continuous attacks.
    #[cfg_attr(not(feature = "yonin-medamagaeru"), allow(dead_code))]
    pub window: usize,
}
impl Repetition {
    pub const NONE: Self = Self {
        count: 1,
        window: 0,
    };
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    schema_version: u8,
    rule_id: u32,
    position: WirePosition,
    history: Option<WireHistory>,
    pending: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireHistory {
    initial: WirePosition,
    moves: Vec<WireMove>,
}

#[derive(Clone)]
pub struct Game {
    pub(super) initial: Position,
    pub(super) position: Position,
    pub(super) played: Vec<Move>,
    pub(super) eliminated: Vec<u8>,
    context: u64,
    /// Every position reached so far, as `repetition_key`s.
    pub(super) reached: Vec<u64>,
}

impl Game {
    pub fn start() -> Self {
        Self::root(Position::start())
    }
    pub(super) fn root(position: Position) -> Self {
        let context = mix64(position.state_key() ^ u64::from(position.side));
        let mover = NEXT.iter().position(|&next| next == position.side).unwrap() as u8;
        Self {
            initial: position.clone(),
            reached: vec![position.repetition_key(mover)],
            position,
            played: Vec::new(),
            eliminated: Vec::new(),
            context,
        }
    }
    pub fn parse(json: &str) -> Result<Self, String> {
        let req: Request = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if req.schema_version != 3 || req.rule_id != RULE_ID {
            return Err("unsupported schemaVersion or ruleId".into());
        }
        if req.pending.is_some() {
            return Err("four-player rules have no pending action".into());
        }
        let current = Position::from_wire(req.position)?;
        let Some(history) = req.history else {
            return Ok(Self::root(current));
        };
        let mut game = Self::root(Position::from_wire(history.initial)?);
        for mv in history.moves {
            game.play(mv.internal(game.side_to_move())?)?;
        }
        if !game.position.same_state(&current) {
            return Err("history must end at position".into());
        }
        Ok(game)
    }
    pub fn current(&self) -> &Position {
        &self.position
    }
    pub fn side_to_move(&self) -> u8 {
        self.position.side
    }
    pub fn position_hash(&self) -> u64 {
        mix64(self.position.state_key() ^ ((u64::from(self.position.side) + 1) << 32))
    }
    pub fn context_key(&self) -> u64 {
        self.context
    }
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "schemaVersion": 3, "ruleId": RULE_ID, "position": self.position.to_wire(),
            "history": WireHistory { initial: self.initial.to_wire(), moves: self.played.iter().map(|m| m.wire()).collect() },
        }).to_string()
    }
    fn repetition(&self) -> Repetition {
        let last = self.reached.last().unwrap();
        let first = self.reached.iter().position(|key| key == last).unwrap();
        Repetition {
            count: self.reached.iter().filter(|&key| key == last).count(),
            window: self.reached.len() - 1 - first,
        }
    }
    pub fn outcome(&self) -> Outcome {
        self.position.outcome_after(self.repetition())
    }
    pub(super) fn outcome_json(&self) -> serde_json::Value {
        let mut json = serde_json::to_value(self.outcome()).unwrap();
        self.position
            .describe_result(self.repetition(), &self.eliminated, &mut json);
        json
    }
    /// Where `seat` finished: 1 for first to 0 for last, with tied seats sharing
    /// the mean of their places. The four seats always average one half.
    pub fn placement(&self, seat: u8) -> Option<f64> {
        let json = self.outcome_json();
        if json["kind"] == "draw" && json["ranks"].is_null() {
            return Some(0.5);
        }
        let place = |seat: u8| -> Option<u64> {
            if let Some(ranks) = json["ranks"].as_array() {
                return ranks[seat as usize].as_u64();
            }
            let ranking = json["ranking"].as_array()?;
            Some(ranking.iter().position(|v| *v == seat)? as u64)
        };
        let own = place(seat)?;
        (0..4)
            .filter(|&other| other != seat)
            .map(|other| {
                Some(match place(other)?.cmp(&own) {
                    std::cmp::Ordering::Greater => 1. / 3.,
                    std::cmp::Ordering::Equal => 1. / 6.,
                    std::cmp::Ordering::Less => 0.,
                })
            })
            .sum()
    }
    pub fn moves(&self) -> Vec<Move> {
        if self.outcome() != Outcome::ONGOING {
            return Vec::new();
        }
        self.position
            .moves(false, usize::MAX, &mut || false)
            .unwrap()
    }
    pub fn can_capture(&self) -> bool {
        self.moves()
            .into_iter()
            .any(|mv| self.position.capture_value(mv) != 0)
    }
    pub fn play(&mut self, mv: Move) -> Result<(), String> {
        if self.outcome() != Outcome::ONGOING
            || !(!TEAMS && mv == Move::RESIGN
                || self
                    .position
                    .for_pseudo(self.position.side, false, |legal| legal == mv))
        {
            return Err("illegal move".into());
        }
        let prior = self.position.live();
        let undo = self.position.push(mv).ok_or("illegal move")?;
        self.eliminated
            .extend(clockwise(undo.seat, prior & !self.position.live()));
        self.played.push(mv);
        self.reached.push(self.position.repetition_key(undo.seat));
        self.context = self.context.rotate_left(7) ^ self.position_hash();
        Ok(())
    }

    pub fn perft(&mut self, depth: u8) -> u64 {
        fn count(position: &mut Position, depth: u8) -> u64 {
            if depth == 0 {
                return 1;
            }
            if position.outcome_after(Repetition::NONE) != Outcome::ONGOING {
                return 0;
            }
            let mut pseudo = Vec::new();
            position.for_pseudo(position.side, false, |mv| {
                pseudo.push(mv);
                false
            });
            let mut nodes = 0;
            for mv in pseudo {
                if let Some(undo) = position.push(mv) {
                    nodes += count(position, depth - 1);
                    position.pop(mv, undo);
                }
            }
            nodes
        }
        count(&mut self.position, depth)
    }
}

pub mod compiled {
    pub use super::super::{Game as CompiledGame, NAME, RULE_ID};
    use super::*;

    pub const PROTOCOL: &str = "haitaka-json-v3";

    pub fn start_position_json() -> String {
        Game::start().to_json()
    }
    pub fn validate_position_json(json: &str) -> Result<String, String> {
        Ok(Game::parse(json)?.to_json())
    }
    pub fn inspect_json(json: &str) -> Result<String, String> {
        let game = Game::parse(json)?;
        Ok(serde_json::json!({
            "schemaVersion": 3, "positionHash": format!("{:016x}", game.position_hash()),
            "contextHash": format!("{:016x}", game.context_key()), "outcome": game.outcome_json(),
        })
        .to_string())
    }
    pub fn legal_moves_json(json: &str) -> Result<String, String> {
        serde_json::to_string(&Game::parse(json)?.moves()).map_err(|e| e.to_string())
    }
    pub fn apply_move_json(json: &str, mv: &str) -> Result<String, String> {
        let mut game = Game::parse(json)?;
        game.play(
            serde_json::from_str::<WireMove>(mv)
                .map_err(|e| e.to_string())?
                .internal(game.side_to_move())?,
        )?;
        Ok(game.to_json())
    }
    pub fn perft_json(json: &str, depth: u8) -> Result<String, String> {
        if depth > 4 {
            return Err("four-player perft depth must be <= 4".into());
        }
        let mut game = Game::parse(json)?;
        let start = Instant::now();
        let nodes = game.perft(depth);
        let ms = start.elapsed().as_secs_f64() * 1000.;
        Ok(serde_json::json!({"nodes":nodes, "elapsedMs":ms, "nps":(nodes as f64 * 1000. / ms.max(0.001)) as u64}).to_string())
    }
    pub fn search_json(json: &str, depth: u8, ms: u32, nodes: u32) -> Result<String, String> {
        Game::parse(json)?.search(depth, ms, nodes)?.to_json()
    }
}
