//! Experiments with Gorimuchu shogi: matches between players who see only
//! their part of the board, and how well they guess the rest.
use anyhow::{Context, Result, anyhow, ensure};
use clap::Args;
use haitaka::extended::classical::fog::*;
use haitaka::extended::classical::nnue::FeatureLayout;
use haitaka_wasm::ClassicalNnue;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

#[derive(Args, Debug)]
pub struct MatchArgs {
    /// `name=value,...` over the defaults. `mode` is `fog`, `open` (sees the
    /// whole board), `visible` (takes unseen squares for empty) or `random`;
    /// `policy` names a move model file and `nnue` a network.
    #[arg(long, default_value = "")]
    candidate: String,
    #[arg(long, default_value = "")]
    opponent: String,
    /// Games in total; the players swap sides every game.
    #[arg(long, default_value_t = 200)]
    games: u32,
    #[arg(long, default_value_t = 1)]
    jobs: u32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value_t = 0)]
    move_ms: u32,
    #[arg(long, default_value_t = 0)]
    nodes_per_move: u64,
    #[arg(long, default_value_t = 400)]
    max_plies: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Fog,
    Open,
    Visible,
    Random,
}

struct Player {
    mode: Mode,
    params: FogParams,
    policy: Policy,
    /// Nodes per move, if not those of the match.
    nodes: Option<u64>,
    network: Option<ClassicalNnue>,
}

impl Player {
    fn decide(&self, mind: &FogPlayer, limits: Limits) -> FogDecision {
        match &self.network {
            Some(network) => mind.search_with_nnue(limits, &self.policy, network),
            None => mind.search(limits, &self.policy),
        }
    }
}

fn player(spec: &str) -> Result<Player> {
    let (mut nodes, mut network) = (None, None);
    let (mut mode, mut policy, mut rest) = (Mode::Fog, Policy::handcrafted().clone(), vec![]);
    for part in spec.split(',').filter(|part| !part.is_empty()) {
        match part.split_once('=').context("use name=value")? {
            ("mode", name) => {
                mode = match name {
                    "fog" => Mode::Fog,
                    "open" => Mode::Open,
                    "visible" => Mode::Visible,
                    "random" => Mode::Random,
                    _ => anyhow::bail!("unknown mode {name}"),
                }
            }
            ("policy", path) => {
                policy = Policy::from_bytes(&std::fs::read(path)?).map_err(|e| anyhow!(e))?
            }
            ("nnue", path) => network = Some(super::nnue::load(Path::new(path))?),
            ("nodes", count) => nodes = Some(count.parse()?),
            _ => rest.push(part),
        }
    }
    Ok(Player {
        mode,
        params: FogParams::parse(&rest.join(",")).map_err(|e| anyhow!(e))?,
        policy,
        nodes,
        network,
    })
}

pub fn parallel(count: u32, jobs: u32, work: impl Fn(u32) -> Result<()> + Sync) -> Result<()> {
    let next = AtomicU32::new(0);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..jobs.min(count))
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

#[derive(Default, Clone, Copy)]
struct Counters {
    moves: f64,
    nodes: f64,
    search_ms: f64,
    belief_ms: f64,
    depth: f64,
    samples: f64,
    repaired: f64,
    king: (f64, f64),
    pieces: (f64, f64),
}

impl Counters {
    fn add(&mut self, other: &Self) {
        self.moves += other.moves;
        self.nodes += other.nodes;
        self.search_ms += other.search_ms;
        self.belief_ms += other.belief_ms;
        self.depth += other.depth;
        self.samples += other.samples;
        self.repaired += other.repaired;
        self.king.0 += other.king.0;
        self.king.1 += other.king.1;
        self.pieces.0 += other.pieces.0;
        self.pieces.1 += other.pieces.1;
    }

    fn report(&self) -> serde_json::Value {
        let per_move = |x: f64| (x / self.moves.max(1.) * 100.).round() / 100.;
        let ratio = |(a, b): (f64, f64)| (a / b.max(1.) * 1000.).round() / 1000.;
        json!({"nodesPerMove":per_move(self.nodes).round(),
            "nps":(self.nodes * 1000. / self.search_ms.max(0.001)).round(),
            "searchMs":per_move(self.search_ms),"beliefMs":per_move(self.belief_ms),
            "depth":per_move(self.depth),"samples":per_move(self.samples),
            "repairedPerMove":per_move(self.repaired),
            "kingP":ratio(self.king),"pieceP":ratio(self.pieces)})
    }
}

pub const OPENING_PLIES: u32 = 4;

pub fn mix(seed: u64, index: u64) -> u64 {
    seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ index.wrapping_mul(0xd1b5_4a32_d192_ed03)
}

pub fn play_match(args: MatchArgs) -> Result<()> {
    ensure!(
        (args.move_ms == 0) != (args.nodes_per_move == 0),
        "give either --move-ms or --nodes-per-move"
    );
    let limits = Limits {
        nodes: if args.nodes_per_move == 0 {
            u64::MAX
        } else {
            args.nodes_per_move
        },
        milliseconds: if args.move_ms == 0 {
            u32::MAX
        } else {
            args.move_ms
        },
        depth: 20,
    };
    let players = [player(&args.candidate)?, player(&args.opponent)?];
    let total = Mutex::new(([0u32; 3], 0u64, 0u32, [Counters::default(); 2]));
    parallel(args.games, args.jobs, |index| {
        let candidate_side = (index % 2) as u8;
        let mut game = FogGame::start();
        let mut counters = [Counters::default(); 2];
        // By seat: the candidate, then the opponent.
        let mut minds = [0, 1].map(|seat| {
            let side = candidate_side ^ seat as u8;
            let seed = mix(args.seed, u64::from(index) * 2 + seat);
            FogPlayer::new(&game, side, players[seat as usize].params, seed)
        });
        let mut plies = 0;
        while plies < args.max_plies && game.outcome().kind == "ongoing" {
            let side = game.side_to_move();
            let seat = usize::from(side != candidate_side);
            let player = &players[seat];
            let choice = if plies < OPENING_PLIES || player.mode == Mode::Random {
                // Both games of a pair share the opening.
                let salt = if plies < OPENING_PLIES {
                    index / 2
                } else {
                    index
                };
                let seed = mix(
                    args.seed ^ 0x6f70_656e,
                    u64::from(salt) << 16 | u64::from(plies),
                );
                let choice = random_choice(&game, seed).context("no move")?;
                game.play_choice(&[choice]).map_err(|e| anyhow!(e))?
            } else {
                let c = &mut counters[seat];
                let mind = &minds[seat];
                if player.mode == Mode::Fog {
                    let quality = game.judge(&mind.belief);
                    if let Some(p) = quality.king {
                        c.king.0 += f64::from(p);
                        c.king.1 += 1.;
                    }
                    c.pieces.0 += f64::from(quality.pieces.0);
                    c.pieces.1 += f64::from(quality.pieces.1);
                }
                let limits = Limits {
                    nodes: player.nodes.unwrap_or(limits.nodes),
                    ..limits
                };
                let decision = match player.mode {
                    Mode::Fog => player.decide(mind, limits),
                    Mode::Open => game.search(player.params, limits),
                    _ => game.search_visible(player.params, limits),
                };
                c.moves += 1.;
                c.nodes += decision.nodes as f64;
                c.search_ms += decision.elapsed_ms;
                c.depth += f64::from(decision.depth);
                c.samples += decision.samples as f64;
                game.play_choice(&decision.ranking)
                    .map_err(|e| anyhow!(e))?
            };
            plies += 1;
            if game.outcome().kind != "ongoing" {
                break;
            }
            for (seat, mind) in minds.iter_mut().enumerate() {
                if players[seat].mode != Mode::Fog {
                    continue;
                }
                let own = candidate_side ^ seat as u8;
                let started = Instant::now();
                let before = mind.belief.repaired;
                mind.observe(
                    &game.view(own),
                    (own == side).then_some(choice),
                    &players[seat].policy,
                );
                counters[seat].belief_ms += started.elapsed().as_secs_f64() * 1000.;
                counters[seat].repaired += (mind.belief.repaired - before) as f64;
            }
        }
        let mut total = total.lock().unwrap();
        let outcome = game.outcome();
        total.0[match outcome.winner {
            Some(w) if w == candidate_side => 0,
            None => 1,
            Some(_) => 2,
        }] += 1;
        total.1 += u64::from(plies);
        total.2 += u32::from(outcome.kind == "ongoing");
        for (sum, c) in total.3.iter_mut().zip(&counters) {
            sum.add(c);
        }
        Ok(())
    })?;
    let ([wins, draws, losses], plies, capped, counters) = total.into_inner().unwrap();
    let n = f64::from(args.games);
    let score = (f64::from(wins) + 0.5 * f64::from(draws)) / n;
    let variance = (f64::from(wins) * (1. - score).powi(2)
        + f64::from(draws) * (0.5 - score).powi(2)
        + f64::from(losses) * score.powi(2))
        / n;
    let error = 1.96 * (variance / n).sqrt();
    let elo = |s: f64| {
        let s = s.clamp(1e-3, 1. - 1e-3);
        (400. * (s / (1. - s)).log10()).round()
    };
    println!(
        "{}",
        json!({"candidate":args.candidate,"opponent":args.opponent,"wins":wins,"draws":draws,
            "losses":losses,"capped":capped,"elo":elo(score),
            "elo95Ci":[elo(score-error),elo(score+error)],"plies":plies as f64/n,
            "search":[counters[0].report(),counters[1].report()]})
    );
    Ok(())
}

#[derive(Args, Debug)]
pub struct GenerateArgs {
    /// The player, as in `fog-match`.
    #[arg(long, default_value = "")]
    player: String,
    #[arg(long)]
    output: PathBuf,
    #[arg(long, default_value_t = 1000)]
    games: u32,
    #[arg(long, default_value_t = 1)]
    jobs: u32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value_t = 5000)]
    nodes_per_move: u64,
    #[arg(long, default_value_t = 400)]
    max_plies: u32,
    /// Random moves out of a hundred.
    #[arg(long, default_value_t = 3)]
    random: u64,
}

/// Games per file; a finished file is kept when the command is repeated.
const CHUNK: u32 = 500;

pub fn generate(args: GenerateArgs) -> Result<()> {
    let player = player(&args.player)?;
    ensure!(player.mode == Mode::Fog, "generation needs mode=fog");
    let limits = Limits {
        nodes: args.nodes_per_move,
        milliseconds: u32::MAX,
        depth: 20,
    };
    std::fs::create_dir_all(&args.output)?;
    let chunks = args.games.div_ceil(CHUNK);
    // Jobs share a file, so that a stopped run loses little.
    for chunk in 0..chunks {
        let path = args.output.join(format!("games-{chunk:05}.fog"));
        if path.exists() {
            continue;
        }
        let bytes = Mutex::new(Vec::new());
        let first = chunk * CHUNK;
        parallel(CHUNK.min(args.games - first), args.jobs, |offset| {
            let index = u64::from(first + offset);
            let mut game = FogGame::start();
            let mut record = FogRecord::default();
            let mut minds = [0, 1].map(|side| {
                let seed = mix(args.seed, index * 2 + u64::from(side));
                FogPlayer::new(&game, side, player.params, seed)
            });
            while record.len() < args.max_plies as usize {
                let side = game.side_to_move();
                let seed = mix(args.seed ^ 0x6761_6d65, index << 16 | record.len() as u64);
                let random = record.len() < 2
                    || seed.wrapping_mul(0x9e37_79b9) >> 32 & 0xffff < args.random * 65536 / 100;
                let choice = if random {
                    let choice = random_choice(&game, seed).context("no move")?;
                    record.push(
                        game.play_choice(&[choice]).map_err(|e| anyhow!(e))?,
                        0,
                        true,
                    );
                    choice
                } else {
                    let decision = player.decide(&minds[usize::from(side)], limits);
                    let choice = game
                        .play_choice(&decision.ranking)
                        .map_err(|e| anyhow!(e))?;
                    record.push(choice, decision.score, false);
                    choice
                };
                if game.outcome().kind != "ongoing" {
                    break;
                }
                for own in 0..2 {
                    let told = (own == side).then_some(choice);
                    minds[usize::from(own)].observe(&game.view(own), told, &player.policy);
                }
            }
            record.winner = game.outcome().winner;
            record.write(&mut bytes.lock().unwrap());
            Ok(())
        })?;
        let partial = path.with_extension("partial");
        std::fs::write(&partial, bytes.into_inner().unwrap())?;
        std::fs::rename(partial, path)?;
    }
    println!("{}", json!({"games":args.games,"files":chunks}));
    Ok(())
}

/// The games of all `.fog` files in the given directories.
fn read_games(paths: &[PathBuf]) -> Result<Vec<FogRecord>> {
    let mut games = Vec::new();
    for path in paths {
        let mut files: Vec<_> = std::fs::read_dir(path)
            .with_context(|| format!("read {}", path.display()))?
            .map(|entry| Ok(entry?.path()))
            .collect::<Result<_>>()?;
        files.retain(|file: &PathBuf| file.extension() == Some(Path::new("fog").as_os_str()));
        files.sort();
        for file in files {
            games.extend(FogRecord::read_all(&std::fs::read(file)?).map_err(|e| anyhow!(e))?);
        }
    }
    ensure!(!games.is_empty(), "no games found");
    Ok(games)
}

#[derive(Args, Debug)]
pub struct PolicyArgs {
    #[arg(long, value_delimiter = ',')]
    games: Vec<PathBuf>,
    #[arg(long)]
    output: PathBuf,
    /// Start from this move model instead of the handcrafted one.
    #[arg(long)]
    init: Option<PathBuf>,
    #[arg(long, default_value_t = 5)]
    epochs: u32,
    #[arg(long, default_value_t = 0.1)]
    rate: f32,
}

pub fn train_policy(args: PolicyArgs) -> Result<()> {
    let games = read_games(&args.games)?;
    let init = match &args.init {
        Some(path) => Policy::from_bytes(&std::fs::read(path)?).map_err(|e| anyhow!(e))?,
        None => Policy::handcrafted().clone(),
    };
    // Every twentieth game measures, the others teach.
    let measure = |trainer: &mut PolicyTrainer| {
        let mut fit = PolicyFit::default();
        for game in games.iter().step_by(20) {
            game.fit_policy(trainer, false, &mut fit);
        }
        json!({"positions":fit.positions,"logLikelihood":fit.log_likelihood/fit.positions,
            "first":fit.first/fit.positions})
    };
    let mut trainer = PolicyTrainer::new(init, args.rate);
    println!("{}", json!({"epoch":0,"held":measure(&mut trainer)}));
    for epoch in 1..=args.epochs {
        let mut fit = PolicyFit::default();
        for (_, game) in games.iter().enumerate().filter(|(i, _)| i % 20 != 0) {
            game.fit_policy(&mut trainer, true, &mut fit);
        }
        println!(
            "{}",
            json!({"epoch":epoch,"trained":fit.log_likelihood/fit.positions,"held":measure(&mut trainer)})
        );
    }
    std::fs::write(&args.output, trainer.policy.to_bytes())?;
    Ok(())
}

#[derive(Args, Debug)]
pub struct LabelArgs {
    #[arg(long, value_delimiter = ',')]
    games: Vec<PathBuf>,
    #[arg(long)]
    output: PathBuf,
    #[arg(long, default_value_t = 1)]
    jobs: u32,
    /// Nodes of the search that scores a position, which sees everything.
    #[arg(long, default_value_t = 2000)]
    score_nodes: u64,
    /// The network of that search instead of the handcrafted evaluation.
    #[arg(long)]
    teacher: Option<PathBuf>,
}

/// Turn recorded games into rows for `scripts/small_net_train.py`.
pub fn label(args: LabelArgs) -> Result<()> {
    let games = read_games(&args.games)?;
    let layout = FeatureLayout::new().map_err(|e| anyhow!(e))?;
    let network = args.teacher.as_deref().map(super::nnue::load).transpose()?;
    let out = Mutex::new(std::io::BufWriter::new(std::fs::File::create(
        &args.output,
    )?));
    let positions = AtomicU32::new(0);
    parallel(games.len() as u32, args.jobs, |i| {
        let mut bytes = Vec::new();
        games[i as usize].samples(&layout, args.score_nodes, network.as_ref(), |sample| {
            super::nnue::write_row(
                &mut bytes,
                (sample.ply, sample.side, sample.bucket),
                [0, 1].map(|side| sample.rows[side].iter().copied()),
                sample.score,
                sample.result,
            );
            positions.fetch_add(1, Ordering::Relaxed);
        });
        out.lock().unwrap().write_all(&bytes)?;
        Ok(())
    })?;
    out.into_inner().unwrap().flush()?;
    println!(
        "{}",
        json!({"games":games.len(),"positions":positions.into_inner()})
    );
    Ok(())
}

#[derive(Args, Debug)]
pub struct DecisionArgs {
    #[arg(long, value_delimiter = ',')]
    games: Vec<PathBuf>,
    /// Writes `<output>.u16`, and the offset of every decision to `<output>.idx`.
    #[arg(long)]
    output: PathBuf,
}

/// Turn recorded games into input for `scripts/fog_policy_train.py`.
pub fn decisions(args: DecisionArgs) -> Result<()> {
    let games = read_games(&args.games)?;
    let create = |extension| -> Result<_> {
        let path = args.output.with_extension(extension);
        Ok(std::io::BufWriter::new(std::fs::File::create(path)?))
    };
    let (mut words, mut index) = (create("u16")?, create("idx")?);
    let (mut offset, mut count) = (0u64, 0);
    for game in &games {
        let mut result = Ok(());
        game.decisions(|decision| {
            let bytes: Vec<u8> = decision.iter().flat_map(|w| w.to_le_bytes()).collect();
            let written = index
                .write_all(&offset.to_le_bytes())
                .and_then(|()| words.write_all(&bytes));
            result = std::mem::replace(&mut result, Ok(())).and(written);
            offset += decision.len() as u64;
            count += 1;
        });
        result?;
    }
    words.flush()?;
    index.flush()?;
    println!("{}", json!({"games":games.len(),"decisions":count}));
    Ok(())
}

#[derive(Args, Debug)]
pub struct SearchArgs {
    /// The move model instead of the handcrafted one.
    #[arg(long)]
    policy: Option<PathBuf>,
    /// The network instead of the handcrafted evaluation.
    #[arg(long)]
    network: Option<PathBuf>,
}

/// Answer the requests of `search_views_json`, one per line of the input.
pub fn search(args: SearchArgs) -> Result<()> {
    let policy = match &args.policy {
        Some(path) => Policy::from_bytes(&std::fs::read(path)?).map_err(|e| anyhow!(e))?,
        None => Policy::handcrafted().clone(),
    };
    let network = args.network.as_deref().map(super::nnue::load).transpose()?;
    let mut session = FogSession::default();
    for line in std::io::stdin().lines() {
        let answer = session.search_json(&line?, &policy, network.as_ref());
        println!("{}", answer.map_err(|e| anyhow!(e))?);
    }
    Ok(())
}
