//! What a player can believe about the hidden part of the board: a particle
//! filter over complete positions. Every particle is a position that explains
//! the whole game so far. When the opponent moves, each particle plays one of
//! the moves the observation allows, drawn from the move model, and is weighed
//! by how likely the model found such moves altogether. That way a particle in
//! which a free piece was left untaken loses weight.
use super::super::compact::{ALL, Board, HAND_KINDS, KING, SQUARES, Step, Tables, tables};
use super::board::{Bits, Scored, View};
use super::policy::Policy;

/// Weights of a uniformly random move in the move model. Particles differ in
/// it as they do in style, so the filter learns how predictable the opponent is.
const NOISES: [f32; 2] = [0.02, 0.2];

/// SplitMix64: small, seedable and the same on every target.
#[derive(Clone)]
pub(super) struct Random(pub u64);
impl Random {
    #[inline]
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        super::super::mix64(self.0)
    }
    /// In `[0, 1)`.
    #[inline]
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    #[inline]
    pub fn below(&mut self, n: usize) -> usize {
        ((u128::from(self.next()) * n as u128) >> 64) as usize
    }
}

#[derive(Clone)]
struct Particle {
    board: Board,
    weight: f32,
    opponent: Opponent,
}

/// What kind of player a particle takes the opponent for.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Opponent {
    /// Of those the move model imitates.
    pub style: u8,
    noise: u8,
}

/// A position held possible.
#[derive(Clone)]
pub(super) struct Sample {
    pub board: Board,
    pub opponent: Opponent,
}

#[derive(Clone)]
pub struct Belief {
    /// The last view, which every particle matches.
    view: View,
    particles: Vec<Particle>,
    capacity: usize,
    /// Pieces of each kind in the game, the kings last.
    inventory: [u8; HAND_KINDS + 1],
    random: Random,
    /// Particles rebuilt because nothing explained an observation.
    pub repaired: u64,
    /// Whether the particles have their kinds of opponent yet.
    assigned: bool,
    moves: Vec<Scored>,
    odds: Vec<f32>,
}

impl Belief {
    /// Start from a position known to both players.
    pub(super) fn new(start: &Board, side: u8, capacity: usize, seed: u64) -> Self {
        let particle = Particle {
            board: start.clone(),
            weight: 1.,
            opponent: Opponent::default(),
        };
        let mut inventory = [0; HAND_KINDS + 1];
        for &cell in start.cells.iter().filter(|&&cell| cell != 0) {
            inventory[Board::base(usize::from(cell) - 1)] += 1;
        }
        for hand in start.hands {
            for (total, count) in inventory.iter_mut().zip(hand) {
                *total += count;
            }
        }
        Self {
            inventory,
            view: start.view(tables(), usize::from(side)),
            particles: vec![particle; capacity.max(1)],
            capacity: capacity.max(1),
            random: Random(seed),
            repaired: 0,
            assigned: false,
            moves: Vec::new(),
            odds: Vec::new(),
        }
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// The viewer played `step` and now sees `view`.
    pub(super) fn own_move(&mut self, step: Step, view: &View) {
        let t = tables();
        for particle in &mut self.particles {
            particle.board.make(t, step);
            if !particle.board.looks_like(view) {
                particle.weight = 0.;
            }
        }
        self.settle(t, view);
    }

    /// The opponent moved unseen, and the viewer now sees `view`.
    pub(super) fn enemy_move(&mut self, view: &View, policy: &Policy) {
        let t = tables();
        let seen = self.view.seen;
        let unchanged =
            view.seen == seen && view.cells == self.view.cells && view.hand == self.view.hand;
        let (mut moves, mut odds) = (
            std::mem::take(&mut self.moves),
            std::mem::take(&mut self.odds),
        );
        if !std::mem::replace(&mut self.assigned, true) {
            for (i, particle) in self.particles.iter_mut().enumerate() {
                particle.opponent = Opponent {
                    style: (i % policy.styles()) as u8,
                    noise: (i / policy.styles() % NOISES.len()) as u8,
                };
            }
        }
        for particle in &mut self.particles {
            let board = &mut particle.board;
            moves.clear();
            board.all_moves(t, &mut moves);
            if moves.is_empty() {
                particle.weight = 0.;
                continue;
            }
            let sum = policy.weigh(t, board, &moves, particle.opponent.style, &mut odds);
            let noise = NOISES[usize::from(particle.opponent.noise)];
            let (scale, floor) = ((1. - noise) / sum, noise / moves.len() as f32);
            // A move among unseen squares changes nothing the viewer sees:
            // lines of sight end inside the sight.
            let mut explained = 0.;
            for (&(_, step), p) in moves.iter().zip(odds.iter_mut()) {
                let touches = seen >> step.to & 1 != 0
                    || usize::from(step.from) < SQUARES && seen >> step.from & 1 != 0;
                let matches = touches != unchanged
                    && (unchanged || {
                        let (old, key) = (board.source(step), board.key);
                        let captured = board.make(t, step);
                        let same = board.looks_like(view);
                        board.unmake(step, captured, old, key);
                        same
                    });
                *p = if matches { *p * scale + floor } else { 0. };
                explained += *p;
            }
            if explained == 0. {
                particle.weight = 0.;
                continue;
            }
            particle.weight *= explained;
            let mut left = self.random.unit() * explained;
            let mut choice = 0;
            for (i, &p) in odds.iter().enumerate() {
                if p > 0. {
                    choice = i;
                    left -= p;
                    if left <= 0. {
                        break;
                    }
                }
            }
            board.make(t, moves[choice].1);
        }
        (self.moves, self.odds) = (moves, odds);
        self.settle(t, view);
    }

    /// Accept `view`: rebuild what no longer matches and even out the weights.
    fn settle(&mut self, t: &Tables, view: &View) {
        self.view = *view;
        let sum: f32 = self.particles.iter().map(|p| p.weight).sum();
        let squares: f32 = self.particles.iter().map(|p| p.weight * p.weight).sum();
        let effective = if squares > 0. {
            sum * sum / squares
        } else {
            0.
        };
        let wanted = (self.capacity / 8).max(1) as f32;
        if effective >= wanted {
            if effective < self.capacity as f32 / 2. {
                self.resample(self.capacity);
            } else {
                self.particles.retain(|p| p.weight > 0.);
                self.normalize();
            }
            return;
        }
        // Too few explanations: bend other particles until they match.
        let sources = self.particles.clone();
        let rebuilt = if sum > 0. {
            self.resample(self.capacity / 2);
            self.capacity - self.particles.len()
        } else {
            self.particles.clear();
            self.capacity
        };
        for _ in 0..rebuilt {
            let source = &sources[self.random.below(sources.len())];
            let board = repair(t, &source.board, view, &self.inventory, &mut self.random);
            debug_assert!(board.looks_like(view));
            self.particles.push(Particle {
                board,
                weight: 1.,
                opponent: source.opponent,
            });
        }
        self.repaired += rebuilt as u64;
        self.normalize();
    }

    fn normalize(&mut self) {
        let sum: f32 = self.particles.iter().map(|p| p.weight).sum();
        for particle in &mut self.particles {
            particle.weight /= sum;
        }
    }

    /// Draw `count` equally weighted particles in place.
    fn resample(&mut self, count: usize) {
        let mut random = self.random.clone();
        let drawn = self.draw(count, &mut random);
        self.random = random;
        self.particles = drawn
            .into_iter()
            .map(|i| Particle {
                weight: 1.,
                ..self.particles[i].clone()
            })
            .collect();
        self.normalize();
    }

    /// Indices of `count` particles in proportion to their weights.
    fn draw(&self, count: usize, random: &mut Random) -> Vec<usize> {
        let sum: f64 = self.particles.iter().map(|p| f64::from(p.weight)).sum();
        let step = sum / count as f64;
        let mut at = f64::from(random.unit()) * step;
        let (mut out, mut total) = (Vec::with_capacity(count), 0.);
        for (i, particle) in self.particles.iter().enumerate() {
            total += f64::from(particle.weight);
            while at < total && out.len() < count {
                out.push(i);
                at += step;
            }
        }
        let last = self.particles.iter().rposition(|p| p.weight > 0.);
        out.resize(count, last.unwrap_or(0));
        out
    }

    /// `count` positions in random order. Looking at them does not change what
    /// is believed later, so a game can be replayed without its searches.
    pub(super) fn sample(&self, count: usize) -> Vec<Sample> {
        let mut random = self.random.clone();
        let mut out: Vec<_> = self
            .draw(count, &mut random)
            .into_iter()
            .map(|i| Sample {
                board: self.particles[i].board.clone(),
                opponent: self.particles[i].opponent,
            })
            .collect();
        for i in (1..out.len()).rev() {
            out.swap(i, random.below(i + 1));
        }
        out
    }

    /// The believed probability that `cell` (piece code plus one) is on `at`.
    pub fn probability(&self, at: usize, cell: u8) -> f32 {
        self.particles
            .iter()
            .filter(|p| p.board.cells[at] == cell)
            .map(|p| p.weight)
            .sum()
    }
}

/// `source` changed as little as possible to look like `view`. The opponent
/// owns every piece the viewer does not, so only their places are in doubt.
fn repair(
    t: &Tables,
    source: &Board,
    view: &View,
    inventory: &[u8; HAND_KINDS + 1],
    random: &mut Random,
) -> Board {
    let me = usize::from(view.side);
    let foe = me ^ 1;
    let is_foe = |cell: u8| cell != 0 && usize::from(cell - 1) & 1 == foe;
    let kind_of = |cell: u8| Board::base(usize::from(cell) - 1);
    let mut cells = view.cells;
    let mut displaced = Vec::new();
    let mut appeared = Vec::new();
    let mut hands = [[0; HAND_KINDS]; 2];
    hands[me] = view.hand;
    hands[foe] = source.hands[foe];
    for (at, (cell, &old)) in cells.iter_mut().zip(&source.cells).enumerate() {
        if view.seen >> at & 1 == 0 {
            if is_foe(old) {
                *cell = old;
            }
        } else if old != *cell {
            if is_foe(old) {
                displaced.push((old, at));
            }
            if is_foe(*cell) {
                appeared.push((kind_of(*cell), at));
            }
        }
    }
    let distance = |a: usize, b: usize| (a / 9).abs_diff(b / 9).max((a % 9).abs_diff(b % 9));
    for kind in 0..=HAND_KINDS {
        let on_board = |cells: &[u8; SQUARES], color: usize| {
            cells
                .iter()
                .filter(|&&c| c != 0 && usize::from(c - 1) & 1 == color && kind_of(c) == kind)
                .count()
        };
        let mine = on_board(&cells, me) + view.hand.get(kind).map_or(0, |&n| usize::from(n));
        let total = usize::from(inventory[kind]).saturating_sub(mine);
        let in_hand =
            |hands: &[[u8; HAND_KINDS]; 2]| hands[foe].get(kind).map_or(0, |&n| usize::from(n));
        // Pieces that showed up elsewhere leave where they were thought to be.
        while on_board(&cells, foe) + in_hand(&hands) > total {
            let near = |at: usize| {
                appeared
                    .iter()
                    .filter(|a| a.0 == kind)
                    .map(|a| distance(a.1, at))
                    .min()
                    .unwrap_or(0)
            };
            let hidden = (0..SQUARES)
                .filter(|&at| {
                    view.seen >> at & 1 == 0 && is_foe(cells[at]) && kind_of(cells[at]) == kind
                })
                .min_by_key(|&at| (near(at), random.next()));
            match hidden {
                Some(at) if in_hand(&hands) == 0 || near(at) <= 2 => cells[at] = 0,
                _ if in_hand(&hands) > 0 => hands[foe][kind] -= 1,
                _ => break,
            }
        }
        // Pieces that are not where they were thought to be went somewhere.
        while on_board(&cells, foe) + in_hand(&hands) < total {
            let known = displaced
                .iter()
                .position(|&(cell, _)| kind_of(cell) == kind);
            let (cell, from) = match known {
                Some(i) => {
                    let (cell, at) = displaced.swap_remove(i);
                    (cell, Some(at))
                }
                None => ((kind * 2 + foe) as u8 + 1, None),
            };
            let code = usize::from(cell) - 1;
            let mut free = ALL & !view.seen & !t.dead[code];
            for (at, &other) in cells.iter().enumerate() {
                if other != 0 {
                    free &= !(1 << at);
                    if kind == 0 && code >> 1 == 0 && other == cell {
                        free &= !(0x1ff << (at / 9 * 9));
                    }
                }
            }
            let mut near = free;
            if let Some(from) = from {
                let reach = t.attacks(code, from, 0) & free;
                near = if reach != 0 {
                    reach
                } else {
                    Bits(free)
                        .filter(|&at| distance(at, from) <= 2)
                        .fold(0, |bits, at| bits | 1 << at)
                };
            }
            let choices = if near != 0 { near } else { free };
            let to_hand = kind != KING && (from.is_none() || choices == 0);
            if to_hand {
                hands[foe][kind] += 1;
                continue;
            }
            let Some(at) = Bits(choices).nth(random.below(choices.count_ones().max(1) as usize))
            else {
                break;
            };
            cells[at] = cell;
        }
    }
    Board::from_parts(&cells, hands, view.side_to_move)
}
