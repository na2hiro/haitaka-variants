//! Experiments with the random shogi search. Results of single games are
//! mostly luck, so `random-regret` compares search shapes on fixed positions
//! and `random-match` confirms the promising ones over thousands of games.
use anyhow::{Context, Result, anyhow, ensure};
use clap::Args;
use haitaka::extended::classical::random::{
    Handcrafted, RandomParams, choice_values, network_choice_values, set_random_params,
};
use haitaka::extended::compiled::*;
use haitaka_wasm::ClassicalNnue;
use rand::{Rng, SeedableRng, rngs::StdRng, seq::IndexedRandom};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Args, Debug)]
pub struct MatchArgs {
    /// Search shape of the candidate, `name=value,...` over the defaults.
    #[arg(long, default_value = "")]
    candidate: String,
    #[arg(long, default_value = "")]
    opponent: String,
    /// Network of the candidate; handcrafted evaluation if omitted.
    #[arg(long)]
    candidate_nnue: Option<PathBuf>,
    #[arg(long)]
    opponent_nnue: Option<PathBuf>,
    /// Zero plays random legal moves.
    #[arg(long, default_value_t = 100)]
    candidate_depth: u8,
    #[arg(long, default_value_t = 100)]
    opponent_depth: u8,
    /// Games in total; the players swap sides every game.
    #[arg(long, default_value_t = 1000)]
    games: u32,
    #[arg(long, default_value_t = 1)]
    jobs: u32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value_t = 0)]
    move_ms: u32,
    #[arg(long, default_value_t = 0)]
    nodes_per_move: u32,
    #[arg(long, default_value_t = 600)]
    max_plies: u32,
}

#[derive(Args, Debug)]
pub struct RegretArgs {
    /// Search shapes to compare, separated by `;`.
    #[arg(long, default_value = "")]
    shapes: String,
    #[arg(long, default_value_t = 200)]
    positions: u32,
    #[arg(long, default_value_t = 1)]
    jobs: u32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// The yardstick: depth and shape.
    #[arg(long, default_value_t = 3)]
    reference_depth: u8,
    #[arg(
        long,
        default_value = "leaf_choices=30,leaf_sample=12,scan=30,scan_sample=12,width=8,sample=8,root_sample=16,margin=0.3,gain=0.4,loss=1"
    )]
    reference: String,
    #[arg(long, default_value_t = 100)]
    max_depth: u8,
    #[arg(long, default_value_t = 0)]
    move_ms: u32,
    #[arg(long, default_value_t = 0)]
    nodes_per_move: u32,
    /// Evaluate the yardstick and the searches with this network.
    #[arg(long)]
    network: Option<PathBuf>,
}

fn shape(spec: &str) -> Result<RandomParams> {
    RandomParams::parse(spec).map_err(|e| anyhow!(e))
}

fn limits(move_ms: u32, nodes: u32) -> Result<(u32, u32)> {
    ensure!(
        (move_ms == 0) != (nodes == 0),
        "give either --move-ms or --nodes-per-move"
    );
    Ok((if move_ms == 0 { u32::MAX } else { move_ms }, nodes))
}

fn seeded(seed: u64, index: u32) -> StdRng {
    StdRng::seed_from_u64(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(index))
}

/// Moves with a single landing square are certain, so games from the start
/// position would mostly repeat each other; begin with random moves.
fn opening(rng: &mut StdRng) -> Result<CompiledGame> {
    loop {
        let mut game = CompiledGame::start();
        for _ in 0..OPENING_PLIES {
            let Some(&mv) = game.moves().choose(rng) else {
                break;
            };
            game.play(mv).map_err(|e| anyhow!(e))?;
        }
        if game.outcome().kind == "ongoing" {
            return Ok(game);
        }
    }
}
const OPENING_PLIES: u32 = 8;

fn parallel(count: u32, jobs: u32, work: impl Fn(u32) -> Result<()> + Sync) -> Result<()> {
    let next = AtomicU32::new(0);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..jobs)
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= count {
                            return Ok(());
                        }
                        work(i)?;
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .try_for_each(|t| t.join().map_err(|_| anyhow!("worker panicked"))?)
    })
}

struct Player {
    shape: RandomParams,
    network: Option<ClassicalNnue>,
    depth: u8,
}

#[derive(Default, Clone, Copy)]
struct Counters {
    moves: u64,
    states: u64,
    ms: f64,
    depth: u64,
}

pub fn play_match(args: MatchArgs) -> Result<()> {
    let (timeout, nodes) = limits(args.move_ms, args.nodes_per_move)?;
    let load = |path: &Option<PathBuf>| {
        path.as_deref()
            .map(super::nnue::load)
            .transpose()
            .context("load network")
    };
    let players = [
        Player {
            shape: shape(&args.candidate)?,
            network: load(&args.candidate_nnue)?,
            depth: args.candidate_depth,
        },
        Player {
            shape: shape(&args.opponent)?,
            network: load(&args.opponent_nnue)?,
            depth: args.opponent_depth,
        },
    ];
    // (wins, draws, losses, plies), counters
    let total = Mutex::new(([0u64; 4], [Counters::default(); 2]));
    parallel(args.games, args.jobs, |index| {
        // Both games of a pair share the opening, not the later luck.
        let mut game = opening(&mut seeded(args.seed, index & !1))?;
        let mut rng = seeded(!args.seed, index);
        let candidate_side = (index % 2) as u8;
        let mut counters = [Counters::default(); 2];
        let mut plies = OPENING_PLIES;
        while plies < args.max_plies && game.outcome().kind == "ongoing" {
            let seat = usize::from(game.side_to_move() != candidate_side);
            let player = &players[seat];
            let mv = if player.depth == 0 {
                *game.moves().choose(&mut rng).context("no move")?
            } else {
                set_random_params(Some(player.shape));
                let result = match &player.network {
                    Some(model) => game.search_with_nnue(player.depth, timeout, nodes, model),
                    None => game.search(player.depth, timeout, nodes),
                }
                .map_err(|e| anyhow!(e))?;
                let c = &mut counters[seat];
                c.moves += 1;
                c.states += result.states;
                c.ms += result.elapsed_ms;
                c.depth += u64::from(result.completed_depth);
                let mv = result.best_move.context("no move in an ongoing game")?;
                *game.realizations(mv).choose(&mut rng).unwrap()
            };
            game.play(mv).map_err(|e| anyhow!(e))?;
            plies += 1;
        }
        let mut total = total.lock().unwrap();
        let slot = match game.outcome().winner {
            Some(w) if w == candidate_side => 0,
            Some(_) => 2,
            None => 1,
        };
        total.0[slot] += 1;
        total.0[3] += u64::from(plies);
        for (sum, c) in total.1.iter_mut().zip(counters) {
            sum.moves += c.moves;
            sum.states += c.states;
            sum.ms += c.ms;
            sum.depth += c.depth;
        }
        Ok(())
    })?;
    let ([wins, draws, losses, plies], counters) = total.into_inner().unwrap();
    let n = f64::from(args.games);
    let score = (wins as f64 + 0.5 * draws as f64) / n;
    let variance = (wins as f64 * (1. - score).powi(2)
        + draws as f64 * (0.5 - score).powi(2)
        + losses as f64 * score.powi(2))
        / n;
    let error = 1.96 * (variance / n).sqrt();
    let elo = |s: f64| {
        let s = s.clamp(1e-4, 1. - 1e-4);
        (400. * (s / (1. - s)).log10()).round()
    };
    let side = |c: Counters| {
        let moves = c.moves.max(1) as f64;
        json!({"statesPerMove":(c.states as f64 / moves).round(),
            "nps":(c.states as f64 * 1000. / c.ms.max(0.001)).round(),
            "depth":(c.depth as f64 / moves * 100.).round() / 100.})
    };
    println!(
        "{}",
        json!({"candidate":args.candidate,"opponent":args.opponent,"wins":wins,"draws":draws,"losses":losses,
            "elo":elo(score),"elo95Ci":[elo(score-error),elo(score+error)],"plies":plies as f64/n,
            "search":[side(counters[0]),side(counters[1])]})
    );
    Ok(())
}

pub fn regret(args: RegretArgs) -> Result<()> {
    let (timeout, nodes) = limits(args.move_ms, args.nodes_per_move)?;
    let shapes: Vec<&str> = args.shapes.split(';').map(str::trim).collect();
    let parsed = shapes
        .iter()
        .map(|s| shape(s))
        .collect::<Result<Vec<_>>>()?;
    let reference = shape(&args.reference)?;
    let network = args.network.as_deref().map(super::nnue::load).transpose()?;
    // Per shape: regret, squared regret, states, milliseconds, depth.
    let sums = Mutex::new(vec![[0f64; 5]; shapes.len()]);
    parallel(args.positions, args.jobs, |index| {
        let mut rng = seeded(args.seed, index);
        // A position from quick self-play, uniform over the first 100 plies.
        let game = loop {
            let mut game = opening(&mut rng)?;
            for _ in 0..rng.random_range(0..100) {
                set_random_params(None);
                let mv = match game
                    .search(2, u32::MAX, 400)
                    .map_err(|e| anyhow!(e))?
                    .best_move
                {
                    Some(mv) => mv,
                    None => break,
                };
                let mv = *game.realizations(mv).choose(&mut rng).unwrap();
                game.play(mv).map_err(|e| anyhow!(e))?;
            }
            if game.outcome().kind == "ongoing" {
                break game;
            }
        };
        let values = match &network {
            Some(model) => network_choice_values(&game, model, args.reference_depth, reference),
            None => choice_values(&game, &Handcrafted, args.reference_depth, reference),
        };
        let best = values.iter().map(|v| v.1).fold(-1., f32::max);
        let mut rows = vec![[0f64; 5]; shapes.len()];
        for (row, &shape) in rows.iter_mut().zip(&parsed) {
            set_random_params(Some(shape));
            let mut game = game.clone();
            let result = match &network {
                Some(model) => game.search_with_nnue(args.max_depth, timeout, nodes, model),
                None => game.search(args.max_depth, timeout, nodes),
            }
            .map_err(|e| anyhow!(e))?;
            let mv = result.best_move.context("no move")?;
            let value = values
                .iter()
                .find(|v| v.0 == mv)
                .context("unknown choice")?
                .1;
            let regret = f64::from(best - value);
            if std::env::var_os("LAB_DEBUG").is_some() {
                let mut ranked = values.clone();
                ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
                for v in ranked.iter().take(3).chain([&(mv, value)]) {
                    eprint!("{:.4} {:?} | ", v.1, v.0);
                }
                eprintln!("\n{}", game.to_json());
                eprintln!(
                    "#{index} plies {} choices {} best {best:.4} value {value:.4} score {} states {} depth {}",
                    game.played.len(),
                    values.len(),
                    result.score,
                    result.states,
                    result.completed_depth
                );
            }
            *row = [
                regret,
                regret * regret,
                result.states as f64,
                result.elapsed_ms,
                f64::from(result.completed_depth),
            ];
        }
        let mut sums = sums.lock().unwrap();
        for (sum, row) in sums.iter_mut().zip(rows) {
            for (s, r) in sum.iter_mut().zip(row) {
                *s += r;
            }
        }
        Ok(())
    })?;
    let n = f64::from(args.positions);
    for (name, s) in shapes.iter().zip(sums.into_inner().unwrap()) {
        let mean = s[0] / n;
        let error = ((s[1] / n - mean * mean).max(0.) / n).sqrt();
        println!(
            "regret {:.5} +- {:.5}  states {:>9.0}  ms {:>8.2}  nps {:>9.0}  depth {:.2}  [{name}]",
            mean,
            error,
            s[2] / n,
            s[3] / n,
            s[2] * 1000. / s[3].max(1e-9),
            s[4] / n,
        );
    }
    Ok(())
}
