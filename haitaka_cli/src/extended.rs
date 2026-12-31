use anyhow::{Result, anyhow};
use clap::{Parser, Subcommand};
use haitaka::extended::compiled::*;
use std::io::{self, BufRead, Read};
#[cfg(feature = "gorimuchu")]
mod fog_lab;
#[cfg(any(feature = "classical-nnue", feature = "four-player"))]
mod nnue;
#[cfg(feature = "random-shogi")]
mod random_lab;
mod self_match;

#[derive(Debug, Subcommand)]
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
    Datagen(crate::extended_quantum::DatagenArgs),
    /// Print features (and the --nnue evaluation) of raw training rows.
    #[cfg(feature = "quantum")]
    Features(crate::extended_quantum::DatagenArgs),
    /// Paired-opening match: --nnue against --nnue-b (handcrafted if absent).
    #[cfg(feature = "quantum")]
    Match(crate::extended_quantum::DatagenArgs),
    /// Write the handcrafted evaluation of each raw row to <input>.hc (i16).
    #[cfg(feature = "quantum")]
    Annotate(crate::extended_quantum::DatagenArgs),
    /// Write --nnue as a quantized QNQ1 network to --out.
    #[cfg(feature = "quantum")]
    Quantize(crate::extended_quantum::DatagenArgs),
    /// Search --count rows of --input with --pruning and print search statistics.
    #[cfg(feature = "quantum")]
    Bench(crate::extended_quantum::DatagenArgs),
    /// Static-evaluation change of quiet moves of --count rows of --input.
    #[cfg(feature = "quantum")]
    Swing(crate::extended_quantum::DatagenArgs),
    /// Paired self-play between two JSON search settings (`--candidate-pruning`).
    SelfMatch(self_match::SelfMatchArgs),
    /// Play players of Gorimuchu shogi, who see only part of the board.
    #[cfg(feature = "gorimuchu")]
    FogMatch(fog_lab::MatchArgs),
    /// Choose moves of Gorimuchu shogi from the views a player was shown.
    #[cfg(feature = "gorimuchu")]
    FogSearch(fog_lab::SearchArgs),
    /// Record self-play games of Gorimuchu shogi.
    #[cfg(feature = "gorimuchu")]
    FogGenerate(fog_lab::GenerateArgs),
    /// Fit the move model of Gorimuchu shogi to recorded games.
    #[cfg(feature = "gorimuchu")]
    FogPolicy(fog_lab::PolicyArgs),
    /// Turn recorded games into training rows for a network.
    #[cfg(feature = "gorimuchu")]
    FogLabel(fog_lab::LabelArgs),
    /// Turn recorded games into training data for the move model's network.
    #[cfg(feature = "gorimuchu")]
    FogDecisions(fog_lab::DecisionArgs),
    /// Compare random shogi search shapes and evaluations by self-play.
    #[cfg(feature = "random-shogi")]
    RandomMatch(random_lab::MatchArgs),
    /// Compare search shapes by the value they lose against a wider search.
    #[cfg(feature = "random-shogi")]
    RandomRegret(random_lab::RegretArgs),
    #[cfg(any(feature = "classical-nnue", feature = "four-player"))]
    NnueLayout {
        /// Rows that also depend on where the own king stands (3D minishogi).
        #[arg(long)]
        king_zones: bool,
    },
    #[cfg(any(feature = "classical-nnue", feature = "four-player"))]
    NnueGenerate(nnue::GenerateArgs),
    #[cfg(any(feature = "classical-nnue", feature = "four-player"))]
    NnueMatch(nnue::MatchArgs),
    #[cfg(any(feature = "classical-nnue", feature = "four-player"))]
    NnueEval,
}
#[derive(Debug, Parser)]
pub struct JsonArgs {
    #[command(subcommand)]
    action: Action,
    #[arg(long, global = true, default_value_t = 3)]
    depth: u8,
    #[arg(long, global = true, default_value_t = 1000)]
    timeout_ms: u32,
    /// Zero means unlimited; applies across all iterations and quiescence.
    #[arg(long, global = true, default_value_t = 0)]
    nodes: u32,
    #[arg(long, global = true)]
    r#move: Option<String>,
    /// Rule-specific NNUE evaluation file (quantum: QNN1, QNR1 or QNQ1).
    #[cfg(any(
        feature = "chushogi",
        feature = "classical-nnue",
        feature = "four-player",
        feature = "quantum"
    ))]
    #[arg(long, global = true)]
    nnue: Option<std::path::PathBuf>,
}
pub fn run(args: JsonArgs) -> Result<()> {
    if let Action::SelfMatch(options) = args.action {
        #[cfg(any(
            feature = "chushogi",
            feature = "classical-nnue",
            feature = "four-player"
        ))]
        let nnue = args.nnue.as_deref();
        #[cfg(not(any(
            feature = "chushogi",
            feature = "classical-nnue",
            feature = "four-player"
        )))]
        let nnue = None;
        return self_match::run(options, nnue);
    }
    #[cfg(feature = "chushogi")]
    anyhow::ensure!(
        cfg!(feature = "classical-nnue")
            || args.nnue.is_none()
            || matches!(args.action, Action::Search),
        "--nnue requires json search"
    );
    #[cfg(feature = "quantum")]
    match &args.action {
        Action::Datagen(options) => {
            return crate::extended_quantum::datagen(options, args.nodes, args.nnue.as_deref());
        }
        Action::Features(options) => {
            return crate::extended_quantum::features(options, args.nnue.as_deref());
        }
        Action::Annotate(options) => return crate::extended_quantum::annotate(options),
        Action::Quantize(options) => {
            return crate::extended_quantum::quantize(options, args.nnue.as_deref());
        }
        Action::Swing(options) => {
            return crate::extended_quantum::swing(options, args.nnue.as_deref());
        }
        Action::Bench(options) => {
            return crate::extended_quantum::bench(
                options,
                args.depth,
                args.nodes,
                args.timeout_ms,
                args.nnue.as_deref(),
            );
        }
        Action::Match(options) => {
            return crate::extended_quantum::play_match(
                options,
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
    #[cfg(any(feature = "classical-nnue", feature = "four-player"))]
    {
        anyhow::ensure!(
            args.nnue.is_none()
                || matches!(
                    args.action,
                    Action::Search
                        | Action::NnueGenerate(_)
                        | Action::NnueMatch(_)
                        | Action::NnueEval
                ),
            "--nnue requires a search, generation, match or evaluation"
        );
        match args.action {
            Action::NnueLayout { king_zones } => return nnue::layout(king_zones),
            Action::NnueGenerate(options) => return nnue::generate(options, args.nnue.as_deref()),
            Action::NnueMatch(options) => return nnue::play_match(options, args.nnue.as_deref()),
            _ => {}
        }
    }
    #[cfg(feature = "gorimuchu")]
    match args.action {
        Action::FogSearch(options) => return fog_lab::search(options),
        Action::FogMatch(options) => return fog_lab::play_match(options),
        Action::FogGenerate(options) => return fog_lab::generate(options),
        Action::FogDecisions(options) => return fog_lab::decisions(options),
        Action::FogLabel(options) => return fog_lab::label(options),
        Action::FogPolicy(options) => return fog_lab::train_policy(options),
        _ => {}
    }
    #[cfg(feature = "random-shogi")]
    match args.action {
        Action::RandomMatch(options) => return random_lab::play_match(options),
        Action::RandomRegret(options) => return random_lab::regret(options),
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
        #[cfg(any(feature = "classical-nnue", feature = "four-player"))]
        Action::NnueEval => return nnue::evaluate(&input, args.nnue.as_deref()),
        Action::Search => {
            #[cfg(feature = "chushogi")]
            if let Some(path) = args.nnue.as_deref() {
                let result = self_match::load_chu(path)?.search_json(
                    &input,
                    args.depth,
                    args.timeout_ms,
                    args.nodes,
                );
                println!("{}", result.map_err(|e| anyhow!(e))?);
                return Ok(());
            }
            #[cfg(all(
                not(feature = "chushogi"),
                any(feature = "classical-nnue", feature = "four-player")
            ))]
            if let Some(path) = args.nnue.as_deref() {
                nnue::load(path)?
                    .search_json(&input, args.depth, args.timeout_ms, args.nodes)
                    .map(|result| println!("{result}"))
                    .map_err(|e| anyhow!(e))?;
                return Ok(());
            }
            search_json(&input, args.depth, args.timeout_ms, args.nodes)
        }
        _ => unreachable!(),
    }
    .map_err(|e| anyhow!(e))?;
    println!("{result}");
    Ok(())
}
