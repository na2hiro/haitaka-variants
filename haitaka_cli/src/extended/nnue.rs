use anyhow::{Context, Result, anyhow, ensure};
use clap::Args;
use haitaka::extended::classical::nnue::{self, FeatureLayout, row_capacity};
use haitaka::extended::classical::{ClassicalMove, ClassicalRule};
#[cfg(feature = "shoshogi")]
use haitaka::extended::compiled::v3::{CompiledGame, Selected, start_position_json};
#[cfg(not(feature = "shoshogi"))]
use haitaka::extended::compiled::{CompiledGame, Selected, start_position_json};
use haitaka::extended::{JsonPruning, put_kept_table, set_json_pruning, take_kept_table};
use haitaka_wasm::ClassicalNnue;
use rand::{Rng, SeedableRng, rngs::StdRng, seq::IndexedRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const ROW_CAPACITY: usize = row_capacity::<Selected>();
const ROW_BYTES: usize = 12 + ROW_CAPACITY * 4;
// Keep the 12-byte header. Large rows use two bytes per count and one pad byte.
const WIDE_COUNTS: bool = ROW_CAPACITY > u8::MAX as usize;
const RESULT_OFFSET: usize = if WIDE_COUNTS { 10 } else { 8 };
const CHUNK_GAMES: u32 = 32;

#[derive(Args, Debug)]
pub struct GenerateArgs {
    #[arg(long)]
    output: PathBuf,
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    games: u32,
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    nodes_per_move: u32,
    #[arg(long, default_value_t = 101)]
    seed: u64,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    jobs: u32,
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u16).range(9..))]
    max_plies: u16,
    /// Use the per-game RNG and score-streak adjudication from Board datagen.
    #[arg(long)]
    board_compatible: bool,
    /// Score that ends a game after four searches in a row (raise it for rules
    /// whose start position is already lopsided in material).
    #[arg(long, default_value_t = if Selected::GO_HYBRID { 12_000 } else { 3_000 })]
    adjudicate_score: i32,
    /// Record no position where the side to move can capture. Under forced
    /// captures quiescence never evaluates such positions (it must search the
    /// captures), so they only add noise (toruichi: -9 -> +131 Elo vs hc).
    #[arg(long)]
    skip_capture_positions: bool,
    /// Skip a search iteration unlikely to finish within the node budget (see
    /// `set_iteration_stop_factor`; Board datagen uses 2). 0 searches to the budget.
    #[arg(long, default_value_t = 0)]
    iteration_stop_factor: u32,
    /// JSON search options for the self-play searches (`none`, `recommended`,
    /// or a list; see plans/search-pruning/json.md). Set explicitly on every
    /// worker, so `HAITAKA_JSON_PRUNING` never changes labels by accident.
    #[arg(long, default_value = "none")]
    pruning: String,
}

#[derive(Args, Debug)]
pub struct MatchArgs {
    #[arg(long)]
    output: PathBuf,
    /// An optional opponent network. If omitted, use handcrafted evaluation.
    #[arg(long)]
    opponent: Option<PathBuf>,
    #[arg(long, default_value_t = 256, value_parser = clap::value_parser!(u32).range(1..))]
    pairs: u32,
    #[arg(long, default_value_t = 23)]
    seed: u64,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    jobs: u32,
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
    move_ms: u32,
    /// Search a fixed number of nodes per move instead of `move_ms` (0: use time).
    #[arg(long, default_value_t = 0)]
    nodes_per_move: u32,
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u16).range(7..))]
    max_plies: u16,
    /// Search the opponent without the decided-endgame score (experiments).
    #[arg(long)]
    opponent_no_mop_up: bool,
    /// Search the candidate without the decided-endgame score (experiments).
    #[arg(long)]
    candidate_no_mop_up: bool,
    /// JSON search options for the candidate (`none`, `all`, or a list such as
    /// `poskey,order,lmr`).
    #[arg(long, default_value = "none")]
    candidate_pruning: String,
    /// JSON search options for the opponent.
    #[arg(long, default_value = "none")]
    opponent_pruning: String,
}

pub fn layout() -> Result<()> {
    let layout = FeatureLayout::<Selected>::new().map_err(|e| anyhow!(e))?;
    println!("{}", serde_json::to_string(&layout)?);
    Ok(())
}

pub fn load(path: &Path) -> Result<ClassicalNnue> {
    Ok(load_identified(path)?.0)
}

fn load_identified(path: &Path) -> Result<(ClassicalNnue, String)> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let model = ClassicalNnue::from_bytes(&bytes).map_err(|e| anyhow!("{}", e))?;
    Ok((model, digest))
}

pub fn evaluate(position: &str, model: Option<&Path>) -> Result<()> {
    let model = load(model.context("nnue-eval requires --nnue")?)?;
    let game = CompiledGame::parse(position).map_err(|e| anyhow!(e))?;
    println!("{}", nnue::evaluate(&model, game.current()));
    Ok(())
}

fn rng(seed: u64, index: u32) -> StdRng {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&seed.to_le_bytes());
    bytes[8..12].copy_from_slice(&index.to_le_bytes());
    StdRng::from_seed(bytes)
}

/// What playing `mv` turns into: under random shogi, one of the landings of
/// the chosen piece; otherwise `mv` itself (and `rng` stays untouched).
#[cfg_attr(not(feature = "random-shogi"), allow(unused_variables))]
fn realize(
    game: &CompiledGame,
    mv: ClassicalMove<Selected>,
    rng: &mut StdRng,
) -> ClassicalMove<Selected> {
    #[cfg(feature = "random-shogi")]
    let mv = *game.realizations(mv).choose(rng).unwrap();
    mv
}

fn opening(initial: &CompiledGame, rng: &mut StdRng, plies: u16) -> Result<Option<CompiledGame>> {
    let mut game = initial.clone();
    for _ in 0..plies {
        let legal = game.moves();
        let Some(&mv) = legal.choose(rng) else {
            return Ok(None);
        };
        game.play(mv).map_err(|e| anyhow!(e))?;
    }
    Ok(Some(game))
}

fn redraw_opening(initial: &CompiledGame, rng: &mut StdRng, plies: u16) -> Result<CompiledGame> {
    for _ in 0..1000 {
        if let Some(game) = opening(initial, rng, plies)? {
            return Ok(game);
        }
    }
    anyhow::bail!("random opening ended early after 1000 attempts");
}

fn write_atomic(path: &Path, write: impl FnOnce(&mut BufWriter<File>) -> Result<()>) -> Result<()> {
    let temp = path.with_extension("partial");
    let mut writer = BufWriter::new(File::create(&temp)?);
    write(&mut writer)?;
    writer.flush()?;
    writer.get_ref().sync_all()?;
    drop(writer);
    fs::rename(temp, path)?;
    Ok(())
}

fn run_directory(path: &Path, settings: &Value) -> Result<File> {
    fs::create_dir_all(path)?;
    let lock = File::create(path.join(".lock"))?;
    lock.try_lock()
        .with_context(|| format!("lock {}", path.display()))?;
    let config = path.join("config.json");
    if config.exists() {
        let previous: Value = serde_json::from_reader(File::open(config)?)?;
        ensure!(
            previous == *settings,
            "output directory was started with different settings"
        );
    } else {
        write_atomic(&config, |out| {
            serde_json::to_writer_pretty(out, settings)?;
            Ok(())
        })?;
    }
    Ok(lock)
}

fn parallel(count: u32, jobs: u32, work: impl Fn(u32) -> Result<()> + Sync) -> Result<()> {
    let next = AtomicU32::new(0);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..jobs.min(count))
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            return Ok(());
                        }
                        work(index)?;
                    }
                })
            })
            .collect();
        let results: Vec<Result<()>> = threads
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| anyhow!("self-play worker panicked"))?
            })
            .collect();
        results.into_iter().collect::<Result<()>>()
    })
}

fn row(
    game: &CompiledGame,
    layout: &FeatureLayout<Selected>,
    ply: u16,
    score: i32,
) -> [u8; ROW_BYTES] {
    encode_row(
        (ply, game.side_to_move(), layout.bucket(game.current())),
        [0, 1].map(|side| layout.rows(game.current(), side)),
        score,
    )
}

fn encode_row(
    (ply, side, bucket): (u16, u8, usize),
    features: [impl Iterator<Item = u16>; 2],
    score: i32,
) -> [u8; ROW_BYTES] {
    let mut row = [0; ROW_BYTES];
    row[..2].copy_from_slice(&(score.clamp(-12_000, 12_000) as i16).to_le_bytes());
    row[2..4].copy_from_slice(&ply.to_le_bytes());
    row[4] = side;
    row[5] = bucket as u8;
    for (side, features) in features.into_iter().enumerate() {
        let mut count = 0u16;
        for (i, feature) in features.enumerate() {
            assert!(i < ROW_CAPACITY);
            let offset = 12 + 2 * (side * ROW_CAPACITY + i);
            row[offset..offset + 2].copy_from_slice(&feature.to_le_bytes());
            count += 1;
        }
        if WIDE_COUNTS {
            let offset = 6 + 2 * side;
            row[offset..offset + 2].copy_from_slice(&count.to_le_bytes());
        } else {
            row[6 + side] = count as u8;
        }
    }
    row
}

/// Append a training row made elsewhere, with its result.
#[cfg(feature = "gorimuchu")]
pub fn write_row(
    out: &mut Vec<u8>,
    position: (u16, u8, usize),
    features: [impl Iterator<Item = u16>; 2],
    score: i32,
    result: i8,
) {
    let mut row = encode_row(position, features, score);
    row[RESULT_OFFSET] = result as u8;
    out.extend(row);
}

fn generate_game(
    args: &GenerateArgs,
    initial: &CompiledGame,
    layout: &FeatureLayout<Selected>,
    teacher: Option<&ClassicalNnue>,
    index: u32,
    out: &mut impl Write,
) -> Result<()> {
    haitaka::extended::set_iteration_stop_factor(args.iteration_stop_factor);
    set_json_pruning(
        JsonPruning::parse_for(&args.pruning, Some(Selected::NAME)).map_err(|e| anyhow!(e))?,
    );
    // Each game starts with an empty table, so chunks stay reproducible.
    put_kept_table(None);
    let mut rng = if args.board_compatible {
        StdRng::seed_from_u64(args.seed ^ u64::from(index).wrapping_mul(0x9e37_79b9_7f4a_7c15))
    } else {
        rng(args.seed, index)
    };
    let mut game = if args.board_compatible {
        let Some(game) = opening(initial, &mut rng, 8)? else {
            return Ok(());
        };
        game
    } else {
        redraw_opening(initial, &mut rng, 8)?
    };
    let mut rows = Vec::new();
    let mut adjudication = None;
    let mut streak = 0;
    let mut stuck = None;
    for ply in 8..args.max_plies {
        let result = if let Some(model) = teacher {
            game.search_with_nnue(100, u32::MAX, args.nodes_per_move, model)
        } else {
            game.search(100, u32::MAX, args.nodes_per_move)
        }
        .map_err(|e| anyhow!(e))?;
        let Some(mut mv) = result.best_move else {
            stuck = stuck_winner(&game);
            break;
        };
        if result.completed_depth > 0 {
            if result.score.abs() < 29_000 && !(args.skip_capture_positions && game.can_capture()) {
                rows.push(row(&game, layout, ply, result.score));
            }
            let leader = (result.score.abs() >= args.adjudicate_score)
                .then(|| game.side_to_move() ^ u8::from(result.score < 0));
            streak = if leader.is_none() {
                0
            } else if args.board_compatible || leader == adjudication {
                streak + 1
            } else {
                1
            };
            adjudication = leader;
            if streak >= 4 {
                break;
            }
        }
        if rng.random_bool(0.05) {
            mv = *game
                .moves()
                .choose(&mut rng)
                .context("search returned a move in a terminal position")?;
        }
        game.play(realize(&game, mv, &mut rng))
            .map_err(|e| anyhow!(e))?;
    }
    let winner = if args.board_compatible && streak >= 4 {
        adjudication
    } else {
        game.outcome()
            .winner
            .or(stuck)
            .or(adjudication.filter(|_| streak >= 4))
    };
    for mut row in rows {
        row[RESULT_OFFSET] =
            winner.map_or(0, |winner| if winner == row[4] { 1i8 } else { -1i8 }) as u8;
        out.write_all(&row)?;
    }
    Ok(())
}

/// The winner when search finds no move although the game goes on. Search
/// scores such a node as lost under `STUCK_LOSES`; a Speed side that cannot
/// end its turn with its king safe is one.
fn stuck_winner(game: &CompiledGame) -> Option<u8> {
    (Selected::STUCK_LOSES && game.outcome().kind == "ongoing").then(|| game.side_to_move() ^ 1)
}

pub fn generate(args: GenerateArgs, teacher: Option<&Path>) -> Result<()> {
    let teacher = teacher.map(load_identified).transpose()?;
    let layout = FeatureLayout::new().map_err(|e| anyhow!(e))?;
    let mut settings = json!({
        "version":1, "layoutHash":layout.feature_hash, "games":args.games,
        "seed":args.seed, "nodesPerMove":args.nodes_per_move, "maxPlies":args.max_plies,
        "teacherSha256":teacher.as_ref().map(|(_, hash)| hash),
    });
    if args.board_compatible {
        settings["boardCompatible"] = json!(true);
    }
    if args.skip_capture_positions {
        settings["skipCapturePositions"] = json!(true);
    }
    // Absent when off, so runs written before the option keep matching.
    if args.iteration_stop_factor > 0 {
        settings["iterationStopFactor"] = json!(args.iteration_stop_factor);
    }
    if args.adjudicate_score != 3000 {
        settings["adjudicateScore"] = json!(args.adjudicate_score);
    }
    // Absent when `none`, so runs written before the option keep matching.
    let pruning =
        JsonPruning::parse_for(&args.pruning, Some(Selected::NAME)).map_err(|e| anyhow!(e))?;
    if pruning != JsonPruning::default() {
        settings["pruning"] = json!(pruning.to_string());
    }
    let _lock = run_directory(&args.output, &settings)?;
    let initial = CompiledGame::parse(&start_position_json()).map_err(|e| anyhow!(e))?;
    let chunks = args.games.div_ceil(CHUNK_GAMES);
    let chunk_path = |i| args.output.join(format!("chunk-{i:08}.feat"));
    parallel(chunks, args.jobs, |i| {
        let path = chunk_path(i);
        if !path.exists() {
            let start = i * CHUNK_GAMES;
            write_atomic(&path, |out| {
                for game in start..start.saturating_add(CHUNK_GAMES).min(args.games) {
                    generate_game(
                        &args,
                        &initial,
                        &layout,
                        teacher.as_ref().map(|(model, _)| model),
                        game,
                        out,
                    )?;
                }
                Ok(())
            })?;
        }
        Ok(())
    })?;
    let output = args.output.join("data.feat");
    let mut positions = 0;
    write_atomic(&output, |out| {
        for i in 0..chunks {
            let mut file = File::open(chunk_path(i))?;
            let size = file.metadata()?.len();
            ensure!(
                size.is_multiple_of(ROW_BYTES as u64),
                "damaged generation chunk {i}"
            );
            io::copy(&mut file, out)?;
            positions += size / ROW_BYTES as u64;
        }
        ensure!(positions > 0, "generation produced no training positions");
        Ok(())
    })?;
    println!(
        "{}",
        json!({"games":args.games,"positions":positions,"output":output})
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct MatchGame {
    winner: Option<u8>,
    plies: u16,
    capped: bool,
    #[serde(default)]
    search: [MatchSearch; 2],
}

/// Candidate and opponent counters, independent of which seat they played.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MatchSearch {
    moves: u32,
    nodes: u64,
    elapsed_ms: f64,
    depth_zero: u32,
}

fn timed_game(
    mut game: CompiledGame,
    index: u32,
    candidate_side: u8,
    candidate: &ClassicalNnue,
    opponent: Option<&ClassicalNnue>,
    args: &MatchArgs,
) -> Result<MatchGame> {
    let mut plies = 6;
    let mut stuck = None;
    let mut search: [MatchSearch; 2] = Default::default();
    let pruning = [
        JsonPruning::parse_for(&args.candidate_pruning, Some(Selected::NAME))
            .map_err(|e| anyhow!(e))?,
        JsonPruning::parse_for(&args.opponent_pruning, Some(Selected::NAME))
            .map_err(|e| anyhow!(e))?,
    ];
    // Each player keeps its own table between its moves (`keeptt`).
    let mut tables: [Option<Box<dyn std::any::Any>>; 2] = [None, None];
    let mut rng = rng(args.seed ^ 0x5eed_1a4d, index);
    while plies < args.max_plies {
        let is_candidate = game.side_to_move() == candidate_side;
        let seat = usize::from(!is_candidate);
        set_json_pruning(pruning[seat]);
        put_kept_table(tables[seat].take());
        let model = if is_candidate {
            Some(candidate)
        } else {
            opponent
        };
        let (timeout, nodes) = if args.nodes_per_move > 0 {
            (u32::MAX, args.nodes_per_move)
        } else {
            (args.move_ms, 0)
        };
        haitaka::extended::classical::set_mop_up_enabled(if is_candidate {
            !args.candidate_no_mop_up
        } else {
            !args.opponent_no_mop_up
        });
        let result = if let Some(model) = model {
            game.search_with_nnue(100, timeout, nodes, model)
        } else {
            game.search(100, timeout, nodes)
        }
        .map_err(|e| anyhow!(e))?;
        tables[seat] = take_kept_table();
        let Some(mv) = result.best_move else {
            stuck = stuck_winner(&game);
            break;
        };
        let counters = &mut search[usize::from(!is_candidate)];
        counters.moves += 1;
        counters.nodes += result.states;
        counters.elapsed_ms += result.elapsed_ms;
        counters.depth_zero += u32::from(result.completed_depth == 0);
        game.play(realize(&game, mv, &mut rng))
            .map_err(|e| anyhow!(e))?;
        plies += 1;
    }
    let outcome = game.outcome();
    Ok(MatchGame {
        winner: outcome.winner.or(stuck),
        plies,
        capped: outcome.kind == "ongoing" && stuck.is_none(),
        search,
    })
}

pub fn play_match(args: MatchArgs, candidate: Option<&Path>) -> Result<()> {
    let (candidate, candidate_hash) =
        load_identified(candidate.context("nnue-match requires --nnue")?)?;
    let opponent = args.opponent.as_deref().map(load_identified).transpose()?;
    let mut settings = json!({
        "version":1, "candidateSha256":candidate_hash, "opponentSha256":opponent.as_ref().map(|(_, hash)| hash),
        "pairs":args.pairs, "seed":args.seed, "moveMs":args.move_ms, "maxPlies":args.max_plies,
        "openingRandomPlies":6,
    });
    if args.nodes_per_move > 0 {
        settings["nodesPerMove"] = args.nodes_per_move.into();
    }
    for (name, spec) in [
        ("candidatePruning", &args.candidate_pruning),
        ("opponentPruning", &args.opponent_pruning),
    ] {
        let spec = JsonPruning::parse_for(spec, Some(Selected::NAME)).map_err(|e| anyhow!(e))?;
        if spec != JsonPruning::default() {
            settings[name] = spec.to_string().into();
        }
    }
    let _lock = run_directory(&args.output, &settings)?;
    let initial = CompiledGame::parse(&start_position_json()).map_err(|e| anyhow!(e))?;
    let pair_path = |i| args.output.join(format!("pair-{i:08}.json"));
    parallel(args.pairs, args.jobs, |i| {
        let path = pair_path(i);
        if !path.exists() {
            // Small boards can run out of moves within the random plies;
            // redraw from the same stream (unaffected pairs keep their opening).
            let mut opening_rng = rng(args.seed, i);
            let initial = redraw_opening(&initial, &mut opening_rng, 6)?;
            let opponent = opponent.as_ref().map(|(model, _)| model);
            let games = [
                timed_game(initial.clone(), 2 * i, 0, &candidate, opponent, &args)?,
                timed_game(initial, 2 * i + 1, 1, &candidate, opponent, &args)?,
            ];
            write_atomic(&path, |out| {
                serde_json::to_writer(out, &games)?;
                Ok(())
            })?;
        }
        Ok(())
    })?;
    let (mut wins, mut draws, mut losses, mut capped) = (0, 0, 0, 0);
    let mut bins = [0; 5];
    let mut search: [MatchSearch; 2] = Default::default();
    for i in 0..args.pairs {
        let games: [MatchGame; 2] = serde_json::from_reader(File::open(pair_path(i))?)?;
        let mut bin = 0;
        for (candidate_side, game) in games.into_iter().enumerate() {
            match game.winner {
                Some(winner) if winner as usize == candidate_side => {
                    wins += 1;
                    bin += 2;
                }
                Some(_) => losses += 1,
                None => {
                    draws += 1;
                    bin += 1;
                }
            }
            capped += u32::from(game.capped);
            for (total, played) in search.iter_mut().zip(game.search) {
                total.moves += played.moves;
                total.nodes += played.nodes;
                total.elapsed_ms += played.elapsed_ms;
                total.depth_zero += played.depth_zero;
            }
        }
        bins[bin] += 1;
    }
    let (_, elo, ci) = crate::paired_rating(bins);
    let report = json!({
        "settings":settings, "wins":wins, "draws":draws, "losses":losses, "capped":capped,
        "pairScoreBins":bins, "elo":elo, "elo95Ci":ci,
        "search":{"candidate":search[0],"opponent":search[1]},
    });
    write_atomic(&args.output.join("report.json"), |out| {
        serde_json::to_writer_pretty(out, &report)?;
        Ok(())
    })?;
    println!("{report}");
    Ok(())
}
