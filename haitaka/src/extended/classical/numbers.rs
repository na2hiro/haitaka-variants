//! けろりんむら (120) and めだまがえる (121): five numbered pieces a side on a
//! 7×7 board. Every piece steps like a king and captures only the number one
//! below its own (① captures ⑤). Three captures win. Captured pieces leave the
//! game, so the missing pieces on the board count the captures.
use super::*;

type Bits<R> = <<R as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits;
const RING: usize = 5;
/// A side with this many pieces has lost three.
const DEFEATED: u32 = 2;
/// Goals that win, and the plies a two-all game may last without a capture.
const GOALS: u32 = 3;
const TWO_ALL_PLIES: usize = 50;
/// Handcrafted scores of zero to two captures and goals, of each rank gained,
/// each step closer to a prey or to the centre, and of the move. Tuned by
/// self-play: +107 Elo (けろりんむら) and +636 (めだまがえる) over material.
const CAPTURES: [i32; 3] = [0, 300, 900];
const GOAL_SCORES: [i32; 3] = [0, 300, 900];
const ADVANCE: i16 = 40;
const CHASE: i16 = 8;
const CENTRE: i16 = 4;
const TEMPO: i32 = 10;

pub struct NumberTables<B: 'static> {
    /// King steps, without the squares no piece may enter.
    steps: [B; 49],
    /// Each color's farthest rank, where its pieces lock and count as goals.
    /// Empty without the goal rule.
    goals: [B; 2],
    /// The goal rule (けろりんむら); otherwise the two-all rules (めだまがえる).
    goal_rule: bool,
    /// Handcrafted score of an unlocked piece's square, by color.
    place: [[i16; 49]; 2],
    /// Handcrafted score of a piece's closeness to its prey.
    chase: [[i16; 49]; 49],
}

/// Counts position keys by their low bits, so a count is never too low.
/// Captures are rare here, and scanning a long history for a repetition at
/// every node took up to half of the search time.
#[derive(Clone)]
pub(super) struct KeyCounts(Vec<u16>);

impl KeyCounts {
    const SLOTS: usize = 4096;

    pub(super) fn new(enabled: bool, key: u64) -> Self {
        let mut counts = Self(vec![0; if enabled { Self::SLOTS } else { 0 }]);
        if enabled {
            counts.add(key);
        }
        counts
    }

    #[inline]
    fn slot(&mut self, key: u64) -> &mut u16 {
        &mut self.0[key as usize % Self::SLOTS]
    }

    #[inline]
    pub(super) fn add(&mut self, key: u64) {
        *self.slot(key) += 1;
    }

    #[inline]
    pub(super) fn remove(&mut self, key: u64) {
        *self.slot(key) -= 1;
    }

    /// An upper bound on the occurrences of `key`.
    #[inline]
    pub(super) fn at_most(&self, key: u64) -> u16 {
        self.0[key as usize % Self::SLOTS]
    }
}

/// The numbers `prey` can be captured by, as a five-bit set.
const fn hunters(prey: u32) -> u32 {
    ((prey << 1) | (prey >> (RING - 1))) & ((1 << RING) - 1)
}

impl<R: ClassicalRule> Position<R> {
    #[inline]
    fn number(cell: Cell) -> usize {
        cell.piece.0 as usize % RING
    }

    /// `color`'s pieces that can be captured, by number.
    #[inline]
    fn number_prey(&self, tables: &NumberTables<Bits<R>>, color: u8) -> [Bits<R>; RING] {
        let mut prey = [Bits::<R>::EMPTY; RING];
        let color = color as usize;
        let mut pieces = self.occupied[color].intersection(tables.goals[color].complement());
        while let Some(at) = pieces.pop_first() {
            prey[Self::number(self.cells[at].unwrap())].insert(at);
        }
        prey
    }

    fn number_set(&self, color: u8) -> u32 {
        let mut pieces = self.occupied[color as usize];
        let mut set = 0;
        while let Some(at) = pieces.pop_first() {
            set |= 1 << Self::number(self.cells[at].unwrap());
        }
        set
    }

    /// Three captures, three goals, or a two-all game someone cannot win.
    pub(super) fn number_outcome(&self) -> Outcome {
        let tables = R::NUMBERS.unwrap();
        let count = [self.occupied[0].count(), self.occupied[1].count()];
        for color in 0..2 {
            if count[color ^ 1] <= DEFEATED {
                return Outcome::win(color as u8);
            }
            if tables.goal_rule
                && self.occupied[color]
                    .intersection(tables.goals[color])
                    .count()
                    >= GOALS
            {
                return Outcome::win(color as u8);
            }
        }
        if tables.goal_rule || count != [DEFEATED + 1; 2] {
            return Outcome::ONGOING;
        }
        let sets = [self.number_set(0), self.number_set(1)];
        let can_capture = [0, 1].map(|color| sets[color] & hunters(sets[color ^ 1]) != 0);
        match can_capture {
            [true, true] => Outcome::ONGOING,
            [false, false] => Outcome::DRAW,
            [black, _] => Outcome::win(u8::from(!black)),
        }
    }

    /// Legal moves in ascending order. `TACTICAL` keeps captures and goals.
    pub(super) fn number_moves<const TACTICAL: bool>(&self) -> Vec<ClassicalMove<R>> {
        let tables = R::NUMBERS.unwrap();
        let side = self.side as usize;
        let own = self.occupied[side];
        let goals = tables.goals[side];
        let mut quiet = own.union(self.occupied[side ^ 1]).complement();
        if TACTICAL {
            quiet = quiet.intersection(goals);
        }
        let prey = self.number_prey(tables, self.side ^ 1);
        let mut out = Vec::with_capacity(if TACTICAL { 8 } else { 48 });
        let mut pieces = own.intersection(goals.complement());
        while let Some(from) = pieces.pop_first() {
            let cell = self.cells[from].unwrap();
            let captures = prey[(Self::number(cell) + RING - 1) % RING];
            let mut targets = tables.steps[from].intersection(quiet.union(captures));
            while let Some(to) = targets.pop_first() {
                let mv = |promotion| {
                    ClassicalMove::board(Self::at(from), Path::one(Self::at(to)), promotion)
                };
                out.push(mv(false));
                if Self::def(cell).promotion.is_some() && captures.contains(to) {
                    out.push(mv(true));
                }
            }
        }
        out
    }

    /// Whether `color`'s opponent would win at once if it were its turn.
    pub(super) fn number_threatened(&self, color: u8) -> bool {
        let tables = R::NUMBERS.unwrap();
        let (own, enemy) = (color as usize, (color ^ 1) as usize);
        let hunters = self.occupied[enemy].intersection(tables.goals[enemy].complement());
        if self.occupied[own].count() == DEFEATED + 1 {
            let mut pieces = self.occupied[own].intersection(tables.goals[own].complement());
            while let Some(at) = pieces.pop_first() {
                let number = (Self::number(self.cells[at].unwrap()) + 1) % RING;
                let mut near = tables.steps[at].intersection(hunters);
                while let Some(from) = near.pop_first() {
                    if Self::number(self.cells[from].unwrap()) == number {
                        return true;
                    }
                }
            }
        }
        if !tables.goal_rule
            || self.occupied[enemy]
                .intersection(tables.goals[enemy])
                .count()
                < GOALS - 1
        {
            return false;
        }
        // A capture on the goal rank is rare enough to leave to the search.
        let mut open =
            tables.goals[enemy].intersection(self.occupied[0].union(self.occupied[1]).complement());
        while let Some(at) = open.pop_first() {
            if tables.steps[at].intersects(&hunters) {
                return true;
            }
        }
        false
    }

    /// Handcrafted score for the side to move: captures, goals and progress
    /// towards them, and each piece's distance from its nearest prey.
    pub(super) fn number_evaluate(&self) -> i32 {
        let tables = R::NUMBERS.unwrap();
        let mut score = [TEMPO, 0];
        // Unlocked pieces by color and number.
        let mut squares = [[[0u8; RING]; RING]; 2];
        let mut count = [[0usize; RING]; 2];
        for perspective in 0..2 {
            let color = self.side as usize ^ perspective;
            let mut pieces = self.occupied[color];
            let taken = RING.saturating_sub(pieces.count() as usize);
            score[perspective ^ 1] += CAPTURES[taken.min(2)];
            if tables.goal_rule {
                let goals = pieces.intersection(tables.goals[color]);
                score[perspective] += GOAL_SCORES[(goals.count() as usize).min(2)];
                pieces = pieces.intersection(goals.complement());
            }
            while let Some(at) = pieces.pop_first() {
                score[perspective] += i32::from(tables.place[color][at]);
                let number = Self::number(self.cells[at].unwrap());
                let slot = &mut count[perspective][number];
                squares[perspective][number][*slot] = at as u8;
                *slot += 1;
            }
        }
        for (own, score) in score.iter_mut().enumerate() {
            for number in 0..RING {
                let prey = (number + RING - 1) % RING;
                let targets = &squares[own ^ 1][prey][..count[own ^ 1][prey]];
                for &at in &squares[own][number][..count[own][number]] {
                    let chase = &tables.chase[at as usize];
                    let nearest = targets.iter().map(|&target| chase[target as usize]).max();
                    *score += i32::from(nearest.unwrap_or(0));
                }
            }
        }
        score[0] - score[1]
    }

    /// Ordering value of a move onto the goal rank.
    pub(super) fn number_goal_value(&self, to: usize) -> i32 {
        let tables = R::NUMBERS.unwrap();
        if tables.goals[self.side as usize].contains(to) {
            100
        } else {
            0
        }
    }
}

impl<R: ClassicalRule> ClassicalGame<R> {
    /// The fifty-ply limit of a two-all game, then fourfold repetition, which
    /// a side loses if it kept attacking a piece that kept running away.
    pub(super) fn number_history_outcome(&self) -> Outcome {
        let tables = R::NUMBERS.unwrap();
        let current = self.current();
        let latest = self.history.len() - 1;
        let counts = |p: &Position<R>| [p.occupied[0].count(), p.occupied[1].count()];
        let count = counts(current);
        // Shogitter starts looking after ply 51; two-all takes four captures.
        if !tables.goal_rule
            && latest >= TWO_ALL_PLIES + 2
            && count == [DEFEATED + 1; 2]
            && counts(&self.history[latest - TWO_ALL_PLIES]) == count
        {
            return Outcome::DRAW;
        }
        if self.repeats.at_most(current.key) < 4 {
            return Outcome::ONGOING;
        }
        let mut earlier = 0;
        let mut at = latest;
        while at >= 2 {
            at -= 2;
            let position = &self.history[at];
            if counts(position) != count {
                return Outcome::ONGOING;
            }
            if position.key == current.key && position == current {
                earlier += 1;
                if earlier == 3 {
                    return self.number_repetition(at);
                }
            }
        }
        Outcome::ONGOING
    }

    /// Judge the repetition whose first position is `history[first]`.
    fn number_repetition(&self, first: usize) -> Outcome {
        let latest = self.history.len() - 1;
        debug_assert_eq!(self.played.len(), latest);
        // The move into the first position already counts as an attack.
        let turns = first.max(1)..latest;
        for victim in [self.current().side, self.current().side ^ 1] {
            if turns
                .clone()
                .filter(|&at| self.history[at].side == victim)
                .all(|at| self.number_escapes(at))
            {
                return Outcome::win(victim);
            }
        }
        Outcome::DRAW
    }

    /// Whether the piece that moved into `history[at]` attacked the piece that
    /// moved next, and that move left its reach.
    fn number_escapes(&self, at: usize) -> bool {
        let tables = R::NUMBERS.unwrap();
        let position = &self.history[at];
        let ClassicalMove::Move { from, .. } = self.played[at] else {
            return false;
        };
        let attacker = Position::<R>::idx(self.played[at - 1].destination());
        let victim = Position::<R>::idx(from);
        let reach = tables.steps[attacker];
        let number = |square: usize| Position::<R>::number(position.cells[square].unwrap());
        reach.contains(victim)
            && number(attacker) == (number(victim) + 1) % RING
            && !reach.contains(Position::<R>::idx(self.played[at].destination()))
    }
}

#[cfg(any(feature = "kerorinmura", feature = "medamagaeru"))]
mod rules {
    use super::*;
    use haitaka_types::fixed_bitboard::ScalarBitBoard;

    type Board = ScalarBitBoard<u64, 49>;

    /// King steps from `a` to `b` on an empty board.
    const fn steps_between(a: usize, b: usize) -> i16 {
        let (files, ranks) = ((a / 7).abs_diff(b / 7), (a % 7).abs_diff(b % 7));
        (if files > ranks { files } else { ranks }) as i16
    }

    /// `closed`: squares no piece may enter.
    const fn tables(goal_rule: bool, closed: u64) -> NumberTables<Board> {
        let mut steps = [Board::new(0); 49];
        let mut place = [[0i16; 49]; 2];
        let mut chase = [[0i16; 49]; 49];
        let mut from = 0usize;
        while from < 49 {
            let mut set = 0u64;
            let mut to = 0usize;
            while to < 49 {
                let distance = steps_between(from, to);
                if distance == 1 {
                    set |= 1 << to;
                }
                chase[from][to] = (6 - distance) * CHASE;
                to += 1;
            }
            place[0][from] = if goal_rule {
                (6 - (from % 7) as i16) * ADVANCE
            } else {
                -steps_between(from, 24) * CENTRE
            };
            // The half-turn of the first player's square.
            place[1][48 - from] = place[0][from];
            steps[from] = Board::new(set & !closed);
            from += 1;
        }
        let mut first_rank = 0u64;
        if goal_rule {
            let mut file = 0;
            while file < 7 {
                first_rank |= 1 << (file * 7);
                file += 1;
            }
        }
        NumberTables {
            steps,
            goals: [Board::new(first_rank), Board::new(first_rank << 6)],
            goal_rule,
            place,
            chase,
        }
    }

    macro_rules! number_rule {
        (
            $name:ident, $feature:literal, $id:literal, $rank:literal,
            $pieces:expr, $initial:expr, $tables:expr
        ) => {
            #[cfg(feature = $feature)]
            #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
            pub struct $name;

            #[cfg(feature = $feature)]
            impl CaptureRoyalRule for $name {
                type Geometry = Rect<7, 7>;
                type State = ClassicalState;
                type Hands = NoHands;
                type Placement = ClassicalPiece;
                atom_tables!(7, 7, false);
                const ID: u32 = $id;
                const PIECES: &'static [PieceDef] = $pieces;
                const INVENTORY: &'static [usize] = &[1; RING];
                const INVENTORY_MULTIPLIER: usize = 1;
                const PROMOTION_RANKS: usize = 0;
                const ALLOW_NO_ROYALS: bool = true;

                fn validate_position(position: &Position<Self>) -> Result<(), String> {
                    let tables = Self::NUMBERS.unwrap();
                    let occupied = position.occupied[0].union(position.occupied[1]);
                    // Every open square is a step from some neighbor.
                    let open = tables
                        .steps
                        .iter()
                        .fold(Board::EMPTY, |all, steps| all.union(*steps));
                    if occupied.intersects(&open.complement()) {
                        return Err("piece on a square no piece may enter".into());
                    }
                    Ok(())
                }

                /// Pieces of files 2–6 on the first player's side; the second
                /// player's setup is its half-turn.
                fn initial() -> Vec<ClassicalPiece> {
                    let row: [&str; 5] = $initial;
                    (2..=6)
                        .zip(row)
                        .flat_map(|(x, id)| {
                            [
                                ClassicalPiece::make([x, 8 - $rank], id, 0, None),
                                ClassicalPiece::make([8 - x, $rank], id, 1, None),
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
                const ONLY_KINGS: bool = false;
                const FORCED: bool = false;
                const LION: bool = false;
                const UCHIFU: Option<PieceId> = None;
                const SORTED_MOVES: bool = true;
                const NUMBERS: Option<&'static NumberTables<Board>> = {
                    const TABLES: NumberTables<Board> = $tables;
                    Some(&TABLES)
                };

                fn continuation(
                    _: PieceId,
                    _: (isize, isize),
                ) -> Option<&'static [(isize, isize)]> {
                    None
                }
            }
        };
    }

    macro_rules! number_pieces {
        ($($id:literal $base:literal $promotion:expr),* $(,)?) => {
            &[$(piece!($id, KING, &[], $promotion, $base, false, 0, 300)),*]
        };
    }

    number_rule!(
        Kerorinmura,
        "kerorinmura",
        120,
        1,
        number_pieces!("zb" 0 None, "zc" 1 None, "zd" 2 None, "ze" 3 None, "zf" 4 None),
        ["zf", "zd", "zb", "zc", "ze"],
        // Fortresses on files 1, 3, 5 and 7 of the middle rank.
        tables(true, 1 << 3 | 1 << 17 | 1 << 31 | 1 << 45)
    );
    // A promoted piece counts one higher, so the faces of ① to ⑤ are ② to ⑤, ①.
    number_rule!(
        Medamagaeru,
        "medamagaeru",
        121,
        2,
        number_pieces!(
            "zn" 0 Some(PieceId(6)),
            "zo" 1 Some(PieceId(7)),
            "zp" 2 Some(PieceId(8)),
            "zq" 3 Some(PieceId(9)),
            "zr" 4 Some(PieceId(5)),
            "zs" 4 None,
            "zt" 0 None,
            "zu" 1 None,
            "zv" 2 None,
            "zw" 3 None,
        ),
        ["zr", "zp", "zn", "zo", "zq"],
        tables(false, 0)
    );
}

#[cfg(any(feature = "kerorinmura", feature = "medamagaeru"))]
pub use rules::*;

#[cfg(all(test, any(feature = "kerorinmura", feature = "medamagaeru")))]
mod tests;
