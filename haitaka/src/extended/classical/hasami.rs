use super::*;

type Bits<R> = <<R as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits;

fn surrounded<G: BoardGeometry>(
    atoms: &atoms::Atoms<G>,
    start: usize,
    occupied: G::Bits,
    enemies: G::Bits,
) -> G::Bits {
    let empty = occupied.complement();
    let mut visited = G::Bits::EMPTY.with(start);
    let mut open = visited;
    while let Some(at) = open.pop_first() {
        let adjacent = atoms.orthogonal(at);
        if adjacent.intersection(empty) != G::Bits::EMPTY {
            return G::Bits::EMPTY;
        }
        let new = adjacent
            .intersection(enemies)
            .intersection(visited.complement());
        visited = visited.union(new);
        open = open.union(new);
    }
    visited
}

impl<R: ClassicalRule> Position<R> {
    pub(super) fn hasami_capture_landings(&self) -> Bits<R> {
        let atoms = R::atoms().unwrap();
        let mut enemies = self.occupied[(self.side ^ 1) as usize];
        let mut landings = Bits::<R>::EMPTY;
        while let Some(at) = enemies.pop_first() {
            landings = landings.union(atoms.orthogonal(at));
        }
        landings
    }

    pub(super) fn hasami_victims(&self, from: usize, to: usize) -> Bits<R> {
        let atoms = R::atoms().unwrap();
        let original_enemies = self.occupied[(self.side ^ 1) as usize];
        let neighbors = atoms.orthogonal(to);
        if !R::HASAMI_TENBIN && neighbors.intersection(original_enemies) == Bits::<R>::EMPTY {
            return Bits::<R>::EMPTY;
        }
        let rays = atoms.sandwich_rays();
        let friends = self.occupied[self.side as usize].without(from).with(to);
        if R::HASAMI_TENBIN {
            let mut removed = Bits::<R>::EMPTY;
            for direction in (0..8).step_by(2) {
                let edge = direction < 4;
                removed = removed
                    .union(rays.bracket(to, direction, friends, original_enemies, edge))
                    .union(rays.bracket(to, direction + 1, friends, original_enemies, edge));
                if let Some(a) = rays.balance_end(to, direction, friends, original_enemies)
                    && let Some(b) = rays.balance_end(to, direction + 1, friends, original_enemies)
                {
                    removed.insert(a);
                    removed.insert(b);
                }
            }
            removed
        } else {
            let mut enemies = original_enemies;
            // In Shogitter each direction's removals affect the next one.
            let adjacent = [
                R::Geometry::offset(to, 1, 0),
                R::Geometry::offset(to, -1, 0),
                R::Geometry::offset(to, 0, 1),
                R::Geometry::offset(to, 0, -1),
            ];
            for (direction, next) in adjacent.into_iter().enumerate() {
                if let Some(next) = next
                    && enemies.contains(next)
                {
                    let enclosed = surrounded(atoms, next, friends.union(enemies), enemies);
                    enemies = enemies.intersection(enclosed.complement());
                    let bracketed = rays.bracket(to, direction, friends, enemies, false);
                    enemies = enemies.intersection(bracketed.complement());
                }
            }
            original_enemies.intersection(enemies.complement())
        }
    }
}

#[cfg(any(feature = "hasamishogi", feature = "hasami-tenbin-hashiotoshi"))]
mod rules {
    use super::*;

    const PIECES: &[PieceDef] = &[
        piece!("cd", &[], ORTH, None, 0, false, 0, 100),
        piece!("ce", &[], ORTH, None, 1, false, 0, 100),
    ];

    macro_rules! hasami {
        ($name:ident, $feature:literal, $id:literal, $tenbin:literal) => {
            #[cfg(feature = $feature)]
            #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
            pub struct $name;

            #[cfg(feature = $feature)]
            impl CaptureRoyalRule for $name {
                type Geometry = Rect<9, 9>;
                type State = ClassicalState;
                type Hands = NoHands;
                type Placement = ClassicalPiece;
                atom_tables!(9, 9, false);
                const ID: u32 = $id;
                const PIECES: &'static [PieceDef] = PIECES;
                const INVENTORY: &'static [usize] = &[9, 9];
                const INVENTORY_MULTIPLIER: usize = 1;
                const PROMOTION_RANKS: usize = 0;
                const ALLOW_NO_ROYALS: bool = true;
                const PREPARE_EFFECT_MASKS: bool = true;
                const PREPARE_SANDWICH_RAYS: bool = true;

                fn initial() -> Vec<ClassicalPiece> {
                    (1..=9)
                        .flat_map(|x| {
                            [
                                ClassicalPiece::make([x, 9], "cd", 0, None),
                                ClassicalPiece::make([x, 1], "ce", 1, None),
                            ]
                        })
                        .collect()
                }
            }

            #[cfg(feature = $feature)]
            impl ClassicalRule for $name {
                const NAME: &'static str = $feature;
                const CHECK: bool = false;
                const MOP_UP: bool = false;
                const STALEMATE: bool = false;
                const NO_MOVE_LOSES: bool = false;
                const ONLY_KINGS: bool = false;
                const FORCED: bool = false;
                const LION: bool = false;
                const UCHIFU: Option<PieceId> = None;
                const BITBOARD_MOVEGEN: bool = true;
                const SORTED_MOVES: bool = true;
                const HASAMI: bool = true;
                const HASAMI_TENBIN: bool = $tenbin;

                fn continuation(
                    _: PieceId,
                    _: (isize, isize),
                ) -> Option<&'static [(isize, isize)]> {
                    None
                }
            }
        };
    }

    hasami!(HasamiShogi, "hasamishogi", 39, false);
    hasami!(
        HasamiTenbinHashiotoshi,
        "hasami-tenbin-hashiotoshi",
        105,
        true
    );
}

#[cfg(any(feature = "hasamishogi", feature = "hasami-tenbin-hashiotoshi"))]
pub use rules::*;
