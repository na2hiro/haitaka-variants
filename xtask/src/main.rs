use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::Component;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use toml_edit::{DocumentMut, Item, Table, value};

type Result<T> = std::result::Result<T, String>;

#[derive(Debug)]
struct PackageArgs {
    ruleset: String,
    rule_id: Option<u32>,
    output: Option<PathBuf>,
    wasm_dir: PathBuf,
    nnue: Option<PathBuf>,
    features: Option<String>,
    skip_wasm_build: bool,
    allow_missing_wasm: bool,
}

#[derive(Debug)]
struct GenerateDataArgs {
    config: PathBuf,
    extra_args: Vec<OsString>,
}

#[derive(Debug)]
struct TrainArgs {
    config: PathBuf,
    extra_args: Vec<OsString>,
}

#[derive(Debug)]
struct RankExistingArgs {
    config: PathBuf,
    extra_args: Vec<OsString>,
}

#[derive(Debug)]
struct MergeDataArgs {
    config: PathBuf,
    extra_args: Vec<OsString>,
}

#[derive(Debug)]
struct VerifyArgs {
    config: PathBuf,
    extra_args: Vec<OsString>,
}

#[derive(Debug)]
struct BundlePretrainArgs {
    config: PathBuf,
    output: Option<PathBuf>,
}

impl Default for PackageArgs {
    fn default() -> Self {
        Self {
            ruleset: "standard".to_string(),
            rule_id: None,
            output: None,
            wasm_dir: PathBuf::from("haitaka_wasm/pkg"),
            nnue: None,
            features: None,
            skip_wasm_build: false,
            allow_missing_wasm: false,
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let Some(command) = args.next() else {
        print_usage();
        return Err("missing command".to_string());
    };

    match command.to_string_lossy().as_ref() {
        "package" => {
            let raw_args: Vec<OsString> = args.collect();
            if raw_args.iter().any(is_help_arg) {
                print_package_usage();
                Ok(())
            } else {
                package(parse_package_args(raw_args)?)
            }
        }
        "generate" | "generate-data" => {
            let raw_args: Vec<OsString> = args.collect();
            if raw_args.iter().any(is_help_arg) {
                print_generate_data_usage();
                Ok(())
            } else {
                generate_data(parse_generate_data_args(raw_args)?)
            }
        }
        "train" => {
            let raw_args: Vec<OsString> = args.collect();
            if raw_args.iter().any(is_help_arg) {
                print_train_usage();
                Ok(())
            } else {
                train(parse_train_args(raw_args)?)
            }
        }
        "rank-existing" => {
            let raw_args: Vec<OsString> = args.collect();
            if raw_args.iter().any(is_help_arg) {
                print_rank_existing_usage();
                Ok(())
            } else {
                rank_existing(parse_rank_existing_args(raw_args)?)
            }
        }
        "merge" | "merge-data" => {
            let raw_args: Vec<OsString> = args.collect();
            if raw_args.iter().any(is_help_arg) {
                print_merge_data_usage();
                Ok(())
            } else {
                merge_data(parse_merge_data_args(raw_args)?)
            }
        }
        "verify" => {
            let raw_args: Vec<OsString> = args.collect();
            if raw_args.iter().any(is_help_arg) {
                print_verify_usage();
                Ok(())
            } else {
                verify(parse_verify_args(raw_args)?)
            }
        }
        "bundle-pretrain" => {
            let raw_args: Vec<OsString> = args.collect();
            if raw_args.iter().any(is_help_arg) {
                print_bundle_pretrain_usage();
                Ok(())
            } else {
                bundle_pretrain(parse_bundle_pretrain_args(raw_args)?)
            }
        }
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown command: {other}")),
    }
}

fn parse_package_args(raw_args: Vec<OsString>) -> Result<PackageArgs> {
    let mut args = PackageArgs::default();
    let mut iter = raw_args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.to_string_lossy().as_ref() {
            "--ruleset" => args.ruleset = required_value(&mut iter, "--ruleset")?,
            "--rule-id" => {
                let value = required_value(&mut iter, "--rule-id")?;
                args.rule_id = Some(
                    value
                        .parse()
                        .map_err(|_| format!("--rule-id must be an integer, got {value:?}"))?,
                );
            }
            "--output" => args.output = Some(PathBuf::from(required_value(&mut iter, "--output")?)),
            "--wasm-dir" => args.wasm_dir = PathBuf::from(required_value(&mut iter, "--wasm-dir")?),
            "--nnue" => args.nnue = Some(PathBuf::from(required_value(&mut iter, "--nnue")?)),
            "--features" => args.features = Some(required_value(&mut iter, "--features")?),
            "--skip-wasm-build" => args.skip_wasm_build = true,
            "--allow-missing-wasm" => args.allow_missing_wasm = true,
            "-h" | "--help" => {
                print_package_usage();
                return Err("help requested".to_string());
            }
            other => return Err(format!("unknown package option: {other}")),
        }
    }
    Ok(args)
}

fn parse_generate_data_args(raw_args: Vec<OsString>) -> Result<GenerateDataArgs> {
    let (config, extra_args) = parse_config_first_args(raw_args, "generate-data")?;
    Ok(GenerateDataArgs {
        config,
        extra_args: normalize_generate_data_args(extra_args)?,
    })
}

fn parse_train_args(raw_args: Vec<OsString>) -> Result<TrainArgs> {
    let (config, extra_args) = parse_config_first_args(raw_args, "train")?;
    Ok(TrainArgs { config, extra_args })
}

fn parse_rank_existing_args(raw_args: Vec<OsString>) -> Result<RankExistingArgs> {
    let (config, extra_args) = parse_config_first_args(raw_args, "rank-existing")?;
    Ok(RankExistingArgs { config, extra_args })
}

fn parse_merge_data_args(raw_args: Vec<OsString>) -> Result<MergeDataArgs> {
    let (config, extra_args) = parse_config_first_args(raw_args, "merge-data")?;
    Ok(MergeDataArgs { config, extra_args })
}

fn parse_verify_args(raw_args: Vec<OsString>) -> Result<VerifyArgs> {
    let (config, extra_args) = parse_config_first_args(raw_args, "verify")?;
    Ok(VerifyArgs { config, extra_args })
}

fn parse_bundle_pretrain_args(raw_args: Vec<OsString>) -> Result<BundlePretrainArgs> {
    let (config, extra_args) = parse_config_first_args(raw_args, "bundle-pretrain")?;
    let mut output = None;
    let mut iter = extra_args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.to_string_lossy().as_ref() {
            "--output" => output = Some(PathBuf::from(required_value(&mut iter, "--output")?)),
            "-h" | "--help" => {
                print_bundle_pretrain_usage();
                return Err("help requested".to_string());
            }
            other => return Err(format!("unknown bundle-pretrain option: {other}")),
        }
    }
    Ok(BundlePretrainArgs { config, output })
}

fn parse_config_first_args(
    raw_args: Vec<OsString>,
    command_name: &str,
) -> Result<(PathBuf, Vec<OsString>)> {
    let mut iter = raw_args.into_iter();
    let Some(first) = iter.next() else {
        return Err("missing config path".to_string());
    };

    let config = if first == "--config" {
        PathBuf::from(required_value(&mut iter, "--config")?)
    } else if first.to_string_lossy().starts_with('-') {
        return Err(format!(
            "{command_name} expects the config path as the first argument"
        ));
    } else {
        PathBuf::from(first)
    };

    Ok((config, iter.collect()))
}

fn normalize_generate_data_args(raw_args: Vec<OsString>) -> Result<Vec<OsString>> {
    let uses_shard_index = raw_args.iter().any(|arg| {
        let arg = arg.to_string_lossy();
        arg == "--shard-index"
            || arg.starts_with("--shard-index=")
            || arg == "--shard-index-end"
            || arg.starts_with("--shard-index-end=")
    });
    let uses_shard_count = raw_args.iter().any(|arg| {
        let arg = arg.to_string_lossy();
        arg == "--shard-count" || arg.starts_with("--shard-count=")
    });

    let mut normalized = Vec::with_capacity(raw_args.len() + 2);
    let mut iter = raw_args.into_iter();
    let mut saw_shard = false;
    while let Some(arg) = iter.next() {
        let arg_text = arg.to_string_lossy();
        if arg_text == "--shard" {
            if saw_shard {
                return Err("--shard may only be specified once".to_string());
            }
            if uses_shard_index || uses_shard_count {
                return Err(
                    "--shard cannot be combined with --shard-index, --shard-index-end, or --shard-count".to_string(),
                );
            }
            let value = required_value(&mut iter, "--shard")?;
            let (shard_index, shard_index_end, shard_count) = parse_shard_spec(&value)?;
            normalized.extend(shard_args(shard_index, shard_index_end, shard_count));
            saw_shard = true;
        } else if let Some(value) = arg_text.strip_prefix("--shard=") {
            if saw_shard {
                return Err("--shard may only be specified once".to_string());
            }
            if uses_shard_index || uses_shard_count {
                return Err(
                    "--shard cannot be combined with --shard-index, --shard-index-end, or --shard-count".to_string(),
                );
            }
            let (shard_index, shard_index_end, shard_count) = parse_shard_spec(value)?;
            normalized.extend(shard_args(shard_index, shard_index_end, shard_count));
            saw_shard = true;
        } else {
            normalized.push(arg);
        }
    }
    Ok(normalized)
}

fn parse_shard_spec(value: &str) -> Result<(u32, u32, u32)> {
    let Some((shard_range, shard_count)) = value.split_once('/') else {
        return Err(format!(
            "--shard must use N/M or N-P/M format, got {value:?}"
        ));
    };
    let (shard_number, shard_number_end) = if let Some((start, end)) = shard_range.split_once('-') {
        (start, Some(end))
    } else {
        (shard_range, None)
    };
    let shard_number = shard_number
        .parse::<u32>()
        .map_err(|_| format!("--shard numerator must be an integer, got {shard_number:?}"))?;
    let shard_number_end = match shard_number_end {
        Some(value) => Some(
            value
                .parse::<u32>()
                .map_err(|_| format!("--shard range end must be an integer, got {value:?}"))?,
        ),
        None => None,
    };
    let shard_count = shard_count
        .parse::<u32>()
        .map_err(|_| format!("--shard denominator must be an integer, got {shard_count:?}"))?;
    if shard_count == 0 {
        return Err("--shard denominator must be greater than 0".to_string());
    }
    let shard_number_end = shard_number_end.unwrap_or(shard_number);
    if shard_number == 0 || shard_number > shard_count {
        return Err(format!(
            "--shard numerator must be between 1 and {shard_count}, got {shard_number}"
        ));
    }
    if shard_number_end == 0 || shard_number_end > shard_count {
        return Err(format!(
            "--shard range end must be between 1 and {shard_count}, got {shard_number_end}"
        ));
    }
    if shard_number_end < shard_number {
        return Err("--shard range end must be greater than or equal to its start".to_string());
    }
    Ok((shard_number - 1, shard_number_end - 1, shard_count))
}

fn shard_args(shard_index: u32, shard_index_end: u32, shard_count: u32) -> Vec<OsString> {
    vec![
        OsString::from("--shard-index"),
        OsString::from(shard_index.to_string()),
        OsString::from("--shard-index-end"),
        OsString::from(shard_index_end.to_string()),
        OsString::from("--shard-count"),
        OsString::from(shard_count.to_string()),
    ]
}

fn is_help_arg(arg: &OsString) -> bool {
    matches!(arg.to_string_lossy().as_ref(), "-h" | "--help")
}

fn required_value(iter: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<String> {
    iter.next()
        .ok_or_else(|| format!("{flag} requires a value"))
        .map(|value| value.to_string_lossy().into_owned())
}

fn package(args: PackageArgs) -> Result<()> {
    let mut features = args
        .features
        .clone()
        .or_else(|| inferred_package_features(&args.ruleset));
    // Profile suffixes remain required when extra build features (for example
    // nnue-l1-256) are supplied explicitly.
    if let Some(inferred) = inferred_package_features(&args.ruleset) {
        let mut selected: Vec<String> = features
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        for feature in inferred.split(',') {
            if !selected.iter().any(|f| f == feature) {
                selected.push(feature.to_string());
            }
        }
        features = Some(selected.join(","));
    }
    let base_ruleset = args.ruleset.split('+').next().unwrap_or("standard");
    if let Some(donor) = inferred_package_feature(base_ruleset)
        && !features.as_deref().is_some_and(|selected| {
            selected
                .split(',')
                .map(str::trim)
                .any(|feature| feature == donor)
        })
    {
        features = Some(match features {
            Some(selected) if !selected.is_empty() => format!("{donor},{selected}"),
            _ => donor.to_string(),
        });
    }
    let ruleset = canonical_package_profile(&args.ruleset, features.as_deref())?;
    let rule_id = match args.rule_id {
        Some(rule_id) => rule_id,
        None if hand_rule_id(&ruleset).is_some() => hand_rule_id(&ruleset).unwrap(),
        None if !ruleset.contains('+') => default_rule_id(&ruleset),
        None => {
            return Err(format!(
                "--rule-id is required for composite or auxiliary rule profile {ruleset}"
            ));
        }
    };
    let output = args.output.unwrap_or_else(|| {
        if ruleset == "standard" {
            PathBuf::from("target/haitaka-variants.tgz")
        } else {
            PathBuf::from(format!("target/haitaka-variants-{ruleset}.tgz"))
        }
    });

    if !args.skip_wasm_build && !args.allow_missing_wasm {
        let mut command = Command::new("wasm-pack");
        command.args(wasm_pack_args(features.as_deref()));
        let wasm_rustflags = "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS";
        if matches!(
            base_ruleset,
            "queen-king"
                | "narazu"
                | "yonin-shogi"
                | "yonin-doubles"
                | "yonin-true-doubles"
                | "goban-yonin-shogi"
                | "yonin-medamagaeru"
        ) && env::var_os(wasm_rustflags).is_none()
        {
            command.env(wasm_rustflags, "-C target-feature=+simd128");
        }
        run_child(command, "build wasm-bindgen package")?;
    }

    run_command(
        "cargo",
        haitaka_cli_package_args(
            &ruleset,
            rule_id,
            &output,
            &args.wasm_dir,
            args.nnue.as_ref(),
            features.as_deref(),
            args.allow_missing_wasm,
        ),
        "create Shogitter engine package",
    )
}

fn canonical_package_profile(ruleset: &str, features: Option<&str>) -> Result<String> {
    let feature_names: Vec<&str> = features
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|feature| !feature.is_empty())
        .collect();
    let movement_features = [
        "annan",
        "anhoku",
        "antouzai",
        "taimen",
        "haimen",
        "neko",
        "nekoneko",
        "yokoneko",
        "yokonekoneko",
        "tenkyo",
        "tenjiku",
        "tenjiku-mate",
        "anki",
    ];
    let movements: Vec<&str> = movement_features
        .into_iter()
        .filter(|feature| feature_names.contains(feature))
        .collect();
    if movements.len() > 1 {
        return Err(format!(
            "multiple movement features selected: {}",
            movements.join(",")
        ));
    }
    if ["fushiyo", "share", "zoshoku", "babanuki", "suika"]
        .iter()
        .filter(|f| feature_names.contains(f))
        .count()
        > 1
    {
        return Err("multiple mutually exclusive hand rules selected".into());
    }
    let mut profile = ruleset.split('+').next().unwrap_or("standard").to_string();
    if profile == "standard"
        && let Some(movement) = movements.first()
    {
        profile = (*movement).to_string();
    }
    for auxiliary in [
        "oute",
        "sanmaime",
        "inochinotokin",
        "shihonkangen",
        "ningenshogi",
        "tennouzan",
        "tesushogi",
        "tensuu",
        "suika",
        "igyoku",
        "hitomasuou",
        "nakamaware",
        "fushiyo",
        "share",
        "zoshoku",
        "babanuki",
    ] {
        if feature_names.contains(&auxiliary) {
            profile.push('+');
            profile.push_str(auxiliary);
        }
    }
    Ok(profile)
}

fn generate_data(args: GenerateDataArgs) -> Result<()> {
    let features = learn_features_from_config(&args.config)?;
    run_command(
        "cargo",
        haitaka_learn_generate_data_args(&args.config, features.as_deref(), &args.extra_args),
        "generate haitaka_learn data",
    )
}

fn train(args: TrainArgs) -> Result<()> {
    let features = learn_features_from_config(&args.config)?;
    let self_play_bin = build_haitaka_cli(features.as_deref())?;
    run_command(
        "cargo",
        haitaka_learn_train_select_args(
            &args.config,
            features.as_deref(),
            &self_play_bin,
            &args.extra_args,
        ),
        "train and select strongest NNUE checkpoint",
    )
}

fn rank_existing(args: RankExistingArgs) -> Result<()> {
    let features = learn_features_from_config(&args.config)?;
    let self_play_bin = build_haitaka_cli(features.as_deref())?;
    run_command(
        "cargo",
        haitaka_learn_rank_existing_args(
            &args.config,
            features.as_deref(),
            &self_play_bin,
            &args.extra_args,
        ),
        "rank existing NNUE candidates",
    )
}

fn merge_data(args: MergeDataArgs) -> Result<()> {
    let features = learn_features_from_config(&args.config)?;
    run_command(
        "cargo",
        haitaka_learn_merge_data_args(&args.config, features.as_deref(), &args.extra_args),
        "merge haitaka_learn data",
    )
}

fn verify(args: VerifyArgs) -> Result<()> {
    let features = learn_features_from_config(&args.config)?;
    run_command(
        "cargo",
        haitaka_learn_verify_args(&args.config, features.as_deref(), &args.extra_args),
        "verify haitaka_learn NNUE",
    )
}

fn bundle_pretrain(args: BundlePretrainArgs) -> Result<()> {
    let bundle = PretrainBundle::from_config(&args.config, args.output)?;
    bundle.create()?;
    println!("pretrain bundle written to {}", bundle.output.display());
    Ok(())
}

#[derive(Debug)]
struct PretrainBundle {
    output: PathBuf,
    staging_dir: PathBuf,
    config_archive_path: PathBuf,
    output_dir: PathBuf,
    datasets_dir: PathBuf,
    bootstrap_nnue: Option<PathBuf>,
    bootstrap_archive_path: Option<PathBuf>,
    config_text: String,
}

impl PretrainBundle {
    fn from_config(config: &Path, output: Option<PathBuf>) -> Result<Self> {
        let config_text = fs::read_to_string(config)
            .map_err(|err| format!("failed to read config {}: {err}", config.display()))?;
        let value = config_text
            .parse::<toml::Value>()
            .map_err(|err| format!("failed to parse haitaka_learn TOML: {err}"))?;
        let config_dir = config.parent().filter(|path| !path.as_os_str().is_empty());
        let output_dir = toml_path_string(&value, &["paths", "output_dir"])
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("out"));
        let resolved_output_dir = resolve_from_config_dir(config_dir, &output_dir)?;
        let datasets_dir = resolved_output_dir.join("datasets");
        if !datasets_dir.is_dir() {
            return Err(format!(
                "datasets directory does not exist: {}",
                datasets_dir.display()
            ));
        }

        let bootstrap_nnue =
            toml_path_string(&value, &["paths", "bootstrap_nnue"]).map(PathBuf::from);
        let resolved_bootstrap_nnue = bootstrap_nnue
            .as_ref()
            .map(|path| resolve_from_config_dir(config_dir, path))
            .transpose()?;
        if let Some(path) = &resolved_bootstrap_nnue {
            if !path.is_file() {
                return Err(format!("bootstrap NNUE does not exist: {}", path.display()));
            }
        }

        let config_archive_path = config
            .file_name()
            .map(PathBuf::from)
            .ok_or_else(|| format!("config path has no file name: {}", config.display()))?;
        let config_stem = config
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("haitaka_learn");
        let output = output.unwrap_or_else(|| {
            PathBuf::from("target/pretrain-bundles").join(format!("{config_stem}.tgz"))
        });
        let staging_dir = output.with_extension("staging");
        let archive_output_dir =
            safe_archive_path(&output_dir).unwrap_or_else(|| PathBuf::from("out"));
        let bootstrap_archive_path = resolved_bootstrap_nnue
            .as_ref()
            .map(|path| {
                let name = path.file_name().ok_or_else(|| {
                    format!("bootstrap NNUE path has no file name: {}", path.display())
                })?;
                Ok::<PathBuf, String>(PathBuf::from("bootstrap").join(name))
            })
            .transpose()?;
        let bundled_config_text = bundled_config_text(
            &config_text,
            &archive_output_dir,
            bootstrap_archive_path.as_deref(),
        )?;

        Ok(Self {
            output,
            staging_dir,
            config_archive_path,
            output_dir: archive_output_dir,
            datasets_dir,
            bootstrap_nnue: resolved_bootstrap_nnue,
            bootstrap_archive_path,
            config_text: bundled_config_text,
        })
    }

    fn create(&self) -> Result<()> {
        if self.staging_dir.exists() {
            fs::remove_dir_all(&self.staging_dir).map_err(|err| {
                format!(
                    "failed to remove stale staging directory {}: {err}",
                    self.staging_dir.display()
                )
            })?;
        }
        fs::create_dir_all(&self.staging_dir).map_err(|err| {
            format!(
                "failed to create staging directory {}: {err}",
                self.staging_dir.display()
            )
        })?;

        write_staged_file(
            &self.staging_dir.join(&self.config_archive_path),
            self.config_text.as_bytes(),
        )?;
        copy_dir_recursive(
            &self.datasets_dir,
            &self.staging_dir.join(&self.output_dir).join("datasets"),
        )?;
        if let (Some(src), Some(dst)) = (&self.bootstrap_nnue, &self.bootstrap_archive_path) {
            copy_file(src, &self.staging_dir.join(dst))?;
        }

        if let Some(parent) = self.output.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
        }
        run_command(
            "tar",
            vec![
                "-czf".into(),
                self.output.as_os_str().to_os_string(),
                "-C".into(),
                self.staging_dir.as_os_str().to_os_string(),
                ".".into(),
            ],
            "create pretrain transfer bundle",
        )?;
        fs::remove_dir_all(&self.staging_dir).map_err(|err| {
            format!(
                "failed to remove staging directory {}: {err}",
                self.staging_dir.display()
            )
        })?;
        Ok(())
    }
}

fn toml_path_string(value: &toml::Value, keys: &[&str]) -> Option<String> {
    let mut current = value;
    for key in keys {
        current = current.get(*key)?;
    }
    current.as_str().map(ToOwned::to_owned)
}

fn resolve_from_config_dir(config_dir: Option<&Path>, path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(config_dir.unwrap_or_else(|| Path::new(".")).join(path))
    }
}

fn safe_archive_path(path: &Path) -> Option<PathBuf> {
    let mut safe = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => safe.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!safe.as_os_str().is_empty()).then_some(safe)
}

fn bundled_config_text(
    config_text: &str,
    output_dir: &Path,
    bootstrap_nnue: Option<&Path>,
) -> Result<String> {
    let mut doc = config_text
        .parse::<DocumentMut>()
        .map_err(|err| format!("failed to parse haitaka_learn TOML for bundling: {err}"))?;
    if !doc.as_table().contains_key("paths") {
        doc["paths"] = Item::Table(Table::new());
    }
    doc["paths"]["output_dir"] = value(output_dir.to_string_lossy().as_ref());
    if let Some(path) = bootstrap_nnue {
        doc["paths"]["bootstrap_nnue"] = value(path.to_string_lossy().as_ref());
    }
    Ok(doc.to_string())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).map_err(|err| format!("failed to create {}: {err}", dst.display()))?;
    for entry in
        fs::read_dir(src).map_err(|err| format!("failed to read {}: {err}", src.display()))?
    {
        let entry =
            entry.map_err(|err| format!("failed to read {} entry: {err}", src.display()))?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|err| format!("failed to stat {}: {err}", src_path.display()))?;
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if file_type.is_file() {
            copy_file(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn copy_file(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
    }
    fs::copy(src, dst).map_err(|err| {
        format!(
            "failed to copy {} to {}: {err}",
            src.display(),
            dst.display()
        )
    })?;
    Ok(())
}

fn write_staged_file(path: &Path, contents: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|err| format!("failed to write {}: {err}", path.display()))
}

fn learn_features_from_config(config: &PathBuf) -> Result<Option<String>> {
    let raw_toml = fs::read_to_string(config)
        .map_err(|err| format!("failed to read config {}: {err}", config.display()))?;
    learn_features_from_toml(&raw_toml)
}

fn learn_features_from_toml(raw_toml: &str) -> Result<Option<String>> {
    let value = raw_toml
        .parse::<toml::Value>()
        .map_err(|err| format!("failed to parse haitaka_learn TOML: {err}"))?;
    let rules = value
        .get("rules")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| "config must contain [rules]".to_string())?;
    let ruleset = rules
        .get("ruleset")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| "config must set [rules].ruleset".to_string())?;
    let mut features = required_learn_feature_for_ruleset(ruleset)?
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();

    if let Some(win_conditions) = rules.get("win_conditions") {
        let conditions = win_conditions
            .as_array()
            .ok_or_else(|| "rules.win_conditions must be an array".to_string())?;
        for condition in conditions {
            let condition = condition
                .as_str()
                .ok_or_else(|| "rules.win_conditions entries must be strings".to_string())?;
            if !matches!(
                condition,
                "oute"
                    | "sanmaime"
                    | "inochinotokin"
                    | "shihonkangen"
                    | "ningenshogi"
                    | "tennouzan"
                    | "tensuu"
                    | "suika"
            ) {
                return Err(format!("unsupported win condition {condition:?}"));
            }
            features.push(condition.to_string());
        }
    }
    if let Some(constraint) = rules.get("movement_constraint") {
        let constraint = constraint
            .as_str()
            .ok_or_else(|| "rules.movement_constraint must be a string".to_string())?;
        if !matches!(constraint, "igyoku" | "hitomasuou") {
            return Err(format!("unsupported movement constraint {constraint:?}"));
        }
        features.push(constraint.to_string());
    }

    if let Some(captures) = rules.get("capture_rules") {
        for capture in captures
            .as_array()
            .ok_or("rules.capture_rules must be an array")?
        {
            if capture.as_str() != Some("nakamaware") {
                return Err("unsupported capture rule".into());
            }
            if features.iter().any(|f| f == "nakamaware") {
                return Err("duplicate capture rule".into());
            }
            features.push("nakamaware".into());
        }
    }
    if let Some(hand) = rules.get("hand_rule") {
        let hand = hand.as_str().ok_or("rules.hand_rule must be a string")?;
        if !matches!(
            hand,
            "standard" | "fushiyo" | "share" | "zoshoku" | "babanuki"
        ) {
            return Err("unsupported hand rule".into());
        }
        if hand == "zoshoku" {
            return Err("zoshoku NNUE training is not supported".into());
        }
        if hand != "standard" {
            if features.iter().any(|f| f == "suika") {
                return Err("suika is incompatible with other hand rules".into());
            }
            features.push(hand.into());
        }
    }
    if features.is_empty() {
        Ok(None)
    } else {
        Ok(Some(features.join(",")))
    }
}

#[cfg(test)]
fn ruleset_from_toml(raw_toml: &str) -> Result<String> {
    let value = raw_toml
        .parse::<toml::Value>()
        .map_err(|err| format!("failed to parse haitaka_learn TOML: {err}"))?;
    let ruleset = value
        .get("rules")
        .and_then(|rules| rules.get("ruleset"))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| "config must set [rules].ruleset".to_string())?;
    Ok(ruleset.to_string())
}

fn required_learn_feature_for_ruleset(ruleset: &str) -> Result<Option<&'static str>> {
    match ruleset {
        "standard" | "handicap" => Ok(None),
        "annan" => Ok(Some("annan")),
        "anhoku" => Ok(Some("anhoku")),
        "antouzai" => Ok(Some("antouzai")),
        "taimen" => Ok(Some("taimen")),
        "haimen" => Ok(Some("haimen")),
        "neko" => Ok(Some("neko")),
        "nekoneko" => Ok(Some("nekoneko")),
        "yokoneko" => Ok(Some("yokoneko")),
        "yokonekoneko" => Ok(Some("yokonekoneko")),
        "tenkyo" => Ok(Some("tenkyo")),
        "tenjiku" => Ok(Some("tenjiku")),
        "anki" => Ok(Some("anki")),
        _ => Err(format!("unsupported rules.ruleset={ruleset:?}")),
    }
}

fn default_rule_id(ruleset: &str) -> u32 {
    match ruleset {
        "heian-8x8" => 12,
        "heian-9x8" => 13,
        "heian-9x9" => 14,
        "shoshogi" => 43,
        "chushogi" => 48,
        "queen-king" => 147,
        "narazu" => 111,
        "torishogi" => 16,
        "washogi" => 50,
        "heian-dai" => 15,
        "daishogi" => 49,
        "tenjiku-dai" => 59,
        "dai-dai" => 60,
        "maka-dai-dai" => 61,
        "taishogi" => 63,
        "taikyoku" => 64,
        "minishogi" => 51,
        "kyoto-minishogi" => 125,
        "microshogi" => 98,
        "kinkei-mai" => 123,
        "kyoto" => 19,
        "judkins" => 52,
        "gorogoro" => 96,
        "gorogoro-plus" => 97,
        "minishogi-kingin" => 110,
        "annan" => 26,
        "anhoku" => 55,
        "antouzai" => 95,
        "taimen" => 72,
        "haimen" => 74,
        "neko" => 130,
        "nekoneko" => 131,
        "yokoneko" => 132,
        "yokonekoneko" => 133,
        "tenkyo" => 151,
        "tenjiku" => 56,
        "tenjiku-mate" => 176,
        "anki" => 94,
        "gyaku" => 175,
        "footwork" => 38,
        "doukin" => 145,
        "shishi" => 127,
        "xiangqi" => 99,
        "mini-xiangqi-1" => 100,
        "mini-xiangqi-2" => 101,
        "mini-xiangqi-3" => 102,
        "hasamishogi" => 39,
        "hasami-tenbin-hashiotoshi" => 105,
        "nitesashishogi" => 25,
        "volleyball" => 75,
        "alice" => 142,
        "speed" => 66,
        "tokoyo" => 140,
        "hanno" => 150,
        "duck" => 171,
        "shogi-vs-chess" => 167,
        "shogi-vs-go" => 104,
        "kokose" => 160,
        "all-in" => 161,
        "shogi-3d" => 166,
        "yonin-shogi" => 27,
        "yonin-doubles" => 118,
        "yonin-true-doubles" => 124,
        "goban-yonin-shogi" => 169,
        "yonin-medamagaeru" => 122,
        "minishogi-3d" => 170,
        "kerorinmura" => 120,
        "medamagaeru" => 121,
        "random-shogi" => 107,
        "gorimuchu" => 178,
        _ => 0,
    }
}

fn inferred_package_features(ruleset: &str) -> Option<String> {
    let mut parts = ruleset.split('+');
    let base = parts.next().unwrap_or("standard");
    let features = inferred_package_feature(base)
        .into_iter()
        .chain(parts)
        .collect::<Vec<_>>();
    (!features.is_empty()).then(|| features.join(","))
}

fn inferred_package_feature(ruleset: &str) -> Option<&'static str> {
    match ruleset {
        "heian-8x8" => Some("heian-8x8"),
        "heian-9x8" => Some("heian-9x8"),
        "heian-9x9" => Some("heian-9x9"),
        "shoshogi" => Some("shoshogi"),
        "chushogi" => Some("chushogi"),
        "queen-king" => Some("queen-king"),
        "narazu" => Some("narazu"),
        "torishogi" => Some("torishogi"),
        "washogi" => Some("washogi"),
        "heian-dai" => Some("heian-dai"),
        "daishogi" => Some("daishogi"),
        "tenjiku-dai" => Some("tenjiku-dai"),
        "dai-dai" => Some("dai-dai"),
        "maka-dai-dai" => Some("maka-dai-dai"),
        "taishogi" => Some("taishogi"),
        "taikyoku" => Some("taikyoku"),
        "minishogi" => Some("minishogi"),
        "kyoto" => Some("kyoto"),
        "kinkei-mai" => Some("kinkei-mai"),
        "microshogi" => Some("microshogi"),
        "kyoto-minishogi" => Some("kyoto-minishogi"),

        "judkins" => Some("judkins"),
        "gorogoro" => Some("gorogoro"),
        "gorogoro-plus" => Some("gorogoro-plus"),
        "minishogi-kingin" => Some("minishogi-kingin"),
        "annan" => Some("annan"),
        "anhoku" => Some("anhoku"),
        "antouzai" => Some("antouzai"),
        "taimen" => Some("taimen"),
        "haimen" => Some("haimen"),
        "neko" => Some("neko"),
        "nekoneko" => Some("nekoneko"),
        "yokoneko" => Some("yokoneko"),
        "yokonekoneko" => Some("yokonekoneko"),
        "tenkyo" => Some("tenkyo"),
        "tenjiku" => Some("tenjiku"),
        "tenjiku-mate" => Some("tenjiku-mate"),
        "anki" => Some("anki"),
        "gyaku" => Some("gyaku"),
        "footwork" => Some("footwork"),
        "doukin" => Some("doukin"),
        "shishi" => Some("shishi"),
        "xiangqi" => Some("xiangqi"),
        "mini-xiangqi-1" => Some("mini-xiangqi-1"),
        "mini-xiangqi-2" => Some("mini-xiangqi-2"),
        "mini-xiangqi-3" => Some("mini-xiangqi-3"),
        "hasamishogi" => Some("hasamishogi"),
        "hasami-tenbin-hashiotoshi" => Some("hasami-tenbin-hashiotoshi"),
        "nitesashishogi" => Some("nitesashishogi"),
        "volleyball" => Some("volleyball"),
        "alice" => Some("alice"),
        "speed" => Some("speed"),
        "tokoyo" => Some("tokoyo"),
        "hanno" => Some("hanno"),
        "duck" => Some("duck"),
        "shogi-vs-chess" => Some("shogi-vs-chess"),
        "shogi-vs-go" => Some("shogi-vs-go"),
        "kokose" => Some("kokose"),
        "all-in" => Some("all-in"),
        "shogi-3d" => Some("shogi-3d"),
        "yonin-shogi" => Some("yonin-shogi"),
        "yonin-doubles" => Some("yonin-doubles"),
        "yonin-true-doubles" => Some("yonin-true-doubles"),
        "goban-yonin-shogi" => Some("goban-yonin-shogi"),
        "yonin-medamagaeru" => Some("yonin-medamagaeru"),
        "minishogi-3d" => Some("minishogi-3d"),
        "kerorinmura" => Some("kerorinmura"),
        "medamagaeru" => Some("medamagaeru"),
        "random-shogi" => Some("random-shogi"),
        "gorimuchu" => Some("gorimuchu"),
        _ => None,
    }
}

fn wasm_pack_args(features: Option<&str>) -> Vec<OsString> {
    let mut args = os_args([
        "build",
        "haitaka_wasm",
        "--target",
        "web",
        "--out-dir",
        "pkg",
        "--release",
    ]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args
}

fn haitaka_cli_package_args(
    ruleset: &str,
    rule_id: u32,
    output: &PathBuf,
    wasm_dir: &PathBuf,
    nnue: Option<&PathBuf>,
    features: Option<&str>,
    allow_missing_wasm: bool,
) -> Vec<OsString> {
    let mut args = os_args(["run", "-p", "haitaka_cli", "--release"]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args.extend(os_args([
        "--",
        "package",
        "--wasm-dir",
        &wasm_dir.to_string_lossy(),
        "--ruleset",
        ruleset,
        "--rule-id",
        &rule_id.to_string(),
        "--output",
        &output.to_string_lossy(),
    ]));
    if let Some(nnue) = nnue {
        args.push("--nnue".into());
        args.push(nnue.into());
    }
    if allow_missing_wasm {
        args.push("--allow-missing-wasm".into());
    }
    args
}

fn haitaka_learn_generate_data_args(
    config: &PathBuf,
    features: Option<&str>,
    extra_args: &[OsString],
) -> Vec<OsString> {
    let mut args = os_args(["run", "-p", "haitaka_learn", "--release"]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args.extend(os_args(["--", "generate-data", "--config"]));
    args.push(config.as_os_str().to_os_string());
    args.extend(extra_args.iter().cloned());
    args
}

fn haitaka_cli_build_args(features: Option<&str>) -> Vec<OsString> {
    let mut args = os_args([
        "build",
        "-p",
        "haitaka_cli",
        "--release",
        "--message-format=json",
    ]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args
}

fn haitaka_learn_train_select_args(
    config: &PathBuf,
    features: Option<&str>,
    self_play_bin: &Path,
    extra_args: &[OsString],
) -> Vec<OsString> {
    let mut args = os_args(["run", "-p", "haitaka_learn", "--release"]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args.extend(os_args(["--", "train-select", "--config"]));
    args.push(config.as_os_str().to_os_string());
    args.push("--self-play-bin".into());
    args.push(self_play_bin.as_os_str().to_os_string());
    args.extend(extra_args.iter().cloned());
    args
}

fn haitaka_learn_rank_existing_args(
    config: &PathBuf,
    features: Option<&str>,
    self_play_bin: &Path,
    extra_args: &[OsString],
) -> Vec<OsString> {
    let mut args = os_args(["run", "-p", "haitaka_learn", "--release"]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args.extend(os_args(["--", "rank-existing", "--config"]));
    args.push(config.as_os_str().to_os_string());
    args.push("--self-play-bin".into());
    args.push(self_play_bin.as_os_str().to_os_string());
    args.extend(extra_args.iter().cloned());
    args
}

fn haitaka_learn_merge_data_args(
    config: &PathBuf,
    features: Option<&str>,
    extra_args: &[OsString],
) -> Vec<OsString> {
    let mut args = os_args(["run", "-p", "haitaka_learn", "--release"]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args.extend(os_args(["--", "merge-data", "--config"]));
    args.push(config.as_os_str().to_os_string());
    args.extend(extra_args.iter().cloned());
    args
}

fn haitaka_learn_verify_args(
    config: &PathBuf,
    features: Option<&str>,
    extra_args: &[OsString],
) -> Vec<OsString> {
    let mut args = os_args(["run", "-p", "haitaka_learn", "--release"]);
    if let Some(features) = features {
        args.push("--features".into());
        args.push(features.into());
    }
    args.extend(os_args(["--", "verify", "--config"]));
    args.push(config.as_os_str().to_os_string());
    args.extend(extra_args.iter().cloned());
    args
}

fn build_haitaka_cli(features: Option<&str>) -> Result<PathBuf> {
    let output = run_command_capture(
        "cargo",
        haitaka_cli_build_args(features),
        "build haitaka_cli for self-play selection",
    )?;
    haitaka_cli_executable_from_cargo_messages(&output)
}

fn haitaka_cli_executable_from_cargo_messages(output: &[u8]) -> Result<PathBuf> {
    let output = std::str::from_utf8(output)
        .map_err(|err| format!("cargo build emitted non-UTF-8 JSON output: {err}"))?;
    let mut executable = None;
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let message: serde_json::Value = serde_json::from_str(line)
            .map_err(|err| format!("failed to parse cargo JSON message {line:?}: {err}"))?;
        if message.get("reason").and_then(|value| value.as_str()) != Some("compiler-artifact") {
            continue;
        }
        let Some(target) = message.get("target") else {
            continue;
        };
        if target.get("name").and_then(|value| value.as_str()) != Some("haitaka_cli") {
            continue;
        }
        if let Some(path) = message.get("executable").and_then(|value| value.as_str()) {
            executable = Some(PathBuf::from(path));
        }
    }
    executable.ok_or_else(|| {
        "cargo build did not report the haitaka_cli executable path; \
         cannot choose a self-play binary safely"
            .to_string()
    })
}

fn os_args<'a>(args: impl IntoIterator<Item = &'a str>) -> Vec<OsString> {
    args.into_iter().map(OsString::from).collect()
}

fn run_command(program: &str, args: Vec<OsString>, action: &str) -> Result<()> {
    let mut command = Command::new(program);
    command.args(args);
    run_child(command, action)
}

fn run_child(mut command: Command, action: &str) -> Result<()> {
    println!("==> {action}");
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .spawn()
        .map_err(|err| format!("failed to run {program}: {err}"))?;
    let _sigint_guard = ParentSigintGuard::ignore_while_waiting()?;
    let status = child
        .wait()
        .map_err(|err| format!("failed to wait for {program}: {err}"))?;
    if !status.success() {
        return Err(format!("{program} failed with status {status}"));
    }
    Ok(())
}

fn run_command_capture(program: &str, args: Vec<OsString>, action: &str) -> Result<Vec<u8>> {
    println!("==> {action}");
    let child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("failed to run {program}: {err}"))?;
    let _sigint_guard = ParentSigintGuard::ignore_while_waiting()?;
    let output = child
        .wait_with_output()
        .map_err(|err| format!("failed to wait for {program}: {err}"))?;
    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !stdout.is_empty() {
            print!("{stdout}");
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.is_empty() {
            eprint!("{stderr}");
        }
        return Err(format!("{program} failed with status {}", output.status));
    }
    Ok(output.stdout)
}

struct ParentSigintGuard {
    #[cfg(unix)]
    previous_handler: libc::sighandler_t,
}

impl ParentSigintGuard {
    fn ignore_while_waiting() -> Result<Self> {
        ignore_parent_sigint()
    }
}

#[cfg(unix)]
fn ignore_parent_sigint() -> Result<ParentSigintGuard> {
    let previous_handler = unsafe {
        let previous = libc::signal(libc::SIGINT, libc::SIG_IGN);
        if previous == libc::SIG_ERR {
            return Err("failed to install parent SIGINT ignore handler".to_string());
        }
        previous
    };
    Ok(ParentSigintGuard { previous_handler })
}

#[cfg(not(unix))]
fn ignore_parent_sigint() -> Result<ParentSigintGuard> {
    Ok(ParentSigintGuard {})
}

#[cfg(unix)]
impl Drop for ParentSigintGuard {
    fn drop(&mut self) {
        unsafe {
            libc::signal(libc::SIGINT, self.previous_handler);
        }
    }
}

#[cfg(not(unix))]
impl Drop for ParentSigintGuard {
    fn drop(&mut self) {}
}

fn print_usage() {
    eprintln!("Usage: cargo xtask package [options]");
    eprintln!("       cargo generate <config.toml> [generate-data options]");
    eprintln!("       cargo train <config.toml> [train-select options]");
    eprintln!("       cargo rank-existing <config.toml> --output <path> [ranking options]");
    eprintln!("       cargo merge <config.toml> --input <output-dir> [--input <output-dir> ...]");
    eprintln!("       cargo verify <config.toml> [verify options]");
    eprintln!("       cargo bundle-pretrain <config.toml> [--output <bundle.tgz>]");
    eprintln!("       cargo pack");
    eprintln!("       cargo pack-annan");
    eprintln!("       cargo run -p xtask -- package [options]");
}

fn print_generate_data_usage() {
    eprintln!("Usage: cargo generate <config.toml> [generate-data options]");
    eprintln!("Options:");
    eprintln!("  Reads [rules].ruleset from the TOML config, runs haitaka_learn with");
    eprintln!("  --release, and adds the matching --features flag when required.");
    eprintln!("  --shard <N/M> runs lane N of M using 1-indexed lane numbers.");
    eprintln!("  --shard <N-P/M> runs an inclusive lane range, e.g. --shard 3-5/8.");
    eprintln!("  Additional options are passed to haitaka_learn generate-data.");
}

fn print_train_usage() {
    eprintln!("Usage: cargo train <config.toml> [train-select options]");
    eprintln!("Options:");
    eprintln!("  Reads [rules].ruleset from the TOML config, builds haitaka_cli with");
    eprintln!("  matching --features when required, then runs haitaka_learn train-select.");
    eprintln!("  Useful options: --no-resume, --ranking-budget <N>, --storage-saver.");
}

fn print_rank_existing_usage() {
    eprintln!("Usage: cargo rank-existing <config.toml> --output <path> [--ranking-budget <N>]");
    eprintln!("  Builds the matching self-play binary, imports complete legacy pairs,");
    eprintln!("  and resumes fixed-anchor ranking without overwriting the old NNUE.");
}

fn print_merge_data_usage() {
    eprintln!("Usage: cargo merge <config.toml> --input <output-dir> [--input <output-dir> ...]");
    eprintln!("Options:");
    eprintln!("  Reads [rules].ruleset from the TOML config, runs haitaka_learn merge-data");
    eprintln!("  with --release, and adds the matching --features flag when required.");
    eprintln!("  Additional options are passed to haitaka_learn merge-data.");
}

fn print_verify_usage() {
    eprintln!("Usage: cargo verify <config.toml> [verify options]");
    eprintln!("Options:");
    eprintln!("  Reads [rules].ruleset from the TOML config, runs haitaka_learn verify");
    eprintln!("  with --release, and adds the matching --features flag when required.");
    eprintln!("  Additional options are passed to haitaka_learn verify.");
}

fn print_bundle_pretrain_usage() {
    eprintln!("Usage: cargo bundle-pretrain <config.toml> [--output <bundle.tgz>]");
    eprintln!("Options:");
    eprintln!("  Copies the config, configured output_dir/datasets, and optional");
    eprintln!("  paths.bootstrap_nnue into a .tgz for transfer to a training host.");
    eprintln!("  The bundled config is rewritten to use archive-local output/bootstrap paths.");
    eprintln!("  Default output: target/pretrain-bundles/<config-stem>.tgz.");
}

fn print_package_usage() {
    eprintln!("Usage: cargo xtask package [options]");
    eprintln!("       cargo run -p xtask -- package [options]");
    eprintln!("Options:");
    eprintln!("  --ruleset <name>          Package ruleset, default standard");
    eprintln!("  --rule-id <id>            Shogitter rule id, default 0 or 26 for annan");
    eprintln!("  --output <path>           Output .tgz path");
    eprintln!("  --wasm-dir <path>         wasm-pack output directory, default haitaka_wasm/pkg");
    eprintln!("  --nnue <path>             Optional NNUE file to include");
    eprintln!("  --features <features>     Cargo features for wasm and package builds");
    eprintln!("  --skip-wasm-build         Reuse existing wasm-pack output");
    eprintln!("  --allow-missing-wasm      Metadata-only package, not Shogitter-loadable");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_feature_inference_only_uses_real_variant_features() {
        assert_eq!(inferred_package_feature("standard"), None);
        assert_eq!(inferred_package_feature("handicap"), None);
        assert_eq!(inferred_package_feature("custom"), None);
        assert_eq!(inferred_package_feature("annan"), Some("annan"));
        assert_eq!(inferred_package_feature("tenkyo"), Some("tenkyo"));
        assert_eq!(
            inferred_package_feature("tenjiku-mate"),
            Some("tenjiku-mate")
        );
        assert_eq!(default_rule_id("tenjiku-mate"), 176);
        assert_eq!(default_rule_id("tenjiku"), 56);
        assert_eq!(default_rule_id("queen-king"), 147);
        assert_eq!(default_rule_id("narazu"), 111);
        assert_eq!(inferred_package_feature("anki"), Some("anki"));
    }

    #[test]
    fn composite_package_inference_excludes_non_feature_bases() {
        for (profile, expected) in [
            ("standard", None),
            ("handicap", None),
            ("queen-king", Some("queen-king")),
            ("narazu", Some("narazu")),
            ("standard+oute", Some("oute")),
            ("standard+tesushogi", Some("tesushogi")),
            ("standard+tesushogi+share", Some("tesushogi,share")),
            ("handicap+oute", Some("oute")),
            ("annan+oute", Some("annan,oute")),
            ("standard+sanmaime+igyoku", Some("sanmaime,igyoku")),
        ] {
            let features = inferred_package_features(profile);
            assert_eq!(features.as_deref(), expected, "profile {profile}");
            assert_eq!(
                canonical_package_profile(profile, features.as_deref()).unwrap(),
                profile
            );
            let wasm_args = args_as_strings(&wasm_pack_args(features.as_deref()));
            let package_args = args_as_strings(&haitaka_cli_package_args(
                profile,
                123,
                &PathBuf::from("target/composite.tgz"),
                &PathBuf::from("haitaka_wasm/pkg"),
                None,
                features.as_deref(),
                true,
            ));
            for args in [wasm_args, package_args] {
                if let Some(expected) = expected {
                    assert!(has_adjacent_args(&args, "--features", expected));
                } else {
                    assert!(!args.iter().any(|arg| arg == "--features"));
                }
            }
        }
    }

    #[test]
    fn tennouzan_workflows_forward_features_and_rule_172() {
        let features = learn_features_from_toml(
            r#"[rules]
ruleset = "standard"
win_conditions = ["tennouzan"]
rule_id = 172
"#,
        )
        .unwrap();
        assert_eq!(features.as_deref(), Some("tennouzan"));
        let profile = canonical_package_profile("standard", features.as_deref()).unwrap();
        assert_eq!(profile, "standard+tennouzan");
        assert_eq!(inferred_package_features(&profile), features);
        let args = args_as_strings(&haitaka_cli_package_args(
            &profile,
            172,
            &PathBuf::from("target/tennouzan.tgz"),
            &PathBuf::from("haitaka_wasm/pkg"),
            None,
            features.as_deref(),
            true,
        ));
        assert!(has_adjacent_args(&args, "--features", "tennouzan"));
        assert!(has_adjacent_args(&args, "--ruleset", "standard+tennouzan"));
        assert!(has_adjacent_args(&args, "--rule-id", "172"));
        assert!(has_adjacent_args(
            &args_as_strings(&wasm_pack_args(features.as_deref())),
            "--features",
            "tennouzan"
        ));
    }

    #[test]
    fn package_profile_is_derived_from_all_feature_axes() {
        assert_eq!(
            canonical_package_profile("standard", Some("sanmaime,annan,igyoku,oute")).unwrap(),
            "annan+oute+sanmaime+igyoku"
        );
    }

    #[test]
    fn handicap_package_args_do_not_pass_cargo_features() {
        let args = haitaka_cli_package_args(
            "handicap",
            6,
            &PathBuf::from("target/haitaka-variants-handicap.tgz"),
            &PathBuf::from("haitaka_wasm/pkg"),
            None,
            inferred_package_feature("handicap"),
            true,
        );

        assert!(!args.iter().any(|arg| arg == "--features"));
    }

    #[test]
    fn generate_data_infers_variant_feature_from_config_ruleset() {
        let ruleset = ruleset_from_toml("[rules]\nruleset = \"anhoku\"\n").unwrap();
        let args = haitaka_learn_generate_data_args(
            &PathBuf::from("haitaka_learn.anhoku-v0.5.1.toml"),
            required_learn_feature_for_ruleset(&ruleset).unwrap(),
            &normalize_generate_data_args(vec![
                OsString::from("--jobs"),
                OsString::from("0"),
                OsString::from("--shard"),
                OsString::from("1/4"),
            ])
            .unwrap(),
        );
        let args = args_as_strings(&args);

        assert!(args.iter().any(|arg| arg == "--release"));
        assert!(has_adjacent_args(&args, "--features", "anhoku"));
        assert!(has_adjacent_args(
            &args,
            "--config",
            "haitaka_learn.anhoku-v0.5.1.toml"
        ));
        assert!(has_adjacent_args(&args, "--jobs", "0"));
        assert!(has_adjacent_args(&args, "--shard-index", "0"));
        assert!(has_adjacent_args(&args, "--shard-index-end", "0"));
        assert!(has_adjacent_args(&args, "--shard-count", "4"));
    }

    #[test]
    fn learn_features_include_all_configured_rule_axes_in_stable_order() {
        let features = learn_features_from_toml(
            r#"
[rules]
ruleset = "annan"
win_conditions = ["oute", "sanmaime"]
movement_constraint = "igyoku"
rule_id = 123
"#,
        )
        .unwrap();
        assert_eq!(features.as_deref(), Some("annan,oute,sanmaime,igyoku"));
    }

    #[test]
    fn learn_features_include_history_and_loss_conditions() {
        let features = learn_features_from_toml(
            r#"
[rules]
ruleset = "standard"
win_conditions = ["shihonkangen", "ningenshogi"]
rule_id = 124
"#,
        )
        .unwrap();
        assert_eq!(features.as_deref(), Some("shihonkangen,ningenshogi"));
    }

    #[test]
    fn generate_data_omits_features_for_standard_config() {
        let ruleset = ruleset_from_toml("[rules]\nruleset = \"standard\"\n").unwrap();
        let args = haitaka_learn_generate_data_args(
            &PathBuf::from("haitaka_learn.toml"),
            required_learn_feature_for_ruleset(&ruleset).unwrap(),
            &[],
        );

        assert!(!args.iter().any(|arg| arg == "--features"));
    }

    #[test]
    fn train_select_infers_variant_feature_and_forwards_options() {
        let ruleset = ruleset_from_toml("[rules]\nruleset = \"annan\"\n").unwrap();
        let args = haitaka_learn_train_select_args(
            &PathBuf::from("haitaka_learn.annan.toml"),
            required_learn_feature_for_ruleset(&ruleset).unwrap(),
            Path::new("/tmp/custom-target/release/haitaka_cli"),
            &[
                OsString::from("--selection-max-games"),
                OsString::from("128"),
                OsString::from("--storage-saver"),
            ],
        );
        let args = args_as_strings(&args);

        assert!(has_adjacent_args(&args, "--features", "annan"));
        assert!(args.iter().any(|arg| arg == "train-select"));
        assert!(has_adjacent_args(
            &args,
            "--config",
            "haitaka_learn.annan.toml"
        ));
        assert!(has_adjacent_args(
            &args,
            "--self-play-bin",
            "/tmp/custom-target/release/haitaka_cli"
        ));
        assert!(has_adjacent_args(&args, "--selection-max-games", "128"));
        assert!(args.iter().any(|arg| arg == "--storage-saver"));
    }

    #[test]
    fn train_select_omits_features_for_standard_config() {
        let ruleset = ruleset_from_toml("[rules]\nruleset = \"standard\"\n").unwrap();
        let args = haitaka_learn_train_select_args(
            &PathBuf::from("haitaka_learn.toml"),
            required_learn_feature_for_ruleset(&ruleset).unwrap(),
            Path::new("target/release/haitaka_cli"),
            &[],
        );

        assert!(!args.iter().any(|arg| arg == "--features"));
    }

    #[test]
    fn rank_existing_forwards_output_and_budget() {
        let args = haitaka_learn_rank_existing_args(
            &PathBuf::from("haitaka_learn.anhoku.toml"),
            Some("anhoku"),
            Path::new("target/release/haitaka_cli"),
            &[
                OsString::from("--ranking-budget"),
                OsString::from("8192"),
                OsString::from("--output"),
                OsString::from("out/model.reselected.nnue"),
            ],
        );
        let args = args_as_strings(&args);

        assert!(args.iter().any(|arg| arg == "rank-existing"));
        assert!(has_adjacent_args(&args, "--features", "anhoku"));
        assert!(has_adjacent_args(&args, "--ranking-budget", "8192"));
        assert!(has_adjacent_args(
            &args,
            "--output",
            "out/model.reselected.nnue"
        ));
    }

    #[test]
    fn merge_data_preserves_composite_features_and_forwards_inputs() {
        let features = learn_features_from_toml(
            r#"[rules]
ruleset = "taimen"
win_conditions = ["shihonkangen"]
movement_constraint = "hitomasuou"
"#,
        )
        .unwrap();
        let args = haitaka_learn_merge_data_args(
            &PathBuf::from("haitaka_learn.taimen.toml"),
            features.as_deref(),
            &[
                OsString::from("--input"),
                OsString::from("out/machine-a"),
                OsString::from("--input"),
                OsString::from("out/machine-b"),
            ],
        );
        let args = args_as_strings(&args);

        assert!(args.iter().any(|arg| arg == "--release"));
        assert!(has_adjacent_args(
            &args,
            "--features",
            "taimen,shihonkangen,hitomasuou"
        ));
        assert!(args.iter().any(|arg| arg == "merge-data"));
        assert!(has_adjacent_args(
            &args,
            "--config",
            "haitaka_learn.taimen.toml"
        ));
        assert!(has_adjacent_args(&args, "--input", "out/machine-a"));
        assert!(has_adjacent_args(&args, "--input", "out/machine-b"));
    }

    #[test]
    fn verify_preserves_composite_features() {
        let features = learn_features_from_toml(
            r#"[rules]
ruleset = "nekoneko"
win_conditions = ["ningenshogi"]
movement_constraint = "igyoku"
"#,
        )
        .unwrap();
        let args = haitaka_learn_verify_args(
            &PathBuf::from("haitaka_learn.nekoneko.toml"),
            features.as_deref(),
            &[],
        );
        let args = args_as_strings(&args);

        assert!(args.iter().any(|arg| arg == "--release"));
        assert!(has_adjacent_args(
            &args,
            "--features",
            "nekoneko,ningenshogi,igyoku"
        ));
        assert!(args.iter().any(|arg| arg == "verify"));
        assert!(has_adjacent_args(
            &args,
            "--config",
            "haitaka_learn.nekoneko.toml"
        ));
    }

    #[test]
    fn bundle_config_rewrites_output_and_bootstrap_paths() {
        let config = r#"
[rules]
ruleset = "standard"

[paths]
output_dir = "out/local-run"
bootstrap_nnue = "../seed.nnue"
"#;

        let bundled = bundled_config_text(
            config,
            Path::new("out/local-run"),
            Some(Path::new("bootstrap/seed.nnue")),
        )
        .unwrap();

        let value = bundled.parse::<toml::Value>().unwrap();
        assert_eq!(
            toml_path_string(&value, &["paths", "output_dir"]).unwrap(),
            "out/local-run"
        );
        assert_eq!(
            toml_path_string(&value, &["paths", "bootstrap_nnue"]).unwrap(),
            "bootstrap/seed.nnue"
        );
    }

    #[test]
    fn bundle_archive_paths_reject_parent_components() {
        assert_eq!(
            safe_archive_path(Path::new("out/local-run")).unwrap(),
            PathBuf::from("out/local-run")
        );
        assert_eq!(safe_archive_path(Path::new("../out")), None);
        assert_eq!(safe_archive_path(Path::new("/tmp/out")), None);
    }

    #[test]
    fn train_select_uses_haitaka_cli_executable_from_cargo_json() {
        let output = br#"{"reason":"compiler-artifact","package_id":"path+file:///repo#dependency@0.1.0","target":{"name":"dependency","kind":["bin"]},"executable":"/tmp/target/release/dependency"}
{"reason":"compiler-artifact","package_id":"path+file:///repo#haitaka_cli@0.1.0","target":{"name":"haitaka_cli","kind":["bin"]},"executable":"/tmp/custom-target/aarch64-apple-darwin/release/haitaka_cli"}
{"reason":"build-finished","success":true}
"#;

        assert_eq!(
            haitaka_cli_executable_from_cargo_messages(output).unwrap(),
            PathBuf::from("/tmp/custom-target/aarch64-apple-darwin/release/haitaka_cli")
        );
    }

    #[test]
    fn shard_shorthand_is_one_indexed() {
        let args = normalize_generate_data_args(vec![
            OsString::from("--shard=4/4"),
            OsString::from("--ignore-identity-mismatch"),
        ])
        .unwrap();
        let args = args_as_strings(&args);

        assert!(has_adjacent_args(&args, "--shard-index", "3"));
        assert!(has_adjacent_args(&args, "--shard-index-end", "3"));
        assert!(has_adjacent_args(&args, "--shard-count", "4"));
        assert!(args.iter().any(|arg| arg == "--ignore-identity-mismatch"));
    }

    #[test]
    fn shard_shorthand_accepts_inclusive_ranges() {
        let args = normalize_generate_data_args(vec![OsString::from("--shard=3-5/8")]).unwrap();
        let args = args_as_strings(&args);

        assert!(has_adjacent_args(&args, "--shard-index", "2"));
        assert!(has_adjacent_args(&args, "--shard-index-end", "4"));
        assert!(has_adjacent_args(&args, "--shard-count", "8"));
    }

    #[test]
    fn shard_shorthand_rejects_out_of_range_values() {
        assert!(parse_shard_spec("0/4").is_err());
        assert!(parse_shard_spec("5/4").is_err());
        assert!(parse_shard_spec("1/0").is_err());
        assert!(parse_shard_spec("1:4").is_err());
        assert!(parse_shard_spec("5-3/8").is_err());
        assert!(parse_shard_spec("3-9/8").is_err());
    }

    #[test]
    fn shard_shorthand_rejects_explicit_shard_flags() {
        let result = normalize_generate_data_args(vec![
            OsString::from("--shard"),
            OsString::from("1/4"),
            OsString::from("--shard-index-end"),
            OsString::from("0"),
        ]);

        assert!(result.is_err());
    }

    fn args_as_strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn has_adjacent_args(args: &[String], first: &str, second: &str) -> bool {
        args.windows(2)
            .any(|window| window[0] == first && window[1] == second)
    }
}

fn hand_rule_id(profile: &str) -> Option<u32> {
    match profile {
        "standard+nakamaware" => Some(24),
        "standard+fushiyo" => Some(54),
        "standard+share" => Some(57),
        "standard+zoshoku" => Some(93),
        "standard+babanuki" => Some(143),
        "standard+tensuu" => Some(146),
        "standard+suika" => Some(155),
        _ => None,
    }
}

#[cfg(test)]
mod hand_rule_tests {
    use super::*;
    #[test]
    fn hand_rules_forward_and_validate_profiles() {
        let raw = "[rules]\nruleset='annan'\nwin_conditions=['tensuu']\ncapture_rules=['nakamaware']\nhand_rule='share'\nrule_id=65001";
        let features = learn_features_from_toml(raw).unwrap();
        assert_eq!(features.as_deref(), Some("annan,tensuu,nakamaware,share"));
        assert_eq!(
            canonical_package_profile("annan", features.as_deref()).unwrap(),
            "annan+tensuu+nakamaware+share"
        );
        assert!(canonical_package_profile("standard", Some("share,suika")).is_err());
        assert!(
            learn_features_from_toml("[rules]\nruleset='standard'\nhand_rule='zoshoku'")
                .unwrap_err()
                .contains("zoshoku")
        );
        for (rule, id) in [
            ("nakamaware", 24),
            ("fushiyo", 54),
            ("share", 57),
            ("zoshoku", 93),
            ("babanuki", 143),
            ("tensuu", 146),
            ("suika", 155),
        ] {
            let profile = format!("standard+{rule}");
            assert_eq!(hand_rule_id(&profile), Some(id));
            let features = inferred_package_features(&profile).unwrap();
            assert_eq!(
                canonical_package_profile(&profile, Some(&features)).unwrap(),
                profile
            );
        }
    }
}
