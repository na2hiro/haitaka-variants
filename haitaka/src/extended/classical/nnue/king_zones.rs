//! Features of the 5x5x5 board that depend on where the own king stands.
//!
//! The pieces move alike in x and z, so mirroring either axis or swapping the two
//! changes nothing. Every perspective is turned until its king stands in one
//! corner wedge of its layer, then the ordinary rows repeat for each king zone.
use serde::Serialize;

const N: usize = 5;
const SQUARES: usize = N * N * N;
const SYMMETRIES: usize = 8;
const ZONES: usize = 8;

/// The zone of a king that stands `u >= v` steps off the central lines, on
/// rank `y` seen from its own side (4 is the rank it starts on).
const fn zone(u: usize, v: usize, y: usize) -> u8 {
    match (y, u, v) {
        (4, 0, _) => 0,
        (4, 1, 0) => 1,
        (4, 1, _) => 2,
        (4, 2, 2) => 4,
        (4, _, _) => 3,
        (3, 2, _) => 6,
        (3, _, _) => 5,
        _ => 7,
    }
}

const fn turned(square: usize, symmetry: usize) -> usize {
    let [mut x, mut z, y] = [square / (N * N), square / N % N, square % N];
    if symmetry & 1 != 0 {
        x = N - 1 - x;
    }
    if symmetry & 2 != 0 {
        z = N - 1 - z;
    }
    if symmetry & 4 != 0 {
        (x, z) = (z, x);
    }
    (x * N + z) * N + y
}

/// How one side looks at the board: its king's zone and the turned board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KingView {
    zone: u8,
    symmetry: u8,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KingZones {
    /// Rows of one zone, which are the rows of the layout without zones.
    base: usize,
    /// Rows of the own king in the layout without zones.
    king_start: usize,
    /// By the square of the own king, as its player sees it.
    zone: Vec<u8>,
    symmetry: Vec<u8>,
    /// By symmetry and row of the layout without zones.
    turned_rows: Vec<u16>,
}

impl KingZones {
    pub const COUNT: usize = ZONES;

    /// `board_rows` leading rows hold `SQUARES` rows per piece and side.
    pub fn new(base: usize, board_rows: usize, king_start: usize) -> Self {
        let (zone, symmetry) = (0..SQUARES)
            .map(|square| {
                let [x, z, y] = [square / (N * N), square / N % N, square % N];
                let (u, v) = (x.abs_diff(N / 2), z.abs_diff(N / 2));
                let symmetry =
                    u8::from(x > N / 2) | u8::from(z > N / 2) << 1 | u8::from(u < v) << 2;
                (zone(u.max(v), u.min(v), y), symmetry)
            })
            .unzip();
        let turned_rows = (0..SYMMETRIES)
            .flat_map(|symmetry| {
                (0..base).map(move |row| {
                    let row = if row < board_rows {
                        row - row % SQUARES + turned(row % SQUARES, symmetry)
                    } else {
                        row
                    };
                    row as u16
                })
            })
            .collect();
        Self {
            base,
            king_start,
            zone,
            symmetry,
            turned_rows,
        }
    }

    pub fn hash_bytes(&self) -> impl Iterator<Item = u8> + '_ {
        (*b"KingZones1")
            .into_iter()
            .chain(self.zone.iter().copied())
            .chain(self.symmetry.iter().copied())
    }

    /// The view of a side whose king stands on `square`, as that side sees it.
    #[inline]
    pub fn view(&self, square: usize) -> KingView {
        KingView {
            zone: self.zone[square],
            symmetry: self.symmetry[square],
        }
    }

    /// The entry of the king in the rule's list of pieces.
    #[inline]
    pub fn king(&self) -> usize {
        self.king_start / (2 * SQUARES)
    }

    #[inline]
    pub fn row(&self, view: KingView, row: u16) -> u16 {
        let turned = self.turned_rows[usize::from(view.symmetry) * self.base + usize::from(row)];
        (usize::from(view.zone) * self.base) as u16 + turned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kings_turn_into_one_wedge_and_keep_their_zone() {
        let zones = KingZones::new(SQUARES, SQUARES, 0);
        let mut used = [false; ZONES];
        for square in 0..SQUARES {
            let view = zones.view(square);
            let to = turned(square, usize::from(view.symmetry));
            let [x, z] = [to / (N * N), to / N % N];
            assert!(x <= z && z <= N / 2);
            assert_eq!(to % N, square % N);
            assert_eq!(zones.view(to).zone, view.zone);
            assert_eq!(usize::from(zones.row(view, square as u16)) % SQUARES, to);
            used[usize::from(view.zone)] = true;
        }
        assert_eq!(used, [true; ZONES]);
        for symmetry in 0..SYMMETRIES {
            let mut seen: Vec<_> = (0..SQUARES).map(|s| turned(s, symmetry)).collect();
            seen.sort_unstable();
            assert!(seen.into_iter().eq(0..SQUARES));
        }
    }
}
