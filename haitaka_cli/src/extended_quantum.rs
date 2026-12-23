//! Quantum shogi NNUE tooling: self-play data, feature dumps and matches.
use anyhow::{Context, Result, anyhow, bail};
use clap::Args;
use haitaka::extended::quantum::{
    self, QNnue,
    nnue::{self, DatagenConfig, RECORD_BYTES, Rng},
    search::Searcher,
};
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};

#[derive(Debug, Args)]
pub struct DatagenArgs {
    /// Games to play (datagen) or opening pairs (match).
    #[arg(long, default_value_t = 100)]
    games: u32,
    #[arg(long, default_value_t = 1)]
    threads: u32,
    /// Output file for datagen rows (appended).
    #[arg(long)]
    out: Option<std::path::PathBuf>,
    /// Input file of raw rows (features).
    #[arg(long)]
    input: Option<std::path::PathBuf>,
    /// Rows to print (features).
    #[arg(long, default_value_t = 100)]
    count: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Skip an iteration unless nodes so far plus factor times the last
    /// iteration's nodes fit in --nodes. 0 disables.
    #[arg(long, default_value_t = 2)]
    stop_factor: u32,
    #[arg(long, default_value_t = 4)]
    random_min: u32,
    #[arg(long, default_value_t = 16)]
    random_max: u32,
    #[arg(long, default_value_t = 400)]
    max_plies: u32,
    /// Retry random openings scored beyond this by a depth-1 search.
    #[arg(long, default_value_t = 300)]
    balance: i32,
    /// Rule ids with weights, e.g. "108:10,129:1" (108, 129-137 and 157).
    #[arg(long, default_value = "108:1")]
    rules: String,
    /// Second engine for `match`: a QNN1/QNQ1 file; handcrafted when absent.
    #[arg(long)]
    nnue_b: Option<std::path::PathBuf>,
}

fn load(path: &Path) -> Result<QNnue> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    QNnue::from_bytes(&bytes).map_err(|e| anyhow!(e))
}

fn parse_rules(s: &str) -> Result<Vec<(u32, u32)>> {
    s.split(',')
        .map(|part| {
            let (id, w) = part.split_once(':').unwrap_or((part, "1"));
            let id: u32 = id.trim().parse()?;
            quantum::rule_by_id(id).ok_or_else(|| anyhow!("unknown quantum rule {id}"))?;
            Ok((id, w.trim().parse()?))
        })
        .collect()
}

pub fn search(input: &str, depth: u8, timeout_ms: u32, nodes: u32, net: &Path) -> Result<String> {
    quantum::search_json_with_nnue(input, depth, timeout_ms, nodes, &load(net)?)
        .map_err(|e| anyhow!(e))
}

pub fn datagen(args: &DatagenArgs, nodes: u32, net: Option<&Path>) -> Result<()> {
    if nodes == 0 {
        bail!("datagen needs --nodes");
    }
    let out = args
        .out
        .as_ref()
        .ok_or_else(|| anyhow!("datagen needs --out"))?;
    let net = net.map(load).transpose()?.map(Arc::new);
    let cfg = Arc::new(DatagenConfig {
        nodes,
        stop_factor: (args.stop_factor > 0).then_some(args.stop_factor),
        random_plies: (args.random_min, args.random_max.max(args.random_min)),
        max_plies: args.max_plies,
        balance: args.balance,
        rules: parse_rules(&args.rules)?,
    });
    let mut file = BufWriter::new(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(out)
            .with_context(|| format!("open {}", out.display()))?,
    );
    let next = Arc::new(Mutex::new(0u32));
    let (tx, rx) = mpsc::channel();
    let mut handles = vec![];
    for t in 0..args.threads.max(1) {
        let (cfg, next, tx, net) = (cfg.clone(), next.clone(), tx.clone(), net.clone());
        let (games, seed) = (args.games, args.seed);
        handles.push(std::thread::spawn(move || -> Result<(), String> {
            let mut searcher = Searcher::new(u32::MAX, nodes, None).with_nnue(net.as_deref());
            loop {
                let g = {
                    let mut n = next.lock().unwrap();
                    if *n >= games {
                        return Ok(());
                    }
                    *n += 1;
                    *n - 1
                };
                let mut rng =
                    Rng(seed.wrapping_mul(0x1000_0000_01b3) ^ u64::from(g) ^ (u64::from(t) << 48));
                let rec = nnue::self_play_game(&cfg, &mut rng, &mut searcher)?;
                if tx.send(rec).is_err() {
                    return Ok(());
                }
            }
        }));
    }
    drop(tx);
    let start = std::time::Instant::now();
    let (mut games, mut rows, mut nodes_total, mut capped) = (0u64, 0u64, 0u64, 0u64);
    let mut wins = [0u64; 3];
    for rec in rx {
        for r in &rec.rows {
            file.write_all(r)?;
        }
        games += 1;
        rows += rec.rows.len() as u64;
        nodes_total += rec.nodes;
        capped += u64::from(rec.capped);
        wins[rec.winner.map_or(2, usize::from)] += 1;
        if games % 10 == 0 || games == u64::from(args.games) {
            file.flush()?;
            let secs = start.elapsed().as_secs_f64();
            eprintln!(
                "games {games} rows {rows} ({:.1}/game) plies(last) {} rule(last) {} black/white/draw {:?} capped {capped} nps {:.0} rows/s {:.1}",
                rows as f64 / games as f64,
                rec.plies,
                rec.rule,
                wins,
                nodes_total as f64 / secs,
                rows as f64 / secs
            );
        }
    }
    file.flush()?;
    for h in handles {
        h.join()
            .map_err(|_| anyhow!("datagen thread panicked"))?
            .map_err(|e| anyhow!(e))?;
    }
    println!(
        "{}",
        serde_json::json!({"games": games, "rows": rows, "capped": capped, "winners": wins, "seconds": start.elapsed().as_secs_f64()})
    );
    Ok(())
}

pub fn features(args: &DatagenArgs, net: Option<&Path>) -> Result<()> {
    let input = args
        .input
        .as_ref()
        .ok_or_else(|| anyhow!("features needs --input"))?;
    let net = net.map(load).transpose()?;
    let mut bytes = vec![];
    std::fs::File::open(input)?.read_to_end(&mut bytes)?;
    let mut idx = vec![];
    for r in bytes.chunks_exact(RECORD_BYTES).take(args.count) {
        let (p, score, result, ply) = nnue::decode_record(r).map_err(|e| anyhow!(e))?;
        let mut halves = vec![];
        for persp in [p.side, p.side ^ 1] {
            nnue::features(&p, persp, &mut idx);
            let mut v = idx.clone();
            v.sort_unstable();
            halves.push(v);
        }
        println!(
            "{}",
            serde_json::json!({"us": halves[0], "them": halves[1], "score": score, "result": result, "ply": ply,
                "handcrafted": p.evaluate(), "nnue": net.as_ref().map(|n| n.evaluate(&p))})
        );
    }
    Ok(())
}

pub fn quantize(args: &DatagenArgs, net: Option<&Path>) -> Result<()> {
    let net = load(net.ok_or_else(|| anyhow!("quantize needs --nnue"))?)?;
    let out = args
        .out
        .as_ref()
        .ok_or_else(|| anyhow!("quantize needs --out"))?;
    let bytes = net.to_qnq1();
    std::fs::write(out, &bytes).with_context(|| format!("write {}", out.display()))?;
    eprintln!(
        "{} ({} bytes, kernel {})",
        net.description(),
        bytes.len(),
        net.kernel_name()
    );
    Ok(())
}

pub fn annotate(args: &DatagenArgs) -> Result<()> {
    let input = args
        .input
        .as_ref()
        .ok_or_else(|| anyhow!("annotate needs --input"))?;
    let mut bytes = vec![];
    std::fs::File::open(input)?.read_to_end(&mut bytes)?;
    let mut out = Vec::with_capacity(bytes.len() / RECORD_BYTES * 2);
    for r in bytes.chunks_exact(RECORD_BYTES) {
        let (p, ..) = nnue::decode_record(r).map_err(|e| anyhow!(e))?;
        out.extend_from_slice(&(p.evaluate().clamp(-32000, 32000) as i16).to_le_bytes());
    }
    let mut path = input.clone().into_os_string();
    path.push(".hc");
    std::fs::write(&path, out)?;
    Ok(())
}

struct MatchGame {
    rule: u32,
    /// Score of engine A: 1, 0.5 or 0; None for a capped game.
    score: Option<f64>,
    plies: u32,
    nodes: [u64; 2],
    millis: [f64; 2],
}

/// Plays a balanced random opening twice, A as black then as white.
pub fn play_match(
    args: &DatagenArgs,
    nodes: u32,
    timeout_ms: u32,
    net: Option<&Path>,
) -> Result<()> {
    let nets = [
        net.map(load).transpose()?.map(Arc::new),
        args.nnue_b.as_deref().map(load).transpose()?.map(Arc::new),
    ];
    let cfg = Arc::new(DatagenConfig {
        nodes: 10_000,
        stop_factor: None,
        random_plies: (args.random_min, args.random_max.max(args.random_min)),
        max_plies: args.max_plies,
        balance: args.balance,
        rules: parse_rules(&args.rules)?,
    });
    let next = Arc::new(Mutex::new(0u32));
    let (tx, rx) = mpsc::channel();
    let mut handles = vec![];
    for _ in 0..args.threads.max(1) {
        let (cfg, next, tx, nets) = (cfg.clone(), next.clone(), tx.clone(), nets.clone());
        let (pairs, seed, max_plies) = (args.games, args.seed, args.max_plies);
        handles.push(std::thread::spawn(move || -> Result<(), String> {
            let mut opener = Searcher::new(u32::MAX, 10_000, None);
            let mut engines = [
                Searcher::new(timeout_ms, nodes, None).with_nnue(nets[0].as_deref()),
                Searcher::new(timeout_ms, nodes, None).with_nnue(nets[1].as_deref()),
            ];
            loop {
                let pair = {
                    let mut n = next.lock().unwrap();
                    if *n >= pairs {
                        return Ok(());
                    }
                    *n += 1;
                    *n - 1
                };
                let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9) ^ (u64::from(pair) << 20));
                let (opening, _) = nnue::random_opening(&cfg, &mut rng, &mut opener)?;
                for a_color in 0..2u8 {
                    let mut game = opening.clone();
                    let mut used = [0u64; 2];
                    let mut millis = [0f64; 2];
                    let score = loop {
                        let outcome = game.outcome();
                        if outcome.kind != "ongoing" {
                            break Some(match outcome.winner {
                                None => 0.5,
                                Some(w) if w == a_color => 1.0,
                                _ => 0.0,
                            });
                        }
                        if game.history.len() as u32 > max_plies {
                            break None;
                        }
                        let e = usize::from(game.current().side != a_color);
                        let r = engines[e].run(&game, 64, timeout_ms, nodes, None)?;
                        used[e] += r.states;
                        millis[e] += r.elapsed_ms;
                        let mv = r.best_move.ok_or("no move")?;
                        game.push(mv);
                    };
                    let rec = MatchGame {
                        rule: game.current().rule.id,
                        score,
                        plies: game.history.len() as u32 - 1,
                        nodes: used,
                        millis,
                    };
                    if tx.send(rec).is_err() {
                        return Ok(());
                    }
                }
            }
        }));
    }
    drop(tx);
    let (mut w, mut d, mut l, mut capped) = (0u32, 0u32, 0u32, 0u32);
    let (mut nodes_sum, mut ms_sum) = ([0u64; 2], [0f64; 2]);
    let mut per_rule: std::collections::BTreeMap<u32, [u32; 3]> = Default::default();
    let mut n = 0;
    for g in rx {
        n += 1;
        for e in 0..2 {
            nodes_sum[e] += g.nodes[e];
            ms_sum[e] += g.millis[e];
        }
        let slot = per_rule.entry(g.rule).or_default();
        match g.score {
            Some(s) if s > 0.75 => {
                w += 1;
                slot[0] += 1
            }
            Some(s) if s > 0.25 => {
                d += 1;
                slot[1] += 1
            }
            Some(_) => {
                l += 1;
                slot[2] += 1
            }
            None => capped += 1,
        }
        if n % 20 == 0 {
            eprintln!(
                "{n} games: A {w}-{d}-{l} capped {capped} (last {} plies)",
                g.plies
            );
        }
    }
    for h in handles {
        h.join()
            .map_err(|_| anyhow!("match thread panicked"))?
            .map_err(|e| anyhow!(e))?;
    }
    let games = f64::from(w + d + l);
    let mean = (f64::from(w) + 0.5 * f64::from(d)) / games.max(1.);
    let var = (f64::from(w) * (1. - mean).powi(2)
        + f64::from(d) * (0.5 - mean).powi(2)
        + f64::from(l) * mean.powi(2))
        / games.max(1.);
    let se = (var / games.max(1.)).sqrt();
    let elo = |s: f64| -400. * (1. / s.clamp(1e-4, 1. - 1e-4) - 1.).log10();
    println!(
        "{}",
        serde_json::json!({
            "wins": w, "draws": d, "losses": l, "capped": capped, "score": mean,
            "elo": elo(mean), "elo95": [elo(mean - 1.96 * se), elo(mean + 1.96 * se)],
            "nps": [nodes_sum[0] as f64 / ms_sum[0].max(1.) * 1000., nodes_sum[1] as f64 / ms_sum[1].max(1.) * 1000.],
            "perRule": per_rule,
        })
    );
    Ok(())
}
