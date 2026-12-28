//! Pieces, their contact with other seats, the standing of each seat, the open
//! ranks and the turn, seen from each seat. Before training, a network scores
//! like the handmade evaluation.
use super::*;

/// Twenty pieces with a contact, four standings, the ranks, the countdown and
/// the turn.
pub const ROW_CAPACITY: usize = 47;
const BOARD_ROWS: usize = PIECES.len() * 4 * SQUARES;
/// By role, contact (without the empty one) and square.
const CONTACT_START: usize = BOARD_ROWS;
/// A seat playing has three to five pieces and up to two captures.
const PIECE_STATES: usize = ARMY - LOSING_PIECES as usize;
const CAPTURE_STATES: usize = WINNING_CAPTURES as usize;
const STATES: usize = PIECE_STATES * CAPTURE_STATES;
const COUNTDOWN_ROWS: usize = 5;
/// By how many seats play (two to four), role and state.
const STANDINGS: usize = CONTACT_START + 4 * (CONTACTS - 1) * SQUARES;
/// By the best and the worst open rank.
const RANKS: usize = STANDINGS + 3 * 4 * STATES;
const COUNTDOWN: usize = RANKS + 16;
const TURN: usize = COUNTDOWN + COUNTDOWN_ROWS;
const ROWS: usize = TURN + 4;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureLayout {
    rule_id: u32,
    pub feature_hash: u32,
    pub material: Vec<i32>,
    row_capacity: usize,
}

/// `contact` is not 0.
fn contact_row(square: u8, seat: u8, contact: usize, perspective: u8) -> u16 {
    let plane = relative(seat, perspective) * (CONTACTS - 1) + contact - 1;
    (CONTACT_START + plane * SQUARES) as u16 + u16::from(orient(square, perspective))
}
fn standing_row(live: usize, role: usize, state: usize) -> usize {
    STANDINGS + ((live - 2) * 4 + role) * STATES + state
}
fn rank_row(high: u8, low: u8) -> usize {
    RANKS + usize::from(high - 1) * 4 + usize::from(low - 1)
}

impl FeatureLayout {
    pub fn new() -> Result<Self, String> {
        let mut hash = 0x811c9dc5u32;
        let parts = [BOARD_ROWS, CONTACTS, STATES, COUNTDOWN_ROWS, ROWS];
        for &byte in b"FourPlayerNumbers3"
            .iter()
            .chain(&RULE_ID.to_le_bytes())
            .chain(PIECES.iter().flat_map(|id| id.as_bytes()))
            .chain(
                parts
                    .iter()
                    .flat_map(|n| (*n as u32).to_le_bytes())
                    .collect::<Vec<_>>()
                    .iter(),
            )
        {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x01000193);
        }
        // A score is half the sum of the rows.
        let mut material = vec![0; ROWS];
        for contact in 1..CONTACTS {
            let start = usize::from(contact_row(0, 0, contact, 0));
            material[start..start + SQUARES].fill(2 * CONTACT_VALUES[contact]);
        }
        for others in 1..4 {
            for role in 0..4 {
                for state in 0..STATES {
                    let pieces = LOSING_PIECES + 1 + (state / CAPTURE_STATES) as u8;
                    let value = 2 * standing(pieces, (state % CAPTURE_STATES) as u8);
                    material[standing_row(others + 1, role, state)] = if role == 0 {
                        value
                    } else {
                        -value / others as i32
                    };
                }
            }
        }
        for high in 1..4 {
            for low in high + 1..5 {
                material[rank_row(high, low)] = 2 * expected_rank(high, low);
            }
        }
        Ok(Self {
            rule_id: RULE_ID,
            feature_hash: hash,
            material,
            row_capacity: ROW_CAPACITY,
        })
    }

    fn board_row(square: u8, cell: u8, perspective: u8) -> u16 {
        let plane = usize::from(kind(cell)) * 4 + relative(color(cell), perspective);
        (plane * SQUARES) as u16 + u16::from(orient(square, perspective))
    }

    pub fn rows<'a>(
        &'a self,
        position: &'a Position,
        perspective: u8,
    ) -> impl Iterator<Item = u16> + 'a {
        let (rows, count) = Context::new(position).collect(perspective);
        squares(position.occupied())
            .flat_map(move |sq| {
                let cell = position.cells[sq as usize];
                let contact = contact_of(sq, cell, &position.armies, &position.numbers);
                [
                    Some(Self::board_row(sq, cell, perspective)),
                    (contact != 0).then(|| contact_row(sq, color(cell), contact, perspective)),
                ]
            })
            .flatten()
            .chain(rows.into_iter().take(count))
    }

    /// Three buckets of board counts for four and three seats, two for two seats.
    pub fn bucket(&self, position: &Position) -> usize {
        let pieces = usize::from(position.status.counts.iter().sum::<u8>());
        match position.live.count_ones() {
            4 => (20 - pieces.clamp(12, 20)) / 3,
            3 => 3 + ((15 - pieces.clamp(9, 15)) / 2).min(2),
            _ => 6 + usize::from(pieces < 8),
        }
    }

    pub fn perspectives(side: u8) -> [Option<u8>; 2] {
        [Some(side), None]
    }
}

const CONTEXT_ROWS: usize = ROW_CAPACITY - 2 * 4 * ARMY;

/// Everything but the pieces on the board.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Context {
    status: Status,
    live: u8,
    side: u8,
}
impl Context {
    fn new(position: &Position) -> Self {
        Self {
            status: position.status,
            live: position.live,
            side: position.side,
        }
    }
    fn rows(&self, perspective: u8, mut visit: impl FnMut(u16)) {
        let status = &self.status;
        let live = self.live.count_ones() as usize;
        // A finished game has no standings and is never evaluated.
        if live >= 2 {
            for seat in (0..4).filter(|&seat| self.live & seat_bit(seat) != 0) {
                let pieces = usize::from(status.counts[seat as usize] - LOSING_PIECES - 1);
                let captures = usize::from(status.captures[seat as usize]);
                let state = pieces * CAPTURE_STATES + captures;
                visit(standing_row(live, relative(seat, perspective), state) as u16);
            }
            let (high, low) = status.open_ranks();
            visit(rank_row(high, low) as u16);
        }
        if let Some(left) = status.moves_left {
            let left = usize::from(left[self.side as usize]);
            visit((COUNTDOWN + (left / 5).min(COUNTDOWN_ROWS - 1)) as u16);
        }
        visit((TURN + relative(self.side, perspective)) as u16);
    }
    fn collect(&self, perspective: u8) -> ([u16; CONTEXT_ROWS], usize) {
        let mut rows = [0; CONTEXT_ROWS];
        let mut count = 0;
        self.rows(perspective, |row| {
            rows[count] = row;
            count += 1;
        });
        (rows, count)
    }
}

#[derive(Clone, Copy)]
pub struct Delta {
    removed: [(u8, u8); 2 * ARMY],
    removals: u8,
    added: Option<(u8, u8)>,
    /// Square, seat, and the contact before and after the move.
    contacts: [(u8, u8, u8, u8); 4 * ARMY + 1],
    contact_changes: u8,
    before: Context,
    after: Context,
}
impl Delta {
    pub(super) fn new(position: &Position, mv: Move, undo: Undo) -> Self {
        let mut delta = Self {
            removed: [(OFF, EMPTY); 2 * ARMY],
            removals: 0,
            added: None,
            contacts: [(0, 0, 0, 0); 4 * ARMY + 1],
            contact_changes: 0,
            before: Context {
                status: undo.status,
                live: undo.live,
                side: undo.seat,
            },
            after: Context::new(position),
        };
        let mut remove = |square, cell| {
            delta.removed[delta.removals as usize] = (square, cell);
            delta.removals += 1;
        };
        if mv != Move::RESIGN {
            remove(mv.from(), undo.cells.0);
            if undo.cells.1 != EMPTY {
                remove(mv.to, undo.cells.1);
            }
        }
        for &(square, cell) in &undo.removed[..undo.removals as usize] {
            // The moved piece never got a row where it stands.
            if square != mv.to {
                remove(square, cell);
            }
        }
        if mv != Move::RESIGN && position.cells[mv.to as usize] != EMPTY {
            delta.added = Some((mv.to, position.cells[mv.to as usize]));
        }
        delta.compare_contacts(position);
        delta
    }

    fn compare_contacts(&mut self, position: &Position) {
        let (armies, numbers) = (&position.armies, &position.numbers);
        let (mut old_armies, mut old_numbers) = (*armies, *numbers);
        let removed = &self.removed[..self.removals as usize];
        let mut around = 0;
        for &(square, cell) in removed.iter().chain(&self.added) {
            old_armies[color(cell) as usize] ^= BIT[square as usize];
            old_numbers[number(cell) as usize] ^= BIT[square as usize];
            around |= NEAR[square as usize];
        }
        let mut change = |square, cell, before: usize, after: usize| {
            if before != after {
                self.contacts[self.contact_changes as usize] =
                    (square, color(cell), before as u8, after as u8);
                self.contact_changes += 1;
            }
        };
        for &(square, cell) in removed {
            change(
                square,
                cell,
                contact_of(square, cell, &old_armies, &old_numbers),
                0,
            );
        }
        let mut stayed = position.occupied();
        if let Some((square, cell)) = self.added {
            change(square, cell, 0, contact_of(square, cell, armies, numbers));
            stayed &= !BIT[square as usize];
        }
        for square in squares(stayed & around) {
            let cell = position.cells[square as usize];
            change(
                square,
                cell,
                contact_of(square, cell, &old_armies, &old_numbers),
                contact_of(square, cell, armies, numbers),
            );
        }
    }

    pub(super) fn apply<N: Network>(&self, model: &N, seat: u8, acc: &mut N::Accumulator) {
        let mut visit = |row, add| model.update(acc, row, add);
        for &(square, cell) in &self.removed[..self.removals as usize] {
            visit(FeatureLayout::board_row(square, cell, seat), false);
        }
        if let Some((square, cell)) = self.added {
            visit(FeatureLayout::board_row(square, cell, seat), true);
        }
        for &(square, color, before, after) in &self.contacts[..self.contact_changes as usize] {
            for (contact, add) in [(before, false), (after, true)] {
                if contact != 0 {
                    visit(contact_row(square, color, usize::from(contact), seat), add);
                }
            }
        }
        if self.before.status == self.after.status {
            visit((TURN + relative(self.before.side, seat)) as u16, false);
            visit((TURN + relative(self.after.side, seat)) as u16, true);
            return;
        }
        let (before, count) = self.before.collect(seat);
        let before = &before[..count];
        let (after, count) = self.after.collect(seat);
        let after = &after[..count];
        for &row in before.iter().filter(|row| !after.contains(row)) {
            visit(row, false);
        }
        for &row in after.iter().filter(|row| !before.contains(row)) {
            visit(row, true);
        }
    }
}
