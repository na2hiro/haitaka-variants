use super::{PieceId, SquareSet};

struct Slide<B> {
    to: u16,
    blockers: B,
}

/// Inverse of the path masks for one source and slider kind.
struct SlideIndex<B> {
    // Index in the source's slide list, or u16::MAX for a square outside its reach.
    by_square: Box<[u16]>,
    // Destinations excluded if the square at this index is occupied.
    blocked_targets: Box<[B]>,
}

impl<B: SquareSet> SlideIndex<B> {
    #[cfg(any(feature = "shogi-3d", feature = "minishogi-3d"))]
    fn build(slides: &[Slide<B>]) -> Self {
        let mut by_square = vec![u16::MAX; B::BITS];
        let mut blocked_targets = vec![B::EMPTY; slides.len()];
        for (index, slide) in slides.iter().enumerate() {
            by_square[slide.to as usize] = index as u16;
        }
        for slide in slides {
            // Every intervening square is itself a geometric destination.
            let mut blockers = slide.blockers;
            while let Some(square) = blockers.pop_first() {
                blocked_targets[usize::from(by_square[square])].insert(slide.to as usize);
            }
        }
        Self {
            by_square: by_square.into_boxed_slice(),
            blocked_targets: blocked_targets.into_boxed_slice(),
        }
    }

    fn blocked_by(&self, square: usize) -> B {
        self.blocked_targets[usize::from(self.by_square[square])]
    }
}

/// Movement tables for a layered rule, keyed by the flattened source square.
#[doc(hidden)]
pub struct LayeredAttacks<B> {
    // Pawn, lance reach on an empty file, knight, silver, gold and king.
    steps: Vec<[[B; 2]; 8]>,
    // Bishop, rook, and one lance direction per color.
    sliders: [Vec<Box<[Slide<B>]>>; 4],
    slide_targets: [Vec<B>; 2],
    // Wide boards use the forward path masks alone to limit startup and memory.
    compact_slide_index: [Vec<SlideIndex<B>>; 2],
    pub(super) promotion: [B; 2],
}

impl<B: SquareSet> LayeredAttacks<B> {
    fn step(&self, piece: PieceId, color: u8, from: usize) -> B {
        let index = match piece.0 {
            1 | 4 | 5 => return B::EMPTY,
            8..=11 => 6,
            12 | 13 => 7,
            n => n as usize,
        };
        self.steps[from][index][color as usize]
    }

    fn slider(piece: PieceId, color: u8) -> Option<usize> {
        match piece.0 {
            4 | 12 => Some(0),
            5 | 13 => Some(1),
            1 => Some(2 + color as usize),
            _ => None,
        }
    }

    pub(super) fn attacks(
        &self,
        piece: PieceId,
        color: u8,
        from: usize,
        occupied: B,
        allowed: B,
    ) -> B {
        let mut targets = self.step(piece, color, from).intersection(allowed);
        if let Some(slider) = Self::slider(piece, color) {
            if B::BITS <= 128 && slider < 2 {
                let allowed = allowed.intersection(targets.complement());
                return targets.union(self.compact_slider_attacks(slider, from, occupied, allowed));
            }
            for slide in &self.sliders[slider][from] {
                let to = slide.to as usize;
                if allowed.contains(to)
                    && !targets.contains(to)
                    && !slide.blockers.intersects(&occupied)
                {
                    targets.insert(to);
                }
            }
        }
        targets
    }

    fn compact_slider_attacks(&self, slider: usize, from: usize, occupied: B, allowed: B) -> B {
        let possible = self.slide_targets[slider][from];
        let mut candidates = possible.intersection(allowed);
        let index = &self.compact_slide_index[slider][from];
        let slides = &self.sliders[slider][from];
        let mut blockers = possible.intersection(occupied);
        // Either subtract blocked destinations in bulk or test the few available paths.
        if blockers.count() < candidates.count() {
            while let Some(blocker) = blockers.pop_first() {
                candidates = candidates.intersection(index.blocked_by(blocker).complement());
            }
            return candidates;
        }

        let mut targets = B::EMPTY;
        while let Some(to) = candidates.pop_first() {
            let path = &slides[usize::from(index.by_square[to])];
            if !path.blockers.intersects(&occupied) {
                targets.insert(to);
            }
        }
        targets
    }

    pub(super) fn reaches(
        &self,
        piece: PieceId,
        color: u8,
        from: usize,
        to: usize,
        occupied: B,
    ) -> bool {
        self.step(piece, color, from).contains(to)
            || Self::slider(piece, color).is_some_and(|slider| {
                self.blockers(slider, from, to)
                    .is_some_and(|mask| !mask.intersects(&occupied))
            })
    }

    fn blockers(&self, slider: usize, from: usize, to: usize) -> Option<B> {
        let slides = &self.sliders[slider][from];
        if B::BITS <= 128 && slider < 2 {
            let index = usize::from(self.compact_slide_index[slider][from].by_square[to]);
            return slides.get(index).map(|slide| slide.blockers);
        }
        let index = slides.binary_search_by_key(&(to as u16), |m| m.to).ok()?;
        Some(slides[index].blockers)
    }

    pub(super) fn royal_safety<const PINS: bool>(
        &self,
        color: u8,
        kinds: &[B],
        occupied: B,
        own: B,
    ) -> (bool, B) {
        let enemy = |piece: usize| kinds[2 * piece + (color ^ 1) as usize];
        let Some(king) = kinds[14 + color as usize].first() else {
            return (false, B::EMPTY);
        };
        let reverse = &self.steps[king];
        for (piece, pieces) in [
            (0, enemy(0)),
            (2, enemy(2)),
            (3, enemy(3)),
            (
                6,
                enemy(6)
                    .union(enemy(8))
                    .union(enemy(9))
                    .union(enemy(10))
                    .union(enemy(11)),
            ),
            (7, enemy(7).union(enemy(12)).union(enemy(13))),
        ] {
            // Steps are symmetric in x and z. Reversing a step flips the y direction.
            if reverse[piece][color as usize].intersects(&pieces) {
                return (true, B::EMPTY);
            }
        }
        let mut pins = B::EMPTY;
        for (slider, mut sources) in [
            (
                0,
                self.slide_targets[0][king].intersection(enemy(4).union(enemy(12))),
            ),
            (
                1,
                self.slide_targets[1][king].intersection(enemy(5).union(enemy(13))),
            ),
            (
                2 + (color ^ 1) as usize,
                reverse[1][color as usize].intersection(enemy(1)),
            ),
        ] {
            while let Some(from) = sources.pop_first() {
                // In particular, a bishop's blocker mask is directional.
                let blockers = self
                    .blockers(slider, from, king)
                    .unwrap()
                    .intersection(occupied);
                let Some(blocker) = blockers.first() else {
                    return (true, B::EMPTY);
                };
                if PINS && own.contains(blocker) && blockers.without(blocker) == B::EMPTY {
                    pins.insert(blocker);
                }
            }
        }
        (false, pins)
    }
}

#[cfg(any(feature = "shogi-3d", feature = "minishogi-3d"))]
pub(super) struct Cube<const N: usize>;
#[cfg(any(feature = "shogi-3d", feature = "minishogi-3d"))]
impl<const N: usize> Cube<N> {
    fn xyz(square: usize) -> [i32; 3] {
        [
            (square / (N * N)) as i32,
            (square % N) as i32,
            (square / N % N) as i32,
        ]
    }

    fn index([x, y, z]: [i32; 3]) -> usize {
        (x as usize * N + z as usize) * N + y as usize
    }

    pub(super) fn build<B: SquareSet>(promotion_ranks: usize) -> LayeredAttacks<B> {
        let mut steps = Vec::with_capacity(B::BITS);
        let mut sliders = std::array::from_fn(|_| Vec::with_capacity(B::BITS));
        let mut slide_targets = std::array::from_fn(|_| Vec::with_capacity(B::BITS));
        let mut compact_slide_index = std::array::from_fn(|_| Vec::new());
        let mut promotion = [B::EMPTY; 2];
        for from in 0..B::BITS {
            let source = Self::xyz(from);
            let mut local = [[B::EMPTY; 2]; 8];
            let mut paths = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            let mut reach = [B::EMPTY; 2];
            for to in 0..B::BITS {
                if from == to {
                    continue;
                }
                let target = Self::xyz(to);
                let [x, y, z] = std::array::from_fn::<_, 3, _>(|i| target[i] - source[i]);
                let distance = x.abs().max(y.abs()).max(z.abs());
                if distance <= 2 {
                    for (color, forward) in [-y, y].into_iter().enumerate() {
                        if x == 0 && z == 0 && forward == 1 {
                            local[0][color].insert(to);
                        }
                        if x.abs() == 1 && z.abs() == 1 && forward == 2 {
                            local[2][color].insert(to);
                        }
                        if distance == 1 {
                            if forward == 1 || (forward == -1 && x != 0 && z != 0) {
                                local[3][color].insert(to);
                            }
                            if forward >= 0 || x == 0 && z == 0 {
                                local[6][color].insert(to);
                            }
                            local[7][color].insert(to);
                        }
                    }
                }
                if x == 0 && z == 0 {
                    let color = usize::from(y > 0);
                    let mut blockers = B::EMPTY;
                    for rank in source[1].min(target[1]) + 1..source[1].max(target[1]) {
                        blockers.insert(Self::index([source[0], rank, source[2]]));
                    }
                    paths[2 + color].push(Slide {
                        to: to as u16,
                        blockers,
                    });
                    // Lance geometry is also used in reverse for royal safety.
                    local[1][color].insert(to);
                }
                if let Some(blockers) = Self::bishop_blockers(source, target, [x, y, z], distance) {
                    reach[0].insert(to);
                    paths[0].push(Slide {
                        to: to as u16,
                        blockers,
                    });
                }
                if x == 0 || y == 0 || z == 0 {
                    reach[1].insert(to);
                    let blockers = Self::rook_blockers(source, target);
                    paths[1].push(Slide {
                        to: to as u16,
                        blockers,
                    });
                }
            }
            steps.push(local);
            if B::BITS <= 128 {
                for (indices, path) in compact_slide_index.iter_mut().zip(&paths) {
                    indices.push(SlideIndex::build(path));
                }
            }
            for (lists, path) in sliders.iter_mut().zip(paths) {
                lists.push(path.into_boxed_slice());
            }
            for (lists, set) in slide_targets.iter_mut().zip(reach) {
                lists.push(set);
            }
            let rank = source[1] as usize;
            if rank < promotion_ranks {
                promotion[0].insert(from);
            }
            if N - 1 - rank < promotion_ranks {
                promotion[1].insert(from);
            }
        }
        LayeredAttacks {
            steps,
            sliders,
            slide_targets,
            compact_slide_index,
            promotion,
        }
    }

    fn rook_blockers<B: SquareSet>(from: [i32; 3], to: [i32; 3]) -> B {
        let mut blockers = B::EMPTY;
        let span = |i: usize| from[i].min(to[i])..=from[i].max(to[i]);
        for x in span(0) {
            for z in span(2) {
                for y in span(1) {
                    let square = [x, y, z];
                    if square != from && square != to {
                        blockers.insert(Self::index(square));
                    }
                }
            }
        }
        blockers
    }

    fn bishop_blockers<B: SquareSet>(
        from: [i32; 3],
        to: [i32; 3],
        delta: [i32; 3],
        distance: i32,
    ) -> Option<B> {
        let mut blockers = None;
        // Each qualifying face contributes its part of the closed endpoint cuboid,
        // intersected with the triangular fan emanating from the source.
        for [a, b, c] in [[0, 1, 2], [0, 2, 1], [1, 2, 0]] {
            if delta[a].abs() != distance || delta[b].abs() != distance {
                continue;
            }
            let set = blockers.get_or_insert(B::EMPTY);
            for step in 1..=distance {
                let mut square = from;
                square[a] += delta[a].signum() * step;
                square[b] += delta[b].signum() * step;
                for n in 0..=step.min(delta[c].abs()) {
                    square[c] = from[c] + delta[c].signum() * n;
                    if square != to {
                        set.insert(Self::index(square));
                    }
                }
            }
        }
        blockers
    }
}
