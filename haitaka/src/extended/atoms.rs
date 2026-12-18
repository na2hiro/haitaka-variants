//! Per-square movement tables built from a rule's `PieceDef`s.
//!
//! A piece's geometric attacks are the union of its steps (fixed offsets) and
//! its rays (a direction, optionally with a distance limit). Steps become one
//! precomputed set per piece, color and square. Each distinct board direction
//! gets one table of full rays; a blocked or limited ray is cut with the full
//! ray of the cutting square. The result is the same set the square-by-square
//! walk produced, so callers can switch freely.
use super::{CaptureRoyalRule, Cell, ORTH, PieceId};
use haitaka_types::fixed_bitboard::SquareSet;
use haitaka_types::geometry::BoardGeometry;

/// A piece's ray in board orientation: a direction table and a distance limit.
#[derive(Clone, Copy, Debug)]
struct Ray {
    direction: u16,
    /// Zero means unlimited.
    limit: u16,
}

pub struct Atoms<G: BoardGeometry> {
    /// `steps[(piece * 2 + color) * SQUARES + square]`.
    steps: Vec<G::Bits>,
    /// Rays of each piece and color, indexed `piece * 2 + color`.
    rays: Vec<Vec<Ray>>,
    /// Distinct board directions.
    vectors: Vec<(isize, isize)>,
    /// Whether squares along the direction have increasing indices, so the
    /// nearest blocker is the lowest set bit.
    ascending: Vec<bool>,
    /// `full[direction * SQUARES + square]`: every square along the ray,
    /// excluding `square`, up to the board edge.
    full: Vec<G::Bits>,
    /// `R::file_limit` of each piece.
    pub file_limit: Vec<usize>,
    /// Pieces sharing each piece's wire ID, the unit of file limits.
    same_id: Vec<Vec<u16>>,
    /// Squares of each file.
    files: Vec<G::Bits>,
    #[cfg_attr(not(feature = "classical-rules"), allow(dead_code))]
    orthogonal: Vec<G::Bits>,
    #[cfg_attr(not(feature = "classical-rules"), allow(dead_code))]
    edge: G::Bits,
    #[cfg_attr(not(feature = "classical-rules"), allow(dead_code))]
    promotion_zone: [G::Bits; 2],
    /// Index of each direction's reverse.
    opposite: Vec<u16>,
    /// Whether a piece of each color has a ray in each direction.
    used: Vec<[bool; 2]>,
    /// `super::cell_key` of every piece, color and square, in `steps` order.
    cell_keys: Vec<u64>,
}

impl<G: BoardGeometry> Atoms<G> {
    pub fn build<R: CaptureRoyalRule<Geometry = G>>() -> Self {
        let squares = G::SQUARES;
        let pieces = R::PIECES.len();
        let mut steps = vec![G::Bits::EMPTY; pieces * 2 * squares];
        let mut rays = vec![Vec::new(); pieces * 2];
        let mut vectors: Vec<(isize, isize)> = Vec::new();
        for (id, def) in R::PIECES.iter().enumerate() {
            for color in 0..2usize {
                let sign = if color == 0 { 1 } else { -1 };
                let slot = id * 2 + color;
                for from in 0..squares {
                    let set = &mut steps[slot * squares + from];
                    for &(x, y) in def.steps {
                        if let Some(to) = R::step_destination(PieceId(id as u16), from, x * sign, y * sign) {
                            set.insert(to);
                        }
                    }
                }
                for &(x, y) in def.rays {
                    let vector = (x * sign, y * sign);
                    let direction = match vectors.iter().position(|&v| v == vector) {
                        Some(i) => i,
                        None => {
                            vectors.push(vector);
                            vectors.len() - 1
                        }
                    };
                    let limit = R::ray_limit(PieceId(id as u16), x, y).unwrap_or(0);
                    rays[slot].push(Ray {
                        direction: direction as u16,
                        limit: u16::try_from(limit).unwrap_or(u16::MAX),
                    });
                }
            }
        }
        let mut full = vec![G::Bits::EMPTY; vectors.len() * squares];
        for (d, &(dx, dy)) in vectors.iter().enumerate() {
            for from in 0..squares {
                let mut at = from;
                while let Some(next) = G::offset(at, dx, dy) {
                    full[d * squares + from].insert(next);
                    at = next;
                }
            }
        }
        let height = G::HEIGHT as isize;
        let ascending = vectors
            .iter()
            .map(|&(dx, dy)| dx * height + dy > 0)
            .collect();
        let file_limit = (0..pieces)
            .map(|id| R::file_limit(PieceId(id as u16)))
            .collect();
        let same_id = R::PIECES
            .iter()
            .map(|def| {
                (0..pieces as u16)
                    .filter(|&other| R::PIECES[other as usize].id == def.id)
                    .collect()
            })
            .collect();
        let files = (0..G::WIDTH)
            .map(|file| {
                let mut set = G::Bits::EMPTY;
                for rank in 0..G::HEIGHT {
                    set.insert(G::index(file, rank).unwrap());
                }
                set
            })
            .collect();
        let mut orthogonal = Vec::new();
        let mut edge = G::Bits::EMPTY;
        let mut promotion_zone = [G::Bits::EMPTY; 2];
        if R::PREPARE_EFFECT_MASKS {
            orthogonal.reserve(squares);
            for at in 0..squares {
                let mut adjacent = G::Bits::EMPTY;
                for &(dx, dy) in ORTH {
                    if let Some(next) = G::offset(at, dx, dy) {
                        adjacent.insert(next);
                    } else {
                        edge.insert(at);
                    }
                }
                orthogonal.push(adjacent);
                let (_, rank) = G::coordinates(at).unwrap();
                for (color, zone) in promotion_zone.iter_mut().enumerate() {
                    let rank = if color == 0 { rank } else { G::HEIGHT - 1 - rank };
                    if rank < R::PROMOTION_RANKS {
                        zone.insert(at);
                    }
                }
            }
        }
        // Every ray occurs for both colors, reversed, so reverses exist.
        let opposite = vectors
            .iter()
            .map(|&(dx, dy)| vectors.iter().position(|&v| v == (-dx, -dy)).unwrap() as u16)
            .collect();
        let mut used = vec![[false; 2]; vectors.len()];
        for (slot, list) in rays.iter().enumerate() {
            for ray in list {
                used[ray.direction as usize][slot % 2] = true;
            }
        }
        let mut cell_keys = vec![0; pieces * 2 * squares];
        for piece in 0..pieces {
            for color in 0..2u8 {
                let slot = piece * 2 + color as usize;
                for square in 0..squares {
                    cell_keys[slot * squares + square] = super::cell_key(
                        square,
                        Some(Cell {
                            piece: PieceId(piece as u16),
                            color,
                        }),
                    );
                }
            }
        }
        Self {
            opposite,
            used,
            cell_keys,
            steps,
            rays,
            vectors,
            ascending,
            full,
            file_limit,
            same_id,
            files,
            orthogonal,
            edge,
            promotion_zone,
        }
    }

    #[cfg(feature = "classical-rules")]
    pub(super) fn orthogonal(&self, at: usize) -> G::Bits {
        self.orthogonal[at]
    }

    #[cfg(feature = "classical-rules")]
    pub(super) fn edge(&self) -> G::Bits {
        self.edge
    }

    #[cfg(feature = "classical-rules")]
    pub(super) fn promotion_zone(&self, color: u8) -> G::Bits {
        self.promotion_zone[color as usize]
    }

    #[cfg(feature = "classical-rules")]
    pub(super) fn file_mask(&self, file: usize) -> G::Bits {
        self.files[file]
    }

    /// `super::cell_key`, looked up.
    #[inline]
    pub(super) fn cell_key(&self, square: usize, cell: Option<Cell>) -> u64 {
        cell.map_or(0, |c| {
            self.cell_keys[Self::slot(c.piece, c.color) * G::SQUARES + square]
        })
    }

    #[inline]
    fn slot(piece: PieceId, color: u8) -> usize {
        piece.0 as usize * 2 + color as usize
    }

    /// Squares the ray reaches from `from`, including the first blocker.
    #[inline]
    fn slide(&self, ray: Ray, from: usize, occupied: G::Bits) -> G::Bits {
        let squares = G::SQUARES;
        let d = ray.direction as usize;
        let table = &self.full[d * squares..(d + 1) * squares];
        let mut reach = table[from];
        if ray.limit != 0 {
            let (dx, dy) = self.vectors[d];
            let limit = ray.limit as isize;
            if let Some(cut) = G::offset(from, dx * limit, dy * limit) {
                reach = reach.intersection(table[cut].complement());
            }
        }
        let blockers = reach.intersection(occupied);
        let nearest = if self.ascending[d] {
            blockers.first()
        } else {
            blockers.last()
        };
        match nearest {
            Some(at) => reach.intersection(table[at].complement()),
            None => reach,
        }
    }

    /// Every square `piece` of `color` on `from` reaches, friendly or not.
    #[inline]
    pub fn attacks(&self, piece: PieceId, color: u8, from: usize, occupied: G::Bits) -> G::Bits {
        let slot = Self::slot(piece, color);
        let mut set = self.steps[slot * G::SQUARES + from];
        for &ray in &self.rays[slot] {
            set = set.union(self.slide(ray, from, occupied));
        }
        set
    }

    /// `color`'s pieces on `file` with the wire ID of `piece`.
    pub fn file_count(&self, kinds: &[G::Bits], piece: PieceId, color: u8, file: usize) -> usize {
        let mask = self.files[file];
        self.same_id[piece.0 as usize]
            .iter()
            .map(|&p| {
                kinds[p as usize * 2 + color as usize]
                    .intersection(mask)
                    .count() as usize
            })
            .sum()
    }

    /// Enemy pieces whose geometric attacks reach `to`, a square of `color`.
    /// A step or ray of a piece reaches `to` from `s` exactly when the same
    /// piece of `color` would reach `s` from `to`, so look up from `to`.
    pub fn attackers(&self, kinds: &[G::Bits], color: u8, to: usize, occupied: G::Bits) -> G::Bits {
        let enemy = (color ^ 1) as usize;
        let mut found = G::Bits::EMPTY;
        for piece in 0..kinds.len() / 2 {
            let enemies = kinds[piece * 2 + enemy];
            if enemies == G::Bits::EMPTY {
                continue;
            }
            let reach = self.attacks(PieceId(piece as u16), color, to, occupied);
            found = found.union(enemies.intersection(reach));
        }
        found
    }

    /// Boolean royal attack test for rules with fixed steps, unlimited rays,
    /// and no capture restrictions in check detection. Probe each ray's
    /// closest blocker once, even where several species share that ray.
    #[cfg(feature = "classical-rules")]
    pub(super) fn any_unrestricted_attacker(
        &self,
        kinds: &[G::Bits],
        cells: &[Option<Cell>],
        color: u8,
        to: usize,
        occupied: G::Bits,
    ) -> bool {
        let enemy = color ^ 1;
        let squares = G::SQUARES;
        for (piece, pair) in kinds.chunks_exact(2).enumerate() {
            let reverse = (piece * 2 + color as usize) * squares + to;
            if self.steps[reverse].intersection(pair[enemy as usize]) != G::Bits::EMPTY {
                return true;
            }
        }
        for (direction, &reverse) in self.opposite.iter().enumerate() {
            if !self.used[reverse as usize][enemy as usize] {
                continue;
            }
            let blockers = self.full[direction * squares + to].intersection(occupied);
            let closest = if self.ascending[direction] {
                blockers.first()
            } else {
                blockers.last()
            };
            if let Some(at) = closest {
                let c = cells[at].unwrap();
                if c.color == enemy
                    && self.rays[Self::slot(c.piece, enemy)]
                        .iter()
                        .any(|ray| ray.direction == reverse)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Non-royal `own` pieces that alone stand on an enemy ray before one of
    /// the own `royals`. `piece_at` names the piece on an enemy square.
    pub fn pin_candidates(
        &self,
        enemies: G::Bits,
        own: G::Bits,
        royals: G::Bits,
        piece_at: impl Fn(usize) -> PieceId,
        enemy_color: u8,
    ) -> G::Bits {
        // Look outward from each royal against every enemy ray direction:
        // an own non-royal, then an enemy slider with that ray in reach.
        let occupied = enemies.union(own);
        let squares = G::SQUARES;
        let mut pins = G::Bits::EMPTY;
        let mut kings = royals;
        while let Some(king) = kings.first() {
            kings = kings.without(king);
            for d in 0..self.vectors.len() {
                if !self.used[d][enemy_color as usize] {
                    continue;
                }
                let back = self.opposite[d] as usize;
                let toward = |from: usize| {
                    let set = self.full[back * squares + from].intersection(occupied);
                    if self.ascending[back] {
                        set.first()
                    } else {
                        set.last()
                    }
                };
                let Some(first) = toward(king) else { continue };
                if !own.contains(first) || royals.contains(first) {
                    continue;
                }
                let Some(attacker) = toward(first) else {
                    continue;
                };
                if !enemies.contains(attacker) {
                    continue;
                }
                let (dx, dy) = self.vectors[d];
                let (ax, ay) = G::coordinates(attacker).unwrap();
                let (kx, ky) = G::coordinates(king).unwrap();
                let distance = if dx != 0 {
                    (kx as isize - ax as isize) / dx
                } else {
                    (ky as isize - ay as isize) / dy
                } as usize;
                let slot = Self::slot(piece_at(attacker), enemy_color);
                if self.rays[slot].iter().any(|ray| {
                    ray.direction as usize == d
                        && (ray.limit == 0 || distance <= ray.limit as usize)
                }) {
                    pins.insert(first);
                }
            }
        }
        pins
    }
}
