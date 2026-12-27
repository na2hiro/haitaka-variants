//! Searches with `Position::mop_up` against searches without it, from paired
//! random openings. `MOP_UP_AB="pairs,nodes,max_plies"`; run with
//! `--ignored --nocapture` under one rule feature.
use super::*;
use crate::extended::search::search_position;

fn start<R: ClassicalRule>() -> ClassicalGame<R> {
    ClassicalGame::root(
        Position::<R>::from_wire(&WirePosition {
            side_to_move: 0,
            pieces: R::initial(),
            hands: Default::default(),
            state: Default::default(),
        })
        .unwrap(),
    )
}

fn ab<R: ClassicalRule>() {
    let spec = std::env::var("MOP_UP_AB").unwrap_or("32,20000,400".into());
    let v: Vec<u32> = spec.split(',').map(|x| x.parse().unwrap()).collect();
    let (pairs, nodes, max_plies) = (v[0] as usize, v[1], v[2] as usize);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let totals = std::sync::Mutex::new([0usize; 4]);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .min(4)
        {
            s.spawn(|| {
                loop {
                    let pair = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if pair >= pairs {
                        break;
                    }
                    let mut seed = 1000 + pair as u64;
                    let mut opening = start::<R>();
                    for _ in 0..6 {
                        let m = opening.moves();
                        if m.is_empty() {
                            break;
                        }
                        seed = mix64(seed);
                        opening.play(m[(seed % m.len() as u64) as usize]).unwrap();
                    }
                    for mop_side in 0..2u8 {
                        let mut g = opening.clone();
                        let mut plies = 0;
                        while g.outcome() == Outcome::ONGOING && plies < max_plies {
                            let side = g.current().side;
                            MOP_UP_OFF.with(|c| c.set(side != mop_side));
                            let r = search_position(&mut g, 100, 1_000_000, nodes, None).unwrap();
                            let Some(mv) = r.best_move else { break };
                            g.play(mv).unwrap();
                            plies += 1;
                        }
                        let o = g.outcome();
                        let mut t = totals.lock().unwrap();
                        if o == Outcome::win(mop_side) {
                            t[0] += 1;
                        } else if o == Outcome::win(mop_side ^ 1) {
                            t[2] += 1;
                        } else {
                            t[1] += 1;
                            if plies >= max_plies {
                                t[3] += 1;
                            }
                        }
                    }
                }
            });
        }
    });
    let t = totals.into_inner().unwrap();
    let n = (t[0] + t[1] + t[2]) as f64;
    let score = (t[0] as f64 + 0.5 * t[1] as f64) / n;
    let elo = -400.0 * (1.0 / score.clamp(1e-3, 1.0 - 1e-3) - 1.0).log10();
    eprintln!(
        "{}: mop-up vs none W{} D{} L{} (capped {}) elo {elo:+.0}",
        R::NAME,
        t[0],
        t[1],
        t[2],
        t[3]
    );
}

#[cfg(feature = "shoshogi")]
#[test]
#[ignore]
fn shoshogi_mop_up_ab() {
    ab::<ShoClassical>();
}
#[cfg(feature = "washogi")]
#[test]
#[ignore]
fn washogi_mop_up_ab() {
    ab::<Washogi>();
}
#[cfg(feature = "heian-dai")]
#[test]
#[ignore]
fn heian_dai_mop_up_ab() {
    ab::<HeianDai>();
}
#[cfg(feature = "daishogi")]
#[test]
#[ignore]
fn daishogi_mop_up_ab() {
    ab::<Daishogi>();
}

/// King and two Golds against a bare King: decided, good for the stronger
/// side, and better with the bare King on the edge than in the centre.
#[cfg(feature = "shoshogi")]
#[test]
fn mop_up_prefers_the_bare_royal_on_the_edge() {
    let keep = [[5, 9], [4, 9], [6, 9], [5, 1]];
    let bonus = |weak_at: [u16; 2], side: u8| {
        let mut pieces: Vec<_> = ShoClassical::initial()
            .into_iter()
            .filter(|p| keep.contains(&p.at))
            .collect();
        pieces
            .iter_mut()
            .filter(|p| p.color == 1)
            .for_each(|p| p.at = weak_at);
        Position::<ShoClassical>::from_wire(&WirePosition {
            side_to_move: side,
            pieces,
            hands: Default::default(),
            state: Default::default(),
        })
        .unwrap()
        .mop_up()
    };
    // Both four files or ranks away from the attacking King.
    let edge = bonus([1, 5], 0).unwrap();
    let centre = bonus([5, 5], 0).unwrap();
    assert!(edge > centre && centre >= 1000, "{edge} {centre}");
    assert_eq!(bonus([1, 5], 1), Some(-edge));
    // The initial position is not decided.
    assert_eq!(start::<ShoClassical>().current().mop_up(), None);
}
