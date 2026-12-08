#!/usr/bin/env python3
"""Build statically linked rule bundles and optional single-rule controls."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
DONOR_RULES = [
    {
        **rule,
        "features": ["nnue-l1-256"],
        "supportsSfnn": rule["name"] == "tenjiku-mate",
    }
    for rule in json.loads((HERE / "rules.json").read_text())
]
SMALL_BOARD_GROUPS = {
    "small-5x5": [("minishogi", 51), ("minishogi-kingin", 110)],
    "small-5x6": [("gorogoro", 96), ("gorogoro-plus", 97)],
}
PROFILES = {
    "donor": DONOR_RULES,
    "win-condition": json.loads((HERE / "win-condition-rules.json").read_text()),
    **{
        group: [
            {"name": name, "id": rule_id, "features": ["nnue-l1-128"], "compact": True}
            for name, rule_id in rules
        ]
        for group, rules in SMALL_BOARD_GROUPS.items()
    },
}
TARGET = "wasm32-unknown-unknown"
BINDGEN = "0.2.118"


def replace_in(path, old, new, count=1):
    source = path.read_text()
    if source.count(old) != count:
        raise ValueError(f"expected {count} occurrences of {old!r} in {path}")
    path.write_text(source.replace(old, new))


def stage_source(work, revision, rules):
    source = work / "snapshot"
    source.mkdir()
    archive = subprocess.check_output(
        ["git", "archive", revision, "haitaka", "haitaka_types", "haitaka_wasm", "Cargo.toml"],
        cwd=REPO,
    )
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(source, filter="data")

    shared = work / "tables"
    shared.mkdir()
    shutil.copyfile(source / "haitaka/build.rs", shared / "build.rs")
    for name in ("ROOK_MOVES", "BISHOP_MOVES"):
        replace_in(
            shared / "build.rs",
            f"const {name}: &[u128; {{}}] = &[",
            f"pub static {name}: [u128; {{}}] = [",
        )
    (shared / "Cargo.toml").write_text(
        '[package]\nname = "donor-tables"\nversion = "0.1.0"\nedition = "2024"\n'
        '\n[lib]\npath = "lib.rs"\n'
        '\n[features]\nqugiy = []\ncompact-board = []\n'
        '\n[build-dependencies]\nhaitaka-types = { path = "../snapshot/haitaka_types" }\n'
    )
    (shared / "lib.rs").write_text(
        'include!(concat!(env!("OUT_DIR"), "/sliding_moves_table.rs"));\n'
    )

    all_rules = [rule for profile in PROFILES.values() for rule in profile]
    for entry in all_rules:
        rule = entry["name"]
        variant = work / rule
        for crate in ("haitaka_types", "haitaka", "haitaka_wasm"):
            shutil.copytree(source / crate, variant / crate)
        types = variant / "haitaka_types/Cargo.toml"
        core = variant / "haitaka/Cargo.toml"
        wasm = variant / "haitaka_wasm/Cargo.toml"
        replace_in(types, 'name = "haitaka-types"', f'name = "{rule}-types"')
        compact = entry.get("compact", False)
        core_package = f'name = "{rule}-core"'
        if not compact:
            core_package += "\nbuild = false"
        replace_in(core, 'name = "haitaka"', core_package)
        replace_in(
            core,
            'path = "../haitaka_types"',
            f'package = "{rule}-types", path = "../haitaka_types"',
            count=2,
        )
        # Compact boards already use geometry-specific precomputed rays.
        if not compact:
            replace_in(
                core,
                "[dependencies]\n",
                '[dependencies]\ndonor-tables = { path = "../../tables" }\n',
            )
            replace_in(
                variant / "haitaka/src/slider_moves.rs",
                'include!(concat!(env!("OUT_DIR"), "/sliding_moves_table.rs"));',
                "use donor_tables::{BISHOP_MOVES, ROOK_MOVES};",
            )
        replace_in(wasm, 'name = "haitaka_wasm"', f'name = "{rule}-engine"')
        replace_in(wasm, '["cdylib", "rlib"]', '["rlib"]')
        replace_in(wasm, 'path = "../haitaka"', f'package = "{rule}-core", path = "../haitaka"')
        lib = variant / "haitaka_wasm/src/lib.rs"
        code, removed = re.subn(
            r'^ *#\[(?:cfg_attr\(not\(feature = "extended-json"\), *)?wasm_bindgen[^\n]*\]\n',
            "",
            lib.read_text(),
            flags=re.MULTILINE,
        )
        if not removed:
            raise ValueError(f"no Wasm exports found in {lib}")
        lib.write_text(code + "\n" + (HERE / "rule_runtime.rs").read_text())

    release = (source / "Cargo.toml").read_text().split("[profile.release]", 1)[1]
    features = 'sfnn-loader = []\n'
    for entry in all_rules:
        name = entry["name"]
        enabled = [f'dep:{name.replace("-", "_")}']
        if entry.get("supportsSfnn"):
            enabled.append("sfnn-loader")
        features += f'{name} = {json.dumps(enabled)}\n'
    manifest = (
        '[package]\nname = "donor-bundle"\nversion = "0.1.0"\nedition = "2024"\n'
        '\n[workspace]\nresolver = "2"\n'
        '\n[lib]\npath = "lib.rs"\ncrate-type = ["cdylib"]\n'
        f'\n[features]\n{features}'
        f'\n[dependencies]\nwasm-bindgen = "={BINDGEN}"\njs-sys = "0.3.90"\n'
    )
    for entry in all_rules:
        rule = entry["name"]
        dep = rule.replace("-", "_")
        enabled = [rule, *entry.get("features", [])]
        manifest += (
            f'{dep} = {{ package = "{rule}-engine", path = "{rule}/haitaka_wasm", '
            f'features = {json.dumps(enabled)}, optional = true }}\n'
        )
    (work / "Cargo.toml").write_text(manifest + "\n[profile.release]" + release)
    sessions = []
    for entry in rules:
        name = entry["name"]
        module_name = name.replace("-", "_")
        enum_variant = name.title().replace("-", "")
        sfnn = json.dumps(entry.get("supportsSfnn", False))
        sessions.append(f'"{name}" {module_name} {enum_variant} {entry["id"]} {sfnn}')
    shutil.copyfile(HERE / "engine.rs", work / "lib.rs")
    (work / "sessions.rs").write_text(f"sessions!({', '.join(sessions)});\n")


def run_build(work, args, isa, name, features, target_dir):
    artifact = args.out / isa / name
    artifact.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    env["RUSTFLAGS"] = "-Ctarget-feature=" + ("+simd128" if isa == "simd" else "-simd128")
    env["CARGO_TARGET_DIR"] = str(target_dir)
    command = [
        "cargo", "build", "--locked", "--release", "--target", TARGET,
        "--jobs", str(args.jobs), "--features", features,
    ]
    if args.offline:
        command.append("--offline")
    print(f"Building {isa}/{name}", flush=True)
    started = time.monotonic()
    with (artifact / "build.log").open("w") as log:
        build = subprocess.run(command, cwd=work, env=env, stdout=log, stderr=log)
    if build.returncode:
        raise SystemExit(f"Build failed. See {artifact / 'build.log'}")
    subprocess.run(
        [
            args.bindgen, "--target", "web", "--out-dir", artifact,
            target_dir / TARGET / "release/donor_bundle.wasm",
        ],
        check=True,
    )
    return {"isa": isa, "artifact": name, "elapsedSeconds": time.monotonic() - started}


def build_isa(work, args, isa, rules):
    names = [entry["name"] for entry in rules]
    builds = []
    control = work / f"control-{isa}"
    if not args.bundle_only:
        for rule in names:
            builds.append(run_build(work, args, isa, rule, rule, control))
    builds.append(run_build(work, args, isa, "bundle", ",".join(names), work / f"bundle-{isa}"))
    return builds


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", default="HEAD")
    parser.add_argument("--profile", choices=PROFILES, default="donor")
    parser.add_argument("--bindgen", default="wasm-bindgen", help=f"path to wasm-bindgen {BINDGEN}")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--lockfile", type=Path, default=HERE / "dependencies.lock",
                        help="Cargo.lock for the generated bundle workspace")
    parser.add_argument("--isa", choices=["scalar", "simd", "both"], default="both")
    parser.add_argument("--bundle-only", action="store_true", help="skip the standalone controls")
    parser.add_argument("--parallel-isa", action="store_true", help="build scalar and SIMD concurrently")
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    args.out = (args.out or REPO / "target" / f"{args.profile}-wasm-release").resolve()
    rules = PROFILES[args.profile]
    manifest_rules = [{"name": rule["name"], "id": rule["id"]} for rule in rules]
    args.bindgen = shutil.which(args.bindgen) or args.bindgen
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    if subprocess.check_output([args.bindgen, "--version"], text=True).strip() != f"wasm-bindgen {BINDGEN}":
        parser.error(f"wasm-bindgen {BINDGEN} is required")
    revision = subprocess.check_output(
        ["git", "rev-parse", "--verify", args.revision + "^{commit}"], cwd=REPO, text=True
    ).strip()

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "builds.json").unlink(missing_ok=True)
    (args.out / "runtime.json").unlink(missing_ok=True)
    with tempfile.TemporaryDirectory(prefix="staging-", dir=args.out) as temp:
        work = Path(temp)
        stage_source(work, revision, rules)
        shutil.copyfile(args.lockfile, work / "Cargo.lock")
        shutil.copyfile(work / "Cargo.lock", args.out / "Cargo.lock")
        isas = ("scalar", "simd") if args.isa == "both" else (args.isa,)
        if args.parallel_isa:
            with ThreadPoolExecutor(max_workers=len(isas)) as pool:
                groups = list(pool.map(lambda isa: build_isa(work, args, isa, rules), isas))
        else:
            groups = [build_isa(work, args, isa, rules) for isa in isas]

    receipt = {
        "revision": revision,
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "wasmBindgen": BINDGEN,
        "cargoJobsPerIsa": args.jobs,
        "parallelIsa": args.parallel_isa,
        "rules": manifest_rules,
        "builds": [build for group in groups for build in group],
    }
    artifacts = {}
    for isa in isas:
        artifacts[isa] = {}
        for kind, filename in (("module", "donor_bundle.js"), ("wasm", "donor_bundle_bg.wasm")):
            relative = f"{isa}/bundle/{filename}"
            data = (args.out / relative).read_bytes()
            artifacts[isa][kind] = {
                "path": relative, "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
            }
    manifest = {
        "schema": 1, "revision": revision, "rules": manifest_rules, "artifacts": artifacts,
    }
    (args.out / "runtime.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (args.out / "builds.json").write_text(json.dumps(receipt, indent=2) + "\n")


if __name__ == "__main__":
    main()
