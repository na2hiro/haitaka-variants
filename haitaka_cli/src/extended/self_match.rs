//! Paired self-play between two JSON search settings of the same rule, through
//! the string API shared by every JSON engine (v1–v5). Chu shogi can use a
//! network for each player.
use anyhow::{Context, Result, anyhow};
use clap::Args;
use haitaka::extended::compiled::*;
#[cfg(feature = "four-player")]
use haitaka::extended::four_player::{CANDIDATE_SEATS, same_side};
#[cfg(not(feature = "four-player"))]
const CANDIDATE_SEATS: &[u8] = &[0, 1];
#[cfg(not(feature = "four-player"))]
fn same_side(a: u8, b: u8) -> bool {
    a == b
}
use haitaka::extended::{JsonPruning, put_kept_table, set_json_pruning, take_kept_table};
use rand::{SeedableRng, rngs::StdRng, seq::IndexedRandom};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Args, Debug)]
pub struct SelfMatchArgs {
    #[arg(long)]
    output: PathBuf,
    #[arg(long, default_value_t = 64, value_parser = clap::value_parser!(u32).range(1..))]
    pairs: u32,
    #[arg(long, default_value_t = 23)]
    seed: u64,
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..))]
    jobs: u32,
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
    move_ms: u32,
    /// Plies including the random opening.
    #[arg(long, default_value_t = 1024)]
    max_plies: u32,
    #[arg(long, default_value_t = 6)]
    opening_plies: u32,
    #[arg(long, default_value = "none")]
    candidate_pruning: String,
    #[arg(long, default_value = "none")]
    opponent_pruning: String,
    /// Chu shogi: the opponent's network, or `handcrafted`. Defaults to `--nnue`.
    #[arg(long)]
    opponent_nnue: Option<PathBuf>,
}

#[derive(Default, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Counters {
    moves: u64,
    states: u64,
    elapsed_ms: f64,
    depth_sum: u64,
}

struct Played {
    /// 0: candidate won, 1: opponent won, 2: draw or cap.
    result: u8,
    capped: bool,
    plies: u32,
    counters: [Counters; 2],
    /// Singles: where the candidate finished, from 1 (first) to 0 (last).
    placement: Option<f64>,
}

#[cfg(feature = "four-player")]
fn placement(position: &str, seat: u8) -> Result<Option<f64>> {
    let game = CompiledGame::parse(position).map_err(|e| anyhow!(e))?;
    Ok(game.placement(seat).filter(|_| CANDIDATE_SEATS.len() == 4))
}
#[cfg(not(feature = "four-player"))]
fn placement(_position: &str, _seat: u8) -> Result<Option<f64>> {
    Ok(None)
}

#[cfg(feature = "chushogi")]
pub fn load_chu(path: &std::path::Path) -> Result<haitaka_wasm::ChuNnue> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    haitaka_wasm::ChuNnue::from_bytes(&bytes).map_err(|e| anyhow!(e))
}

fn outcome(position: &str) -> Result<Value> {
    let inspected: Value = serde_json::from_str(&inspect_json(position).map_err(|e| anyhow!(e))?)?;
    Ok(inspected["outcome"].clone())
}

fn side_to_move(position: &str) -> Result<u8> {
    let value: Value = serde_json::from_str(position)?;
    value["position"]["sideToMove"]
        .as_u64()
        .or_else(|| value["sideToMove"].as_u64())
        .and_then(|seat| u8::try_from(seat).ok())
        .context("position without sideToMove")
}

fn opening(rng: &mut StdRng, plies: u32) -> Result<Option<String>> {
    let mut position = start_position_json();
    for _ in 0..plies {
        let moves: Vec<Value> =
            serde_json::from_str(&legal_moves_json(&position).map_err(|e| anyhow!(e))?)?;
        let Some(mv) = moves.choose(rng) else {
            return Ok(None);
        };
        position = apply_move_json(&position, &mv.to_string()).map_err(|e| anyhow!(e))?;
    }
    Ok((outcome(&position)?["kind"] == "ongoing").then_some(position))
}

fn play(
    mut position: String,
    candidate_side: u8,
    pruning: [JsonPruning; 2],
    args: &SelfMatchArgs,
    search: &dyn Fn(usize, &str, u32) -> Result<String, String>,
) -> Result<Played> {
    let mut counters = [Counters::default(); 2];
    let mut tables: [Option<Box<dyn std::any::Any>>; 2] = [None, None];
    let mut plies = args.opening_plies;
    loop {
        let state = outcome(&position)?;
        if state["kind"] != "ongoing" {
            let result = match state["winner"].as_u64() {
                Some(w) if same_side(w as u8, candidate_side) => 0,
                Some(_) => 1,
                None => 2,
            };
            return Ok(Played {
                result,
                capped: false,
                plies,
                counters,
                placement: placement(&position, candidate_side)?,
            });
        }
        if plies >= args.max_plies {
            return Ok(Played {
                result: 2,
                capped: true,
                plies,
                counters,
                placement: None,
            });
        }
        let seat = usize::from(!same_side(side_to_move(&position)?, candidate_side));
        set_json_pruning(pruning[seat]);
        put_kept_table(tables[seat].take());
        let result: Value =
            serde_json::from_str(&search(seat, &position, args.move_ms).map_err(|e| anyhow!(e))?)?;
        tables[seat] = take_kept_table();
        let c = &mut counters[seat];
        c.moves += 1;
        c.states += result["states"].as_u64().unwrap_or(0);
        c.elapsed_ms += result["elapsedMs"].as_f64().unwrap_or(0.0);
        c.depth_sum += result["completedDepth"].as_u64().unwrap_or(0);
        let mv = &result["bestMove"];
        if mv.is_null() {
            // Search scores a position without a move as lost; a Speed side
            // that cannot end its turn with its king safe has none.
            let lost = same_side(side_to_move(&position)?, candidate_side);
            return Ok(Played {
                result: if cfg!(feature = "four-player") {
                    2
                } else {
                    u8::from(lost)
                },
                capped: false,
                plies,
                counters,
                placement: None,
            });
        }
        position = apply_move_json(&position, &mv.to_string()).map_err(|e| anyhow!(e))?;
        plies += 1;
    }
}

pub fn run(args: SelfMatchArgs, nnue: Option<&std::path::Path>) -> Result<()> {
    let pruning = [
        JsonPruning::parse_for(&args.candidate_pruning, Some(NAME)).map_err(|e| anyhow!(e))?,
        JsonPruning::parse_for(&args.opponent_pruning, Some(NAME)).map_err(|e| anyhow!(e))?,
    ];
    #[cfg(feature = "chushogi")]
    let models = {
        let opponent = match args.opponent_nnue.as_deref() {
            Some(path) if path.as_os_str() == "handcrafted" => None,
            path => path.or(nnue),
        };
        [
            nnue.map(load_chu).transpose()?,
            opponent.map(load_chu).transpose()?,
        ]
    };
    #[cfg(not(feature = "chushogi"))]
    anyhow::ensure!(
        nnue.is_none() && args.opponent_nnue.is_none(),
        "self-match networks are only for Chu shogi"
    );
    let search = |_seat: usize, position: &str, ms: u32| -> Result<String, String> {
        #[cfg(feature = "chushogi")]
        if let Some(model) = &models[_seat] {
            return model.search_json(position, 100, ms, 0);
        }
        search_json(position, 100, ms, 0)
    };
    std::fs::create_dir_all(&args.output)?;
    let next = AtomicU32::new(0);
    let games = Mutex::new(Vec::new());
    std::thread::scope(|scope| -> Result<()> {
        let workers: Vec<_> = (0..args.jobs.min(args.pairs))
            .map(|_| {
                scope.spawn(|| -> Result<()> {
                    loop {
                        let pair = next.fetch_add(1, Ordering::Relaxed);
                        if pair >= args.pairs {
                            return Ok(());
                        }
                        let mut rng = StdRng::seed_from_u64(
                            args.seed.wrapping_mul(1_000_003) ^ u64::from(pair),
                        );
                        let start = (0..1000)
                            .find_map(|_| opening(&mut rng, args.opening_plies).transpose())
                            .context("no random opening")??;
                        let played: Vec<_> = CANDIDATE_SEATS
                            .iter()
                            .map(|&seat| play(start.clone(), seat, pruning, &args, &search))
                            .collect::<Result<_>>()?;
                        games.lock().unwrap().push((pair, played));
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().map_err(|_| anyhow!("worker panicked"))??;
        }
        Ok(())
    })?;
    let games = games.into_inner().unwrap();
    let mut bins = vec![0u32; 2 * CANDIDATE_SEATS.len() + 1];
    let (mut wins, mut losses, mut draws, mut capped) = (0, 0, 0, 0);
    let mut totals = [Counters::default(); 2];
    let mut records = Vec::new();
    for (pair, played) in &games {
        let mut bin = 0;
        for game in played {
            match game.result {
                0 => {
                    wins += 1;
                    bin += 2;
                }
                1 => losses += 1,
                _ => {
                    draws += 1;
                    bin += 1;
                }
            }
            capped += u32::from(game.capped);
            for (total, c) in totals.iter_mut().zip(game.counters) {
                total.moves += c.moves;
                total.states += c.states;
                total.elapsed_ms += c.elapsed_ms;
                total.depth_sum += c.depth_sum;
            }
            records.push(
                json!({"pair":pair,"result":game.result,"plies":game.plies,"capped":game.capped}),
            );
        }
        bins[bin] += 1;
    }
    let depth = |c: &Counters| c.depth_sum as f64 / c.moves.max(1) as f64;
    let nps = |c: &Counters| c.states as f64 * 1000.0 / c.elapsed_ms.max(1.0);
    let mut report = json!({
        "candidatePruning": pruning[0].to_string(), "opponentPruning": pruning[1].to_string(),
        "nnue": nnue, "opponentNnue": args.opponent_nnue, "moveMs": args.move_ms, "pairs": args.pairs, "seed": args.seed,
        "wins": wins, "losses": losses, "draws": draws, "capped": capped,
        "depth": [depth(&totals[0]), depth(&totals[1])],
        "nps": [nps(&totals[0]), nps(&totals[1])],
    });
    if CANDIDATE_SEATS.len() == 4 {
        report["rotationScoreBins"] = json!(bins);
        #[cfg(feature = "four-player")]
        {
            let placements: Vec<Vec<_>> = games
                .iter()
                .map(|(_, played)| played.iter().map(|game| game.placement).collect())
                .collect();
            report["placement"] = super::nnue::placement_summary(&placements);
        }
    } else {
        let bins: [u32; 5] = bins.try_into().unwrap();
        let (_, elo, ci) = crate::paired_rating(bins);
        report["pairScoreBins"] = json!(bins);
        report["elo"] = json!(elo);
        report["elo95Ci"] = json!(ci);
    }
    std::fs::write(
        args.output.join("games.json"),
        serde_json::to_string(&records)?,
    )?;
    std::fs::write(
        args.output.join("report.json"),
        serde_json::to_string_pretty(&report)?,
    )?;
    println!("{report}");
    Ok(())
}
