use super::*;

type Selected = super::super::compiled::Selected;
type Game = ClassicalGame<Selected>;
type Bits = <<Selected as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits;
const SIZE: u16 = Selected::LOCAL_RANKS as u16;

fn at([x, y, z]: [u16; 3]) -> [u16; 2] {
    [x, (z - 1) * SIZE + y]
}

fn index(square: [u16; 3]) -> usize {
    Position::<Selected>::idx(at(square))
}

fn movement(from: [u16; 3], to: [u16; 3], promotion: bool) -> ClassicalMove<Selected> {
    ClassicalMove::board(at(from), Path::one(at(to)), promotion)
}

fn game(pieces: &[([u16; 3], PieceId, u8)], hand: &[(&str, u16)]) -> Game {
    let wire = WirePosition {
        side_to_move: 0,
        pieces: pieces
            .iter()
            .map(|&(at, piece, color)| place::<SIZE>(at, piece, color))
            .collect(),
        hands: [
            hand.iter().map(|&(id, count)| (id.into(), count)).collect(),
            BTreeMap::new(),
        ],
        state: ClassicalState::default(),
    };
    Game::root(Position::from_wire(&wire).unwrap())
}

#[test]
fn start_position_and_nnue_rows() {
    let mut start = Game::start();
    let expected = if SIZE == 9 { 372 } else { 40 };
    assert_eq!(start.current().to_wire().pieces.len(), expected);
    assert_eq!(start.perft(1), if SIZE == 9 { 424 } else { 72 });
    assert_eq!(
        Game::parse(&start.to_json()).unwrap().position_hash(),
        start.position_hash()
    );
    let layout = nnue::FeatureLayout::<Selected>::new().unwrap();
    let black: Vec<_> = layout.rows(start.current(), 0).collect();
    let white: Vec<_> = layout.rows(start.current(), 1).collect();
    assert_eq!(black.len(), expected);
    assert_eq!(white.len(), expected);
    assert!(
        black
            .iter()
            .chain(&white)
            .all(|&row| usize::from(row) < layout.material.len())
    );
}

#[test]
fn rook_rectangles_and_asymmetric_bishop_faces() {
    let table = Selected::layered_attacks().unwrap();
    let from = index([1, 1, 1]);
    let to = index([4, 4, 3]);
    let blocking = Bits::EMPTY.with(index([3, 3, 1]));
    assert!(table.reaches(BISHOP, 0, from, to, Bits::EMPTY));
    assert!(!table.reaches(BISHOP, 0, from, to, blocking));
    assert!(table.reaches(BISHOP, 0, to, from, blocking));
    // With three equal displacements, any of the three faces can block.
    assert!(!table.reaches(
        BISHOP,
        0,
        from,
        index([4, 4, 4]),
        Bits::EMPTY.with(index([1, 3, 3]))
    ));
    let rook_to = index([4, 4, 1]);
    assert!(table.reaches(ROOK, 0, from, rook_to, Bits::EMPTY));
    assert!(!table.reaches(ROOK, 0, from, rook_to, blocking));
    assert!(!table.reaches(ROOK, 0, from, to, Bits::EMPTY));
    let adjacent = index([2, 2, 1]);
    let orthogonal_blocker = Bits::EMPTY.with(index([1, 2, 1]));
    assert!(!table.reaches(ROOK, 0, from, adjacent, orthogonal_blocker));
    assert!(table.reaches(PieceId(13), 0, from, adjacent, orthogonal_blocker));
}

#[test]
fn batched_slider_attacks_match_destination_checks() {
    use rand::{Rng, SeedableRng, rngs::StdRng};

    let table = Selected::layered_attacks().unwrap();
    let mut rng = StdRng::seed_from_u64(301);
    for occupancy_probability in [0.10, 0.50] {
        let mut occupied = Bits::EMPTY;
        for square in 0..Bits::BITS {
            if rng.random_bool(occupancy_probability) {
                occupied.insert(square);
            }
        }
        for from in (0..Bits::BITS).step_by(7) {
            for piece in [BISHOP, ROOK, PieceId(12), PieceId(13)] {
                for allowed in [Bits::FULL, occupied, occupied.complement()] {
                    let attacks = table.attacks(piece, 0, from, occupied, allowed);
                    for to in 0..Bits::BITS {
                        let expected =
                            allowed.contains(to) && table.reaches(piece, 0, from, to, occupied);
                        assert_eq!(attacks.contains(to), expected, "{piece:?}: {from} -> {to}");
                    }
                }
            }
        }
    }
}

#[test]
fn king_safety_tracks_rectangle_blockers() {
    let king = PieceId(7);
    let position = game(
        &[
            ([4, 4, 3], king, 0),
            ([SIZE, 1, SIZE], king, 1),
            ([2, 2, 3], ROOK, 1),
            ([3, 3, 3], PieceId(6), 0),
        ],
        &[],
    );
    let moves = position.moves();
    assert!(!moves.contains(&movement([3, 3, 3], [3, 3, 4], false)));
    assert!(moves.contains(&movement([3, 3, 3], [3, 2, 3], false)));
}

#[test]
fn captures_demote_and_drops_use_local_ranks_and_files() {
    let king = PieceId(7);
    let mut game = game(
        &[
            ([1, SIZE, 1], king, 0),
            ([SIZE, 1, SIZE], king, 1),
            ([2, 3, 2], ROOK, 0),
            ([2, 3, 4], PieceId(11), 1),
            ([2, 2, 3], PAWN, 0),
        ],
        &[("aa", 1)],
    );
    let moves = game.moves();
    assert!(!moves.contains(&ClassicalMove::drop_with_color(PAWN, at([2, 3, 3]), None)));
    assert!(!moves.contains(&ClassicalMove::drop_with_color(PAWN, at([2, 1, 4]), None)));
    assert!(moves.contains(&ClassicalMove::drop_with_color(PAWN, at([2, 3, 5]), None)));
    assert!(!moves.contains(&movement([2, 2, 3], [2, 1, 3], false)));
    assert!(moves.contains(&movement([2, 2, 3], [2, 1, 3], true)));
    let layout = nnue::FeatureLayout::<Selected>::new().unwrap();
    let mv = movement([2, 3, 2], [2, 3, 4], false);
    let before = game.current().clone();
    game.play(mv).unwrap();
    assert_eq!(game.current().to_wire().hands[0].get("ad"), Some(&1));
    let mut rows: [Vec<_>; 2] =
        std::array::from_fn(|side| layout.rows(&before, side as u8).collect());
    layout.update(&before, game.current(), mv, |side, feature, add| {
        if add {
            rows[side].push(feature);
        } else {
            let index = rows[side].iter().position(|&row| row == feature).unwrap();
            rows[side].swap_remove(index);
        }
    });
    for (side, rows) in rows.iter_mut().enumerate() {
        let mut expected: Vec<_> = layout.rows(game.current(), side as u8).collect();
        rows.sort_unstable();
        expected.sort_unstable();
        assert_eq!(*rows, expected);
    }
}

#[test]
fn pawn_drop_mate_is_illegal() {
    let king = PieceId(7);
    let mut pieces = vec![([1, 3, 1], king, 0), ([1, 1, 1], king, 1)];
    for (x, y, z) in [
        (1, 1, 2),
        (2, 1, 1),
        (2, 1, 2),
        (1, 2, 2),
        (2, 2, 1),
        (2, 2, 2),
    ] {
        pieces.push(([x, y, z], PAWN, 1));
    }
    let drop = ClassicalMove::drop_with_color(PAWN, at([1, 2, 1]), None);
    assert!(!game(&pieces, &[("aa", 1)]).moves().contains(&drop));
    pieces.remove(2); // Empty [1, 1, 2] is now an escape.
    assert!(game(&pieces, &[("aa", 1)]).moves().contains(&drop));
}

#[cfg(feature = "minishogi-3d")]
#[test]
fn knight_can_land_outside_the_promotion_zone_on_the_penultimate_rank() {
    let king = PieceId(7);
    let knight = PieceId(2);
    let mut game = game(
        &[
            ([1, 5, 1], king, 0),
            ([5, 1, 5], king, 1),
            ([2, 4, 2], knight, 0),
        ],
        &[("ac", 1)],
    );
    let mv = movement([2, 4, 2], [3, 2, 3], false);
    assert!(
        !game
            .moves()
            .contains(&ClassicalMove::drop_with_color(knight, at([3, 2, 3]), None))
    );
    assert!(!game.moves().contains(&movement([2, 4, 2], [3, 2, 3], true)));
    game.play(mv).unwrap();
    assert!(Game::parse(&game.to_json()).is_ok());
}
