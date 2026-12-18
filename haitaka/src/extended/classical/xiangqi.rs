use super::*;

type Bits<G> = <G as BoardGeometry>::Bits;

struct ShapedSteps<G: BoardGeometry> {
    free: Bits<G>,
    blocked: [(usize, Bits<G>); 4],
}

pub struct XiangqiSteps<G: BoardGeometry>(Vec<ShapedSteps<G>>);

impl<G: BoardGeometry> XiangqiSteps<G> {
    #[cfg(any(
        feature = "xiangqi",
        feature = "mini-xiangqi-1",
        feature = "mini-xiangqi-2",
        feature = "mini-xiangqi-3"
    ))]
    fn build<R: ClassicalRule<Geometry = G>>() -> Self {
        let mut table = Vec::with_capacity(8 * G::SQUARES);
        for (id, piece) in R::PIECES.iter().take(4).enumerate() {
            for color in 0..2 {
                let sign = if color == 0 { 1 } else { -1 };
                for from in 0..G::SQUARES {
                    let mut free = Bits::<G>::EMPTY;
                    let mut blocked = [(0, Bits::<G>::EMPTY); 4];
                    for &(dx, dy) in piece.steps {
                        let (dx, dy) = (dx * sign, dy * sign);
                        let Some(to) = G::offset(from, dx, dy) else {
                            continue;
                        };
                        if !R::xiangqi_restricted(PieceId(id as u16), color, to) {
                            continue;
                        }
                        if id <= 1 {
                            free.insert(to);
                        } else {
                            // The horse's orthogonal leg and elephant's diagonal eye.
                            let eye = G::offset(from, dx / 2, dy / 2).unwrap();
                            let (blocker, destinations) = blocked
                                .iter_mut()
                                .find(|(at, mask)| *mask == Bits::<G>::EMPTY || *at == eye)
                                .unwrap();
                            *blocker = eye;
                            destinations.insert(to);
                        }
                    }
                    table.push(ShapedSteps { free, blocked });
                }
            }
        }
        Self(table)
    }

    pub(super) fn targets(&self, from: usize, c: Cell, occupied: Bits<G>) -> Bits<G> {
        let step = &self.0[(c.piece.0 as usize * 2 + c.color as usize) * G::SQUARES + from];
        if c.piece.0 <= 1 {
            return step.free;
        }
        let mut targets = Bits::<G>::EMPTY;
        for &(blocker, destinations) in &step.blocked {
            if !occupied.contains(blocker) {
                targets = targets.union(destinations);
            }
        }
        targets
    }
}

impl<R: ClassicalRule> Position<R> {
    pub(super) fn xiangqi_no_facing(&self, from: usize, to: usize) -> bool {
        let Some(own) = self.kinds[self.side as usize].first() else {
            return true;
        };
        let Some(enemy) = self.kinds[(self.side ^ 1) as usize].first() else {
            return true;
        };
        let own = if own == from { to } else { own };
        if to == enemy || own / R::Geometry::HEIGHT != enemy / R::Geometry::HEIGHT {
            return true;
        }
        // NoTaimen looks forward from the moving side's king.
        if self.relative_rank(own, self.side) <= self.relative_rank(enemy, self.side) {
            return true;
        }
        let (low, high) = (own.min(enemy), own.max(enemy));
        (low + 1..high).any(|at| at == to || (at != from && self.cells[at].is_some()))
    }
}

#[cfg(any(
    feature = "xiangqi",
    feature = "mini-xiangqi-1",
    feature = "mini-xiangqi-2",
    feature = "mini-xiangqi-3"
))]
mod rules {
    use super::*;

    const PIECES: &[PieceDef] = &[
        piece!("yr", ORTH, &[], None, 0, true, 0, 2000),
        piece!("ys", DIAG, &[], None, 1, false, 0, 200),
        piece!(
            "yt",
            &[
                (1, -2),
                (-1, -2),
                (2, -1),
                (-2, -1),
                (2, 1),
                (-2, 1),
                (1, 2),
                (-1, 2)
            ],
            &[],
            None,
            2,
            false,
            0,
            400
        ),
        piece!(
            "yu",
            &[(2, -2), (-2, -2), (2, 2), (-2, 2)],
            &[],
            None,
            3,
            false,
            0,
            200
        ),
        piece!("yv", &[], ORTH, None, 4, false, 0, 900),
        piece!("yw", &[], ORTH, None, 5, false, 0, 450),
        piece!("yx", &[(0, -1)], &[], Some(PieceId(7)), 6, false, 0, 100),
        piece!(
            "yy",
            &[(0, -1), (-1, 0), (1, 0)],
            &[],
            None,
            6,
            false,
            0,
            200
        ),
    ];

    macro_rules! xiangqi {
        ($name:ident, $feature:literal, $id:literal, $w:literal, $h:literal,
            [$left:literal, $right:literal, $front:literal], $inventory:expr, $initial:expr) => {
            #[cfg(feature = $feature)]
            #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
            pub struct $name;

            #[cfg(feature = $feature)]
            impl CaptureRoyalRule for $name {
                type Geometry = Rect<$w, $h>;
                type State = ClassicalState;
                type Hands = NoHands;
                type Placement = ClassicalPiece;
                atom_tables!($w, $h, true);
                const ID: u32 = $id;
                const PIECES: &'static [PieceDef] = PIECES;
                const INVENTORY: &'static [usize] = $inventory;
                const CACHE_ROYALS: bool = true;
                const PROMOTION_RANKS: usize = $h / 2;

                fn initial() -> Vec<ClassicalPiece> {
                    let black: &[([u16; 2], &str)] = $initial;
                    black
                        .iter()
                        .flat_map(|&([x, y], piece)| {
                            [
                                ClassicalPiece::make([x, y], piece, 0, None),
                                ClassicalPiece::make([$w + 1 - x, $h + 1 - y], piece, 1, None),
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
                const FORCED: bool = true;
                const LION: bool = false;
                const UCHIFU: Option<PieceId> = None;
                const BITBOARD_MOVEGEN: bool = true;
                const CANNONS: bool = true;
                const XIANGQI: bool = true;
                const SORTED_MOVES: bool = true;

                fn xiangqi_steps() -> Option<&'static XiangqiSteps<Self::Geometry>> {
                    static STEPS: std::sync::OnceLock<XiangqiSteps<Rect<$w, $h>>> =
                        std::sync::OnceLock::new();
                    Some(STEPS.get_or_init(XiangqiSteps::build::<Self>))
                }

                fn cannon_modes(piece: PieceId) -> Option<(bool, bool)> {
                    (piece == PieceId(5)).then_some((true, false))
                }

                fn xiangqi_restricted(piece: PieceId, color: u8, to: usize) -> bool {
                    let (x, y) = Self::Geometry::coordinates(to).unwrap();
                    let (x, y) = if color == 0 {
                        (x + 1, y + 1)
                    } else {
                        ($w - x, $h - y)
                    };
                    match piece.0 {
                        0 | 1 => ($left..=$right).contains(&x) && y >= $front,
                        3 => y > $h / 2,
                        _ => true,
                    }
                }

                fn continuation(
                    _: PieceId,
                    _: (isize, isize),
                ) -> Option<&'static [(isize, isize)]> {
                    None
                }
            }
        };
    }

    xiangqi!(
        MiniXiangqi1,
        "mini-xiangqi-1",
        100,
        5,
        6,
        [2, 4, 5],
        &[1, 1, 1, 1, 1, 1, 3],
        &[
            ([1, 5], "yx"),
            ([1, 6], "yv"),
            ([2, 6], "ys"),
            ([3, 4], "yx"),
            ([3, 5], "yw"),
            ([3, 6], "yr"),
            ([4, 6], "yt"),
            ([5, 5], "yx"),
            ([5, 6], "yu")
        ]
    );
    xiangqi!(
        MiniXiangqi2,
        "mini-xiangqi-2",
        101,
        5,
        6,
        [4, 5, 4],
        &[1, 1, 1, 1, 0, 1, 1],
        &[
            ([1, 6], "yt"),
            ([2, 6], "yw"),
            ([4, 4], "yx"),
            ([5, 4], "yu"),
            ([5, 5], "ys"),
            ([5, 6], "yr")
        ]
    );
    xiangqi!(
        MiniXiangqi3,
        "mini-xiangqi-3",
        102,
        5,
        6,
        [2, 4, 4],
        &[1, 1, 1, 1, 0, 1, 1],
        &[
            ([1, 6], "yw"),
            ([2, 4], "yx"),
            ([3, 4], "yu"),
            ([3, 5], "ys"),
            ([3, 6], "yr"),
            ([5, 6], "yt")
        ]
    );
    xiangqi!(
        Xiangqi,
        "xiangqi",
        99,
        9,
        10,
        [4, 6, 8],
        &[1, 2, 2, 2, 2, 2, 5],
        &[
            ([1, 7], "yx"),
            ([1, 10], "yv"),
            ([2, 8], "yw"),
            ([2, 10], "yt"),
            ([3, 7], "yx"),
            ([3, 10], "yu"),
            ([4, 10], "ys"),
            ([5, 7], "yx"),
            ([5, 10], "yr"),
            ([6, 10], "ys"),
            ([7, 7], "yx"),
            ([7, 10], "yu"),
            ([8, 8], "yw"),
            ([8, 10], "yt"),
            ([9, 7], "yx"),
            ([9, 10], "yv")
        ]
    );
}

#[cfg(any(
    feature = "xiangqi",
    feature = "mini-xiangqi-1",
    feature = "mini-xiangqi-2",
    feature = "mini-xiangqi-3"
))]
pub use rules::*;
