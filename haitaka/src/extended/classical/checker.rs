//! Checker Shogi (174). One engine move contains one completed turn.
use super::*;
use crate::extended::path::BoundedPath;

// The starting inventory is 36 pieces. Each jump removes a distinct enemy.
pub(super) const CHECKER_PATH_CAPACITY: usize = 35;
pub type CheckerPath = BoundedPath<CHECKER_PATH_CAPACITY>;
type Bits<R> = <<R as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits;
type MoveFilter<'a, R> = Option<&'a dyn Fn(ClassicalMove<R>) -> bool>;

const SQUARES: usize = <Rect<9, 9> as BoardGeometry>::SQUARES;
const OFF_BOARD: u8 = u8::MAX;
const LANCE: PieceId = PieceId(1);
const KING: usize = 7;

const fn build_landings() -> [u8; SQUARES * SQUARES] {
    let mut landings = [OFF_BOARD; SQUARES * SQUARES];
    let mut from = 0;
    while from < SQUARES {
        let mut victim = 0;
        while victim < SQUARES {
            let x = 2 * (victim / 9) as isize - (from / 9) as isize;
            let y = 2 * (victim % 9) as isize - (from % 9) as isize;
            if x >= 0 && x < 9 && y >= 0 && y < 9 {
                landings[from * SQUARES + victim] = (x * 9 + y) as u8;
            }
            victim += 1;
        }
        from += 1;
    }
    landings
}

static LANDINGS: [u8; SQUARES * SQUARES] = build_landings();

#[derive(Clone, Copy)]
struct Jump {
    to: usize,
    victim: usize,
}

#[derive(Clone, Copy)]
struct CheckerBoard<B> {
    friends: B,
    enemies: B,
    king: B,
    enemy_king: B,
}

struct CapturePaths<'a, R: ClassicalRule> {
    origin: usize,
    path: [[u16; 2]; CHECKER_PATH_CAPACITY],
    safe: bool,
    moves: &'a mut Vec<ClassicalMove<R>>,
    limit: usize,
    keep: MoveFilter<'a, R>,
    stop: &'a mut dyn FnMut() -> bool,
}

impl<R: ClassicalRule> Position<R> {
    fn checker_jumps(
        from: usize,
        mover: Cell,
        occupied: Bits<R>,
        enemies: Bits<R>,
    ) -> impl Iterator<Item = Jump> {
        let lance = mover.piece == LANCE;
        let atoms = R::atoms().unwrap();
        // Only the lance has to find a blocker anywhere along its ray.
        let reach = if lance {
            atoms.attacks(mover.piece, mover.color, from, occupied)
        } else {
            atoms.native_steps(mover.piece, mover.color, from)
        };
        let mut targets = reach.intersection(enemies);
        core::iter::from_fn(move || {
            while let Some(victim) = targets.pop_first() {
                let to = if lance {
                    R::Geometry::offset(victim, 0, if mover.color == 0 { -1 } else { 1 })
                } else {
                    let landing = LANDINGS[from * SQUARES + victim];
                    (landing != OFF_BOARD).then_some(landing as usize)
                };
                if let Some(to) = to.filter(|&to| !occupied.contains(to)) {
                    return Some(Jump { to, victim });
                }
            }
            None
        })
    }

    fn checker_jumps_from(&self, from: usize, mover: Cell) -> impl Iterator<Item = Jump> + use<R> {
        let enemies = self.occupied[(mover.color ^ 1) as usize];
        Self::checker_jumps(
            from,
            mover,
            self.occupied[mover.color as usize].union(enemies),
            enemies,
        )
    }

    /// Decode a jump from a move already accepted by the generator.
    /// The lance lands just beyond its victim; every other piece lands
    /// at twice its native step, which has at least one odd component.
    fn checker_hurdle(mover: Cell, from: [u16; 2], to: [u16; 2]) -> Option<usize> {
        if mover.piece == LANCE {
            let backward = if mover.color == 0 { 1 } else { -1 };
            R::Geometry::offset(Self::idx(to), 0, backward)
        } else if ((from[0] ^ to[0]) | (from[1] ^ to[1])) & 1 == 0 {
            Some((Self::idx(from) + Self::idx(to)) / 2)
        } else {
            None
        }
    }

    pub(super) fn checker_victim(&self, from: usize, to: usize) -> Option<usize> {
        let mover = self.cells[from].unwrap();
        let victim = Self::checker_hurdle(mover, Self::at(from), Self::at(to))?;
        self.occupied[(mover.color ^ 1) as usize]
            .contains(victim)
            .then_some(victim)
    }

    fn checker_board(&self, color: u8) -> CheckerBoard<Bits<R>> {
        CheckerBoard {
            friends: self.occupied[color as usize],
            enemies: self.occupied[(color ^ 1) as usize],
            king: self.kinds[KING * 2 + color as usize],
            enemy_king: self.kinds[KING * 2 + (color ^ 1) as usize],
        }
    }

    pub(super) fn checker_attacked(&self, color: u8) -> bool {
        self.checker_board_attacked(self.checker_board(color))
    }

    fn checker_board_attacked(&self, board: CheckerBoard<Bits<R>>) -> bool {
        let mut sources = board.enemies;
        while let Some(from) = sources.pop_first() {
            if Self::checker_reaches_royal(
                from,
                self.cells[from].unwrap(),
                board.enemies.without(from),
                board.friends,
                board.king,
            ) {
                return true;
            }
        }
        false
    }

    fn checker_reaches_royal(
        from: usize,
        mover: Cell,
        friends: Bits<R>,
        enemies: Bits<R>,
        kings: Bits<R>,
    ) -> bool {
        // Only the origin and the captured victims need clearing. All
        // previous landings were empty before the turn.
        Self::checker_jumps(from, mover, friends.union(enemies), enemies).any(|j| {
            kings.contains(j.victim)
                || Self::checker_reaches_royal(
                    j.to,
                    mover,
                    friends,
                    enemies.without(j.victim),
                    kings,
                )
        })
    }

    fn checker_with_jump<T>(
        &mut self,
        from: usize,
        mover: Cell,
        j: Jump,
        examine: impl FnOnce(&mut Self, usize, Cell) -> T,
    ) -> T {
        let victim = self.cells[j.victim].unwrap();
        self.set_cell_scratch(from, None);
        self.set_cell_scratch(j.victim, None);
        self.set_cell_scratch(j.to, Some(mover));
        let result = examine(self, j.to, victim);
        self.set_cell_scratch(j.to, None);
        self.set_cell_scratch(j.victim, Some(victim));
        self.set_cell_scratch(from, Some(mover));
        result
    }

    /// The reference checks safety before promotion and without applying
    /// nifu to the hypothetical captures that establish the obligation.
    fn checker_safe_jump(
        &self,
        from: usize,
        mover: Cell,
        j: Jump,
        mut board: CheckerBoard<Bits<R>>,
    ) -> bool {
        if board.enemy_king.contains(j.victim) {
            return true;
        }
        board.friends = board.friends.without(from).with(j.to);
        board.enemies.remove(j.victim);
        if board.king.contains(from) {
            board.king = board.king.without(from).with(j.to);
        }
        !self.checker_board_attacked(board)
            || Self::checker_jumps(
                j.to,
                mover,
                board.friends.union(board.enemies),
                board.enemies,
            )
            .any(|next| self.checker_safe_jump(j.to, mover, next, board))
    }

    pub(super) fn checker_requires_capture(&self) -> bool {
        let board = self.checker_board(self.side);
        let mut sources = board.friends;
        while let Some(from) = sources.pop_first() {
            let mover = self.cells[from].unwrap();
            if self
                .checker_jumps_from(from, mover)
                .any(|jump| self.checker_safe_jump(from, mover, jump, board))
            {
                return true;
            }
        }
        false
    }

    pub(super) fn checker_captures(
        &self,
        out: &mut Vec<ClassicalMove<R>>,
        limit: usize,
        keep: MoveFilter<'_, R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        let board = self.checker_board(self.side);
        let mut scratch = None;
        let mut sources = self.occupied[self.side as usize];
        let mut paths = CapturePaths {
            origin: 0,
            path: [[0; 2]; CHECKER_PATH_CAPACITY],
            safe: false,
            moves: out,
            limit,
            keep,
            stop,
        };
        while let Some(from) = sources.pop_first() {
            if (paths.stop)() {
                return None;
            }
            let mover = self.cells[from].unwrap();
            paths.origin = from;
            let can_promote = self.relative_rank(from, mover.color) < R::PROMOTION_RANKS;
            for j in self.checker_jumps_from(from, mover) {
                if !paths.safe {
                    paths.safe = self.checker_safe_jump(from, mover, j, board);
                }
                let scratch = scratch.get_or_insert_with(|| self.clone());
                scratch.checker_capture_path(from, mover, j, 0, can_promote, &mut paths)?;
                if paths.moves.len() >= limit {
                    return Some(paths.safe);
                }
            }
        }
        Some(paths.safe)
    }

    fn checker_capture_path(
        &mut self,
        from: usize,
        mover: Cell,
        j: Jump,
        depth: usize,
        can_promote: bool,
        paths: &mut CapturePaths<'_, R>,
    ) -> Option<()> {
        if (paths.stop)() {
            return None;
        }
        self.checker_with_jump(from, mover, j, |p, to, victim| {
            paths.path[depth] = Self::at(to);
            let rank = p.relative_rank(to, mover.color);
            let def = Self::def(mover);
            let can_promote = can_promote || rank < R::PROMOTION_RANKS;
            let continues = !Self::def(victim).royal
                && p.checker_jumps_from(to, mover)
                    .any(|j| p.checker_safe_jump(to, mover, j, p.checker_board(mover.color)));
            let file_allowed = p.classical_file_allowed(to);
            if continues {
                if file_allowed {
                    for next in p.checker_jumps_from(to, mover) {
                        p.checker_capture_path(to, mover, next, depth + 1, can_promote, paths)?;
                        if paths.moves.len() >= paths.limit {
                            break;
                        }
                    }
                }
            } else {
                let path = CheckerPath::from_steps(&paths.path[..=depth]).unwrap();
                for promotion in [false, true] {
                    if (!promotion && (!file_allowed || rank < def.dead_ranks))
                        || (promotion && (!can_promote || def.promotion.is_none()))
                    {
                        continue;
                    }
                    let mv = ClassicalMove::board_turn(Self::at(paths.origin), path, promotion);
                    if paths.keep.is_none_or(|keep| keep(mv)) {
                        paths.moves.push(mv);
                        if paths.moves.len() >= paths.limit {
                            break;
                        }
                    }
                }
            }
            Some(())
        })
    }

    pub(super) fn checker_capture_value(&self, mut from: [u16; 2], path: &[[u16; 2]]) -> i32 {
        let mover = self.cells[Self::idx(from)].unwrap();
        let enemies = self.occupied[(mover.color ^ 1) as usize];
        let mut value = 0;
        for &to in path {
            let Some(victim) =
                Self::checker_hurdle(mover, from, to).filter(|&at| enemies.contains(at))
            else {
                break;
            };
            value += Self::def(self.cells[victim].unwrap()).value;
            from = to;
        }
        value
    }
}
