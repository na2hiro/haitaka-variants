use super::*;

// Hasamishogi resolves each orthogonal direction before looking at the next.
const ORTHOGONAL: [(isize, isize); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const AXES: [(isize, isize); 4] = [(1, 0), (0, 1), (1, 1), (1, -1)];

type Bits<R> = <<R as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits;

fn balance_end<R: ClassicalRule>(
    to: usize,
    dx: isize,
    dy: isize,
    friends: Bits<R>,
    enemies: Bits<R>,
) -> Option<usize> {
    let mut at = to;
    while let Some(next) = R::Geometry::offset(at, dx, dy) {
        if !friends.contains(next) {
            return enemies.contains(next).then_some(next);
        }
        at = next;
    }
    None
}

fn surrounded<R: ClassicalRule>(start: usize, friends: Bits<R>, enemies: Bits<R>) -> Bits<R> {
    let mut visited = Bits::<R>::EMPTY.with(start);
    let mut open = visited;
    while let Some(at) = open.pop_first() {
        for (dx, dy) in ORTHOGONAL {
            if let Some(next) = R::Geometry::offset(at, dx, dy) {
                if enemies.contains(next) {
                    if !visited.contains(next) {
                        visited.insert(next);
                        open.insert(next);
                    }
                } else if !friends.contains(next) {
                    return Bits::<R>::EMPTY;
                }
            }
        }
    }
    visited
}

impl<R: ClassicalRule> Position<R> {
    pub(super) fn hasami_victims(&self, from: usize, to: usize) -> Bits<R> {
        let friends = self.occupied[self.side as usize].without(from).with(to);
        let original_enemies = self.occupied[(self.side ^ 1) as usize];
        if R::HASAMI_TENBIN {
            let mut removed = Bits::<R>::EMPTY;
            for (dx, dy) in AXES {
                let edge = dx == 0 || dy == 0;
                removed = removed
                    .union(move_effects::bracket::<R::Geometry>(to, dx, dy, friends, original_enemies, edge))
                    .union(move_effects::bracket::<R::Geometry>(to, -dx, -dy, friends, original_enemies, edge));
                if let Some(a) = balance_end::<R>(to, dx, dy, friends, original_enemies)
                    && let Some(b) = balance_end::<R>(to, -dx, -dy, friends, original_enemies)
                {
                    removed.insert(a);
                    removed.insert(b);
                }
            }
            removed
        } else {
            let mut enemies = original_enemies;
            for (dx, dy) in ORTHOGONAL {
                if let Some(next) = R::Geometry::offset(to, dx, dy)
                    && enemies.contains(next)
                {
                    enemies = enemies.intersection(surrounded::<R>(next, friends, enemies).complement());
                }
                enemies = enemies.intersection(move_effects::bracket::<R::Geometry>(to, dx, dy, friends, enemies, false).complement());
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

                fn initial() -> Vec<ClassicalPiece> {
                    (1..=9).flat_map(|x| [
                        ClassicalPiece::make([x, 9], "cd", 0, None),
                        ClassicalPiece::make([x, 1], "ce", 1, None),
                    ]).collect()
                }
            }

            #[cfg(feature = $feature)]
            impl ClassicalRule for $name {
                const NAME: &'static str = $feature;
                const CHECK: bool = false;
                const MOP_UP: bool = false;
                const STALEMATE: bool = false;
                const ONLY_KINGS: bool = false;
                const FORCED: bool = false;
                const LION: bool = false;
                const UCHIFU: Option<PieceId> = None;
                const BITBOARD_MOVEGEN: bool = true;
                const HASAMI: bool = true;
                const HASAMI_TENBIN: bool = $tenbin;

                fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
                    None
                }
            }
        };
    }

    hasami!(HasamiShogi, "hasamishogi", 39, false);
    hasami!(HasamiTenbinHashiotoshi, "hasami-tenbin-hashiotoshi", 105, true);
}

#[cfg(any(feature = "hasamishogi", feature = "hasami-tenbin-hashiotoshi"))]
pub use rules::*;
