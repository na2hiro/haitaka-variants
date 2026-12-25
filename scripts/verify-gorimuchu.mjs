#!/usr/bin/env node
// Play Gorimuchu shogi in WASM, each side seeing only its views, and check that
// the native program answers every request alike. Then measure timed moves.
// Usage: node scripts/verify-gorimuchu.mjs <wasm-dir> <haitaka_cli> [move-model] [network]
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';

const [dir, cli, model, network] = process.argv.slice(2);
const engine = await import(pathToFileURL(resolve(dir, 'haitaka_wasm.js')));
engine.initSync({module: readFileSync(join(dir, 'haitaka_wasm_bg.wasm'))});
if (model) engine.load_move_model(readFileSync(model));
if (network) engine.load_nnue(readFileSync(network));

function play(limits, maxPlies) {
  let position = engine.start_position_json();
  const views = [0, 1].map(side => [JSON.parse(engine.view_json(position, side))]);
  const log = [];
  for (let ply = 0; ply < maxPlies; ply++) {
    const side = ply % 2;
    const request = JSON.stringify({side, views: views[side], seed: 7 + side, ...limits});
    const started = performance.now();
    const answer = JSON.parse(engine.search_views_json(request));
    log.push({side, request, answer, elapsed: performance.now() - started});
    const legal = new Set(JSON.parse(engine.legal_moves_json(position)).map(m => JSON.stringify(m)));
    const {move} = answer.ranking.find(({move}) => legal.has(JSON.stringify(move)));
    position = engine.apply_move_json(position, JSON.stringify(move));
    if (JSON.parse(engine.inspect_json(position)).outcome.kind !== 'ongoing') break;
    for (const own of [0, 1]) views[own].push(JSON.parse(engine.view_json(position, own)));
  }
  return log;
}

const fixed = play({nodeBudget: 20000}, 80);
const files = [...(model ? ['--policy', model] : []), ...(network ? ['--network', network] : [])];
for (const side of [0, 1]) {
  const mine = fixed.filter(entry => entry.side === side);
  const input = mine.map(entry => entry.request + '\n').join('');
  const output = execFileSync(cli, ['json', 'fog-search', ...files], {input, encoding: 'utf8', maxBuffer: 1 << 28});
  output.trim().split('\n').map(line => JSON.parse(line)).forEach((native, i) => {
    const wasm = mine[i].answer;
    for (const key of ['nodes', 'depth', 'samples', 'score']) assert.equal(wasm[key], native[key], key);
    assert.deepEqual(wasm.ranking[0].move, native.ranking[0].move);
  });
}
const timed = play({timeoutMs: 100}, 60);
const mean = f => timed.reduce((sum, entry) => sum + f(entry), 0) / timed.length;
console.log(JSON.stringify({
  compared: fixed.length,
  timedMoves: timed.length,
  nodesPerMove: Math.round(mean(e => e.answer.nodes)),
  meanMs: +mean(e => e.elapsed).toFixed(1),
  maxMs: +Math.max(...timed.map(e => e.elapsed)).toFixed(1),
  depth: +mean(e => e.answer.depth).toFixed(2),
}));
