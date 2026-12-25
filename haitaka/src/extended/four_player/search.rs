use super::*;
use crate::extended::search::{
    SearchGame, SearchResult, iteration_stop_factor, json_pruning, repetition_key, search_position,
};
use std::collections::HashMap;
use std::time::Duration;

pub(super) trait Evaluation {
    const EXPENSIVE: bool = false;
    fn score(&self, position: &Position, seat: u8) -> i32;
    fn push(&mut self, _position: &Position, _mv: Move, _undo: &Undo) {}
    fn pop(&mut self, _position: &Position, _mv: Move, _undo: &Undo) {}
}

pub(super) struct Material;
impl Evaluation for Material {
    fn score(&self, position: &Position, seat: u8) -> i32 {
        let own = position.material[seat as usize];
        if TEAMS {
            let partner = position.material[(seat ^ 1) as usize];
            let opponent =
                position.material[(seat ^ 2) as usize] + position.material[(seat ^ 3) as usize];
            (own + partner - opponent) / 2
        } else {
            let mut others = 0;
            let mut count = 0;
            for opponent in 0..4 {
                if opponent != seat && position.royals & seat_bit(opponent) != 0 {
                    others += position.material[opponent as usize];
                    count += 1;
                }
            }
            own - others / count.max(1)
        }
    }
}

impl Game {
    pub fn search(&self, depth: u8, ms: u32, budget: u32) -> Result<SearchResult<Move>, String> {
        self.search_using(depth, ms, budget, Material)
    }

    pub(super) fn search_using(
        &self,
        depth: u8,
        ms: u32,
        budget: u32,
        evaluator: impl Evaluation,
    ) -> Result<SearchResult<Move>, String> {
        let mut game = self.tree(evaluator);
        if TEAMS {
            let mut result = search_position(&mut game, depth, ms, budget, None)?;
            result.outcome = self.outcome();
            Ok(result)
        } else if json_pruning().paranoid {
            self.paranoid(game, self.position.side, depth, ms, budget)
        } else {
            max_n(&mut game, depth, ms, budget)
        }
    }

    /// Singles: a seat to label besides the mover, chosen by `pick` among the
    /// seats still playing. Search evaluates its own seat at positions where
    /// another seat moves, so a network has to learn those too.
    pub fn other_view(&self, pick: impl FnOnce(usize) -> usize) -> Option<u8> {
        let seats: Vec<u8> = (0..4)
            .filter(|&seat| {
                !TEAMS && seat != self.position.side && self.position.royals & seat_bit(seat) != 0
            })
            .collect();
        (!seats.is_empty()).then(|| seats[pick(seats.len())])
    }

    /// The paranoid search value of this position for `seat`, on move or not.
    pub fn search_view(&self, seat: u8, nodes: u32) -> Result<SearchResult<Move>, String> {
        self.view_using(seat, nodes, Material)
    }

    pub(super) fn view_using(
        &self,
        seat: u8,
        nodes: u32,
        evaluator: impl Evaluation,
    ) -> Result<SearchResult<Move>, String> {
        self.paranoid(self.tree(evaluator), seat, 100, u32::MAX, nodes)
    }

    pub(super) fn tree<E: Evaluation>(&self, evaluator: E) -> Tree<E> {
        let (&current, earlier) = self.reached.split_last().unwrap();
        let mut played = HashMap::new();
        for &key in earlier {
            *played.entry(key).or_insert(0) += 1;
        }
        Tree {
            position: self.position.clone(),
            evaluator,
            history: Vec::new(),
            root: Visit {
                key: current,
                earlier: played.get(&current).copied().unwrap_or(0),
            },
            played,
        }
    }

    fn paranoid(
        &self,
        tree: Tree<impl Evaluation>,
        root: u8,
        depth: u8,
        ms: u32,
        budget: u32,
    ) -> Result<SearchResult<Move>, String> {
        let mut game = Paranoid { root, tree };
        let mut result = search_position(&mut game, depth, ms, budget, None)?;
        result.outcome = self.outcome();
        if root != self.position.side {
            result.score = -result.score;
            return Ok(result);
        }
        // A mate that several opponents could only force together says little
        // about the game: every seat would give up. Let MaxN use what is left.
        let doomed = result.score <= -29_000 && self.position.royals.count_ones() > 2;
        let left_ms = ms.saturating_sub(result.elapsed_ms.ceil() as u32);
        let left_nodes = u64::from(budget).saturating_sub(result.states) as u32;
        if doomed && left_ms > 0 && (budget == 0 || left_nodes > 0) {
            let mut fallback = max_n(&mut game.tree, depth, left_ms, left_nodes)?;
            if fallback.completed_depth > 0 {
                fallback.states += result.states;
                fallback.elapsed_ms += result.elapsed_ms;
                fallback.nps =
                    (fallback.states as f64 * 1000. / fallback.elapsed_ms.max(0.001)) as u64;
                return Ok(fallback);
            }
        }
        Ok(result)
    }
}

pub(super) struct Tree<E> {
    position: Position,
    evaluator: E,
    history: Vec<(Move, Undo, Visit)>,
    root: Visit,
    /// How often the game reached each position before the root.
    played: HashMap<u64, usize>,
}

#[derive(Clone, Copy)]
struct Visit {
    key: u64,
    /// Occurrences of this position before this one.
    earlier: usize,
}

impl<E: Evaluation> Tree<E> {
    pub(super) fn push_move(&mut self, mv: Move) -> bool {
        let Some(undo) = self.position.push(mv) else {
            return false;
        };
        self.evaluator.push(&self.position, mv, &undo);
        let key = self.position.repetition_key(undo.seat);
        let earlier = self.played.get(&key).copied().unwrap_or(0)
            + usize::from(self.root.key == key)
            + self.history.iter().filter(|(.., v)| v.key == key).count();
        self.history.push((mv, undo, Visit { key, earlier }));
        true
    }
    fn earlier(&self) -> usize {
        self.history.last().map_or(self.root, |&(.., v)| v).earlier
    }
    pub(super) fn outcome(&self) -> Outcome {
        self.position.outcome_after(self.earlier() + 1)
    }
    fn pop_move(&mut self) {
        let (mv, undo, _) = self.history.pop().unwrap();
        self.evaluator.pop(&self.position, mv, &undo);
        self.position.pop(mv, undo);
    }
}

impl<E: Evaluation> SearchGame for Tree<E> {
    type Move = Move;
    const SCHEMA: u8 = 3;
    const MAY_KEEP_SIDE: bool = true;

    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Move>> {
        self.position.moves(false, limit, stop)
    }
    fn must_evade_check(&self) -> bool {
        self.position.checks & seat_bit(self.position.side) != 0
    }
    fn tactical_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Move>> {
        self.position.moves(true, usize::MAX, stop)
    }
    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        if stop() {
            return None;
        }
        let mut outcome = self.outcome();
        outcome.winner = outcome.winner.map(|seat| seat / 2);
        Some(outcome)
    }
    fn side(&self) -> u8 {
        self.position.side / 2
    }
    fn evaluate(&self) -> i32 {
        // The shared search uses a read-only evaluation callback.
        self.evaluator.score(&self.position, self.position.side)
    }
    fn push(&mut self, mv: Move) {
        assert!(self.push_move(mv));
    }
    fn pop(&mut self) {
        self.pop_move();
    }
    fn key(&self) -> u64 {
        let position = self.position.key ^ mix64(u64::from(self.position.side) << 30);
        repetition_key(position, self.earlier())
    }
    fn capture_value(&self, mv: Move) -> i32 {
        self.position.capture_value(mv)
    }
    fn promotion(mv: Move) -> bool {
        mv.promotes()
    }
    fn royal_threatened(&self, side: u8) -> bool {
        self.position.checks & (3 << (side * 2)) != 0
    }
    fn history_key(&self, mv: Move) -> Option<u32> {
        Some(self.position.history_key(mv))
    }
    fn reducible(&self, mv: Move) -> bool {
        self.position.quiet(mv)
    }
}

impl Position {
    fn history_key(&self, mv: Move) -> u32 {
        let source = match mv.drop_piece() {
            Some(piece) => SQUARES as u32 + u32::from(piece),
            None => u32::from(mv.from().unwrap()),
        };
        let mover = u32::from(self.side) * (SQUARES + HAND_KINDS) as u32 + source;
        mover * SQUARES as u32 + u32::from(mv.to)
    }
    fn quiet(&self, mv: Move) -> bool {
        mv != Move::RESIGN && !mv.promotes() && self.cells[mv.to as usize] == EMPTY
    }
}

/// Singles as a two-sided game: the root seat (side 0) against the other
/// seats, who all minimize the root's score. Unlike MaxN this allows cutoffs.
struct Paranoid<E> {
    root: u8,
    tree: Tree<E>,
}

impl<E: Evaluation> SearchGame for Paranoid<E> {
    type Move = Move;
    const SCHEMA: u8 = 3;
    const MAY_KEEP_SIDE: bool = true;

    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Move>> {
        let mut moves = self.tree.position.moves(false, limit, stop)?;
        if moves.is_empty() {
            moves.push(Move::RESIGN);
        }
        Some(moves)
    }
    fn must_evade_check(&self) -> bool {
        self.tree.must_evade_check()
    }
    fn tactical_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Move>> {
        let position = &self.tree.position;
        let mut moves = position.moves(true, usize::MAX, stop)?;
        if position.side != self.root {
            // Exchanges among the other seats do not concern the root.
            moves.retain(|&mv| {
                let target = position.cells[mv.to as usize];
                target != EMPTY && color(target) == self.root
            });
        }
        Some(moves)
    }
    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        if stop() {
            return None;
        }
        let position = &self.tree.position;
        Some(if position.royals & seat_bit(self.root) == 0 {
            Outcome::win(1)
        } else {
            let mut outcome = self.tree.outcome();
            outcome.winner = outcome.winner.map(|_| 0);
            outcome
        })
    }
    fn side(&self) -> u8 {
        u8::from(self.tree.position.side != self.root)
    }
    fn evaluate(&self) -> i32 {
        let score = self
            .tree
            .evaluator
            .score(&self.tree.position, self.root)
            .clamp(-28_999, 28_999);
        if self.side() == 0 { score } else { -score }
    }
    fn push(&mut self, mv: Move) {
        assert!(self.tree.push_move(mv));
    }
    fn pop(&mut self) {
        self.tree.pop_move();
    }
    fn key(&self) -> u64 {
        // A kept table may be shared by seats of one player.
        self.tree.key() ^ mix64((1 << 40) + u64::from(self.root))
    }
    fn capture_value(&self, mv: Move) -> i32 {
        self.tree.position.capture_value(mv)
    }
    fn promotion(mv: Move) -> bool {
        mv.promotes()
    }
    fn royal_threatened(&self, side: u8) -> bool {
        let root = seat_bit(self.root);
        let seats = if side == 0 { root } else { !root };
        self.tree.position.checks & seats != 0
    }
    fn history_key(&self, mv: Move) -> Option<u32> {
        Some(self.tree.position.history_key(mv))
    }
    fn reducible(&self, mv: Move) -> bool {
        self.tree.position.quiet(mv)
    }
}

struct MaxN {
    start: Instant,
    timeout: Duration,
    budget: u64,
    nodes: u64,
    timed_out: bool,
}

impl MaxN {
    fn expired(&mut self) -> bool {
        if self.nodes >= self.budget {
            return true;
        }
        if self.nodes & 255 == 0 {
            self.timed_out = self.start.elapsed() >= self.timeout;
        }
        self.timed_out
    }

    fn visit<E: Evaluation>(
        &mut self,
        game: &mut Tree<E>,
        depth: u8,
        ply: i32,
        preferred: Option<Move>,
    ) -> Option<([i32; 4], Option<Move>)> {
        if self.expired() {
            return None;
        }
        self.nodes += 1;
        let seat = game.position.side as usize;
        if depth == 0 || game.outcome() != Outcome::ONGOING {
            return Some((scores(game, ply), None));
        }

        // MaxN propagates the selected child's entire vector. A seat chooses
        // the move that maximizes its own component, independently of turn order.
        let mut moves = Vec::new();
        game.position.for_pseudo(seat as u8, false, |mv| {
            moves.push(mv);
            false
        });
        moves.sort_by_cached_key(|&mv| {
            std::cmp::Reverse(if Some(mv) == preferred {
                100_000
            } else {
                game.position.capture_value(mv) * 10 + 500 * i32::from(mv.promotes())
            })
        });
        if E::EXPENSIVE && depth == 1 {
            return self.leaf_moves(game, moves, ply, seat);
        }
        let mut best: Option<([i32; 4], Option<Move>)> = None;
        for mv in moves {
            if !game.push_move(mv) {
                continue;
            }
            let child = self.visit(game, depth - 1, ply + 1, None);
            game.pop_move();
            let (values, _) = child?;
            if best.is_none_or(|(old, _)| values[seat] > old[seat]) {
                best = Some((values, Some(mv)));
                if values[seat] == MATE - ply - 1 {
                    break;
                }
            }
        }
        if best.is_none() {
            assert!(game.push_move(Move::RESIGN));
            let child = self.visit(game, depth - 1, ply + 1, None);
            game.pop_move();
            return child.map(|(values, _)| (values, Some(Move::RESIGN)));
        }
        best
    }
    // At the frontier, only the mover's score is needed to compare
    // siblings. Evaluate the other perspectives once on the chosen leaf.
    fn leaf_moves(
        &mut self,
        game: &mut Tree<impl Evaluation>,
        moves: Vec<Move>,
        ply: i32,
        seat: usize,
    ) -> Option<([i32; 4], Option<Move>)> {
        let mut best = None;
        let mut best_value = -MATE - 1;
        for mv in moves {
            if !game.push_move(mv) {
                continue;
            }
            if self.expired() {
                game.pop_move();
                return None;
            }
            self.nodes += 1;
            let value = score(game, ply + 1, seat, game.outcome());
            game.pop_move();
            if value > best_value {
                best = Some(mv);
                best_value = value;
                if value == MATE - ply - 1 {
                    break;
                }
            }
        }
        let mv = best.unwrap_or(Move::RESIGN);
        assert!(game.push_move(mv));
        let outcome = game.outcome();
        let values = std::array::from_fn(|index| {
            if index == seat && best.is_some() {
                best_value
            } else {
                score(game, ply + 1, index, outcome)
            }
        });
        game.pop_move();
        Some((values, Some(mv)))
    }
}

fn score(game: &Tree<impl Evaluation>, ply: i32, seat: usize, outcome: Outcome) -> i32 {
    let position = &game.position;
    if outcome == Outcome::DRAW {
        0
    } else if outcome.winner == Some(seat as u8) {
        MATE - ply
    } else if position.royals & seat_bit(seat as u8) == 0 {
        -MATE + ply
    } else {
        game.evaluator
            .score(position, seat as u8)
            .clamp(-28_999, 28_999)
    }
}

fn scores(game: &Tree<impl Evaluation>, ply: i32) -> [i32; 4] {
    let outcome = game.outcome();
    std::array::from_fn(|seat| score(game, ply, seat, outcome))
}

fn max_n(
    game: &mut Tree<impl Evaluation>,
    depth: u8,
    ms: u32,
    budget: u32,
) -> Result<SearchResult<Move>, String> {
    if !(1..=100).contains(&depth) || ms == 0 {
        return Err("depth must be 1..100 and timeoutMs must be positive".into());
    }
    let mut search = MaxN {
        start: Instant::now(),
        timeout: Duration::from_millis(u64::from(ms)),
        budget: if budget == 0 {
            u64::MAX
        } else {
            u64::from(budget)
        },
        nodes: 0,
        timed_out: false,
    };
    let outcome = game.outcome();
    let seat = game.position.side as usize;
    let mut score = scores(game, 0)[seat];
    let mut completed_depth = 0;
    let mut best_move = None;
    if outcome == Outcome::ONGOING {
        best_move = game
            .position
            .moves(false, 1, &mut || false)
            .unwrap()
            .first()
            .copied()
            .or(Some(Move::RESIGN));
        let factor = u64::from(iteration_stop_factor());
        for d in 1..=depth {
            let before = search.nodes;
            let Some((values, mv)) = search.visit(game, d, 0, best_move) else {
                break;
            };
            score = values[seat];
            best_move = mv;
            completed_depth = d;
            if score == MATE - i32::from(d)
                || (factor != 0
                    && before.saturating_add((search.nodes - before).saturating_mul(factor + 1))
                        > search.budget)
            {
                break;
            }
        }
    }
    let elapsed_ms = search.start.elapsed().as_secs_f64() * 1000.;
    Ok(SearchResult {
        schema_version: 3,
        best_move,
        completed_depth,
        timed_out: search.timed_out,
        node_limit_reached: search.nodes >= search.budget,
        elapsed_ms,
        states: search.nodes,
        nps: (search.nodes as f64 * 1000. / elapsed_ms.max(0.001)) as u64,
        score,
        outcome,
        stats: Default::default(),
    })
}
