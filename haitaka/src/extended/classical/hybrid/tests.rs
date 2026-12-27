use super::*;
use crate::extended::classical::nnue::FeatureLayout;
use std::collections::BTreeSet;

fn game<R: ClassicalRule>(
    side: u8,
    pieces: &[([u16; 2], &str, u8)],
    state: R::State,
    hands: [BTreeMap<String, u16>; 2],
) -> ClassicalGame<R> {
    ClassicalGame::root(
        Position::<R>::from_wire(&WirePosition {
            side_to_move: side,
            pieces: pieces
                .iter()
                .map(|&(at, piece, color)| ClassicalPiece::make(at, piece, color, None))
                .collect(),
            hands,
            state,
        })
        .unwrap(),
    )
}

fn mv<R: ClassicalRule>(from: [u16; 2], to: [u16; 2]) -> ClassicalMove<R> {
    ClassicalMove::board(from, Path::one(to), false)
}

fn cell<R: ClassicalRule>(game: &ClassicalGame<R>, at: [u16; 2]) -> Option<(&'static str, u8)> {
    game.current().cells[Position::<R>::idx(at)].map(|c| (Position::<R>::def(c).id, c.color))
}

fn play<R: ClassicalRule>(game: &mut ClassicalGame<R>, mv: ClassicalMove<R>) {
    let layout = FeatureLayout::new().unwrap();
    let before = game.current().clone();
    game.push(mv);
    game.pop();
    assert_eq!(game.current(), &before);
    game.play(mv).unwrap();
    assert_eq!(
        ClassicalGame::<R>::parse(&game.to_json())
            .unwrap()
            .current(),
        game.current()
    );
    let mut rows: [BTreeSet<_>; 2] =
        std::array::from_fn(|color| layout.rows(&before, color as u8).collect());
    layout.update(&before, game.current(), mv, |color, row, add| {
        if add {
            assert!(rows[color].insert(row));
        } else {
            assert!(rows[color].remove(&row));
        }
    });
    for (color, rows) in rows.into_iter().enumerate() {
        assert_eq!(rows, layout.rows(game.current(), color as u8).collect());
    }
}

#[test]
fn en_passant_enters_reserve_and_expires() {
    let mut state = ChessState::default();
    state
        .double_step
        .set(Position::<ShogiVsChess>::idx([3, 7]), true);
    let mut game = game::<ShogiVsChess>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([5, 1], "yl", 1),
            ([3, 7], "ki", 0),
            ([4, 5], "ki", 1),
        ],
        state,
        Default::default(),
    );
    play(&mut game, mv([3, 7], [3, 5]));
    let en_passant = mv([4, 5], [3, 6]);
    assert!(
        game.tactical_moves(&mut || false)
            .unwrap()
            .contains(&en_passant)
    );
    let mut expired = game.clone();
    play(&mut expired, mv([5, 1], [6, 1]));
    play(&mut expired, mv([9, 9], [9, 8]));
    assert!(!expired.moves().contains(&en_passant));
    play(&mut game, en_passant);
    assert_eq!(cell(&game, [3, 5]), None);
    assert_eq!(game.current().hands.count(1, CHESS_PAWN), 1);
    assert_eq!(game.current().state.en_passant, None);
}

#[test]
fn chess_castling_checks_transit_and_moves_the_rook() {
    let pieces = [
        ([8, 9], "ah", 0),
        ([5, 1], "yl", 1),
        ([2, 1], "vo", 1),
        ([9, 1], "vo", 1),
    ];
    let state = ChessState {
        castling: [true; 2],
        ..ChessState::default()
    };
    let start = game::<ShogiVsChess>(1, &pieces, state, Default::default());
    for (destination, rook_home, rook_to) in [(3, 2, 4), (7, 9, 6)] {
        let mut castled = start.clone();
        play(&mut castled, mv([5, 1], [destination, 1]));
        assert_eq!(cell(&castled, [rook_home, 1]), None);
        assert_eq!(cell(&castled, [rook_to, 1]), Some(("vo", 1)));
        assert_eq!(castled.current().state.castling, [false; 2]);
    }
    let mut returned = start;
    play(&mut returned, mv([2, 1], [2, 2]));
    play(&mut returned, mv([8, 9], [8, 8]));
    play(&mut returned, mv([2, 2], [2, 1]));
    assert_eq!(returned.current().state.castling, [false, true]);

    let mut attacked = pieces.to_vec();
    attacked.push(([4, 5], "ag", 0));
    let attacked = game::<ShogiVsChess>(1, &attacked, state, Default::default());
    assert!(!attacked.moves().contains(&mv([5, 1], [3, 1])));
    assert!(attacked.moves().contains(&mv([5, 1], [7, 1])));
}

#[test]
fn chess_pawn_underpromotes_and_returns_as_pawn() {
    let mut game = game::<ShogiVsChess>(
        1,
        &[
            ([9, 9], "ah", 0),
            ([5, 1], "yl", 1),
            ([3, 8], "ki", 1),
            ([4, 9], "ag", 0),
        ],
        ChessState::default(),
        Default::default(),
    );
    let (from, to) = ([3, 8], [3, 9]);
    assert!(!game.moves().contains(&mv(from, to)));
    for choice in ChessPromotion::ALL {
        assert!(
            game.moves()
                .contains(&ClassicalMove::chess_promotion(from, to, choice))
        );
    }
    play(
        &mut game,
        ClassicalMove::chess_promotion(from, to, ChessPromotion::Knight),
    );
    assert_eq!(cell(&game, to), Some(("0k", 1)));
    play(&mut game, mv([4, 9], to));
    assert_eq!(game.current().hands.count(0, CHESS_PAWN), 1);
}

#[test]
fn go_captures_a_connected_group_including_a_royal() {
    let mut game = game::<ShogiVsGo>(
        1,
        &[
            ([9, 9], "ah", 1),
            ([1, 1], "ah", 0),
            ([1, 2], "al", 0),
            ([2, 1], "yn", 1),
            ([2, 2], "yn", 1),
        ],
        ClassicalState::default(),
        ShogiVsGo::initial_hands(),
    );
    let drop = ClassicalMove::drop(STONE, [1, 3]);
    assert!(game.tactical_moves(&mut || false).unwrap().contains(&drop));
    play(&mut game, drop);
    assert_eq!(cell(&game, [1, 1]), None);
    assert_eq!(cell(&game, [1, 2]), None);
    assert_eq!(cell(&game, [1, 3]), Some(("yn", 1)));
    assert_eq!(game.current().hands.count(1, PieceId(3)), 1);
    assert_eq!(game.current().hands.count(1, STONE), 1);
    assert_eq!(game.outcome(), Outcome::win(1));
}

#[test]
fn shogi_stone_drop_flips_before_the_liberty_check() {
    let mut hands = ShogiVsGo::initial_hands();
    hands[0].insert("yn".into(), 1);
    let mut game = game::<ShogiVsGo>(
        0,
        &[
            ([1, 1], "ah", 0),
            ([1, 3], "aa", 0),
            ([2, 2], "ae", 0),
            ([9, 1], "ah", 1),
        ],
        ClassicalState::default(),
        hands,
    );
    assert!(!game.moves().contains(&ClassicalMove::drop(STONE, [1, 2])));
    play(&mut game, ClassicalMove::drop(STONE, [4, 4]));
    assert_eq!(cell(&game, [4, 4]), Some(("yn", 1)));
    assert_eq!(game.current().hands.count(0, STONE), 0);
}

#[test]
fn go_capture_move_may_reopen_the_liberty_at_its_source() {
    let game = game::<ShogiVsGo>(
        1,
        &[
            ([9, 9], "ah", 0),
            ([9, 1], "ah", 1),
            ([2, 2], "aa", 0),
            ([2, 1], "yn", 1),
            ([1, 2], "yn", 1),
            ([3, 2], "ae", 1),
        ],
        ClassicalState::default(),
        ShogiVsGo::initial_hands(),
    );
    let board_move = mv([3, 2], [2, 3]);
    assert!(game.moves().contains(&board_move));
    let tactics = game.tactical_moves(&mut || false).unwrap();
    assert!(!tactics.contains(&board_move));
    assert!(tactics.contains(&ClassicalMove::drop(STONE, [2, 3])));
}
