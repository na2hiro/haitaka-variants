use rand::rng;
use rand::rngs::ThreadRng;
use rand::seq::IndexedRandom;

// Movegenerator tests
use super::*;

// Tests the generation of board moves based on giving a subset of squares
#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
fn subset_movegen_habu_position() {
    fn visit(board: &Board, depth: u8) {
        let random = board.hash();
        let subset_a = BitBoard::new(random.into());
        let subset_b = !subset_a;
        let mut subset_moves = 0;

        board.generate_board_moves_for(subset_a, |moves| {
            subset_moves += moves.len();
            false
        });
        board.generate_board_moves_for(subset_b, |moves| {
            subset_moves += moves.len();
            false
        });

        let mut total_moves = 0;
        board.generate_board_moves(|moves| {
            total_moves += moves.len();
            false
        });
        assert_eq!(subset_moves, total_moves);

        if depth > 0 {
            board.generate_moves(|moves| {
                for mv in moves {
                    let mut board = board.clone();
                    board.play_unchecked(mv);
                    visit(&board, depth - 1);
                }
                false
            });
        }
    }
    // Famous Habu-Kato game (https://en.wikipedia.org/wiki/Shogi_notation)
    // with sublime Silver drop sacrifice on square 5b
    let board = "ln1g5/1r2S1k2/p2pppn2/2ps2p2/1p7/2P6/PPSPPPPLP/2G2K1pr/LN4G1b w BGSLPnp 62"
        .parse()
        .unwrap();
    visit(&board, 2);
}

#[cfg(feature = "oute")]
#[test]
fn oute_is_an_immediate_win_and_stops_play() {
    let board: Board = "4k4/9/9/9/9/9/4R4/9/4K4 w - 1".parse().unwrap();
    assert_eq!(board.immediate_winner(), Some(Color::Black));
    assert_eq!(board.status(), GameStatus::Won);
    assert!(!board.generate_moves(|_| true));
    assert!(!board.is_legal("5a4a".parse().unwrap()));
}

#[cfg(all(feature = "oute", not(feature = "king-constraint-category")))]
#[test]
fn oute_checking_pawn_drop_with_evasions_is_legal() {
    let mut board: Board = "4k4/9/9/9/9/9/9/9/4K4 b P 1".parse().unwrap();
    let mv: Move = "P*5b".parse().unwrap();

    assert!(board.is_legal_drop(mv));
    assert!(board.is_legal(mv));
    assert!(board.generate_drops(|moves| moves.has(mv)));
    assert!(board.generate_moves(|moves| moves.has(mv)));
    assert!(board.generate_checks(|moves| moves.has(mv)));

    board.play(mv);
    assert_eq!(board.winner(), Some(Color::Black));
    assert!(!board.generate_moves(|_| true));
    assert!(!board.generate_board_moves(|_| true));
    assert!(!board.generate_drops(|_| true));
}

#[cfg(all(feature = "oute", not(feature = "donor-category")))]
#[test]
fn oute_checking_pawn_drop_without_evasions_is_illegal() {
    let board: Board = "3pkp3/9/4G4/9/9/9/9/9/4K4 b P 1".parse().unwrap();
    let mv: Move = "P*5b".parse().unwrap();

    assert!(!board.is_legal_drop(mv));
    assert!(!board.is_legal(mv));
    assert!(!board.generate_drops(|moves| moves.has(mv)));
    assert!(!board.generate_moves(|moves| moves.has(mv)));
    assert!(!board.generate_checks(|moves| moves.has(mv)));
}

#[cfg(all(feature = "tennouzan", not(feature = "king-constraint-category")))]
#[test]
fn tennouzan_king_reaching_center_wins_for_either_color() {
    let initial: Board = "4k4/9/9/9/9/4K4/8P/9/9 b - 1".parse().unwrap();
    for swap in [false, true] {
        let mut board = if swap {
            initial.color_swapped()
        } else {
            initial.clone()
        };
        let winner = board.side_to_move();
        assert_eq!(board.immediate_winner(), None);
        let mv: Move = if swap { "5d5e" } else { "5f5e" }.parse().unwrap();
        assert!(board.is_legal(mv));
        assert!(board.generate_moves(|moves| moves.has(mv)));
        board.play(mv);
        assert_eq!(board.king(winner), Square::E5);
        assert_eq!(board.immediate_winner(), Some(winner));
        assert_eq!(board.winner(), Some(winner));
        assert_eq!(board.status(), GameStatus::Won);
        assert!(!board.generate_moves(|_| true));
        assert!(!board.generate_board_moves(|_| true));
        assert!(!board.generate_drops(|_| true));
        let other_move: Move = if swap { "5i4i" } else { "5a4a" }.parse().unwrap();
        assert!(!board.is_legal(other_move));
    }
}

#[cfg(feature = "tennouzan")]
#[test]
fn tennouzan_requires_the_physical_king_at_center() {
    let board: Board = "4k4/9/9/9/4G4/4K4/9/9/9 w - 1".parse().unwrap();
    #[cfg(feature = "annan")]
    assert_eq!(
        crate::variant_rules::effective_piece(&board, Color::Black, Square::E5),
        Piece::King
    );
    assert_eq!(board.immediate_winner(), None);
}

#[cfg(feature = "tennouzan")]
#[test]
fn tennouzan_does_not_allow_entering_an_attacked_center() {
    let board: Board = "k8/9/4r4/9/9/4K4/9/9/9 b - 1".parse().unwrap();
    let mv: Move = "5f5e".parse().unwrap();
    assert!(!board.is_legal(mv));
    assert!(!board.generate_moves(|moves| moves.has(mv)));
}

#[cfg(all(feature = "tennouzan", not(feature = "ningenshogi")))]
#[test]
fn tennouzan_keeps_normal_checkmate_as_a_win() {
    let mut board: Board = "8k/6G2/7B1/9/9/9/9/9/K8 b R 1".parse().unwrap();
    board.play("R*1b".parse().unwrap());
    assert_ne!(board.king(Color::Black), Square::E5);
    assert_eq!(board.winner(), Some(Color::Black));
}

#[cfg(all(feature = "tennouzan", feature = "shihonkangen"))]
#[test]
fn tennouzan_respects_immediate_loss_precedence() {
    let board: Board = "4k4/9/9/9/4K4/9/9/9/9 w RBGSN 1".parse().unwrap();
    assert_eq!(board.immediate_winner(), Some(Color::White));
    assert_eq!(board.status(), GameStatus::WonBySideToMove);
}

#[cfg(feature = "sanmaime")]
#[test]
fn three_hand_pieces_are_an_immediate_win() {
    let board: Board = "4k4/9/9/9/9/9/9/9/4K4 w RBG 1".parse().unwrap();
    assert_eq!(board.immediate_winner(), Some(Color::Black));
    assert_eq!(board.status(), GameStatus::Won);
}

#[cfg(feature = "inochinotokin")]
#[test]
fn a_previous_movers_tokin_is_an_immediate_win() {
    let board: Board = "4k4/9/9/9/9/9/4+P4/9/4K4 w - 1".parse().unwrap();
    assert_eq!(board.immediate_winner(), Some(Color::Black));
    assert_eq!(board.status(), GameStatus::Won);
}

#[cfg(feature = "shihonkangen")]
#[test]
fn reaching_five_hand_pieces_is_an_immediate_loss() {
    let mut board: Board = "4k4/9/9/Rp7/9/9/9/9/4K4 b RBGS 1".parse().unwrap();
    assert_eq!(board.immediate_winner(), None);

    board.play("9d8d".parse().unwrap());

    assert_eq!(board.num_in_hand(Color::Black, Piece::Pawn), 1);
    assert_eq!(board.immediate_winner(), Some(Color::White));
    assert_eq!(board.winner(), Some(Color::White));
    assert_eq!(board.status(), GameStatus::WonBySideToMove);
    assert!(!board.generate_moves(|_| true));
}

#[cfg(all(feature = "sanmaime", feature = "shihonkangen"))]
#[test]
fn immediate_loss_takes_precedence_over_win_conditions() {
    let board: Board = "4k4/9/9/9/9/9/9/9/4K4 w RBGSN 1".parse().unwrap();

    assert_eq!(board.immediate_winner(), Some(Color::White));
    assert_eq!(board.winner(), Some(Color::White));
    assert_eq!(board.status(), GameStatus::WonBySideToMove);
    assert!(!board.generate_moves(|_| true));
}

#[cfg(feature = "ningenshogi")]
#[test]
fn human_shogi_checkmate_requires_both_players_to_finish_moving() {
    fn mate(start: &str, moves: &[&str]) -> Board {
        let mut board: Board = start.parse().unwrap();
        for mv in moves {
            board.play(mv.parse().unwrap());
        }
        board
    }
    // White moves its original King and drops both blockers. Dropped pieces
    // carry no original-piece requirement; Black moves its Rook on the last ply.
    let completed_moves = [
        "4d4c", "5a6a", "1g1f", "6a5a", "1f1g", "P*6a", "1g1f", "P*4a", "9b5b+",
    ];
    let both_complete = mate("4k4/R8/9/5K3/9/9/8G/9/9 b 2p 1", &completed_moves);
    let only_defender_complete = mate("4k4/R8/9/5K3/9/9/7PG/9/9 b 2p 1", &completed_moves);
    let only_mater_complete = mate("3pkp3/R8/p8/5K3/9/9/9/9/9 b - 1", &["4d4c", "9c9d", "9b5b"]);
    let neither_complete = mate(
        "3pkp3/R8/p8/5K3/9/9/8P/9/9 b - 1",
        &["4d4c", "9c9d", "9b5b"],
    );
    for (board, mater_pending, defender_pending, mater_wins) in [
        (both_complete, false, false, true),
        (only_defender_complete, true, false, false),
        (only_mater_complete, false, true, false),
        (neither_complete, true, true, false),
    ] {
        for board in [board.clone(), board.color_swapped()] {
            let defender = board.side_to_move();
            let mater = !defender;
            assert_eq!(
                !(board.unmoved_pieces() & board.colors(mater)).is_empty(),
                mater_pending
            );
            assert_eq!(
                !(board.unmoved_pieces() & board.colors(defender)).is_empty(),
                defender_pending
            );
            assert!(!board.checkers().is_empty());
            assert!(!board.generate_moves(|_| true));
            assert_eq!(
                board.winner(),
                Some(if mater_wins { mater } else { defender })
            );
            assert_eq!(
                board.status(),
                if mater_wins {
                    GameStatus::Won
                } else {
                    GameStatus::WonBySideToMove
                }
            );
        }
    }
}

#[cfg(feature = "ningenshogi")]
#[test]
fn human_shogi_capture_removes_an_unmoved_piece_from_the_requirement() {
    let mut board: Board = "4k4/9/9/4rP3/9/9/9/9/8K w - 1".parse().unwrap();
    assert!(board.unmoved_pieces().has(Square::D4));

    board.play("5d4d".parse().unwrap());

    assert!(!board.unmoved_pieces().has(Square::D4));
}

#[test]
fn color_swapped_board_preserves_position_and_legal_moves() {
    let board: Board = "4k4/9/4+p4/9/2B6/9/4P4/9/4K4 b R2Prp 17".parse().unwrap();
    let swapped = board.color_swapped();
    assert_eq!(swapped.color_swapped(), board);
    assert_eq!(swapped.side_to_move(), !board.side_to_move());
    assert_eq!(swapped.move_number(), board.move_number());
    for color in Color::ALL {
        assert_eq!(swapped.hand(!color), board.hand(color));
    }
    let mut expected_moves = Vec::new();
    board.generate_moves(|moves| {
        for mv in moves {
            expected_moves.push(
                match mv {
                    Move::BoardMove {
                        from,
                        to,
                        promotion,
                    } => Move::BoardMove {
                        from: from.flip(),
                        to: to.flip(),
                        promotion,
                    },
                    Move::Drop { piece, to } => Move::Drop {
                        piece,
                        to: to.flip(),
                    },
                }
                .to_string(),
            );
        }
        false
    });
    let mut actual_moves = Vec::new();
    swapped.generate_moves(|moves| {
        actual_moves.extend(moves.into_iter().map(|mv| mv.to_string()));
        false
    });
    expected_moves.sort();
    actual_moves.sort();
    assert_eq!(actual_moves, expected_moves);
    let reparsed: Board = swapped.to_string().parse().unwrap();
    assert_eq!(swapped, reparsed);
    assert_eq!(swapped.hash(), reparsed.hash());
}

#[cfg(feature = "ningenshogi")]
#[test]
fn human_shogi_color_swap_rotates_original_piece_history() {
    let mut board: Board = "3pkp3/R8/p8/5K3/9/9/8G/9/9 b - 1".parse().unwrap();
    for mv in ["4d4c", "9c9d", "1g1f", "9d9e", "1f1g", "9e9f"] {
        board.play(mv.parse().unwrap());
    }
    let swapped = board.color_swapped();
    assert_eq!(swapped.unmoved_pieces(), board.unmoved_pieces().rotate());
    assert_ne!(swapped.unmoved_pieces(), swapped.occupied());
    assert_eq!(swapped.color_swapped(), board);
    assert_eq!(swapped.color_swapped().hash(), board.hash());
}

#[cfg(feature = "ningenshogi")]
#[test]
fn human_shogi_history_participates_in_position_identity() {
    let mut moved: Board = "4k4/9/9/9/9/9/9/9/4K4 b - 1".parse().unwrap();
    moved.play("5i5h".parse().unwrap());
    moved.play("5a5b".parse().unwrap());
    moved.play("5h5i".parse().unwrap());
    moved.play("5b5a".parse().unwrap());

    let reparsed: Board = format!("{moved}").parse().unwrap();
    assert_ne!(moved.unmoved_pieces(), reparsed.unmoved_pieces());
    assert_ne!(moved.hash(), reparsed.hash());
    assert!(!moved.same_position(&reparsed));
}

#[cfg(feature = "igyoku")]
#[test]
fn igyoku_forbids_physical_king_moves() {
    let board: Board = "4k4/9/9/9/9/9/9/9/4K4 b - 1".parse().unwrap();
    assert!(!board.is_legal("5i5h".parse().unwrap()));
    let mut saw_king = false;
    board.generate_moves(|moves| {
        saw_king |= matches!(
            moves,
            PieceMoves::BoardMoves {
                piece: Piece::King,
                ..
            }
        );
        false
    });
    assert!(!saw_king);
}

#[cfg(feature = "hitomasuou")]
#[test]
fn hitomasuou_only_allows_destinations_in_the_home_zone() {
    let board: Board = "4k4/9/9/9/9/9/4K4/9/9 b - 1".parse().unwrap();
    assert!(board.is_legal("5g5h".parse().unwrap()));
    assert!(!board.is_legal("5g4f".parse().unwrap()));
}

#[cfg(all(feature = "annan", feature = "king-constraint-category"))]
#[test]
fn king_constraint_only_applies_to_the_physical_king() {
    let board: Board = "k8/9/9/9/4P4/4K4/9/9/9 b - 1".parse().unwrap();
    assert!(
        board.is_legal("5e4d".parse().unwrap()),
        "a Pawn moving with donated King movement must not inherit the King's zone restriction"
    );
}

#[allow(dead_code)]
fn test_is_legal(board: Board) {
    use std::collections::HashSet;

    // both board_moves and drops are included
    let mut legals = HashSet::new();
    board.generate_moves(|mvs| {
        legals.extend(mvs);
        false
    });

    for from in Square::ALL {
        for to in Square::ALL {
            for promotion in [true, false] {
                let mv = Move::BoardMove {
                    from,
                    to,
                    promotion,
                };
                assert_eq!(legals.contains(&mv), board.is_legal(mv), "{}", mv);
            }
        }
    }
}

#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
fn test_forbidden_drops(board: &Board) {
    use std::collections::HashSet;

    let mut legals = HashSet::new();
    board.generate_drops(|mvs| {
        legals.extend(mvs);
        false
    });

    let forbidden = match board.side_to_move() {
        Color::White => Rank::I.bitboard(),
        Color::Black => Rank::A.bitboard(),
    };

    let forbidden_for_knight = match board.side_to_move() {
        Color::White => Rank::H.bitboard(),
        Color::Black => Rank::B.bitboard(),
    };

    for to in forbidden {
        for piece in [Piece::Pawn, Piece::Lance, Piece::Knight] {
            let mv = Move::Drop { piece, to };
            assert!(!legals.contains(&mv));
        }
    }

    for to in forbidden_for_knight {
        let mv = Move::Drop {
            piece: Piece::Knight,
            to,
        };
        assert!(!legals.contains(&mv));
    }
}

#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
fn test_nifu(board: &Board) {
    let color = board.side_to_move();

    board.generate_drops_for(Piece::Pawn, |mvs| {
        for mv in mvs {
            assert_eq!(mv.piece().unwrap(), Piece::Pawn);
            assert!(board.pawn_drop_ok(color, mv.to()));
        }
        false
    });

    let pawns = board.colored_pieces(color, Piece::Pawn);
    for square in pawns {
        let forbidden = square.file().bitboard() & !board.occupied();
        for to in forbidden {
            let mv = Move::Drop {
                piece: Piece::Pawn,
                to,
            };
            assert!(!board.is_legal_drop(mv));
        }
    }
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
fn legality_simple() {
    test_is_legal(Board::startpos());
    test_is_legal(
        "ln1g5/1r2S1k2/p2pppn2/2ps2p2/1p7/2P6/PPSPPPPLP/2G2K1pr/LN4G1b w BGSLPnp 62"
            .parse()
            .unwrap(),
    );
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
fn legality_drops() {
    let board: Board = "ln1g5/1r2S1k2/p2pppn2/2ps2p2/1p7/2P6/PPSPPPPLP/2G2K1pr/LN4G1b w BGSLPnp 62"
        .parse()
        .unwrap();
    test_forbidden_drops(&board);
    test_nifu(&board);
}

#[test]
fn non_check() {
    let sfen: &str = "lnsgk1snl/1r4gb1/p1pppp2p/6pR1/1p7/2P6/PP1PPPP1P/1BG6/LNS1KGSNL w Pp 12";
    let board: Board = sfen.parse().unwrap();
    let checkers = board.checkers();
    assert!(checkers.is_empty());
}

#[test]
#[cfg(not(feature = "anki"))]
fn pawn_push_mate_is_valid() {
    // White King on 1e is almost mate
    let sfen = "lns4+Rl/1r1g5/p1p1pSp1p/1p1p1p3/8k/7N1/PPPPPPP1P/1B7/LNSGKGSNL b BG2p 25";
    let board: Board = sfen.parse().unwrap();
    assert!(board.checkers().is_empty());

    assert_eq!(board.side_to_move(), Color::Black);
    let mv = Move::Drop {
        piece: Piece::Gold,
        to: Square::F1,
    };
    assert!(board.is_legal_drop(mv));
    assert!(board.is_legal(mv));

    let mv = Move::Drop {
        piece: Piece::Gold,
        to: Square::E2,
    };
    assert!(board.is_legal_drop(mv));
    assert!(board.is_legal(mv));

    let mv = Move::BoardMove {
        from: Square::G1,
        to: Square::F1,
        promotion: false,
    };
    assert!(board.is_legal_board_move(mv));
    assert!(board.is_legal(mv));
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
#[cfg(not(feature = "shihonkangen"))]
fn discount_pawn_drop_mate_in_perft() {
    // See old discussion at: https://www.talkchess.com/forum3/viewtopic.php?f=7&t=71550
    //
    // Testing this SFEN did expose a bug in the haitaka 0.2.1 code:
    // When generating Pawn drops, all drops would be skipped if the first drop we looked
    // at happened to be an illegal checkmate.
    let sfen: &str = "7lk/9/8S/9/9/9/9/7L1/8K b P 1";
    let board: Board = Board::tsume(sfen).unwrap();
    assert_eq!(board.side_to_move(), Color::Black);
    assert!(board.has_in_hand(Color::Black, Piece::Pawn));

    let mut num_moves = 0;
    board.generate_moves(|mvs| {
        // remember that the listener may be called back multiple times
        num_moves += mvs.into_iter().len();
        false
    });
    assert_eq!(num_moves, 85);
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
#[cfg(not(feature = "shihonkangen"))]
fn donot_move_into_check() {
    let sfen: &str = "7lk/9/8S/9/9/9/9/7L1/8K b P 1";
    let mut board: Board = Board::tsume(sfen).unwrap();
    assert_eq!(board.side_to_move(), Color::Black);

    // Ki1-h1
    let mv = Move::BoardMove {
        from: Square::I1,
        to: Square::H1,
        promotion: false,
    };
    assert!(board.is_legal(mv));

    board.play_unchecked(mv);
    assert_eq!(board.side_to_move(), Color::White);
    assert_eq!(board.checkers, BitBoard::EMPTY);

    // L2ax2g+
    let mv = Move::BoardMove {
        from: Square::A2,
        to: Square::H2,
        promotion: true,
    };
    assert!(board.is_legal(mv));
    board.play_unchecked(mv);

    assert_eq!(board.side_to_move(), Color::Black);
    assert_eq!(board.checkers.len(), 1);
    assert!(board.checkers.has(Square::H2));
    assert_eq!(board.piece_on(Square::H2).unwrap(), Piece::PLance);
    assert_eq!(board.color_on(Square::H2).unwrap(), Color::White);

    let mv = Move::Drop {
        piece: Piece::Pawn,
        to: Square::E5,
    };
    assert!(!board.is_legal(mv));

    board.generate_moves(|mvs| {
        for mv in mvs {
            assert!(mv.is_board_move());
            let from: Square = mv.from().unwrap();
            let piece = board.piece_on(from).unwrap();
            assert_eq!(piece, Piece::King);
        }
        false
    });
}

#[test]
fn no_drop_on_top() {
    let board: Board = "ln1g5/1r4k2/p2pppn2/2ps2p2/1p7/2P6/PPSPPPPLP/2G2K1pr/LN4G1b b BG2SLPnp 61"
        .parse()
        .unwrap();
    assert_eq!(board.side_to_move(), Color::Black);
    let open_squares = !board.occupied();
    board.generate_drops(|mvs| {
        for mv in mvs {
            assert!(open_squares.has(mv.to()));
        }
        false
    });
}

#[test]
fn checkers_are_updated() {
    let sfen: &str = "7lk/9/8S/9/9/9/9/7L1/8K b P 1";
    let mut board: Board = Board::tsume(sfen).unwrap();

    // After K1i2i L2ax2h the Black King should be in check
    // and only King moves should be legal

    let mv1 = Move::BoardMove {
        from: Square::I1,
        to: Square::I2,
        promotion: false,
    };
    let mv2 = Move::BoardMove {
        from: Square::A2,
        to: Square::H2,
        promotion: false,
    };
    let mv3 = Move::BoardMove {
        from: Square::C1,
        to: Square::D2,
        promotion: true,
    };

    board.play_unchecked(mv1);
    assert_eq!(board.side_to_move(), Color::White);
    assert_eq!(board.checkers().len(), 0);

    board.play_unchecked(mv2);
    assert_eq!(board.side_to_move(), Color::Black);
    assert_eq!(board.checkers().len(), 1);
    assert!(board.checkers.has(Square::H2));
    assert!(!board.is_legal(mv3));
}

#[test]
fn tsume() {
    let sfen = "lpg6/3s2R2/1kpppp3/p8/9/P8/2N6/9/9 b BGN 1";
    // from_sfen will fail - since there is only one King on board
    assert!(matches!(
        Board::from_sfen(sfen),
        Err(SFENParseError::InvalidBoard)
    ));
    // tsume will succeed
    let board = Board::tsume(sfen).unwrap();
    assert!(board.has(Color::White, Piece::King));
    assert!(!board.has(Color::Black, Piece::King));
    assert_eq!(board.num_in_hand(Color::White, Piece::Gold), 2);
    assert_eq!(board.num_in_hand(Color::White, Piece::Silver), 3);
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "tenjiku-mate",
    feature = "anki"
)))]
#[cfg(not(feature = "shihonkangen"))]
fn generate_checks() {
    let sfen = "lpg6/3s2R2/1kpppp3/p8/9/P8/2N6/9/9 b BGN 1";
    let board = Board::tsume(sfen).unwrap();

    let mut nmoves: usize = 0;
    let mut nmoves_iter: usize = 0;
    let mut nmoves_into_iter: usize = 0;

    board.generate_board_moves(|mvs| {
        for mv in mvs {
            assert!(mv.is_board_move());
            nmoves += 1;
        }
        nmoves_iter += mvs.len();
        nmoves_into_iter += mvs.into_iter().len();
        false
    });
    assert_eq!(nmoves, 29);
    assert_eq!(nmoves_iter, 16); // this doesn't count promotions
    assert_eq!(nmoves_into_iter, 29); // should match nmoves

    let mut nchecks: usize = 0;
    let mut nchecks_iter: usize = 0;
    let mut nchecks_into_iter: usize = 0;

    board.generate_checks(|mvs| {
        for mv in mvs {
            assert!(mv.is_drop());
            nchecks += 1;
        }
        nchecks_iter += mvs.len();
        nchecks_into_iter += mvs.len();
        false
    });
    assert_eq!(nchecks, 15);
    assert_eq!(nchecks_iter, 15);
    assert_eq!(nchecks_into_iter, 15);
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
// The historical line also assumes native king steps while in check.
#[cfg(not(any(
    feature = "shihonkangen",
    feature = "ningenshogi",
    feature = "tenjiku-mate"
)))]
fn play_tsume() {
    // first tsume in Zoku Tsumu-ya-Tsumuzaru-ya
    // by the First Meijin, Ohashi Sokei
    let sfen = "lpg6/3s2R2/1kpppp3/p8/9/P8/2N6/9/9 b BGN 1";
    let mut board = Board::tsume(sfen).unwrap();

    assert_eq!(board.side_to_move(), Color::Black);
    assert_eq!(board.status(), GameStatus::Ongoing);

    let moves = "\
        N*7e K8c-7b 
        B*8c K7b-8b 
        B8c-9b+ L9ax9b 
        R3bx6b= G7ax6b 
        S*8c K8b-9c 
        S8c-9b+ K9cx9b 
        G*8c K9b-9a L*9b";
    let moves: Vec<Move> = moves
        .split_ascii_whitespace()
        .map(|s| Move::parse(s).unwrap())
        .collect();

    for mv in moves {
        let mut v: Vec<Move> = Vec::new();

        if board.side_to_move() == Color::Black {
            board.generate_checks(|mvs| {
                v.extend(mvs);
                false
            });
        } else {
            assert_eq!(board.checkers.len(), 1);
            board.generate_moves(|mvs| {
                v.extend(mvs);
                false
            });
        }

        assert!(v.contains(&mv), "Move {mv} not found");
        board.play(mv);
    }

    assert_eq!(board.side_to_move(), Color::White);
    assert_eq!(board.status(), GameStatus::Won); // meaning: won for Black
}

#[test]
// Under haimen an enemy piece directly behind one of these pieces donates its
// movement, which changes whether the White King is in check, so this
// standard-semantics assertion does not hold for that variant. The neko
// run-reflection variants likewise alter the donor relationships.
#[cfg(not(any(
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
fn invalid_tsume() {
    // invalid position: White King is in check
    let sfen = "8l/5gB2/7Gk/7p1/7sp/9/9/9/9 b R";
    assert!(Board::tsume(sfen).is_err());
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
#[cfg(not(feature = "shihonkangen"))]
fn discovered_checks1() {
    let sfen = "8l/5gB2/7G1/7pk/7sp/9/9/9/9 b R";
    let board = Board::tsume(sfen).unwrap();

    let checkers = board.checkers();
    let pinned = board.pinned();
    assert!(checkers.is_empty());
    assert!(pinned.is_empty());

    let mut moves: Vec<Move> = Vec::new();
    let mut checks: Vec<Move> = Vec::new();

    let gold = board.pieces(Piece::Gold);
    board.generate_board_moves_for(gold, |mvs| {
        moves.extend(mvs);
        false
    });
    assert_eq!(moves.len(), 5);

    board.generate_checks(|mvs| {
        for mv in mvs {
            if mv.is_board_move() {
                checks.push(mv);
            }
        }
        false
    });
    assert_eq!(checks.len(), 5);
    let mv: Move = "2c1b".parse::<Move>().unwrap();
    assert!(checks.contains(&mv));

    checks.clear();
    board.generate_checks(|mvs| {
        checks.extend(mvs);
        false
    });
    assert_eq!(checks.len(), 7);
}

#[test]
// Under haimen an enemy piece directly behind one of these pieces donates its
// movement, changing the checker/pin counts asserted below, so this
// standard-semantics test does not hold for that variant. The neko
// run-reflection variants likewise alter the donor relationships.
#[cfg(not(any(
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
#[cfg(not(any(feature = "oute", feature = "shihonkangen")))]
fn pinners() {
    let sfen = "8l/5gB2/8k/7p1/7sp/9/9/9/8K b RG";
    let mut board = Board::tsume(sfen).unwrap();

    assert!(board.checkers.is_empty());
    assert!(board.pinned.is_empty());

    let mv: Move = "G*2c".parse::<Move>().unwrap();
    assert!(board.is_legal(mv));
    board.play_unchecked(mv);

    assert!(board.checkers.len() == 1);
    assert!(board.pinned.is_empty());

    let mv: Move = "1c1d".parse::<Move>().unwrap();
    assert!(board.is_legal(mv));
    board.play_unchecked(mv);

    assert!(board.checkers.len() == 0);
    assert!(board.pinned.is_empty());
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
#[cfg(not(feature = "shihonkangen"))]
fn undiscovered_checks() {
    /*
        R . . . . . G . k
        . . . . . . P . .
        . . . . . . . . .
        . . . . . . . . .
        . . . . . . . . .
        . . . . . . . . .
        . . . . . . . . .
        . . . . . . . . .
        . . . . . . . . .
    */

    let sfen = "R5G1k/6P2/9/9/9/9/9/9/9 b - 1";
    let board = Board::tsume(sfen).unwrap();

    let mv: Move = "3a2a".parse::<Move>().unwrap();
    assert_eq!(
        mv,
        Move::BoardMove {
            from: Square::A3,
            to: Square::A2,
            promotion: false
        }
    );
    assert!(board.is_legal(mv));

    let mut moves: Vec<Move> = Vec::new();
    let mut checks: Vec<Move> = Vec::new();

    board.generate_moves(|mvs| {
        moves.extend(mvs);
        false
    });

    board.generate_checks(|mvs| {
        checks.extend(mvs);
        false
    });

    assert!(moves.contains(&mv));
    assert!(checks.contains(&mv));
    assert_eq!(checks.len(), 1);
}

#[test]
#[cfg(not(feature = "tenkyo"))]
#[cfg(not(any(feature = "oute", feature = "shihonkangen")))]
fn discovered_checks2() {
    /*
    . . . . . . . . .
    . . . . . . . k .
    . . . . . . . . .
    . . . . . S . . .
    . . . . . . . . .
    . . . B . . . . .
    . . . . . . . . .
    . . . . . . . . .
    . . . . . . . . .
    */

    let sfen = "9/7k1/9/5S3/9/3B5/9/9/9 b - 1";
    let board = Board::tsume(sfen).unwrap();

    let mv = "4d3c".parse::<Move>().unwrap();
    assert!(board.is_legal(mv));

    let mv: Move = "4d3c+".parse::<Move>().unwrap();
    assert!(board.is_legal(mv));

    let silver = Square::D4.bitboard();

    let mut moves: Vec<Move> = Vec::new();
    let mut checks: Vec<Move> = Vec::new();

    board.generate_board_moves_for(silver, |mvs| {
        moves.extend(mvs);
        false
    });

    board.generate_checks(|mvs| {
        checks.extend(mvs);
        false
    });

    assert_eq!(moves.len(), 8);
    assert_eq!(checks.len(), 7);

    let mv = "4d3c".parse::<Move>().unwrap();
    assert!(moves.contains(&mv));
    assert!(checks.contains(&mv));

    let mv = "4d3c+".parse::<Move>().unwrap();
    assert!(moves.contains(&mv));
    assert!(checks.contains(&mv));

    let mv = "4d5e".parse::<Move>().unwrap();
    assert!(moves.contains(&mv));
    assert!(!checks.contains(&mv));
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
#[cfg(not(feature = "shihonkangen"))]
fn discovered_checks3() {
    /*
    . . . . . . . . .
    . . . . . . . k .
    . . . . . . . . .
    . . . . . . . S .
    . . . . . . . . .
    . . . . . . . . .
    . . . . . . . . .
    . . . . . . . L .
    . . . . . . . . .
    */

    let sfen = "9/7k1/9/7S1/9/9/9/7L1/9 b -";
    let board = Board::tsume(sfen).unwrap();

    let mut moves: Vec<Move> = Vec::new();
    let mut checks: Vec<Move> = Vec::new();

    board.generate_moves(|mvs| {
        moves.extend(mvs);
        false
    });

    board.generate_checks(|mvs| {
        checks.extend(mvs);
        false
    });

    assert_eq!(moves.len(), 11);
    assert_eq!(checks.len(), 8);
}

#[test]
fn fuzzing_generate_moves() {
    let mut rng = rng();

    fn rollout(board: &mut Board, depth: usize, rng: &mut ThreadRng) -> bool {
        if depth == 0 {
            return true;
        }
        let mut v: Vec<Move> = Vec::new();
        board.generate_moves(|mvs| {
            v.extend(mvs);
            false
        });

        if v.is_empty() {
            return true;
        }
        let mv = v.choose(rng).unwrap();
        board.play_unchecked(*mv);
        rollout(board, depth - 1, rng)
    }
    for _ in 0..100 {
        let mut board = Board::startpos();
        assert!(rollout(&mut board, 100, &mut rng));
    }
}

#[test]
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
)))]
fn fuzzing_checks() {
    let mut rng = rng();

    // Zoku Tsumuya Tsumazaruya #198
    let sfen = "+P+n1g1+Pp+P1/2gg+p+s+pLn/1gppP1S+Pp/1+s+PPSPPPk/N1L2N+PL1/6L1+P/9/9/9 b - 1";

    fn rollout(board: &mut Board, depth: usize, rng: &mut ThreadRng) -> bool {
        if depth == 0 {
            return true;
        }
        let color = board.side_to_move();
        let mut v: Vec<Move> = Vec::new();
        if color == Color::Black {
            board.generate_checks(|mvs| {
                v.extend(mvs);
                false
            });
        } else {
            board.generate_moves(|mvs| {
                v.extend(mvs);
                false
            });
        }

        if v.is_empty() {
            return true;
        }
        let mv = v.choose(rng).unwrap();
        board.play(*mv);
        rollout(board, depth - 1, rng)
    }
    for _ in 0..200 {
        let mut board = Board::tsume(sfen).unwrap();
        assert!(rollout(&mut board, 100, &mut rng));
    }
}

#[test]
fn board_hash_trait_works() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let board1 = Board::startpos();
    let board2 = Board::startpos();
    let mut board3 = Board::startpos();
    board3.play_unchecked("7g7f".parse().unwrap());

    let mut hasher1 = DefaultHasher::new();
    Hash::hash(&board1, &mut hasher1);
    let hash1 = hasher1.finish();

    let mut hasher2 = DefaultHasher::new();
    Hash::hash(&board2, &mut hasher2);
    let hash2 = hasher2.finish();

    let mut hasher3 = DefaultHasher::new();
    Hash::hash(&board3, &mut hasher3);
    let hash3 = hasher3.finish();

    assert_eq!(hash1, hash2, "Hashes of identical boards should match");
    assert_ne!(hash1, hash3, "Hashes of different boards should differ");
}

// ========================
// Piece-influence variant tests
// ========================

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_front_donor_changes_movement() {
    let board: Board = "k8/9/9/4R4/4G4/9/9/9/8K b - 1".parse().unwrap();
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::E1,
        promotion: false,
    };

    assert!(board.is_legal_board_move(rook_like));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(rook_like);
        generated
    });
    assert!(generated);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_without_front_donor_uses_native_movement() {
    let board: Board = "k8/9/9/9/4G4/9/9/9/8K b - 1".parse().unwrap();
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A5,
        promotion: false,
    };
    let gold_like = Move::BoardMove {
        from: Square::E5,
        to: Square::D5,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(rook_like));
    assert!(board.is_legal_board_move(gold_like));
}

#[test]
#[cfg(feature = "antouzai")]
fn antouzai_left_donor_changes_movement() {
    let board: Board = "k8/9/9/9/3RG4/9/9/9/8K b - 1".parse().unwrap();
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A5,
        promotion: false,
    };

    assert!(board.is_legal_board_move(rook_like));
}

#[test]
#[cfg(feature = "antouzai")]
fn antouzai_right_donor_changes_movement() {
    let board: Board = "9/k8/9/9/4GB3/9/9/9/8K b - 1".parse().unwrap();
    let bishop_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A1,
        promotion: false,
    };

    assert!(board.is_legal_board_move(bishop_like));
}

#[test]
#[cfg(feature = "antouzai")]
fn antouzai_left_and_right_donors_union_movement() {
    let board: Board = "9/k8/9/9/3RGB3/9/9/9/8K b - 1".parse().unwrap();
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A5,
        promotion: false,
    };
    let bishop_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A1,
        promotion: false,
    };

    assert!(board.is_legal_board_move(rook_like));
    assert!(board.is_legal_board_move(bishop_like));

    let mut generated_rook = false;
    let mut generated_bishop = false;
    board.generate_board_moves(|mvs| {
        generated_rook |= mvs.has(rook_like);
        generated_bishop |= mvs.has(bishop_like);
        generated_rook && generated_bishop
    });
    assert!(generated_rook);
    assert!(generated_bishop);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_king_capture_removes_enemy_donor_attack() {
    let board: Board = "k8/9/4n4/4g4/3K5/9/9/9/9 b - 1".parse().unwrap();
    let from = board.king(Color::Black);
    let to = board
        .colored_pieces(Color::White, Piece::Gold)
        .next_square()
        .unwrap();
    let capture = Move::BoardMove {
        from,
        to,
        promotion: false,
    };

    let moves = crate::variant_rules::pseudo_legals_for(
        crate::variant_rules::effective_piece(&board, Color::Black, from),
        Color::Black,
        from,
        board.occupied(),
    );
    assert!(moves.has(to));

    let mut after = board.clone();
    after.play_unchecked(capture);
    let (checkers, _) = after.calculate_checkers_and_pins(Color::Black);
    assert!(checkers.is_empty());

    assert!(board.is_legal_board_move(capture));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(capture);
        generated
    });
    assert!(generated);
}

#[test]
#[cfg(feature = "antouzai")]
fn antouzai_king_capture_removes_enemy_donor_attack() {
    let board: Board = "k8/9/9/3gn4/2K6/9/9/9/9 b - 1".parse().unwrap();
    let from = board.king(Color::Black);
    let to = board
        .colored_pieces(Color::White, Piece::Gold)
        .next_square()
        .unwrap();
    let capture = Move::BoardMove {
        from,
        to,
        promotion: false,
    };

    let moves = crate::variant_rules::effective_movements(&board, Color::Black, from)
        .pseudo_legals(Color::Black, from, board.occupied());
    assert!(moves.has(to));

    let mut after = board.clone();
    after.play_unchecked(capture);
    let (checkers, _) = after.calculate_checkers_and_pins(Color::Black);
    assert!(checkers.is_empty());

    assert!(board.is_legal_board_move(capture));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(capture);
        generated
    });
    assert!(generated);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_effective_slider_check_is_detected() {
    let board: Board = "k8/9/9/9/9/9/4p3K/4r4/9 b - 1".parse().unwrap();
    assert_eq!(board.checkers(), Square::G5.bitboard());
    test_is_legal(board);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_capture_of_enemy_donor_must_not_expose_own_king() {
    let board: Board =
        "2sg1k3/4g2b1/l2Kp1s1+P/pP2PPpp1/2+r6/P6P1/+n3+bgP2/2+p5+l/3+s3+n1 b Prgs2n2l5p 129"
            .parse()
            .unwrap();
    let capture_donor = Move::BoardMove {
        from: Square::D5,
        to: Square::C5,
        promotion: false,
    };

    let mut after = board.clone();
    after.play_unchecked(capture_donor);
    let (checkers, _) = after.calculate_checkers_and_pins(Color::Black);
    assert!(
        !checkers.is_empty(),
        "removing the Pawn donor restores the White Gold's native check"
    );

    assert!(!board.is_legal_board_move(capture_donor));
    assert!(!board.is_legal(capture_donor));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(capture_donor);
        generated
    });
    assert!(!generated);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_influenced_king_may_move_next_to_enemy_king_when_not_attacked() {
    let board: Board =
        "2+B1R1+N+R1/3s2N1+B/4s4/2p2k+L2/p2pP2P1/2PPKp3/P4P3/+p1G6/4+pNG2 w 2G2SNL4P2l2p 126"
            .parse()
            .unwrap();
    let adjacent = Move::BoardMove {
        from: Square::D4,
        to: Square::E4,
        promotion: false,
    };

    let effective_moves = crate::variant_rules::pseudo_legals_for(
        crate::variant_rules::effective_piece(&board, Color::White, Square::D4),
        Color::White,
        Square::D4,
        board.occupied(),
    );
    assert!(effective_moves.has(Square::E4));

    let mut after = board.clone();
    after.play_unchecked(adjacent);
    assert_eq!(
        crate::variant_rules::effective_piece(&after, Color::Black, after.king(Color::Black)),
        Piece::Pawn
    );
    let (checkers, _) = after.calculate_checkers_and_pins(Color::White);
    assert!(
        checkers.is_empty(),
        "the adjacent enemy King does not attack with King movement here"
    );

    assert!(board.is_legal_board_move(adjacent));
    assert!(board.is_legal(adjacent));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(adjacent);
        generated
    });
    assert!(generated);

    let reparsed: Board = after.to_string().parse().unwrap();
    assert_eq!(reparsed, after);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_last_rank_drops_stay_illegal_but_second_rank_knight_drop_is_legal() {
    let board: Board = "k8/9/9/9/9/9/9/9/8K b NLP 1".parse().unwrap();
    let forbidden = [
        Move::Drop {
            piece: Piece::Pawn,
            to: Square::A5,
        },
        Move::Drop {
            piece: Piece::Lance,
            to: Square::A5,
        },
        Move::Drop {
            piece: Piece::Knight,
            to: Square::A5,
        },
    ];
    let allowed = Move::Drop {
        piece: Piece::Knight,
        to: Square::B5,
    };

    for mv in forbidden {
        assert!(!board.is_legal_drop(mv));
    }
    assert!(board.is_legal_drop(allowed));

    let mut saw_allowed = false;
    let mut saw_forbidden = false;
    board.generate_drops(|mvs| {
        saw_allowed |= mvs.has(allowed);
        saw_forbidden |= forbidden.into_iter().any(|mv| mvs.has(mv));
        saw_allowed && saw_forbidden
    });

    assert!(saw_allowed);
    assert!(!saw_forbidden);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_last_rank_move_must_promote() {
    let board: Board = "k8/4B4/4P4/9/9/9/9/9/8K b - 1".parse().unwrap();
    let non_promotion = Move::BoardMove {
        from: Square::C5,
        to: Square::A3,
        promotion: false,
    };
    let promotion = Move::BoardMove {
        from: Square::C5,
        to: Square::A3,
        promotion: true,
    };

    assert!(!board.is_legal_board_move(non_promotion));
    assert!(board.is_legal_board_move(promotion));

    let mut saw_non_promotion = false;
    let mut saw_promotion = false;
    board.generate_board_moves(|mvs| {
        saw_non_promotion |= mvs.has(non_promotion);
        saw_promotion |= mvs.has(promotion);
        saw_non_promotion && saw_promotion
    });

    assert!(!saw_non_promotion);
    assert!(saw_promotion);
}

#[test]
#[cfg(feature = "anhoku")]
fn anhoku_knight_may_remain_unpromoted_on_second_rank() {
    let board: Board = "k8/4B4/4N4/9/9/9/9/9/8K b - 1".parse().unwrap();
    let non_promotion = Move::BoardMove {
        from: Square::C5,
        to: Square::B4,
        promotion: false,
    };

    assert!(board.is_legal_board_move(non_promotion));

    let mut saw_non_promotion = false;
    board.generate_board_moves(|mvs| {
        saw_non_promotion |= mvs.has(non_promotion);
        saw_non_promotion
    });

    assert!(saw_non_promotion);
}

#[test]
#[cfg(feature = "antouzai")]
fn antouzai_effective_slider_check_is_detected() {
    let board: Board = "k8/9/9/9/9/9/3rp3K/9/9 b - 1".parse().unwrap();
    assert_eq!(board.checkers(), Square::G5.bitboard());
    test_is_legal(board);
}

#[test]
#[cfg(feature = "tenkyo")]
fn tenkyo_point_symmetric_enemy_donor_changes_movement() {
    let board: Board = "1k7/9/6R2/9/9/9/2b6/9/8K b - 1".parse().unwrap();
    let diagonal = Move::BoardMove {
        from: Square::C3,
        to: Square::B2,
        promotion: false,
    };
    let native_rook = Move::BoardMove {
        from: Square::C3,
        to: Square::C2,
        promotion: false,
    };

    assert!(board.is_legal_board_move(diagonal));
    assert!(!board.is_legal_board_move(native_rook));
}

#[test]
#[cfg(feature = "tenkyo")]
fn tenkyo_point_symmetric_friendly_donor_changes_movement() {
    let board: Board = "1k7/9/6R2/9/9/9/2B6/9/8K b - 1".parse().unwrap();
    let diagonal = Move::BoardMove {
        from: Square::C3,
        to: Square::B2,
        promotion: false,
    };

    assert!(board.is_legal_board_move(diagonal));

    let center_board: Board = "1k7/9/9/9/4R4/9/9/9/8K b - 1".parse().unwrap();
    assert_eq!(
        crate::variant_rules::effective_piece(&center_board, Color::Black, Square::E5),
        Piece::Rook
    );
}

#[test]
#[cfg(feature = "tenkyo")]
fn tenkyo_quiet_move_creating_reflected_donor_check_is_rejected() {
    let board: Board = "k8/9/9/9/6g1K/2R6/9/9/9 b - 1".parse().unwrap();
    let creates_check = Move::BoardMove {
        from: Square::G6,
        to: Square::G5,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(creates_check));
}

#[test]
#[cfg(feature = "tenjiku")]
fn tenjiku_keeps_native_and_adds_annan_backer_movement() {
    let board: Board = "1k7/9/9/9/4R4/4B4/9/9/K8 b - 1".parse().unwrap();
    let donor_diagonal = Move::BoardMove {
        from: Square::E5,
        to: Square::D4,
        promotion: false,
    };
    let native_rook = Move::BoardMove {
        from: Square::E5,
        to: Square::E6,
        promotion: false,
    };

    assert!(board.is_legal_board_move(donor_diagonal));
    assert!(board.is_legal_board_move(native_rook));
}

#[test]
#[cfg(feature = "tenjiku")]
fn tenjiku_king_move_into_donor_only_attack_is_rejected() {
    let board: Board = "k4K3/9/9/9/4g4/4r4/9/9/9 b - 1".parse().unwrap();
    let into_donor_attack = Move::BoardMove {
        from: Square::D1,
        to: Square::E1,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(into_donor_attack));
}

#[test]
#[cfg(feature = "tenjiku")]
fn tenjiku_backed_slider_native_check_is_detected() {
    let board: Board = "k8/9/9/4g4/4r4/9/9/9/4K4 b - 1".parse().unwrap();

    assert_eq!(board.checkers(), Square::E5.bitboard());
    test_is_legal(board);
}

#[test]
#[cfg(feature = "anki")]
fn anki_unions_knight_square_donors_and_replaces_native_movement() {
    let board: Board = "1k7/9/3G1B3/9/4R4/9/9/9/K8 b - 1".parse().unwrap();
    let bishop_move = Move::BoardMove {
        from: Square::E5,
        to: Square::D4,
        promotion: false,
    };
    let gold_move = Move::BoardMove {
        from: Square::E5,
        to: Square::D5,
        promotion: false,
    };
    let native_rook_move = Move::BoardMove {
        from: Square::E5,
        to: Square::E7,
        promotion: false,
    };

    assert!(board.is_legal_board_move(bishop_move));
    assert!(board.is_legal_board_move(gold_move));
    assert!(!board.is_legal_board_move(native_rook_move));
}

#[test]
#[cfg(feature = "anki")]
fn anki_king_move_into_donor_only_attack_is_rejected() {
    let board: Board = "k4K3/9/9/6r2/4g4/9/9/9/9 b - 1".parse().unwrap();
    let into_donor_attack = Move::BoardMove {
        from: Square::D1,
        to: Square::E1,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(into_donor_attack));
}

// ========================
// Annan-specific tests
// ========================

#[test]
#[cfg(feature = "annan")]
#[cfg(not(feature = "oute"))]
fn annan_king_capture_removes_enemy_backer_attack() {
    let board: Board = "k8/4K4/4r4/4p4/9/9/9/9/9 b - 1".parse().unwrap();
    let from = board.king(Color::Black);
    let to = board
        .colored_pieces(Color::White, Piece::Rook)
        .next_square()
        .unwrap();
    let capture = Move::BoardMove {
        from,
        to,
        promotion: false,
    };

    let moves = crate::variant_rules::pseudo_legals_for(
        crate::variant_rules::effective_piece(&board, Color::Black, from),
        Color::Black,
        from,
        board.occupied(),
    );
    assert!(moves.has(to));

    let mut after = board.clone();
    after.play_unchecked(capture);
    let (checkers, _) = after.calculate_checkers_and_pins(Color::Black);
    assert!(checkers.is_empty());

    assert!(board.is_legal_board_move(capture));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(capture);
        generated
    });
    assert!(generated);
}

/// Capturing the backer resolves check when the checker only attacks via backing.
///
/// Position: Black King on 5i, White King on 1a, White Pawn on 5g backed by
/// White Rook on 5f. The Pawn moves like a Rook and checks the King along the file.
/// Black Rook on 5a can capture the backer on 5f, removing the check.
#[test]
#[cfg(feature = "annan")]
#[cfg(not(feature = "oute"))]
fn annan_capture_backer_resolves_check() {
    // rank a: Black Rook on 5a
    // rank c: White King on 9c (safe from Black Rook — different file)
    // rank f: White Rook on 5f (backer)
    // rank g: White Pawn on 5g (checker, moves like Rook due to backing)
    // rank i: Black King on 5i
    let board: Board = "4R4/9/k8/9/9/4r4/4p4/9/4K4 b - 1".parse().unwrap();

    assert!(
        !board.checkers().is_empty(),
        "Black King should be in check from backed Pawn"
    );

    // Capturing the backer (White Rook on 5f) with Black Rook from 5a
    let capture_backer = Move::BoardMove {
        from: Square::A5, // 5a
        to: Square::F5,   // 5f
        promotion: false,
    };
    assert!(
        board.is_legal(capture_backer),
        "Capturing the backer should be legal to resolve check"
    );

    // Verify: after capturing backer, Black is no longer in check
    let mut after = board.clone();
    after.play_unchecked(capture_backer);
    assert!(
        after.checkers().is_empty(),
        "After capturing backer, check should be resolved"
    );
}

/// Capturing the backer does NOT resolve check when the checker natively attacks the king.
///
/// Position: White Gold on 5h backed by White Rook on 5g.
/// The Gold moves like a Rook due to backing, but natively also attacks 5i.
/// Capturing the Rook (backer on 5g) doesn't help — Gold still checks natively.
#[test]
#[cfg(feature = "annan")]
fn annan_capture_backer_does_not_help_native_check() {
    // rank b: White King on 9b (safe)
    // rank g: White Rook on 5g (backer)
    // rank h: White Gold on 5h (checker — natively attacks 5i as Gold)
    // rank i: Black King on 5i
    // Black has a Rook on 5a to have a piece that could capture 5g
    let board: Board = "4R4/k8/9/9/9/9/4r4/4g4/4K4 b - 1".parse().unwrap();

    assert!(
        !board.checkers().is_empty(),
        "Black King should be in check from Gold"
    );

    // Capturing the backer (Rook on 5g) should NOT resolve check
    // because the Gold on 5h natively attacks 5i.
    let capture_backer = Move::BoardMove {
        from: Square::A5, // 5a
        to: Square::G5,   // 5g
        promotion: false,
    };
    assert!(
        !board.is_legal(capture_backer),
        "Capturing backer should NOT be legal when checker natively attacks king"
    );
}

/// Drops can interpose against a non-slider that is effectively a slider due to backing.
///
/// Position: White Pawn on 5g backed by White Rook on 5f → Pawn checks like Rook.
/// Black should be able to drop a piece on 5h to interpose.
#[test]
#[cfg(feature = "annan")]
#[cfg(not(feature = "oute"))]
fn annan_drop_interpose_backed_slider() {
    // rank b: White King on 9b (safe)
    // rank f: White Rook on 5f (backer)
    // rank g: White Pawn on 5g (checker, moves like Rook)
    // rank i: Black King on 5i
    let board: Board = "9/k8/9/9/9/4r4/4p4/9/4K4 b G 1".parse().unwrap();

    assert!(
        !board.checkers().is_empty(),
        "Black King should be in check"
    );

    // Drop Gold on 5h to interpose
    let drop = Move::Drop {
        piece: Piece::Gold,
        to: Square::H5, // 5h
    };
    assert!(
        board.is_legal(drop),
        "Dropping on interposition square should be legal against backed-slider check"
    );
}

/// Drops cannot interpose against an unbacked non-slider check.
#[test]
#[cfg(feature = "annan")]
fn annan_drop_no_interpose_non_slider() {
    // White Pawn on 5h (no backer) gives check to Black King on 5i
    // Black has a Gold in hand — but cannot interpose (no ray to block)
    // rank b: White King on 9b (safe)
    // rank h: White Pawn on 5h (no backer, checks King on 5i)
    // rank i: Black King on 5i
    let board: Board = "9/k8/9/9/9/9/9/4p4/4K4 b G 1".parse().unwrap();

    assert!(
        !board.checkers().is_empty(),
        "Black King should be in check from Pawn"
    );

    // No valid drop should resolve check (non-slider, nothing to interpose)
    let mut any_legal_drop = false;
    board.generate_drops(|moves| {
        for _mv in moves {
            any_legal_drop = true;
            return true;
        }
        false
    });
    assert!(!any_legal_drop, "No drop should resolve a non-slider check");
}

#[test]
#[cfg(feature = "annan")]
fn annan_sideways_pawn_move_creating_nifu_is_illegal() {
    let board: Board = "8k/9/4P4/9/9/9/3P5/3G5/K8 b - 1".parse().unwrap();

    let mv = Move::BoardMove {
        from: Square::G6, // 6g
        to: Square::G5,   // 5g
        promotion: false,
    };

    assert!(!board.is_legal_board_move(mv));
    assert!(!board.is_legal(mv));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(mv);
        generated
    });
    assert!(
        !generated,
        "A pawn move that creates nifu should not be generated"
    );
}

#[test]
#[cfg(feature = "annan")]
fn annan_nifu_pawn_move_is_legal_only_with_promotion() {
    let board: Board = "8k/9/3P5/3GG4/9/9/4P4/9/K8 b - 1".parse().unwrap();

    let non_promo = Move::BoardMove {
        from: Square::C6, // 6c
        to: Square::C5,   // 5c
        promotion: false,
    };
    let promo = Move::BoardMove {
        from: Square::C6, // 6c
        to: Square::C5,   // 5c
        promotion: true,
    };

    assert!(!board.is_legal_board_move(non_promo));
    assert!(board.is_legal_board_move(promo));

    let mut generated_non_promo = false;
    let mut generated_promo = false;
    board.generate_board_moves(|mvs| {
        generated_non_promo |= mvs.has(non_promo);
        generated_promo |= mvs.has(promo);
        false
    });

    assert!(
        !generated_non_promo,
        "The non-promotion nifu move should not be generated"
    );
    assert!(
        generated_promo,
        "The promotion move should still be generated"
    );
}

#[test]
#[cfg(feature = "annan")]
fn annan_sideways_pawn_move_updates_pawnless_files() {
    let board: Board = "8k/9/9/9/9/9/3P5/3G5/K8 b - 1".parse().unwrap();

    let mv = Move::BoardMove {
        from: Square::G6, // 6g
        to: Square::G5,   // 5g
        promotion: false,
    };

    assert!(board.is_legal_board_move(mv));

    let mut after = board.clone();
    after.play_unchecked(mv);

    assert!(
        after.pawn_drop_ok(Color::Black, Square::E6),
        "The source file should become pawnless after the pawn moves away"
    );
    assert!(
        !after.pawn_drop_ok(Color::Black, Square::E5),
        "The destination file should stop being pawnless after the pawn moves in"
    );
}

#[test]
#[cfg(feature = "annan")]
fn annan_nifu_pawn_move_does_not_count_as_check() {
    let board: Board = "9/9/4P4/9/9/5k3/3P5/3GG4/K8 b - 1".parse().unwrap();

    let mv = Move::BoardMove {
        from: Square::G6, // 6g
        to: Square::G5,   // 5g
        promotion: false,
    };

    assert!(!board.is_legal_board_move(mv));

    let mut generated = false;
    board.generate_checks(|mvs| {
        generated |= mvs.has(mv);
        generated
    });
    assert!(
        !generated,
        "A pawn move that becomes nifu should not be treated as a checking move"
    );

    let mut after = board.clone();
    after.play_unchecked(mv);
    assert!(
        after.checkers().is_empty(),
        "The moved nifu pawn itself should not be counted as a checker"
    );
}

#[test]
#[cfg(feature = "annan")]
fn annan_illegal_pawn_drop_mate_is_not_legal_or_generated() {
    let board: Board =
        "1nsg1gb1+B/1r1k5/2pp2p1p/1p4gp1/2n3n2/1P1PP2P1/2P1LKP1P/2+r6/2+l2GS+l1 w SL3Psn2p 1"
            .parse()
            .unwrap();
    let pawn_drop_mate: Move = "P*4f".parse().unwrap();

    assert!(
        !board.is_legal_drop(pawn_drop_mate),
        "illegal pawn-drop mate should not be legal"
    );
    assert!(
        !board.is_legal(pawn_drop_mate),
        "illegal pawn-drop mate should be excluded from legal moves"
    );

    let mut generated_drop = false;
    board.generate_drops(|moves| {
        generated_drop |= moves.has(pawn_drop_mate);
        generated_drop
    });
    assert!(
        !generated_drop,
        "illegal pawn-drop mate should not be generated as a drop"
    );

    let mut generated_move = false;
    board.generate_moves(|moves| {
        generated_move |= moves.has(pawn_drop_mate);
        generated_move
    });
    assert!(
        !generated_move,
        "illegal pawn-drop mate should not be generated as a legal move"
    );

    let mut generated_check = false;
    board.generate_checks(|moves| {
        generated_check |= moves.has(pawn_drop_mate);
        generated_check
    });
    assert!(
        !generated_check,
        "illegal pawn-drop mate should not be generated as a checking move"
    );
}

#[test]
#[cfg(feature = "annan")]
#[cfg(not(feature = "oute"))]
fn annan_double_check_can_be_resolved_by_capturing_shared_backer() {
    let board: Board =
        "1nsgkgs+Bl/1r5b1/2pp2p1p/1p5P1/2n6/1P1Pl4/2P2PP1P/5K3/1+lS+rpGSN+l w N4Pgp 1"
            .parse()
            .unwrap();
    let mating_try: Move = "6i5h".parse().unwrap();
    assert!(board.is_legal(mating_try));

    let mut after = board.clone();
    after.play_unchecked(mating_try);

    assert_eq!(
        after.checkers().len(),
        2,
        "the mating try currently creates a double check"
    );

    let defense: Move = "4i5h".parse().unwrap();
    assert!(
        after.is_legal(defense),
        "capturing the shared checker/backer should resolve both checks"
    );

    let mut generated = false;
    after.generate_moves(|mvs| {
        generated |= mvs.has(defense);
        generated
    });
    assert!(generated, "the legal defense should be generated");

    let mut resolved = after.clone();
    resolved.play_unchecked(defense);
    assert!(
        resolved.checkers().is_empty(),
        "after the capture, Black should no longer be in check"
    );
}

// ========================
// Taimen (対面将棋): enemy piece in front donates movement (mutual swap)
// ========================

#[test]
#[cfg(feature = "taimen")]
fn taimen_enemy_front_donor_changes_movement() {
    // Black Gold on E5 with an enemy (White) Rook directly in front: the Gold
    // moves like a Rook. Mirrors the anhoku layout, but the donor is an enemy.
    let board: Board = "k8/9/9/4r4/4G4/9/9/9/8K b - 1".parse().unwrap();
    // E5 -> E1 is a rook-only horizontal slide (the front donor on D5 only blocks
    // the vertical file, so this distinguishes rook movement cleanly).
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::E1,
        promotion: false,
    };

    assert!(board.is_legal_board_move(rook_like));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(rook_like);
        generated
    });
    assert!(generated);

    // The swap is mutual: the enemy Rook in front moves like a Gold.
    let rook_sq = board
        .colored_pieces(Color::White, Piece::Rook)
        .next_square()
        .unwrap();
    assert_eq!(
        crate::variant_rules::effective_piece(&board, Color::Black, Square::E5),
        Piece::Rook
    );
    assert_eq!(
        crate::variant_rules::effective_piece(&board, Color::White, rook_sq),
        Piece::Gold
    );
}

#[test]
#[cfg(feature = "taimen")]
fn taimen_without_enemy_front_donor_uses_native_movement() {
    // No enemy in front: the Gold keeps its native movement.
    let board: Board = "k8/9/9/9/4G4/9/9/9/8K b - 1".parse().unwrap();
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A5,
        promotion: false,
    };
    let gold_like = Move::BoardMove {
        from: Square::E5,
        to: Square::D5,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(rook_like));
    assert!(board.is_legal_board_move(gold_like));
}

// ========================
// Haimen (背面将棋): enemy piece behind donates movement (mutual swap)
// ========================

#[test]
#[cfg(feature = "haimen")]
fn haimen_enemy_back_donor_changes_movement() {
    // Black Gold on E5 with an enemy (White) Rook directly behind: the Gold
    // moves like a Rook. Mirrors the annan layout, but the donor is an enemy.
    let board: Board = "k8/9/9/9/4G4/4r4/9/9/8K b - 1".parse().unwrap();
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A5,
        promotion: false,
    };

    assert!(board.is_legal_board_move(rook_like));

    let mut generated = false;
    board.generate_board_moves(|mvs| {
        generated |= mvs.has(rook_like);
        generated
    });
    assert!(generated);

    // The swap is mutual: the enemy Rook behind moves like a Gold.
    let rook_sq = board
        .colored_pieces(Color::White, Piece::Rook)
        .next_square()
        .unwrap();
    assert_eq!(
        crate::variant_rules::effective_piece(&board, Color::Black, Square::E5),
        Piece::Rook
    );
    assert_eq!(
        crate::variant_rules::effective_piece(&board, Color::White, rook_sq),
        Piece::Gold
    );
}

#[test]
#[cfg(feature = "haimen")]
fn haimen_without_enemy_back_donor_uses_native_movement() {
    // No enemy behind: the Gold keeps its native movement.
    let board: Board = "k8/9/9/9/4G4/9/9/9/8K b - 1".parse().unwrap();
    let rook_like = Move::BoardMove {
        from: Square::E5,
        to: Square::A5,
        promotion: false,
    };
    let gold_like = Move::BoardMove {
        from: Square::E5,
        to: Square::D5,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(rook_like));
    assert!(board.is_legal_board_move(gold_like));
}

#[test]
#[cfg(feature = "taimen")]
fn taimen_quiet_move_creating_enemy_donor_check_is_rejected() {
    // Black is not in check. Moving the Black Rook G5->F5 places it directly in
    // front of the White Pawn on E5, donating rook movement to that pawn, which
    // then checks the Black King on A5 up the file. The move is not pinned and
    // there was no checker, so it must be rejected by the post-move donor recheck.
    let board: Board = "4K4/9/9/9/4p4/9/4R4/9/8k b - 1".parse().unwrap();
    assert!(board.checkers().is_empty());

    let self_check = Move::BoardMove {
        from: Square::G5,
        to: Square::F5,
        promotion: false,
    };
    let safe = Move::BoardMove {
        from: Square::G5,
        to: Square::H5,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(self_check));
    assert!(board.is_legal_board_move(safe));

    // It must not be generated either.
    let mut generated_self_check = false;
    let mut generated_safe = false;
    board.generate_board_moves(|mvs| {
        generated_self_check |= mvs.has(self_check);
        generated_safe |= mvs.has(safe);
        false
    });
    assert!(!generated_self_check);
    assert!(generated_safe);
}

#[test]
#[cfg(feature = "haimen")]
fn haimen_quiet_move_creating_enemy_donor_check_is_rejected() {
    // Black is not in check. Moving the Black Rook C5->D5 places it directly behind
    // the White Pawn on E5, donating rook movement to that pawn, which then checks
    // the Black King on I5 down the file. The move is not pinned and there was no
    // checker, so it must be rejected by the post-move donor recheck.
    let board: Board = "8k/9/4R4/9/4p4/9/9/9/4K4 b - 1".parse().unwrap();
    assert!(board.checkers().is_empty());

    let self_check = Move::BoardMove {
        from: Square::C5,
        to: Square::D5,
        promotion: false,
    };
    let safe = Move::BoardMove {
        from: Square::C5,
        to: Square::B5,
        promotion: false,
    };

    assert!(!board.is_legal_board_move(self_check));
    assert!(board.is_legal_board_move(safe));

    let mut generated_self_check = false;
    let mut generated_safe = false;
    board.generate_board_moves(|mvs| {
        generated_self_check |= mvs.has(self_check);
        generated_safe |= mvs.has(safe);
        false
    });
    assert!(!generated_self_check);
    assert!(generated_safe);
}

#[test]
#[cfg(feature = "taimen")]
fn taimen_drop_creating_enemy_donor_check_is_rejected() {
    // Dropping a Black Rook in front of the White Pawn on E5 (F5) donates rook
    // movement to it, checking the Black King on A5. Such a drop must be rejected
    // even though Black is not currently in check.
    let board: Board = "4K4/9/9/9/4p4/9/9/9/8k b R 1".parse().unwrap();
    assert!(board.checkers().is_empty());

    let self_check = Move::Drop {
        piece: Piece::Rook,
        to: Square::F5,
    };
    assert!(!board.is_legal_drop(self_check));

    let mut generated = false;
    board.generate_drops(|mvs| {
        generated |= mvs.has(self_check);
        false
    });
    assert!(!generated);
}

#[test]
#[cfg(feature = "taimen")]
fn taimen_check_resolved_by_drop_on_checker_donor_square() {
    // White Rook on E5 checks the Black King on A5 up the file. Dropping a Black
    // Gold on F5 (directly in front of the rook) turns the rook into a gold, which
    // no longer checks. F5 is outside the between-rays {B5,C5,D5}, so it must still
    // be generated and accepted as a legal evasion.
    let board: Board = "4K4/9/9/9/4r4/9/9/9/8k b G 1".parse().unwrap();
    assert!(!board.checkers().is_empty());

    let donor_drop = Move::Drop {
        piece: Piece::Gold,
        to: Square::F5,
    };
    let useless_drop = Move::Drop {
        piece: Piece::Gold,
        to: Square::I9,
    };

    assert!(board.is_legal_drop(donor_drop));
    assert!(!board.is_legal_drop(useless_drop));

    let mut generated_donor = false;
    let mut generated_useless = false;
    board.generate_moves(|mvs| {
        generated_donor |= mvs.has(donor_drop);
        generated_useless |= mvs.has(useless_drop);
        false
    });
    assert!(generated_donor);
    assert!(!generated_useless);
}

#[test]
#[cfg(feature = "taimen")]
fn taimen_check_resolved_by_board_move_to_checker_donor_square() {
    // White Rook on E5 checks the Black King on A5. The Black Gold on G5 can step
    // forward onto F5 (the rook's donor square), turning the rook into a gold and
    // resolving the check. F5 is outside the between-rays, so this board move must
    // be generated and accepted.
    let board: Board = "4K4/9/9/9/4r4/9/4G4/9/8k b - 1".parse().unwrap();
    assert!(!board.checkers().is_empty());

    let donor_move = Move::BoardMove {
        from: Square::G5,
        to: Square::F5,
        promotion: false,
    };
    let non_resolving = Move::BoardMove {
        from: Square::G5,
        to: Square::G4,
        promotion: false,
    };

    assert!(board.is_legal_board_move(donor_move));
    assert!(!board.is_legal_board_move(non_resolving));

    let mut generated = false;
    board.generate_moves(|mvs| {
        generated |= mvs.has(donor_move);
        false
    });
    assert!(generated);
}

#[test]
#[cfg(feature = "haimen")]
fn haimen_check_resolved_by_drop_on_checker_donor_square() {
    // White Rook on E5 checks the Black King on I5 down the file. Dropping a Black
    // Gold on D5 (directly behind the rook) turns the rook into a gold, resolving
    // the check. D5 is outside the between-rays {F5,G5,H5}, so it must still be
    // generated and accepted as a legal evasion.
    let board: Board = "8k/9/9/9/4r4/9/9/9/4K4 b G 1".parse().unwrap();
    assert!(!board.checkers().is_empty());

    let donor_drop = Move::Drop {
        piece: Piece::Gold,
        to: Square::D5,
    };
    let useless_drop = Move::Drop {
        piece: Piece::Gold,
        to: Square::A1,
    };

    assert!(board.is_legal_drop(donor_drop));
    assert!(!board.is_legal_drop(useless_drop));

    let mut generated_donor = false;
    board.generate_moves(|mvs| {
        generated_donor |= mvs.has(donor_drop);
        false
    });
    assert!(generated_donor);
}

#[test]
#[cfg(feature = "taimen")]
fn taimen_false_pin_blocker_donor_can_move_off_ray() {
    // White Gold on E5 moves like a Rook only because the Black Rook on F5 donates
    // that movement (F5 is in front of the gold). The rook on F5 is also the sole
    // blocker shielding the Black King on G5, so the pre-move pin test flags it.
    // But moving F5 off the file removes the donor, the gold reverts to gold and no
    // longer attacks the king, so F5->F4 is legal and must be generated.
    let board: Board = "k8/9/9/9/4g4/4R4/4K4/9/9 b - 1".parse().unwrap();
    assert!(board.checkers().is_empty());

    let off_ray = Move::BoardMove {
        from: Square::F5,
        to: Square::F4,
        promotion: false,
    };
    assert!(board.is_legal_board_move(off_ray));

    let mut generated = false;
    board.generate_moves(|mvs| {
        generated |= mvs.has(off_ray);
        false
    });
    assert!(generated);
}

#[test]
#[cfg(feature = "haimen")]
fn haimen_false_pin_blocker_donor_can_move_off_ray() {
    // White Gold on E5 moves like a Rook only because the Black Rook on D5 donates
    // that movement (D5 is behind the gold). D5 is also the sole blocker shielding
    // the Black King on C5; moving it off the file removes the donor, so D5->D4 is
    // a legal escape that must be generated despite the pre-move pin test.
    let board: Board = "k8/9/4K4/4R4/4g4/9/9/9/9 b - 1".parse().unwrap();
    assert!(board.checkers().is_empty());

    let off_ray = Move::BoardMove {
        from: Square::D5,
        to: Square::D4,
        promotion: false,
    };
    assert!(board.is_legal_board_move(off_ray));

    let mut generated = false;
    board.generate_moves(|mvs| {
        generated |= mvs.has(off_ray);
        false
    });
    assert!(generated);
}

// ---------------------------------------------------------------------------
// neko family (run-reflection donor variants)
// ---------------------------------------------------------------------------

// Cross-checks the fast generator against independent legality oracles for the
// current position:
//   (a) soundness: every generated move, once played, leaves our own king safe;
//   (b) board-move and drop membership agree with `is_legal` (whose in-check path
//       uses the authoritative clone-and-recompute `variant_move_resolves_check`).
#[cfg(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
))]
fn neko_assert_consistent(board: &Board) {
    use std::collections::HashSet;

    let color = board.side_to_move();
    let mut legals: HashSet<Move> = HashSet::new();
    board.generate_moves(|mvs| {
        legals.extend(mvs);
        false
    });

    // (a) soundness
    for &mv in &legals {
        let mut b = board.clone();
        b.play_unchecked(mv);
        let (checkers, _) = b.calculate_checkers_and_pins(color);
        assert!(
            checkers.is_empty(),
            "generated move leaves king in check: {mv}"
        );
    }

    // (b) board moves. `is_legal_board_move` is permissive about the promotion
    // flag for physically non-promotable pieces (it only checks the promotion
    // zone, not `is_promotable`), so the generator and `is_legal` only have to
    // agree on the canonical encodings the generator actually emits.
    for from in Square::ALL {
        let promotable = board
            .piece_on(from)
            .is_some_and(|piece| piece.is_promotable());
        for to in Square::ALL {
            for promotion in [false, true] {
                if promotion && !promotable {
                    continue;
                }
                let mv = Move::BoardMove {
                    from,
                    to,
                    promotion,
                };
                assert_eq!(legals.contains(&mv), board.is_legal(mv), "board move {mv}");
            }
        }
    }

    // (b) drops
    for &piece in &[
        Piece::Pawn,
        Piece::Lance,
        Piece::Knight,
        Piece::Silver,
        Piece::Gold,
        Piece::Bishop,
        Piece::Rook,
    ] {
        if !board.has_in_hand(color, piece) {
            continue;
        }
        for to in Square::ALL {
            let mv = Move::Drop { piece, to };
            assert_eq!(legals.contains(&mv), board.is_legal(mv), "drop {mv}");
        }
    }
}

#[test]
#[cfg(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki"
))]
fn neko_generated_moves_are_legal_and_consistent() {
    let mut rng = rng();

    fn rollout(board: &mut Board, depth: usize, rng: &mut ThreadRng) {
        neko_assert_consistent(board);
        if depth == 0 {
            return;
        }
        let mut v: Vec<Move> = Vec::new();
        board.generate_moves(|mvs| {
            v.extend(mvs);
            false
        });
        if v.is_empty() {
            return;
        }
        let mv = *v.choose(rng).unwrap();
        board.play_unchecked(mv);
        rollout(board, depth - 1, rng);
    }

    for _ in 0..20 {
        let mut board = Board::startpos();
        rollout(&mut board, 24, &mut rng);
    }
    // Longer games reach captures, drops, checks and pins.
    for _ in 0..6 {
        let mut board = Board::startpos();
        rollout(&mut board, 120, &mut rng);
    }
}

#[test]
#[cfg(feature = "neko")]
fn neko_vertical_friendly_run_swaps_abilities() {
    use crate::variant_rules::effective_piece;
    // Black Pawn (E5) directly above Black Rook (F5): a friendly vertical run.
    let board: Board = "k8/9/9/9/4P4/4R4/9/9/8K b - 1".parse().unwrap();
    assert_eq!(
        effective_piece(&board, Color::Black, Square::E5),
        Piece::Rook
    );
    assert_eq!(
        effective_piece(&board, Color::Black, Square::F5),
        Piece::Pawn
    );

    // The Pawn now moves as a Rook (sideways along its rank).
    assert!(board.is_legal_board_move(Move::BoardMove {
        from: Square::E5,
        to: Square::E9,
        promotion: false,
    }));
    // The Rook now moves as a Pawn, so it cannot slide sideways anymore.
    assert!(!board.is_legal_board_move(Move::BoardMove {
        from: Square::F5,
        to: Square::F9,
        promotion: false,
    }));
}

#[test]
#[cfg(feature = "neko")]
fn neko_king_participates_in_run() {
    use crate::variant_rules::effective_piece;
    // Black King (E5) above Black Rook (F5): the King gains rook movement and the
    // Rook gains king movement.
    let board: Board = "k8/9/9/9/4K4/4R4/9/9/9 b - 1".parse().unwrap();
    assert_eq!(
        effective_piece(&board, Color::Black, Square::E5),
        Piece::Rook
    );
    assert_eq!(
        effective_piece(&board, Color::Black, Square::F5),
        Piece::King
    );
}

#[test]
#[cfg(feature = "nekoneko")]
fn nekoneko_vertical_enemy_run_swaps_abilities() {
    use crate::variant_rules::effective_piece;
    // Black Pawn (E5) above a White Rook (F5): runs include enemy pieces, so the
    // Pawn adopts the enemy Rook's movement.
    let board: Board = "k8/9/9/9/4P4/4r4/9/9/8K b - 1".parse().unwrap();
    assert_eq!(
        effective_piece(&board, Color::Black, Square::E5),
        Piece::Rook
    );
}

#[test]
#[cfg(feature = "yokoneko")]
fn yokoneko_horizontal_friendly_run_swaps_abilities() {
    use crate::variant_rules::effective_piece;
    // Black Pawn (E5) next to Black Rook (E4) along rank E: a horizontal run.
    let board: Board = "k8/9/9/9/4PR3/9/9/9/8K b - 1".parse().unwrap();
    assert_eq!(
        effective_piece(&board, Color::Black, Square::E5),
        Piece::Rook
    );
    assert_eq!(
        effective_piece(&board, Color::Black, Square::E4),
        Piece::Pawn
    );
}

#[test]
#[cfg(feature = "yokonekoneko")]
fn yokonekoneko_horizontal_enemy_run_swaps_abilities() {
    use crate::variant_rules::effective_piece;
    // Black Pawn (E5) next to a White Rook (E4) along rank E.
    let board: Board = "k8/9/9/9/4Pr3/9/9/9/8K b - 1".parse().unwrap();
    assert_eq!(
        effective_piece(&board, Color::Black, Square::E5),
        Piece::Rook
    );
}

// The candidate-based checker and pin detection must agree with the reference
// computation built from the full movement-influence map, for both colors, on
// every child of positions reached by random rollouts (including drops).
#[test]
#[cfg(feature = "donor-category")]
fn candidate_checkers_match_influence_reference() {
    fn assert_same(board: &Board) {
        for color in Color::ALL {
            let fast = board.calculate_checkers_and_pins_excluding(color, BitBoard::EMPTY);
            let reference = board.calculate_checkers_and_pins_by_influence(color, BitBoard::EMPTY);
            assert_eq!(fast, reference, "checkers and pins of {color:?} in {board}");
            assert_eq!(
                board.candidate_checkers(color, BitBoard::EMPTY),
                reference.0,
                "checkers of {color:?} in {board}"
            );
        }
    }

    let mut rng = rng();
    let mut checked_positions = 0usize;
    let mut checks_seen = 0usize;
    for _ in 0..40 {
        let mut board = Board::startpos();
        for _ in 0..80 {
            let mut v: Vec<Move> = Vec::new();
            board.generate_moves(|mvs| {
                v.extend(mvs);
                false
            });
            if v.is_empty() {
                break;
            }
            for &mv in &v {
                let mut child = board.clone();
                child.play_unchecked(mv);
                assert_same(&child);
                checked_positions += 1;
                checks_seen += usize::from(!child.checkers().is_empty());
            }
            board.play_unchecked(*v.choose(&mut rng).unwrap());
        }
    }
    assert!(checked_positions > 10_000);
    assert!(checks_seen > 0);
}

// The per-square `effective_movements` shortcut must agree with the full
// movement-influence map on every piece of positions reached by random rollouts.
#[test]
#[cfg(feature = "donor-category")]
fn effective_movements_match_influence_map() {
    use crate::variant_rules::{MovementInfluence, effective_movements};

    let mut rng = rng();
    let mut compared = 0usize;
    for _ in 0..40 {
        let mut board = Board::startpos();
        for _ in 0..80 {
            for color in Color::ALL {
                let influence = MovementInfluence::compute(&board, color);
                for square in board.colors(color) {
                    let native = board.piece_on(square).unwrap();
                    assert_eq!(
                        effective_movements(&board, color, square),
                        influence.effective_movements(native, square),
                        "{color:?} {square} in {board}"
                    );
                    compared += 1;
                }
            }
            let mut v: Vec<Move> = Vec::new();
            board.generate_moves(|mvs| {
                v.extend(mvs);
                false
            });
            if v.is_empty() {
                break;
            }
            board.play_unchecked(*v.choose(&mut rng).unwrap());
        }
    }
    assert!(compared > 10_000);
}

// `generate_checks` must emit exactly the legal moves after which the
// opponent's recorded checkers are non-empty.
#[test]
#[cfg(feature = "donor-category")]
fn donor_generate_checks_match_replayed_checkers() {
    use std::collections::HashSet;

    let mut rng = rng();
    let mut checks_seen = 0usize;
    for _ in 0..40 {
        let mut board = Board::startpos();
        for _ in 0..80 {
            let mut v: Vec<Move> = Vec::new();
            board.generate_moves(|mvs| {
                v.extend(mvs);
                false
            });
            if v.is_empty() {
                break;
            }
            let expected: HashSet<Move> = v
                .iter()
                .copied()
                .filter(|&mv| {
                    let mut child = board.clone();
                    child.play_unchecked(mv);
                    !child.checkers().is_empty()
                })
                .collect();
            let mut generated: HashSet<Move> = HashSet::new();
            board.generate_checks(|mvs| {
                generated.extend(mvs);
                false
            });
            assert_eq!(generated, expected, "{board}");
            checks_seen += expected.len();
            board.play_unchecked(*v.choose(&mut rng).unwrap());
        }
    }
    assert!(checks_seen > 0);
}

// The uchi-fuzume shortcuts must agree with replaying the pawn drop: the
// prefilter with the checkers `play_unchecked` records, and a reported legal
// capture with the generated moves.
#[test]
#[cfg(feature = "donor-category")]
fn donor_pawn_drop_mate_shortcuts_match_replay() {
    let mut rng = rng();
    let mut checking_drops = 0usize;
    for _ in 0..30 {
        let mut board = Board::startpos();
        for _ in 0..100 {
            let color = board.side_to_move();
            if board.checkers().is_empty() && board.has(!color, Piece::King) {
                let mut board = board.clone();
                if !board.has_in_hand(color, Piece::Pawn) {
                    board.unchecked_set_hand(color, Piece::Pawn, 1);
                }
                // Pawn drops are only considered on files without our pawn.
                let mut pawnless = !board.occupied();
                for pawn in board.colored_pieces(color, Piece::Pawn) {
                    pawnless &= !pawn.file().bitboard();
                }
                for to in pawnless {
                    let mut child = board.clone();
                    child.play_unchecked(Move::Drop {
                        piece: Piece::Pawn,
                        to,
                    });
                    let gives_check = child.checkers().has(to);
                    assert_eq!(
                        board.dropped_pawn_gives_check(to),
                        gives_check,
                        "{to} in {board}"
                    );
                    if gives_check {
                        checking_drops += 1;
                        let mut capture = false;
                        child.generate_moves(|mvs| {
                            capture |= mvs.into_iter().any(|mv| {
                                matches!(mv, Move::BoardMove { to: target, .. } if target == to)
                            });
                            capture
                        });
                        assert_eq!(child.has_legal_capture_of(to), capture, "{to} in {child}");
                    }
                }
            }
            let mut v: Vec<Move> = Vec::new();
            board.generate_moves(|mvs| {
                v.extend(mvs);
                false
            });
            if v.is_empty() {
                break;
            }
            board.play_unchecked(*v.choose(&mut rng).unwrap());
        }
    }
    assert!(checking_drops > 0);
}
