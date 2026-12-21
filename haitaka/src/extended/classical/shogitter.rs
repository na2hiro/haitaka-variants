//! Shogitter variants with rotated movement, setup, shrinking, or screen captures.
use super::*;

pub(super) const FIRST_SQUEEZE: u8 = 50;
pub(super) const SECOND_SQUEEZE: u8 = 80;

#[cfg(any(feature = "rokuroku", feature = "fuseki", feature = "shibori"))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlyState {
    /// Completed plies, capped at the final board change.
    ply: u8,
}

#[cfg(any(feature = "rokuroku", feature = "fuseki", feature = "shibori"))]
impl PositionState for PlyState {
    fn hash_bytes(&self, add: &mut impl FnMut(u8)) {
        add(self.ply);
    }

    fn ply(&self) -> u8 {
        self.ply
    }

    fn set_ply(&mut self, ply: u8) {
        self.ply = ply;
    }
}

impl<R: ClassicalRule> Position<R> {
    pub(super) fn diagonal_count(
        &self,
        to: usize,
        color: u8,
        piece: PieceId,
        from: Option<usize>,
    ) -> usize {
        let file = R::file_index(to);
        self.cells
            .iter()
            .enumerate()
            .filter(|&(at, cell)| {
                Some(at) != from
                    && cell.is_some_and(|c| c.piece == piece && c.color == color)
                    && R::file_index(at) == file
            })
            .count()
    }

    pub(super) fn classical_destinations(
        &self,
        from: usize,
        c: Cell,
    ) -> <R::Geometry as BoardGeometry>::Bits {
        if R::XIANGQI && c.piece.0 <= 3 {
            return R::xiangqi_steps().unwrap().targets(
                from,
                c,
                self.occupied[0].union(self.occupied[1]),
            );
        }
        let atoms = R::atoms().unwrap();
        if let Some((quiet_before, quiet_after)) = R::cannon_modes(c.piece) {
            return atoms.cannon_targets(
                c.piece,
                c.color,
                from,
                self.occupied[0].union(self.occupied[1]),
                quiet_before,
                quiet_after,
            );
        }
        let targets = self.geometric_attacks(atoms, from, c);
        if R::SQUEEZE {
            targets.intersection(R::squeeze_mask(self.border()))
        } else {
            targets
        }
    }

    pub(super) fn in_setup(&self) -> bool {
        R::SETUP_PLIES != 0 && self.state.ply() < R::SETUP_PLIES
    }

    pub(super) fn setup_drop_allowed(&self, piece: PieceId, to: usize) -> bool {
        if self.relative_rank(to, self.side) < R::Geometry::HEIGHT - R::SETUP_RANKS {
            return false;
        }
        if R::SETUP_RANKS == 1 {
            return Self::other_major(piece)
                .is_none_or(|other| self.hands.count(self.side, other) != 0);
        }
        if piece == PieceId(0) {
            return true;
        }
        let (file, _) = R::Geometry::coordinates(to).unwrap();
        let first_rank = if self.side == 0 {
            R::Geometry::HEIGHT - R::SETUP_RANKS
        } else {
            0
        };
        (first_rank..first_rank + R::SETUP_RANKS).any(|rank| {
            let at = R::Geometry::index(file, rank).unwrap();
            at != to && self.cells[at].is_none_or(|cell| cell.piece == PieceId(0))
        })
    }

    pub(super) fn other_major(piece: PieceId) -> Option<PieceId> {
        match piece {
            PieceId(4) => Some(PieceId(5)),
            PieceId(5) => Some(PieceId(4)),
            _ => None,
        }
    }

    pub(super) fn border(&self) -> usize {
        let ply = self.state.ply();
        usize::from(ply >= FIRST_SQUEEZE) + usize::from(ply >= SECOND_SQUEEZE)
    }

    pub(super) fn shrinks_next(&self) -> bool {
        R::SQUEEZE && matches!(self.state.ply() + 1, FIRST_SQUEEZE | SECOND_SQUEEZE)
    }

    pub(super) fn advance_ply(&mut self) {
        let shrinks = self.shrinks_next();
        let ply = self.state.ply().saturating_add(1).min(R::TIMED_PLIES);
        self.state.set_ply(ply);
        if shrinks {
            let mut removed = self.occupied[0]
                .union(self.occupied[1])
                .intersection(R::squeeze_mask(self.border()).complement());
            while let Some(at) = removed.pop_first() {
                self.set_cell(at, None);
            }
        }
    }

    pub(super) fn classical_acceptable_at_shrink(
        &self,
        mv: ClassicalMove<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        let to = match mv {
            ClassicalMove::Move { path, .. } => Self::idx(*path.last().unwrap()),
            ClassicalMove::Drop { to, .. } => Self::idx(to),
            _ => unreachable!(),
        };
        let next = self.classical_apply(mv);
        // The reference judges nifu and check after removing the rim, using
        // the surviving mover to identify the side that just played.
        if next.cells[to].is_none() {
            return Some(true);
        }
        if !next.classical_file_allowed(to) || next.classical_attacked(self.side) {
            return Some(false);
        }
        if matches!(mv, ClassicalMove::Drop { piece, .. } if Some(piece.id) == R::UCHIFU)
            && next.classical_capture_outcome() == Outcome::ONGOING
            && next.classical_attacked(next.side)
        {
            return next.classical_has_check_escape(stop);
        }
        Some(true)
    }

    pub(super) fn promotion_rank(&self, at: usize, color: u8) -> usize {
        if R::DIAGONAL_FILES {
            let (x, y) = R::Geometry::coordinates(at).unwrap();
            if color == 0 {
                x + y
            } else {
                R::Geometry::WIDTH + R::Geometry::HEIGHT - 2 - x - y
            }
        } else {
            self.relative_rank(at, color)
        }
    }

    pub(super) fn dead_destination(&self, to: usize, c: Cell) -> bool {
        let def = Self::def(c);
        if R::DIAGONAL_FILES && c.piece.0 <= 2 {
            let sign = if c.color == 0 { 1 } else { -1 };
            return !def
                .steps
                .iter()
                .chain(def.rays)
                .any(|&(dx, dy)| R::Geometry::offset(to, dx * sign, dy * sign).is_some());
        }
        def.dead_ranks != 0
            && self.relative_rank(to, c.color)
                < def.dead_ranks + if R::SQUEEZE { self.border() } else { 0 }
    }

    pub(super) fn suppressed_knight(&self, from: usize, c: Cell) -> bool {
        R::SQUEEZE
            && self.state.ply() >= SECOND_SQUEEZE
            && c.piece == PieceId(2)
            && self.relative_rank(from, c.color) == 5
    }

    #[cfg(any(
        feature = "naname",
        feature = "rokuroku",
        feature = "fuseki",
        feature = "shibori",
        feature = "taihou"
    ))]
    fn validate_shogitter_position(&self) -> Result<(), String> {
        if self.state.ply() > R::TIMED_PLIES {
            return Err("ply exceeds the final rule transition".into());
        }
        if R::SETUP_PLIES != 0 && !self.in_setup() && self.royals(0) + self.royals(1) == 0 {
            return Err("both sides lack every royal after setup".into());
        }
        if R::SQUEEZE {
            let occupied = self.occupied[0].union(self.occupied[1]);
            if occupied.intersection(R::squeeze_mask(self.border()).complement())
                != <R::Geometry as BoardGeometry>::Bits::EMPTY
            {
                return Err("piece outside the shrunken board".into());
            }
            if self.border() == 0 && self.royals(0) + self.royals(1) == 0 {
                return Err("both sides lack every royal before the first shrink".into());
            }
        }
        Ok(())
    }
}

#[cfg(any(
    feature = "naname",
    feature = "rokuroku",
    feature = "fuseki",
    feature = "shibori",
    feature = "taihou"
))]
mod definitions {
    use super::*;

    #[cfg(any(feature = "naname", feature = "taihou"))]
    fn reflected_initial(black: &[([u16; 2], &str)]) -> Vec<ClassicalPiece> {
        black
            .iter()
            .flat_map(|&([x, y], piece)| {
                [
                    ClassicalPiece::make([x, y], piece, 0, None),
                    ClassicalPiece::make([10 - x, 10 - y], piece, 1, None),
                ]
            })
            .collect()
    }

    macro_rules! shogitter_rule {
        ($rule:ident, $feature:literal, $id:literal, $size:literal, $state:ty,
            $pieces:expr, $inventory:expr, $initial:expr, $dan:literal,
            $setup:literal, $setup_ranks:literal) => {
            #[cfg(feature = $feature)]
            #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
            pub struct $rule;

            #[cfg(feature = $feature)]
            impl CaptureRoyalRule for $rule {
                type Geometry = Rect<$size, $size>;
                type State = $state;
                type Hands = Hands<{ if $id == 141 { 22 } else { 14 } }>;
                type Placement = ClassicalPiece;
                atom_tables!($size, $size, true);
                const ID: u32 = $id;
                const PIECES: &'static [PieceDef] = $pieces;
                const INVENTORY: &'static [usize] = $inventory;
                const CACHE_ROYALS: bool = true;
                const PROMOTION_RANKS: usize = $dan;
                const ALLOW_NO_ROYALS: bool = Self::SETUP_PLIES != 0 || Self::SQUEEZE;
                const DIAGONAL_FILES: bool = Self::ID == 32;

                fn initial() -> Vec<ClassicalPiece> {
                    $initial
                }

                fn capture_return(piece: PieceId) -> Option<PieceId> {
                    let base = Self::PIECES[piece.0 as usize].base;
                    Self::PIECES
                        .iter()
                        .position(|def| def.base == base)
                        .map(|id| PieceId(id as u16))
                }

                fn file_limit(piece: PieceId) -> usize {
                    usize::from(piece == PieceId(0) && !Self::CANNONS)
                }

                fn validate_position(position: &Position<Self>) -> Result<(), String> {
                    position.validate_shogitter_position()
                }
            }

            #[cfg(feature = $feature)]
            impl ClassicalRule for $rule {
                const NAME: &'static str = $feature;
                const CHECK: bool = true;
                const CHECKMATE: bool = !Self::CANNONS;
                const STALEMATE: bool = false;
                const ONLY_KINGS: bool = false;
                const FORCED: bool = false;
                const LION: bool = false;
                const UCHIFU: Option<PieceId> = if Self::DIAGONAL_FILES || Self::CANNONS {
                    None
                } else {
                    Some(PieceId(0))
                };
                const BITBOARD_MOVEGEN: bool = true;
                const CANNONS: bool = Self::ID == 141;
                const SETUP_PLIES: u8 = $setup;
                const SETUP_RANKS: usize = $setup_ranks;
                const SQUEEZE: bool = Self::ID == 128;

                fn initial_hands() -> [BTreeMap<String, u16>; 2] {
                    std::array::from_fn(|_| {
                        Self::INVENTORY
                            .iter()
                            .enumerate()
                            .filter(|&(base, _)| {
                                Self::SETUP_PLIES != 0 && (Self::ID != 149 || base != 0)
                            })
                            .map(|(base, &count)| (Self::PIECES[base].id.to_owned(), count as u16))
                            .collect()
                    })
                }

                fn squeeze_mask(border: usize) -> <Self::Geometry as BoardGeometry>::Bits {
                    static MASKS: std::sync::OnceLock<
                        [<Rect<$size, $size> as BoardGeometry>::Bits; 3],
                    > = std::sync::OnceLock::new();
                    MASKS.get_or_init(|| {
                        std::array::from_fn(|inset| {
                            let mut mask = <Rect<$size, $size> as BoardGeometry>::Bits::EMPTY;
                            for x in inset..$size - inset {
                                for y in inset..$size - inset {
                                    mask.insert(x * $size + y);
                                }
                            }
                            mask
                        })
                    })[border]
                }

                fn droppable(piece: PieceId) -> bool {
                    (Self::SETUP_PLIES != 0 || !Self::PIECES[piece.0 as usize].royal)
                        && Self::capture_return(piece) == Some(piece)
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

    #[cfg(feature = "naname")]
    const NANAME_GOLD: &[(isize, isize)] = &[(1, -1), (0, -1), (-1, -1), (-1, 0), (1, 1), (-1, 1)];

    #[cfg(feature = "naname")]
    const NANAME_PIECES: &[PieceDef] = &[
        piece!("bp", &[(-1, -1)], &[], Some(PieceId(8)), 0, false, 0, 100),
        piece!("bq", &[], &[(-1, -1)], Some(PieceId(9)), 1, false, 0, 300),
        piece!(
            "br",
            &[(-1, -2), (-2, -1)],
            &[],
            Some(PieceId(10)),
            2,
            false,
            0,
            300
        ),
        piece!(
            "bs",
            &[(0, -1), (-1, -1), (1, 0), (-1, 0), (0, 1)],
            &[],
            Some(PieceId(11)),
            3,
            false,
            0,
            450
        ),
        piece!("bt", NANAME_GOLD, &[], None, 4, false, 0, 550),
        piece!("bu", &[], ORTH, Some(PieceId(12)), 5, false, 0, 750),
        piece!("bv", &[], DIAG, Some(PieceId(13)), 6, false, 0, 900),
        piece!("bw", KING, &[], None, 7, true, 0, 2500),
        piece!("bx", NANAME_GOLD, &[], None, 0, false, 0, 550),
        piece!("by", NANAME_GOLD, &[], None, 1, false, 0, 550),
        piece!("bz", NANAME_GOLD, &[], None, 2, false, 0, 550),
        piece!("ca", NANAME_GOLD, &[], None, 3, false, 0, 550),
        piece!("cb", DIAG, ORTH, None, 5, false, 0, 1000),
        piece!("cc", ORTH, DIAG, None, 6, false, 0, 1150),
    ];

    #[cfg(feature = "taihou")]
    const TAIHOU_PIECES: &[PieceDef] = &[
        piece!(
            "1b",
            &[(0, -1), (-1, 0), (1, 0)],
            &[],
            Some(PieceId(8)),
            0,
            false,
            0,
            100
        ),
        PieceDef { ..SHO_PIECES[1] },
        PieceDef { ..SHO_PIECES[2] },
        PieceDef { ..SHO_PIECES[3] },
        PieceDef { ..SHO_PIECES[4] },
        PieceDef { ..SHO_PIECES[5] },
        PieceDef { ..SHO_PIECES[6] },
        PieceDef { ..SHO_PIECES[7] },
        PieceDef { ..SHO_PIECES[8] },
        PieceDef { ..SHO_PIECES[9] },
        PieceDef { ..SHO_PIECES[10] },
        PieceDef { ..SHO_PIECES[11] },
        PieceDef { ..SHO_PIECES[12] },
        PieceDef { ..SHO_PIECES[13] },
        piece!("0t", &[], ORTH, Some(PieceId(18)), 8, false, 0, 710),
        piece!("0u", &[], ORTH, Some(PieceId(19)), 9, false, 0, 550),
        piece!("0v", &[], DIAG, Some(PieceId(20)), 10, false, 0, 620),
        piece!("0w", &[], DIAG, Some(PieceId(21)), 11, false, 0, 480),
        piece!("0x", DIAG, ORTH, None, 8, false, 0, 920),
        piece!("0y", DIAG, ORTH, None, 9, false, 0, 920),
        piece!("0z", ORTH, DIAG, None, 10, false, 0, 850),
        piece!("1a", ORTH, DIAG, None, 11, false, 0, 850),
    ];

    #[cfg(any(feature = "rokuroku", feature = "fuseki", feature = "shibori"))]
    const STANDARD_PIECES: &[PieceDef] = SHO_PIECES.split_at(14).0;
    #[cfg(any(feature = "fuseki", feature = "shibori"))]
    const STANDARD_INVENTORY: &[usize] = &[9, 2, 2, 2, 1, 1, 2, 1];

    shogitter_rule!(
        Naname,
        "naname",
        32,
        9,
        ClassicalState,
        NANAME_PIECES,
        &[9, 2, 2, 2, 2, 1, 1, 1],
        reflected_initial(NANAME_INITIAL),
        6,
        0,
        0
    );
    shogitter_rule!(
        Rokuroku,
        "rokuroku",
        149,
        6,
        PlyState,
        STANDARD_PIECES,
        &[6, 1, 1, 1, 1, 1, 1, 1],
        (1..=6)
            .flat_map(|x| [
                ClassicalPiece::make([x, 5], "aa", 0, None),
                ClassicalPiece::make([x, 2], "aa", 1, None),
            ])
            .collect(),
        2,
        12,
        1
    );
    shogitter_rule!(
        Fuseki,
        "fuseki",
        148,
        9,
        PlyState,
        STANDARD_PIECES,
        STANDARD_INVENTORY,
        Vec::new(),
        3,
        40,
        4
    );
    shogitter_rule!(
        Shibori,
        "shibori",
        128,
        9,
        PlyState,
        STANDARD_PIECES,
        STANDARD_INVENTORY,
        standard_initial(9, false),
        3,
        0,
        0
    );
    shogitter_rule!(
        Taihou,
        "taihou",
        141,
        9,
        ClassicalState,
        TAIHOU_PIECES,
        &[5, 2, 2, 2, 1, 1, 2, 1, 1, 1, 1, 1],
        reflected_initial(TAIHOU_INITIAL),
        3,
        0,
        0
    );

    #[cfg(feature = "naname")]
    const NANAME_INITIAL: &[([u16; 2], &str)] = &[
        ([4, 8], "bp"),
        ([5, 7], "bp"),
        ([5, 8], "bp"),
        ([5, 9], "bq"),
        ([6, 6], "bp"),
        ([6, 7], "bp"),
        ([6, 8], "bv"),
        ([6, 9], "br"),
        ([7, 5], "bp"),
        ([7, 6], "bp"),
        ([7, 9], "bs"),
        ([8, 4], "bp"),
        ([8, 5], "bp"),
        ([8, 6], "bu"),
        ([8, 9], "bt"),
        ([9, 5], "bq"),
        ([9, 6], "br"),
        ([9, 7], "bs"),
        ([9, 8], "bt"),
        ([9, 9], "bw"),
    ];

    #[cfg(feature = "taihou")]
    const TAIHOU_INITIAL: &[([u16; 2], &str)] = &[
        ([1, 7], "1b"),
        ([1, 9], "ab"),
        ([2, 8], "ag"),
        ([2, 9], "ac"),
        ([3, 7], "1b"),
        ([3, 8], "0v"),
        ([3, 9], "ad"),
        ([4, 8], "0w"),
        ([4, 9], "ae"),
        ([5, 7], "1b"),
        ([5, 9], "ah"),
        ([6, 8], "0t"),
        ([6, 9], "ae"),
        ([7, 7], "1b"),
        ([7, 8], "0u"),
        ([7, 9], "ad"),
        ([8, 8], "af"),
        ([8, 9], "ac"),
        ([9, 7], "1b"),
        ([9, 9], "ab"),
    ];
}

#[cfg(feature = "fuseki")]
pub use definitions::Fuseki;
#[cfg(feature = "naname")]
pub use definitions::Naname;
#[cfg(feature = "rokuroku")]
pub use definitions::Rokuroku;
#[cfg(feature = "shibori")]
pub use definitions::Shibori;
#[cfg(feature = "taihou")]
pub use definitions::Taihou;

#[cfg(all(
    test,
    any(
        feature = "naname",
        feature = "rokuroku",
        feature = "fuseki",
        feature = "shibori",
        feature = "taihou"
    )
))]
mod tests;
