use anyhow::{Result, anyhow};
use clap::{Parser, ValueEnum};
use haitaka::extended::compiled::*;
use std::io::{self, BufRead, Read};
#[derive(Debug, Clone, ValueEnum)]
enum Action {
    Startpos,
    Validate,
    Inspect,
    Moves,
    Apply,
    Perft,
    Search,
    Oracle,
    /// Quantum self-play training rows (see quantum::nnue).
    #[cfg(feature = "quantum")]
    Datagen,
    /// Print features (and the --nnue evaluation) of raw training rows.
    #[cfg(feature = "quantum")]
    Features,
    /// Paired-opening match: --nnue against --nnue-b (handcrafted if absent).
    #[cfg(feature = "quantum")]
    Match,
    /// Write the handcrafted evaluation of each raw row to <input>.hc (i16).
    #[cfg(feature = "quantum")]
    Annotate,
    /// Write --nnue as a quantized QNQ1 network to --out.
    #[cfg(feature = "quantum")]
    Quantize,
    /// Search --count rows of --input with --pruning and print search statistics.
    #[cfg(feature = "quantum")]
    Bench,
    /// Static-evaluation change of quiet moves of --count rows of --input.
    #[cfg(feature = "quantum")]
    Swing,
}
#[derive(Debug, Parser)]
pub struct JsonArgs {
    #[arg(value_enum)]
    action: Action,
    #[arg(long, default_value_t = 3)]
    depth: u8,
    #[arg(long, default_value_t = 1000)]
    timeout_ms: u32,
    /// Zero means unlimited; applies across all iterations and quiescence.
    #[arg(long, default_value_t = 0)]
    nodes: u32,
    #[arg(long)]
    r#move: Option<String>,
    /// Minase MNUE evaluation file for Chu shogi search, or a quantum shogi
    /// network (QNN1, QNR1 or QNQ1).
    #[cfg(any(feature = "chushogi", feature = "quantum"))]
    #[arg(long)]
    nnue: Option<std::path::PathBuf>,
    #[cfg(feature = "quantum")]
    #[command(flatten)]
    datagen: crate::extended_quantum::DatagenArgs,
}
pub fn run(args: JsonArgs) -> Result<()> {
    #[cfg(feature = "chushogi")]
    anyhow::ensure!(
        args.nnue.is_none() || matches!(args.action, Action::Search),
        "--nnue requires json search"
    );
    #[cfg(feature = "quantum")]
    match args.action {
        Action::Datagen => {
            return crate::extended_quantum::datagen(
                &args.datagen,
                args.nodes,
                args.nnue.as_deref(),
            );
        }
        Action::Features => {
            return crate::extended_quantum::features(&args.datagen, args.nnue.as_deref());
        }
        Action::Annotate => return crate::extended_quantum::annotate(&args.datagen),
        Action::Quantize => {
            return crate::extended_quantum::quantize(&args.datagen, args.nnue.as_deref());
        }
        Action::Swing => {
            return crate::extended_quantum::swing(&args.datagen, args.nnue.as_deref());
        }
        Action::Bench => {
            return crate::extended_quantum::bench(
                &args.datagen,
                args.depth,
                args.nodes,
                args.timeout_ms,
                args.nnue.as_deref(),
            );
        }
        Action::Match => {
            return crate::extended_quantum::play_match(
                &args.datagen,
                args.nodes,
                args.timeout_ms,
                args.nnue.as_deref(),
            );
        }
        Action::Search if args.nnue.is_some() => {
            let mut input = String::new();
            io::stdin().read_to_string(&mut input)?;
            let result = crate::extended_quantum::search(
                &input,
                args.depth,
                args.timeout_ms,
                args.nodes,
                args.nnue.as_deref().unwrap(),
            )?;
            println!("{result}");
            return Ok(());
        }
        _ => {}
    }
    if matches!(args.action, Action::Startpos) {
        println!("{}", start_position_json());
        return Ok(());
    }
    if matches!(args.action, Action::Oracle) {
        // JSON-lines verifier: useful for reference engines, no subprocess per position.
        for line in io::stdin().lock().lines() {
            let input = line?;
            let game = CompiledGame::parse(&input).map_err(|e| anyhow!(e))?;
            let mut transitions = vec![];
            for mv in game.moves() {
                let mut next = game.clone();
                next.play(mv).map_err(|e| anyhow!(e))?;
                transitions.push(serde_json::json!({"move":mv,"position":next.current().to_wire(),"outcome":next.outcome(),"hash":format!("{:016x}",next.position_hash())}));
            }
            println!(
                "{}",
                serde_json::json!({"position":game.current().to_wire(),"moves":game.moves(),"outcome":game.outcome(),"hash":format!("{:016x}",game.position_hash()),"transitions":transitions})
            );
        }
        return Ok(());
    }
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let result = match args.action {
        Action::Validate => validate_position_json(&input),
        Action::Inspect => inspect_json(&input),
        Action::Moves => legal_moves_json(&input),
        Action::Apply => apply_move_json(
            &input,
            args.r#move
                .as_deref()
                .ok_or_else(|| anyhow!("apply requires --move JSON"))?,
        ),
        Action::Perft => perft_json(&input, args.depth),
        Action::Search => {
            #[cfg(feature = "chushogi")]
            if let Some(path) = args.nnue {
                use anyhow::Context;
                let bytes =
                    std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
                let model = MinaseNnue::from_bytes(&bytes).map_err(|e| anyhow!(e))?;
                return search_json_with_nnue(
                    &input,
                    args.depth,
                    args.timeout_ms,
                    args.nodes,
                    &model,
                )
                .map(|result| println!("{result}"))
                .map_err(|e| anyhow!(e));
            }
            search_json(&input, args.depth, args.timeout_ms, args.nodes)
        }
        _ => unreachable!(),
    }
    .map_err(|e| anyhow!(e))?;
    println!("{result}");
    Ok(())
}
