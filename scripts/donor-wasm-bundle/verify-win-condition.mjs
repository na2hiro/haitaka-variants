import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const [bundleDir, standaloneDir, shogitter, isa = "both"] =
  process.argv.slice(2);
assert(
  bundleDir &&
    standaloneDir &&
    shogitter &&
    ["both", "simd", "scalar"].includes(isa),
  "Usage: verify-win-condition.mjs <bundle-dir> <standalone-dir> <shogitter-checkout> [scalar|simd|both]"
);
const readJson = (path) => JSON.parse(readFileSync(path, "utf8"));
const rules = readJson(new URL("win-condition-rules.json", import.meta.url));
const engineConfig = readJson(
  resolve(shogitter, "packages/ai/src/haitakaEngineConfig.json")
);
for (const rule of rules) {
  const config = engineConfig.find(({ name }) => name === rule.name);
  assert.deepEqual(config?.ruleIds, [rule.id], rule.name);
  assert.deepEqual(config.wasmFeatures, rule.features, rule.name);
  assert.equal(config.supportsSfnn, rule.supportsSfnn, rule.name);
}
const ruleFixtures = {
  oute: "4k4/9/9/9/9/9/4R4/9/4K4 w - 1",
  sanmaime: "4k4/9/9/9/9/9/9/9/4K4 w RBG 1",
  inochinotokin: "4k4/9/9/9/9/9/4+P4/9/4K4 w - 1",
  shihonkangen: "4k4/9/9/Rp7/9/9/9/9/4K4 b RBGS 1 moves 9d8d",
  ningenshogi: "3pkp3/R8/p8/5K3/9/9/9/9/9 b - 1 moves 4d4c 9c9d 9b5b",
  tennouzan: "4k4/9/9/9/9/4K4/8P/9/9 b - 1 moves 5f5e",
};
const positions = [
  "lnsgkgsnl/1r5b1/ppppppppp/9/9/9/PPPPPPPPP/1B5R1/LNSGKGSNL b - 1",
  "lnsgkgsnl/1r5b1/pppppp1pp/6p2/9/2P6/PP1PPPPPP/1B5R1/LNSGKGSNL b - 3",
];
const moveCycle = ["5i5h", "5a5b", "5h5i", "5b5a"];

function modelDescriptor(rule, filename) {
  return readJson(
    resolve(shogitter, "app/bot/vendors/haitaka", rule, filename)
  );
}

function modelBytes({ url, bytes, sha256 }) {
  const data = readFileSync(resolve(shogitter, "public", url.slice(1)));
  assert.equal(data.length, bytes, url);
  assert.equal(createHash("sha256").update(data).digest("hex"), sha256, url);
  return data;
}

async function loadModule(directory, filename) {
  const js = resolve(directory, `${filename}.js`);
  const wasm = readFileSync(resolve(directory, `${filename}_bg.wasm`));
  const engine = await import(pathToFileURL(js));
  await engine.default({ module_or_path: wasm });
  const gzipBytes = [wasm, readFileSync(js)].reduce(
    (total, bytes) => total + gzipSync(bytes, { level: 6 }).length,
    0
  );
  return { engine, gzipBytes };
}

function take(result, fields) {
  try {
    return Object.fromEntries(fields.map((field) => [field, result[field]]));
  } finally {
    result.free?.();
  }
}

function search(engine, sfen, depth) {
  return take(engine.search(sfen, depth), ["bestMove", "states"]);
}

function verifyEvaluators(rule, single, bundled) {
  for (const engine of [single, bundled]) {
    assert.throws(
      () => engine.evaluate_nnue(positions[0]),
      /NNUE is not loaded/
    );
  }
  if (rule.supportsSfnn) {
    for (const filename of ["model.json", "mini-model.json"]) {
      const { arch, nn, progress } = modelDescriptor("standard", filename);
      const weights = modelBytes(nn);
      const progressBytes = modelBytes(progress);
      for (const engine of [single, bundled]) {
        assert.equal(engine.load_sfnn(weights, progressBytes, arch), arch);
      }
      assert.deepEqual(
        search(bundled, positions[1], 3),
        search(single, positions[1], 3)
      );
    }
  } else {
    assert.throws(
      () => bundled.load_sfnn(new Uint8Array(), new Uint8Array(), ""),
      /not supported/
    );
  }
  if (!rule.features) return;
  const descriptor = modelDescriptor(rule.name, "variant-model.json");
  const weights = modelBytes(descriptor);
  for (const engine of [single, bundled]) {
    assert.equal(engine.load_nnue(weights), descriptor.description);
  }
  for (const sfen of positions) {
    assert.equal(bundled.evaluate_nnue(sfen), single.evaluate_nnue(sfen));
  }
}

function verifyUsi(rule, standalone, createBundled) {
  const single = new standalone.UsiEngine();
  const bundled = createBundled();
  const sessions = [single, bundled];
  try {
    for (const engine of sessions)
      assert.deepEqual(engine.send("position startpos"), []);
    const [baseline, actual] = sessions.map((engine) =>
      engine.send("go depth 2").at(-1)
    );
    assert.match(baseline, /^bestmove (?!resign)/);
    assert.equal(actual, baseline);

    for (const limit of rule.name === "tesushogi"
      ? [49, 99, 149]
      : [undefined]) {
      let fixture = ruleFixtures[rule.name];
      if (limit) {
        const moves = Array.from({ length: limit }, (_, i) => moveCycle[i % 4]);
        fixture = `${positions[0]} moves ${moves.join(" ")}`;
        for (const engine of sessions) {
          assert.deepEqual(
            engine.send(`setoption name MoveLimit value ${limit}`),
            []
          );
        }
      }
      for (const engine of sessions)
        assert.deepEqual(engine.send(`position sfen ${fixture}`), []);
      const [expected, terminal] = sessions.map((engine) =>
        engine.send("go depth 1")
      );
      assert.match(expected[0], /^info string gameover no-legal-move/);
      assert.equal(expected.at(-1), "bestmove resign");
      assert.deepEqual(terminal, expected);
    }
  } finally {
    for (const engine of sessions) engine.free();
  }
}

function benchmark(single, bundled) {
  const depth = 4;
  let states = 0;
  for (const sfen of positions) {
    const expected = search(single, sfen, depth);
    assert(expected.bestMove && expected.states > 0);
    assert.deepEqual(search(bundled, sfen, depth), expected);
    states += expected.states;
  }
  const engines = [single, bundled];
  const times = [[], []];
  function time(index) {
    const start = performance.now();
    for (const sfen of positions) search(engines[index], sfen, depth);
    return performance.now() - start;
  }
  for (let i = 0; i < 3; i++) for (const index of [0, 1]) time(index);
  for (let i = 0; i < 11; i++) {
    for (const index of i % 2 === 0 ? [0, 1] : [1, 0])
      times[index].push(time(index));
  }
  const [standaloneMs, bundleMs] = times.map(
    (samples) => samples.sort((a, b) => a - b)[5]
  );
  return {
    statesPerSample: states,
    standaloneMs,
    bundleMs,
    npsRatio: standaloneMs / bundleMs,
  };
}

const results = {};
for (const instructionSet of isa === "both" ? ["scalar", "simd"] : [isa]) {
  const bundle = await loadModule(
    resolve(bundleDir, instructionSet, "bundle"),
    "donor_bundle"
  );
  assert.throws(
    () => new bundle.engine.DonorEngine(26),
    /unsupported donor rule ID/
  );
  const checks = [];
  for (const rule of rules) {
    const single = await loadModule(
      resolve(standaloneDir, instructionSet, rule.name),
      "haitaka_wasm"
    );
    const createBundled = () => new bundle.engine.DonorEngine(rule.id);
    const bundled = createBundled();
    try {
      verifyUsi(rule, single.engine, createBundled);
      for (const sfen of positions) {
        const fields = ["nodes"];
        assert.deepEqual(
          take(bundled.perft(sfen, 2), fields),
          take(single.engine.perft(sfen, 2), fields)
        );
      }
      verifyEvaluators(rule, single.engine, bundled);
      const iterationFields = ["bestMove", "completedDepth", "states"];
      assert.deepEqual(
        take(
          bundled.search_iterative_deepening(positions[1], 3, 0),
          iterationFields
        ),
        take(
          single.engine.search_iterative_deepening(positions[1], 3, 0),
          iterationFields
        )
      );
      checks.push({
        rule: rule.name,
        standaloneGzipBytes: single.gzipBytes,
        ...benchmark(single.engine, bundled),
      });
      console.error(`${instructionSet}/${rule.name} verified`);
    } finally {
      bundled.free();
    }
  }
  results[instructionSet] = { bundleGzipBytes: bundle.gzipBytes, checks };
}
console.log(JSON.stringify(results, null, 2));
