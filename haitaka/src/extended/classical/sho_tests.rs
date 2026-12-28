//! Differential check: Shoshogi on the classical engine (`ShoClassical`)
//! against the original JSON v1 implementation (`ShoGame`).
use super::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = mix64(self.0);
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn sho_start() -> ShoGame {
    Game {
        history: vec![
            Position::<Shoshogi>::from_wire(&WirePosition {
                side_to_move: 0,
                pieces: Shoshogi::initial(),
                hands: Default::default(),
                state: Default::default(),
            })
            .unwrap(),
        ],
    }
}

fn classical_start() -> ClassicalGame<ShoClassical> {
    ClassicalGame::root(
        Position::<ShoClassical>::from_wire(&WirePosition {
            side_to_move: 0,
            pieces: ShoClassical::initial(),
            hands: Default::default(),
            state: Default::default(),
        })
        .unwrap(),
    )
}

fn classical_moves(g: &ClassicalGame<ShoClassical>) -> Vec<JsonMove> {
    let mut out: Vec<_> = g
        .moves()
        .into_iter()
        .map(|m| match m {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                ..
            } => {
                assert_eq!(path.len(), 1, "Shoshogi has no multi-step moves");
                JsonMove {
                    schema_version: 1,
                    from,
                    to: path[0],
                    promotion,
                }
            }
            ClassicalMove::Drop { .. } => panic!("Shoshogi has no drops"),
        })
        .collect();
    out.sort();
    out
}

fn same_board(a: &ShoGame, b: &ClassicalGame<ShoClassical>) {
    let mut x: Vec<_> = a
        .current()
        .to_wire()
        .pieces
        .into_iter()
        .map(|p| (p.at, p.piece, p.color))
        .collect();
    let wire = b.current().to_wire();
    let mut y: Vec<_> = wire
        .pieces
        .into_iter()
        .map(|p| {
            assert!(p.origin.is_none());
            (p.at, p.piece, p.color)
        })
        .collect();
    x.sort();
    y.sort();
    assert_eq!(x, y);
    assert_eq!(a.current().to_wire().side_to_move, wire.side_to_move);
}

/// Random games; `back` is the chance (in %) of moving the last moved piece
/// straight back, which produces repetitions and perpetual attacks.
fn compare(games: usize, max_plies: usize, back: usize, seed: u64) -> (usize, [usize; 3]) {
    let mut rng = Rng(seed);
    let mut plies = 0;
    let mut outcomes = [0; 3];
    for _ in 0..games {
        let mut a = sho_start();
        let mut b = classical_start();
        let mut last: [Option<JsonMove>; 2] = [None, None];
        for ply in 0..max_plies {
            same_board(&a, &b);
            assert_eq!(a.outcome(), b.outcome(), "outcome at ply {ply}");
            let moves = a.moves();
            assert_eq!(moves, classical_moves(&b), "moves at ply {ply}");
            if moves.is_empty() {
                break;
            }
            let side = a.current().to_wire().side_to_move as usize;
            let reverse = last[side].and_then(|m| {
                let r = JsonMove {
                    schema_version: 1,
                    from: m.to,
                    to: m.from,
                    promotion: false,
                };
                moves.contains(&r).then_some(r)
            });
            let mv = match reverse {
                Some(r) if rng.below(100) < back => r,
                _ => moves[rng.below(moves.len())],
            };
            last[side] = Some(mv);
            a.play(mv).unwrap();
            b.play(ClassicalMove::board(
                mv.from,
                Path::one(mv.to),
                mv.promotion,
            ))
            .unwrap();
            plies += 1;
        }
        let o = a.outcome();
        assert_eq!(o, b.outcome());
        let k = if o == Outcome::ONGOING {
            0
        } else if o == Outcome::DRAW {
            1
        } else {
            2
        };
        outcomes[k] += 1;
    }
    (plies, outcomes)
}

#[test]
fn sho_classical_matches_original_in_random_games() {
    let (plies, outcomes) = compare(400, 300, 0, 1);
    eprintln!("random: plies {plies}, ongoing/draw/win {outcomes:?}");
    assert!(plies > 10_000);
    assert!(
        outcomes[2] > 0,
        "some games must end by capturing the royals"
    );
}

#[test]
fn sho_classical_matches_original_with_repetitions() {
    let (plies, outcomes) = compare(400, 200, 70, 2);
    eprintln!("repetition: plies {plies}, ongoing/draw/win {outcomes:?}");
    assert!(outcomes[1] + outcomes[2] > 0);
}

#[test]
fn sho_classical_perft_matches_original() {
    let mut a = sho_start();
    let mut b = classical_start();
    for depth in 1..=3 {
        assert_eq!(a.perft(depth), b.perft(depth), "perft {depth}");
    }
}

/// The v1 JSON API served by the classical engine returns byte-identical
/// responses to the original implementation along random games.
#[test]
fn sho_v1_api_matches_original_json() {
    use super::sho_v1 as new;
    use crate::extended as old;
    assert_eq!(old::start_position_json(), new::start_position_json());
    let mut rng = Rng(3);
    for game in 0..12 {
        let mut json = new::start_position_json();
        for _ in 0..(30 + game * 10) {
            assert_eq!(
                old::validate_position_json(&json),
                new::validate_position_json(&json)
            );
            assert_eq!(old::inspect_json(&json), new::inspect_json(&json));
            let legal = new::legal_moves_json(&json).unwrap();
            assert_eq!(old::legal_moves_json(&json).unwrap(), legal);
            let moves: Vec<JsonMove> = serde_json::from_str(&legal).unwrap();
            if moves.is_empty() {
                break;
            }
            let mv = serde_json::to_string(&moves[rng.below(moves.len())]).unwrap();
            let next = new::apply_move_json(&json, &mv).unwrap();
            assert_eq!(old::apply_move_json(&json, &mv).unwrap(), next);
            json = next;
        }
        let perft = |s: Result<String, String>| -> u64 {
            serde_json::from_str::<serde_json::Value>(&s.unwrap()).unwrap()["nodes"]
                .as_u64()
                .unwrap()
        };
        assert_eq!(
            perft(old::perft_json(&json, 2)),
            perft(new::perft_json(&json, 2))
        );
        // Rejections keep their messages.
        let bad = r#"{"schemaVersion":1,"from":[1,1],"to":[9,9],"promotion":false}"#;
        assert_eq!(
            old::apply_move_json(&json, bad),
            new::apply_move_json(&json, bad)
        );
        let wrong = json.replacen("\"schemaVersion\":1", "\"schemaVersion\":3", 1);
        assert_eq!(
            old::validate_position_json(&wrong),
            new::validate_position_json(&wrong)
        );
        // A position alone (no history) is a fresh analysis root.
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let alone = serde_json::json!({"schemaVersion":1,"ruleId":43,"position":v["position"],"history":[]}).to_string();
        assert_eq!(
            old::validate_position_json(&alone),
            new::validate_position_json(&alone)
        );
        assert_eq!(old::inspect_json(&alone), new::inspect_json(&alone));
    }
}

#[test]
fn sho_v1_search_reports_a_legal_v1_move() {
    use super::sho_v1 as new;
    let json = new::start_position_json();
    let r: serde_json::Value =
        serde_json::from_str(&new::search_json(&json, 4, 10_000, 200_000).unwrap()).unwrap();
    assert_eq!(r["schemaVersion"], 1);
    let mv = serde_json::to_string(&r["bestMove"]).unwrap();
    assert!(new::apply_move_json(&json, &mv).is_ok(), "{mv}");
}

/// Old (`ShoGame`) vs new (`ShoClassical`) search, paired openings.
/// `SHO_MATCH="pairs,timeout_ms,nodes"`; run with `--ignored --nocapture`.
#[test]
#[ignore]
fn sho_search_old_vs_new_match() {
    use crate::extended::search::search_position;
    let spec = std::env::var("SHO_MATCH").unwrap_or("16,100,0".into());
    let v: Vec<u32> = spec.split(',').map(|x| x.parse().unwrap()).collect();
    let (pairs, timeout, nodes) = (v[0] as usize, v[1], if v[2] == 0 { u32::MAX } else { v[2] });
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(4);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let totals = std::sync::Mutex::new(([0i64; 3], [0u64; 2], [0f64; 2]));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let pair = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if pair >= pairs {
                    break;
                }
                let mut rng = Rng(1000 + pair as u64);
                let mut opening = sho_start();
                for _ in 0..6 {
                    let m = opening.moves();
                    opening.play(m[rng.below(m.len())]).unwrap();
                }
                for new_side in 0..2u8 {
                    let mut a = opening.clone();
                    let mut b = classical_start();
                    // Replay the opening on the classical game.
                    let mut replay = sho_start();
                    for w in &opening.history[1..] {
                        let mv = replay
                            .moves()
                            .into_iter()
                            .find(|&m| {
                                let mut t = replay.clone();
                                t.play(m).unwrap();
                                t.current() == w
                            })
                            .unwrap();
                        replay.play(mv).unwrap();
                        b.play(ClassicalMove::board(mv.from, Path::one(mv.to), mv.promotion)).unwrap();
                    }
                    let mut plies = 0;
                    let mut st = [0u64; 2];
                    let mut ms = [0f64; 2];
                    while a.outcome() == Outcome::ONGOING && plies < 400 && !a.moves().is_empty() {
                        let side = a.current().side;
                        let mv = if side == new_side || std::env::var("SHO_SELF").is_ok() {
                            let r = search_position(&mut b, 100, timeout, nodes, None).unwrap();
                            st[1] += r.states;
                            ms[1] += r.elapsed_ms;
                            match r.best_move.unwrap() {
                                ClassicalMove::Move { from, path, promotion, .. } => JsonMove {
                                    schema_version: 1,
                                    from,
                                    to: path[0],
                                    promotion,
                                },
                                _ => unreachable!(),
                            }
                        } else {
                            let r = search_position(&mut a, 100, timeout, nodes, None).unwrap();
                            st[0] += r.states;
                            ms[0] += r.elapsed_ms;
                            r.best_move.unwrap()
                        };
                        a.play(mv).unwrap();
                        b.play(ClassicalMove::board(mv.from, Path::one(mv.to), mv.promotion)).unwrap();
                        plies += 1;
                    }
                    let o = a.outcome();
                    if plies >= 400 && b.current().mop_up().is_some() {
                        eprintln!("DECIDED {}", serde_json::to_string(&b.current().to_wire()).unwrap());
                    }
                    if o != Outcome::win(0) && o != Outcome::win(1) {
                        let w = a.current().to_wire();
                        let count = |c: u8| w.pieces.iter().filter(|p| p.color == c).count();
                        let royals = |c: u8| {
                            w.pieces
                                .iter()
                                .filter(|p| p.color == c && (p.piece == "ah" || p.piece == "cg"))
                                .count()
                        };
                        let value = |c: u8| -> i32 {
                            w.pieces
                                .iter()
                                .filter(|p| p.color == c)
                                .map(|p| SHO_PIECES.iter().find(|d| d.id == p.piece).unwrap().value)
                                .sum()
                        };
                        eprintln!(
                            "draw plies {plies} reason {} new_side {new_side} pieces {}/{} royals {}/{} material {}/{}",
                            if plies >= 400 { "cap" } else { "repetition" },
                            count(0), count(1), royals(0), royals(1), value(0), value(1)
                        );
                    }
                    let mut t = totals.lock().unwrap();
                    if o == Outcome::win(new_side) {
                        t.0[0] += 1;
                    } else if o == Outcome::win(new_side ^ 1) {
                        t.0[2] += 1;
                    } else {
                        t.0[1] += 1;
                    }
                    for i in 0..2 {
                        t.1[i] += st[i];
                        t.2[i] += ms[i];
                    }
                }
            });
        }
    });
    let (wdl, st, ms) = totals.into_inner().unwrap();
    let n = (wdl[0] + wdl[1] + wdl[2]) as f64;
    let score = (wdl[0] as f64 + 0.5 * wdl[1] as f64) / n;
    let elo = -400.0 * (1.0 / score.clamp(1e-3, 1.0 - 1e-3) - 1.0).log10();
    eprintln!(
        "new vs old: W{} D{} L{} elo {:+.0}; nps old {:.0}k new {:.0}k",
        wdl[0],
        wdl[1],
        wdl[2],
        elo,
        st[0] as f64 / ms[0],
        st[1] as f64 / ms[1]
    );
}

/// From decided positions (`SHO_DECIDED` file, one wire position per line),
/// the classical engine plays both sides; counts wins within 300 plies.
#[test]
#[ignore]
fn sho_convert_decided() {
    use crate::extended::search::search_position;
    let path = std::env::var("SHO_DECIDED").unwrap();
    let nodes: u32 = std::env::var("SHO_NODES").map_or(20_000, |v| v.parse().unwrap());
    let lines = std::fs::read_to_string(path).unwrap();
    let (mut won, mut total, mut plies_sum) = (0, 0, 0);
    for line in lines.lines().filter(|l| !l.is_empty()) {
        let wire: WirePosition<ClassicalState, ClassicalPiece> =
            serde_json::from_str(line).unwrap();
        let mut g = ClassicalGame::root(Position::<ShoClassical>::from_wire(&wire).unwrap());
        let strong = if g.current().mop_up().unwrap() > 0 {
            g.current().side
        } else {
            g.current().side ^ 1
        };
        let mut plies = 0;
        while g.outcome() == Outcome::ONGOING && plies < 300 {
            let r = search_position(&mut g, 100, 100_000, nodes, None).unwrap();
            g.play(r.best_move.unwrap()).unwrap();
            plies += 1;
        }
        total += 1;
        if g.outcome() == Outcome::win(strong) {
            won += 1;
            plies_sum += plies;
        }
        eprintln!("{:?} after {plies}", g.outcome());
    }
    eprintln!(
        "converted {won}/{total}, mean plies {}",
        plies_sum / won.max(1)
    );
}
