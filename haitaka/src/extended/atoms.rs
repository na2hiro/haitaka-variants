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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    Flat,
    Cylinder,
    Reflect,
    Donut,
    Diamond,
}

/// A monotone part of an ordered ray. Wraps and bounces split the ray
/// wherever index order changes.
struct RaySegment<B> {
    mask: B,
    ascending: bool,
}

struct TopologyTables<B> {
    diamond: bool,
    /// Index by the same slot and source square as the ordinary step table.
    rays: Vec<Vec<Box<[RaySegment<B>]>>>,
    lower: Vec<B>,
    upper: Vec<B>,
    jumps: Vec<Vec<(u8, u8)>>,
    reverse_steps: Vec<B>,
    /// Possible ray and jump sources per piece, color and target, before occupancy tests.
    reverse_paths: Vec<B>,
}

impl Topology {
    fn step<G: BoardGeometry>(self, from: usize, dx: &mut isize, dy: &mut isize) -> Option<usize> {
        let (x, y) = G::coordinates(from).unwrap();
        let (mut x, mut y) = (x as isize + *dx, y as isize + *dy);
        let (w, h) = (G::WIDTH as isize, G::HEIGHT as isize);
        match self {
            Self::Cylinder => x = x.rem_euclid(w),
            Self::Donut => {
                x = x.rem_euclid(w);
                y = y.rem_euclid(h);
            }
            Self::Reflect => {
                let reflect = |n: &mut isize, delta: &mut isize, size| {
                    if *n < 0 {
                        *n = -*n;
                        *delta = -*delta;
                    } else if *n >= size {
                        *n = 2 * (size - 1) - *n;
                        *delta = -*delta;
                    }
                };
                reflect(&mut x, dx, w);
                reflect(&mut y, dy, h);
            }
            Self::Flat | Self::Diamond => {}
        }
        G::index(x as usize, y as usize)
    }
}

/// A piece's ray in board orientation: a direction table and a distance limit.
#[derive(Clone, Copy, Debug)]
struct Ray {
    direction: u16,
    /// Zero means unlimited.
    limit: u16,
}

/// Orthogonal rays first, then diagonals. Opposite directions are paired.
#[cfg_attr(not(feature = "classical-rules"), allow(dead_code))]
pub(super) struct SandwichRays<B>(Vec<[B; 8]>);

impl<B: SquareSet> SandwichRays<B> {
    fn build<G: BoardGeometry<Bits = B>>() -> Self {
        const DIRECTIONS: [(isize, isize); 8] = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
        ];
        Self(
            (0..G::SQUARES)
                .map(|from| {
                    std::array::from_fn(|direction| {
                        let (dx, dy) = DIRECTIONS[direction];
                        let mut ray = B::EMPTY;
                        let mut at = from;
                        while let Some(next) = G::offset(at, dx, dy) {
                            ray.insert(next);
                            at = next;
                        }
                        ray
                    })
                })
                .collect(),
        )
    }

    #[cfg(feature = "classical-rules")]
    fn closest(bits: B, direction: usize) -> Option<usize> {
        if direction % 2 == 0 {
            bits.first()
        } else {
            bits.last()
        }
    }

    /// Enemies between the landing square and a friend (or, optionally, the edge).
    #[cfg(feature = "classical-rules")]
    pub(super) fn bracket(
        &self,
        to: usize,
        direction: usize,
        friends: B,
        enemies: B,
        edge: bool,
    ) -> B {
        let ray = self.0[to][direction];
        match Self::closest(ray.intersection(enemies.complement()), direction) {
            Some(at) if friends.contains(at) => ray.intersection(self.0[at][direction ^ 1]),
            None if edge => ray,
            _ => B::EMPTY,
        }
    }

    /// An enemy adjacent to the landing square or behind an uninterrupted run of friends.
    #[cfg(feature = "classical-rules")]
    pub(super) fn balance_end(
        &self,
        to: usize,
        direction: usize,
        friends: B,
        enemies: B,
    ) -> Option<usize> {
        Self::closest(
            self.0[to][direction].intersection(friends.complement()),
            direction,
        )
        .filter(|&at| enemies.contains(at))
    }
}

pub struct Atoms<G: BoardGeometry> {
    /// `steps[(piece * 2 + color) * SQUARES + square]`.
    steps: Vec<G::Bits>,
    /// The same with the rays of an empty board; only for flat lion rules.
    open: Vec<G::Bits>,
    /// `open_sources[color * SQUARES + to]`: every square from which some
    /// piece of `color` reaches `to` on an empty board. Kept with `open`.
    open_sources: Vec<G::Bits>,
    /// Reverse step masks, unioned across kinds, indexed by defender color.
    #[cfg_attr(not(feature = "classical-rules"), allow(dead_code))]
    step_sources: Vec<G::Bits>,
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
    topology: Option<Box<TopologyTables<G::Bits>>>,
    #[cfg_attr(not(feature = "classical-rules"), allow(dead_code))]
    sandwich_rays: Option<SandwichRays<G::Bits>>,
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
                        if let Some(to) =
                            R::step_destination(PieceId(id as u16), from, x * sign, y * sign)
                        {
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
            }
        }
        for at in 0..squares {
            let (_, rank) = G::coordinates(at).unwrap();
            for (color, zone) in promotion_zone.iter_mut().enumerate() {
                let rank = if color == 0 {
                    rank
                } else {
                    G::HEIGHT - 1 - rank
                };
                if rank < R::PROMOTION_RANKS {
                    zone.insert(at);
                }
            }
        }
        let file_count = G::WIDTH + if R::DIAGONAL_FILES { G::HEIGHT - 1 } else { 0 };
        let mut files = vec![G::Bits::EMPTY; file_count];
        for square in 0..squares {
            files[R::file_index(square)].insert(square);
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
        let topology = (R::TOPOLOGY != Topology::Flat)
            .then(|| Box::new(Self::build_topology::<R>(&mut steps)));
        let mut step_sources = Vec::new();
        if R::PREPARE_STEP_SOURCES {
            step_sources.resize(2 * squares, G::Bits::EMPTY);
            for (slot, masks) in steps.chunks_exact(squares).enumerate() {
                let color = slot % 2;
                for (to, &mask) in masks.iter().enumerate() {
                    let union = &mut step_sources[color * squares + to];
                    *union = union.union(mask);
                }
            }
        }
        let mut open = Vec::new();
        if R::OPEN_REACH {
            open.clone_from(&steps);
            for (i, set) in open.iter_mut().enumerate() {
                for ray in &rays[i / squares] {
                    let mut at = i % squares;
                    let (dx, dy) = vectors[ray.direction as usize];
                    let mut left = if ray.limit == 0 {
                        usize::MAX
                    } else {
                        ray.limit as usize
                    };
                    while left > 0
                        && let Some(next) = G::offset(at, dx, dy)
                    {
                        set.insert(next);
                        at = next;
                        left -= 1;
                    }
                }
            }
        }
        let mut open_sources = Vec::new();
        if R::OPEN_REACH {
            open_sources.resize(2 * squares, G::Bits::EMPTY);
            for (i, &set) in open.iter().enumerate() {
                let mut set = set;
                while let Some(to) = set.pop_first() {
                    open_sources[i / squares % 2 * squares + to].insert(i % squares);
                }
            }
        }
        Self {
            open,
            open_sources,
            topology,
            step_sources,
            sandwich_rays: R::PREPARE_SANDWICH_RAYS.then(SandwichRays::build::<G>),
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
    pub(super) fn sandwich_rays(&self) -> &SandwichRays<G::Bits> {
        self.sandwich_rays.as_ref().unwrap()
    }

    fn build_topology<R: CaptureRoyalRule<Geometry = G>>(
        steps: &mut [G::Bits],
    ) -> TopologyTables<G::Bits> {
        // These topologies use small rectangular boards and standard shogi rays.
        assert!(G::SQUARES <= 256);
        let topology = R::TOPOLOGY;
        let mut rays = Vec::with_capacity(steps.len());
        let mut jumps = Vec::with_capacity(steps.len());
        let mut reverse_steps = vec![G::Bits::EMPTY; steps.len()];
        let mut reverse_paths = vec![G::Bits::EMPTY; steps.len()];
        for (id, def) in R::PIECES.iter().enumerate() {
            for color in 0..2u8 {
                let sign = if color == 0 { 1 } else { -1 };
                let base = Self::slot(PieceId(id as u16), color) * G::SQUARES;
                for from in 0..G::SQUARES {
                    let slot = base + from;
                    let mut possible = G::Bits::EMPTY;
                    let mut fixed = G::Bits::EMPTY;
                    let mut paths = Vec::new();
                    let mut hops = Vec::new();
                    for (&(dx, dy), is_ray) in def
                        .steps
                        .iter()
                        .map(|v| (v, false))
                        .chain(def.rays.iter().map(|v| (v, true)))
                    {
                        let (mut dx, mut dy) = (dx * sign, dy * sign);
                        let Some(first) = topology.step::<G>(from, &mut dx, &mut dy) else {
                            continue;
                        };
                        if first == from {
                            continue;
                        }
                        if topology == Topology::Diamond
                            && let Some(second) = G::offset(first, dx, dy)
                        {
                            hops.push((first as u8, second as u8));
                            possible.insert(second);
                        }
                        if is_ray && topology != Topology::Diamond {
                            let mut squares = vec![first];
                            let mut mask = G::Bits::EMPTY.with(first);
                            let mut at = first;
                            while let Some(next) = topology.step::<G>(at, &mut dx, &mut dy) {
                                if next == from {
                                    break;
                                }
                                if !mask.contains(next) {
                                    squares.push(next);
                                    mask.insert(next);
                                }
                                at = next;
                            }
                            possible = possible.union(mask);
                            paths.push(Self::ray_segments(&squares));
                        } else if !is_ray {
                            fixed.insert(first);
                            reverse_steps[base + first].insert(from);
                        } else {
                            let mut at = first;
                            possible.insert(at);
                            while let Some(next) = G::offset(at, dx, dy) {
                                possible.insert(next);
                                at = next;
                            }
                        }
                    }
                    steps[slot] = fixed;
                    while let Some(to) = possible.pop_first() {
                        reverse_paths[base + to].insert(from);
                    }
                    rays.push(paths);
                    jumps.push(hops);
                }
            }
        }
        let mut lower = Vec::with_capacity(G::SQUARES);
        let mut upper = Vec::with_capacity(G::SQUARES);
        let mut mask = G::Bits::EMPTY;
        for i in 0..G::SQUARES {
            upper.push(mask.complement());
            mask.insert(i);
            lower.push(mask);
        }
        TopologyTables {
            lower,
            upper,
            diamond: topology == Topology::Diamond,
            rays,
            jumps,
            reverse_steps,
            reverse_paths,
        }
    }

    fn ray_segments(squares: &[usize]) -> Box<[RaySegment<G::Bits>]> {
        let mut segments = Vec::new();
        let mut rest = squares;
        while let Some((&first, tail)) = rest.split_first() {
            let ascending = tail.first().is_none_or(|&next| first < next);
            let mut mask = G::Bits::EMPTY.with(first);
            let mut previous = first;
            rest = tail;
            while let Some((&next, remaining)) = rest.split_first() {
                if (previous < next) != ascending {
                    break;
                }
                previous = next;
                mask.insert(next);
                rest = remaining;
            }
            segments.push(RaySegment { mask, ascending });
        }
        segments.into_boxed_slice()
    }

    /// Movement with edge wrapping, reflection or a first-square hurdle.
    pub(super) fn topology_attacks(
        &self,
        piece: PieceId,
        color: u8,
        from: usize,
        occupied: G::Bits,
    ) -> G::Bits {
        let tables = self.topology.as_ref().unwrap();
        let slot = Self::slot(piece, color) * G::SQUARES + from;
        let mut targets = self.steps[slot];
        if tables.diamond {
            for &ray in &self.rays[Self::slot(piece, color)] {
                targets = targets.union(self.slide(ray, from, occupied));
            }
        }
        for ray in &tables.rays[slot] {
            for segment in ray.iter() {
                let blockers = segment.mask.intersection(occupied);
                if blockers == G::Bits::EMPTY {
                    targets = targets.union(segment.mask);
                } else {
                    let prefix = if segment.ascending {
                        tables.lower[blockers.first().unwrap()]
                    } else {
                        tables.upper[blockers.last().unwrap()]
                    };
                    targets = targets.union(segment.mask.intersection(prefix));
                    break;
                }
            }
        }
        for &(first, second) in &tables.jumps[slot] {
            if occupied.contains(first as usize) {
                targets.insert(second as usize);
            }
        }
        targets
    }

    /// The target is a royal, so it is itself a blocker on every ray.
    pub(super) fn topology_attacked(
        &self,
        kinds: &[G::Bits],
        enemy: u8,
        to: usize,
        occupied: G::Bits,
    ) -> bool {
        let tables = self.topology.as_ref().unwrap();
        for slot in (enemy as usize..kinds.len()).step_by(2) {
            let enemies = kinds[slot];
            if enemies == G::Bits::EMPTY {
                continue;
            }
            let base = slot * G::SQUARES;
            if enemies.intersection(tables.reverse_steps[base + to]) != G::Bits::EMPTY {
                return true;
            }
            let mut sources = enemies.intersection(tables.reverse_paths[base + to]);
            while let Some(from) = sources.pop_first() {
                let index = base + from;
                if tables.diamond {
                    if tables.jumps[index].iter().any(|&(first, second)| {
                        second as usize == to && occupied.contains(first as usize)
                    }) || self.rays[slot]
                        .iter()
                        .any(|&ray| self.slide(ray, from, occupied).contains(to))
                    {
                        return true;
                    }
                } else {
                    for ray in &tables.rays[index] {
                        for segment in ray.iter() {
                            let blockers = segment.mask.intersection(occupied);
                            if blockers == G::Bits::EMPTY {
                                continue;
                            }
                            let first = if segment.ascending {
                                blockers.first()
                            } else {
                                blockers.last()
                            };
                            if first == Some(to) {
                                return true;
                            }
                            break;
                        }
                    }
                }
            }
        }
        false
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

    #[cfg(feature = "checker-shogi")]
    #[inline]
    pub(super) fn native_steps(&self, piece: PieceId, color: u8, from: usize) -> G::Bits {
        self.steps[Self::slot(piece, color) * G::SQUARES + from]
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

    /// Squares from which a piece of `color` may reach one of `targets`,
    /// blocked or not.
    pub fn sources(&self, color: u8, mut targets: G::Bits) -> G::Bits {
        let mut found = G::Bits::EMPTY;
        while let Some(to) = targets.pop_first() {
            found = found.union(self.open_sources[color as usize * G::SQUARES + to]);
        }
        found
    }

    /// `attacks` restricted to `allowed`. With `open`, a piece or ray that
    /// cannot reach `allowed` on an empty board is skipped.
    #[inline]
    pub fn attacks_within(
        &self,
        piece: PieceId,
        color: u8,
        from: usize,
        occupied: G::Bits,
        allowed: G::Bits,
    ) -> G::Bits {
        let slot = Self::slot(piece, color);
        let index = slot * G::SQUARES + from;
        if let Some(open) = self.open.get(index)
            && open.intersection(allowed) == G::Bits::EMPTY
        {
            return G::Bits::EMPTY;
        }
        let mut set = self.steps[index].intersection(allowed);
        for &ray in &self.rays[slot] {
            let line = self.full[ray.direction as usize * G::SQUARES + from];
            if line.intersection(allowed) != G::Bits::EMPTY {
                set = set.union(self.slide(ray, from, occupied).intersection(allowed));
            }
        }
        set
    }

    /// Cannon rays share the ordinary first-blocker lookup. The first
    /// blocker is the screen, and the second is the only possible capture.
    pub(super) fn cannon_targets(
        &self,
        piece: PieceId,
        color: u8,
        from: usize,
        occupied: G::Bits,
        quiet_before: bool,
        quiet_after: bool,
    ) -> G::Bits {
        let slot = Self::slot(piece, color);
        let mut targets = self.steps[slot * G::SQUARES + from].intersection(occupied.complement());
        for &ray in &self.rays[slot] {
            let before = self.slide(ray, from, occupied);
            if quiet_before {
                targets = targets.union(before.intersection(occupied.complement()));
            }
            if let Some(screen) = before.intersection(occupied).first() {
                let after = self.slide(ray, screen, occupied);
                targets = targets.union(if quiet_after {
                    after
                } else {
                    after.intersection(occupied)
                });
            }
        }
        for &(dx, dy) in &self.vectors {
            let Some(screen) = G::offset(from, dx, dy) else {
                continue;
            };
            if occupied.contains(screen)
                && self.steps[slot * G::SQUARES + from].contains(screen)
                && let Some(to) = G::offset(screen, dx, dy)
            {
                targets.insert(to);
            }
        }
        targets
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

    pub(super) fn attacked_by_kind(
        &self,
        kinds: &[G::Bits],
        piece: PieceId,
        color: u8,
        to: usize,
        occupied: G::Bits,
    ) -> bool {
        let enemies = kinds[Self::slot(piece, color ^ 1)];
        enemies != G::Bits::EMPTY
            && enemies.intersection(self.attacks(piece, color, to, occupied)) != G::Bits::EMPTY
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
    pub(super) fn any_unrestricted_attacker<const FROM_SOURCES: bool>(
        &self,
        kinds: &[G::Bits],
        cells: &[Option<Cell>],
        color: u8,
        to: usize,
        occupied: G::Bits,
    ) -> bool {
        self.any_unrestricted_attacker_where::<FROM_SOURCES>(
            kinds,
            cells,
            color,
            to,
            occupied,
            |_| true,
        )
    }

    #[cfg(feature = "classical-rules")]
    pub(super) fn any_unrestricted_attacker_where<const FROM_SOURCES: bool>(
        &self,
        kinds: &[G::Bits],
        cells: &[Option<Cell>],
        color: u8,
        to: usize,
        occupied: G::Bits,
        allowed: impl Fn(PieceId) -> bool,
    ) -> bool {
        let enemy = color ^ 1;
        let squares = G::SQUARES;
        if FROM_SOURCES {
            let mut candidates =
                self.step_sources[color as usize * squares + to].intersection(occupied);
            while let Some(from) = candidates.pop_first() {
                let c = cells[from].unwrap();
                let reverse = Self::slot(c.piece, color) * squares + to;
                if c.color == enemy && allowed(c.piece) && self.steps[reverse].contains(from) {
                    return true;
                }
            }
        } else {
            for (piece, pair) in kinds.chunks_exact(2).enumerate() {
                let reverse = (piece * 2 + color as usize) * squares + to;
                if allowed(PieceId(piece as u16))
                    && self.steps[reverse].intersection(pair[enemy as usize]) != G::Bits::EMPTY
                {
                    return true;
                }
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
                    && allowed(c.piece)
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
