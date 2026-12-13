#![cfg(feature = "tenjiku-mate")]

use haitaka::{Board, Color, GameStatus, Move, Piece, RuleSpec, SelectedRule, Square};

fn legal_moves(board: &Board) -> Vec<Move> {
    let mut legal = Vec::new();
    board.generate_moves(|moves| {
        legal.extend(moves);
        false
    });
    legal
}

fn perft(board: &Board, depth: u8) -> usize {
    if depth == 0 {
        return 1;
    }
    legal_moves(board)
        .into_iter()
        .map(|mv| {
            let mut child = board.clone();
            child.play_unchecked(mv);
            perft(&child, depth - 1)
        })
        .sum()
}

fn assert_legal(board: &Board, usi: &str, expected: bool) {
    let mv = usi.parse().unwrap();
    assert_eq!(board.is_legal(mv), expected, "{usi} on {board}");
    assert_eq!(
        legal_moves(board).contains(&mv),
        expected,
        "{usi} on {board}"
    );
}

#[test]
fn tenjiku_mate_startpos_matches_shogitter() {
    assert_eq!(SelectedRule::NAME, "tenjiku-mate");
    assert_eq!(SelectedRule::RULE_ID, 176);
    let board = Board::startpos();
    assert_eq!(perft(&board, 1), 30);
    assert_eq!(perft(&board, 2), 900);
}

#[test]
fn king_captures_checking_rook_from_a_distance_and_loses_its_movement() {
    let mut board = Board::from_sfen("8k/4r4/9/9/9/9/9/4K4/9 b - 1").unwrap();
    assert_legal(&board, "5h4g", false);
    assert_legal(&board, "5h5f", false);
    assert_legal(&board, "5h5b+", false);
    assert_legal(&board, "5h5b", true);
    board.play("5h5b".parse().unwrap());
    assert_eq!(board.king(Color::Black), Square::B5);
    assert_eq!(board.num_in_hand(Color::Black, Piece::Rook), 1);
    board.play("1a1b".parse().unwrap());
    assert_legal(&board, "5b4c", true);
    assert_legal(&board, "5b5f", false);
}

#[test]
fn a_protected_pawn_check_can_mate_by_replacing_native_king_steps() {
    let mut board = Board::from_sfen("4r3k/9/9/9/9/4p4/9/4K4/9 w - 1").unwrap();
    board.play("5f5g".parse().unwrap());
    assert_legal(&board, "5h4g", false);
    assert!(legal_moves(&board).is_empty());
    assert_eq!(board.status(), GameStatus::Won);
}

#[test]
fn borrowed_knight_movement_uses_the_kings_orientation() {
    for (sfen, mv) in [
        ("8k/9/9/9/9/5n3/9/4K4/9 b - 1", "5h6f"),
        ("8K/4k4/9/5N3/9/9/9/9/9 w - 1", "5b6d"),
    ] {
        let board = Board::from_sfen(sfen).unwrap();
        assert_eq!(board.checkers().len(), 1);
        assert_legal(&board, mv, true);
    }
}

#[test]
fn king_borrows_all_checkers_and_their_promoted_movement() {
    let board = Board::from_sfen("8k/4r4/9/9/7b1/9/9/4K4/9 b - 1").unwrap();
    assert_eq!(board.checkers().len(), 2);
    assert_legal(&board, "5h7f", true);
    assert_legal(&board, "5h7h", true);

    let board = Board::from_sfen("8k/9/9/9/9/9/5+r3/4K4/9 b - 1").unwrap();
    assert_legal(&board, "5h8h", true);
}

#[test]
fn a_blocked_checker_does_not_lend_its_movement() {
    let board = Board::from_sfen("8k/4r4/9/9/4P4/9/9/4KG3/9 b - 1").unwrap();
    assert!(board.checkers().is_empty());
    assert_legal(&board, "5h7h", false);
    assert_legal(&board, "4h4e", false);
    assert_legal(&board, "5h6g", true);
}

#[test]
fn a_move_or_drop_cannot_give_the_enemy_king_an_attack_on_our_king() {
    let board = Board::from_sfen("4k4/6R2/9/9/9/9/9/9/4K4 b R 1").unwrap();
    assert_legal(&board, "3b3a", false);
    assert_legal(&board, "3b3a+", false);
    assert_legal(&board, "R*3a", false);
    assert_legal(&board, "3b3c", true);

    let board = Board::from_sfen("4k4/6R2/9/9/4P4/9/9/9/4K4 b R 1").unwrap();
    assert_legal(&board, "3b3a", true);
    assert_legal(&board, "R*3a", true);
}

#[test]
fn search_and_game_status_see_the_distant_king_evasion() {
    let mut board = Board::from_sfen("k6r1/6r2/9/9/9/9/9/9/8K w - 1").unwrap();
    let check = "3b1b".parse().unwrap();
    let mut checks = Vec::new();
    board.generate_checks(|moves| {
        checks.extend(moves);
        false
    });
    assert!(checks.contains(&check));
    board.play(check);
    assert!(!board.checkers().is_empty());
    assert!(board.null_move().is_none());
    assert_eq!(board.status(), GameStatus::Ongoing);
    assert_legal(&board, "1i3i", true);
}

#[test]
fn pawn_drop_mate_is_illegal_and_interpositions_remain_legal() {
    let board = Board::from_sfen("8k/6G2/7K1/9/9/9/9/9/9 b P 1").unwrap();
    assert_legal(&board, "P*1b", false);
    assert_legal(&board, "P*2b", true);

    let board = Board::from_sfen("8k/4r4/9/9/9/9/9/4K4/9 b G 1").unwrap();
    assert_legal(&board, "G*5e", true);
    assert_legal(&board, "G*4e", false);
}

#[test]
fn moving_the_king_can_discover_a_borrowed_countercheck() {
    let board = Board::from_sfen("4k4/9/2K3r2/1B7/9/9/9/9/9 b - 1").unwrap();
    assert_legal(&board, "7c3c", false);
    assert_legal(&board, "7c7d", true);
}

#[test]
fn a_checking_drop_can_block_its_own_borrowed_countercheck() {
    let board = Board::from_sfen("4k4/9/9/9/9/9/9/9/4K4 b RN 1").unwrap();
    assert_legal(&board, "R*3a", false);
    assert_legal(&board, "R*5c", true);

    let board = Board::from_sfen("4k4/9/5K3/9/9/9/9/9/9 b N 1").unwrap();
    assert_legal(&board, "N*6c", false);
    assert_legal(&board, "N*6d", true);
}

#[test]
fn generated_checks_match_replayed_positions() {
    use std::collections::HashSet;

    for sfen in [
        "lnsgkgsnl/1r5b1/p1pppp1pp/6p2/1p7/2P6/PP1PPPPPP/1B5R1/LNSGKGSNL b - 7",
        "4k4/9/4G4/4R4/9/7K1/9/9/9 b BN 1",
        "4k4/9/2K3r2/1B7/9/9/9/9/9 b - 1",
        "4k4/6R2/9/9/9/9/9/9/4K4 b R 1",
    ] {
        let board = Board::from_sfen(sfen).unwrap();
        let expected: HashSet<_> = legal_moves(&board)
            .into_iter()
            .filter(|&mv| {
                let mut child = board.clone();
                child.play_unchecked(mv);
                let reloaded = Board::from_sfen(&child.to_string()).unwrap();
                assert_eq!(child.checkers(), reloaded.checkers(), "{sfen} {mv}");
                assert_eq!(child.pinned(), reloaded.pinned(), "{sfen} {mv}");
                !reloaded.checkers().is_empty()
            })
            .collect();
        let mut generated = HashSet::new();
        board.generate_checks(|moves| {
            for mv in moves {
                assert!(generated.insert(mv), "duplicate check {sfen} {mv}");
            }
            false
        });
        assert_eq!(generated, expected, "{sfen}");
    }
}
