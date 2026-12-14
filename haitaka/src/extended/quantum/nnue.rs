//! Learned evaluation for quantum shogi, and the self-play data it trains on.
//!
//! Features are king-free and per perspective (the board is rotated for
//! white, owners and worlds are relative to the perspective):
//!
//! * board kinds: one feature per possible kind of a board piece, by
//!   (owner, world, promoted, kind, square) — a piece with mask {Fu,Hi}
//!   activates two features;
//! * board uncertainty: (owner, world, popcount bucket, square);
//! * hand: per (holder, world, kind) the number of hand pieces that may be
//!   that kind, and separately the number that are determined to be it;
//! * king candidates: per world, the number of pieces that may be the king.
//!
//! The network is (FEATURES -> L1) x 2 perspectives, clipped ReLU, L2, L3, 1.
//! `scripts/quantum_nnue_train.py` mirrors [`features`]; keep them in sync.
use super::{HAND, MAX_PIECES, OU, QGame, QPosition, search::Searcher};

pub const BOARD_KIND: usize = 0;
pub const BOARD_POP: usize = BOARD_KIND + 2 * 2 * 2 * 8 * 81;
pub const HAND_ANY: usize = BOARD_POP + 2 * 2 * 5 * 81;
pub const HAND_DET: usize = HAND_ANY + 2 * 2 * 8 * 20;
pub const KING_CAND: usize = HAND_DET + 2 * 2 * 8 * 20;
pub const FEATURES: usize = KING_CAND + 2 * 9;

#[inline]
const fn pop_bucket(mask: u8) -> usize {
    match mask.count_ones() {
        0 | 1 => 0,
        2 => 1,
        3 => 2,
        4 | 5 => 3,
        _ => 4,
    }
}

/// Active feature indices of `p` from `persp`'s point of view.
pub fn features(p: &QPosition, persp: u8, out: &mut Vec<u16>) {
    out.clear();
    let mut any = [[[0u8; 8]; 2]; 2];
    let mut det = [[[0u8; 8]; 2]; 2];
    let mut cand = [0usize; 2];
    for w in 0..2 {
        let wr = w ^ persp as usize;
        for id in p.world_ids(w) {
            let q = p.pieces[id];
            let own = (q.owner ^ persp) as usize;
            if q.mask & OU != 0 {
                cand[wr] += 1;
            }
            if q.sq == HAND {
                for k in 0..8 {
                    if q.mask & (1 << k) != 0 {
                        any[own][wr][k] += 1;
                    }
                }
                if q.mask.count_ones() == 1 {
                    det[own][wr][q.mask.trailing_zeros() as usize] += 1;
                }
                continue;
            }
            let sq = if persp == 0 { q.sq } else { 80 - q.sq } as usize;
            let base = ((own * 2 + wr) * 2 + q.promoted as usize) * 8;
            for k in 0..8 {
                if q.mask & (1 << k) != 0 {
                    out.push((BOARD_KIND + (base + k) * 81 + sq) as u16);
                }
            }
            out.push((BOARD_POP + ((own * 2 + wr) * 5 + pop_bucket(q.mask)) * 81 + sq) as u16);
        }
    }
    for own in 0..2 {
        for wr in 0..2 {
            for k in 0..8 {
                let g = (own * 2 + wr) * 8 + k;
                let c = any[own][wr][k] as usize;
                if c > 0 {
                    out.push((HAND_ANY + g * 20 + c.min(20) - 1) as u16);
                }
                let c = det[own][wr][k] as usize;
                if c > 0 {
                    out.push((HAND_DET + g * 20 + c.min(20) - 1) as u16);
                }
            }
        }
    }
    for (wr, &c) in cand.iter().enumerate() {
        out.push((KING_CAND + wr * 9 + c.min(8)) as u16);
    }
}

// ------------------------------------------------------------- network

const MAX_L1: usize = 512;
const MAX_L: usize = 64;

/// Float network. File layout (little endian): magic `QNN1` (or `QNR1`: the
/// output is added to the handcrafted evaluation), u32 features,
/// l1, l2, l3, f32 scale, then f32 ft_w[features][l1], ft_b[l1],
/// h1_w[l2][2*l1], h1_b[l2], h2_w[l3][l2], h2_b[l3], out_w[l3], out_b.
pub struct QNnue {
    residual: bool,
    l1: usize,
    l2: usize,
    l3: usize,
    scale: f32,
    ft_w: Vec<f32>,
    ft_b: Vec<f32>,
    /// Transposed: h1_wt[input][l2], so the first hidden layer is a sum of
    /// columns over the non-zero inputs.
    h1_wt: Vec<f32>,
    h1_b: Vec<f32>,
    h2_w: Vec<f32>,
    h2_b: Vec<f32>,
    out_w: Vec<f32>,
    out_b: f32,
}

impl QNnue {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 24 || (&bytes[..4] != b"QNN1" && &bytes[..4] != b"QNR1") {
            return Err("not a QNN1/QNR1 network".into());
        }
        let residual = &bytes[..4] == b"QNR1";
        let u = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        let (features, l1, l2, l3) = (u(4), u(8), u(12), u(16));
        let scale = f32::from_le_bytes(bytes[20..24].try_into().unwrap());
        if features != FEATURES {
            return Err(format!(
                "network has {features} features, expected {FEATURES}"
            ));
        }
        if l1 > MAX_L1 || l2 > MAX_L || l3 > MAX_L {
            return Err("network layers too large".into());
        }
        let total = features * l1 + l1 + l2 * 2 * l1 + l2 + l3 * l2 + l3 + l3 + 1;
        if bytes.len() != 24 + 4 * total {
            return Err(format!(
                "network size {} does not match its header ({})",
                bytes.len(),
                24 + 4 * total
            ));
        }
        let mut floats = bytes[24..]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()));
        let mut take = |n: usize| -> Vec<f32> { floats.by_ref().take(n).collect() };
        let ft_w = take(features * l1);
        let ft_b = take(l1);
        let h1_w = take(l2 * 2 * l1);
        let h1_b = take(l2);
        let h2_w = take(l3 * l2);
        let h2_b = take(l3);
        let out_w = take(l3);
        let out_b = take(1)[0];
        let mut h1_wt = vec![0f32; 2 * l1 * l2];
        for j in 0..l2 {
            for i in 0..2 * l1 {
                h1_wt[i * l2 + j] = h1_w[j * 2 * l1 + i];
            }
        }
        Ok(Self {
            residual,
            l1,
            l2,
            l3,
            scale,
            ft_w,
            ft_b,
            h1_wt,
            h1_b,
            h2_w,
            h2_b,
            out_w,
            out_b,
        })
    }
    /// Score in centipawn-like units from the side to move's perspective.
    pub fn evaluate(&self, p: &QPosition) -> i32 {
        let mut st = NnueState::default();
        self.refresh(p, &mut st);
        self.output(&st, p.side) + if self.residual { p.evaluate() } else { 0 }
    }
    /// Width, format and layer sizes, e.g.
    /// `king-free L1=128 quantum QNN1 8102-128x2-32-32-1`.
    pub fn description(&self) -> String {
        format!(
            "king-free L1={} quantum {} {FEATURES}-{}x2-{}-{}-1",
            self.l1,
            if self.residual { "QNR1" } else { "QNN1" },
            self.l1,
            self.l2,
            self.l3
        )
    }
    /// Whether the network output is a correction to the handcrafted evaluation.
    pub fn residual(&self) -> bool {
        self.residual
    }
    /// Recomputes both accumulators of `p` from scratch.
    pub fn refresh(&self, p: &QPosition, st: &mut NnueState) {
        let l1 = self.l1;
        st.key = p.key;
        for persp in 0..2 {
            features(p, persp as u8, &mut st.feats[persp]);
            let acc = &mut st.acc[persp];
            acc.clear();
            acc.extend_from_slice(&self.ft_b);
            for &f in &st.feats[persp] {
                let row = &self.ft_w[f as usize * l1..(f as usize + 1) * l1];
                acc.iter_mut().zip(row).for_each(|(a, w)| *a += w);
            }
        }
    }
    /// Computes `p`'s accumulators from its parent's by adding and removing
    /// only the features that differ (a move changes a few pieces, a
    /// collapse a few masks, so most features are shared). `scratch` is a
    /// zeroed [`FEATURES`]-long buffer and is left zeroed; feature lists have
    /// no duplicates.
    pub fn update(
        &self,
        parent: &NnueState,
        p: &QPosition,
        st: &mut NnueState,
        scratch: &mut [i8],
    ) {
        let l1 = self.l1;
        st.key = p.key;
        for persp in 0..2 {
            features(p, persp as u8, &mut st.feats[persp]);
            let acc = &mut st.acc[persp];
            acc.clear();
            acc.extend_from_slice(&parent.acc[persp]);
            let (old, new) = (&parent.feats[persp], &st.feats[persp]);
            old.iter().for_each(|&f| scratch[f as usize] -= 1);
            new.iter().for_each(|&f| scratch[f as usize] += 1);
            for &f in old {
                if scratch[f as usize] < 0 {
                    let row = &self.ft_w[f as usize * l1..(f as usize + 1) * l1];
                    acc.iter_mut().zip(row).for_each(|(a, w)| *a -= w);
                }
                scratch[f as usize] = 0;
            }
            for &f in new {
                if scratch[f as usize] > 0 {
                    let row = &self.ft_w[f as usize * l1..(f as usize + 1) * l1];
                    acc.iter_mut().zip(row).for_each(|(a, w)| *a += w);
                }
                scratch[f as usize] = 0;
            }
        }
    }
    /// Network output for the side to move `side` from both accumulators
    /// (without the handcrafted part of a residual network).
    pub fn output(&self, st: &NnueState, side: u8) -> i32 {
        let l1 = self.l1;
        let mut x = [0f32; 2 * MAX_L1];
        for (half, persp) in [side, side ^ 1].into_iter().enumerate() {
            for (d, a) in x[half * l1..(half + 1) * l1]
                .iter_mut()
                .zip(&st.acc[persp as usize])
            {
                *d = a.clamp(0., 1.);
            }
        }
        let x = &x[..2 * l1];
        let l2 = self.l2;
        let mut h1 = [0f32; MAX_L];
        h1[..l2].copy_from_slice(&self.h1_b);
        for (i, &v) in x.iter().enumerate() {
            if v != 0. {
                let col = &self.h1_wt[i * l2..(i + 1) * l2];
                h1[..l2].iter_mut().zip(col).for_each(|(h, w)| *h += v * w);
            }
        }
        h1[..l2].iter_mut().for_each(|h| *h = h.clamp(0., 1.));
        let mut h2 = [0f32; MAX_L];
        for (j, h) in h2[..self.l3].iter_mut().enumerate() {
            let w = &self.h2_w[j * self.l2..(j + 1) * self.l2];
            let s: f32 = w.iter().zip(&h1[..self.l2]).map(|(a, b)| a * b).sum();
            *h = (s + self.h2_b[j]).clamp(0., 1.);
        }
        let o: f32 = self
            .out_w
            .iter()
            .zip(&h2[..self.l3])
            .map(|(a, b)| a * b)
            .sum();
        ((o + self.out_b) * self.scale) as i32
    }
}

/// Per-position accumulators (absolute perspectives 0 and 1) and the sorted
/// feature lists they were built from.
#[derive(Clone, Default)]
pub struct NnueState {
    pub key: u64,
    pub feats: [Vec<u16>; 2],
    pub acc: [Vec<f32>; 2],
}

// --------------------------------------------------------------- records

/// Raw training row: 40 piece slots of (square or 255, flags, mask) where
/// flags bit 0 = owner, bit 1 = promoted, bit 7 = present; then side, rule
/// id, score (i16, side to move), result (i8: 1 win, 0 draw, -1 loss for the
/// side to move, 127 unknown), padding and ply (u16).
pub const RECORD_BYTES: usize = 128;
pub const RESULT_UNKNOWN: i8 = 127;

pub fn encode_record(p: &QPosition, score: i16, result: i8, ply: u16) -> [u8; RECORD_BYTES] {
    let mut r = [0u8; RECORD_BYTES];
    for w in 0..2 {
        for id in p.world_ids(w) {
            let q = p.pieces[id];
            r[id * 3] = q.sq;
            r[id * 3 + 1] = q.owner | (u8::from(q.promoted) << 1) | 0x80;
            r[id * 3 + 2] = q.mask;
        }
    }
    r[120] = p.side;
    r[121] = p.rule.id as u8;
    r[122..124].copy_from_slice(&score.to_le_bytes());
    r[124] = result as u8;
    r[126..128].copy_from_slice(&ply.to_le_bytes());
    r
}

pub fn decode_record(r: &[u8]) -> Result<(QPosition, i16, i8, u16), String> {
    let rule = super::rule_by_id(u32::from(r[121])).ok_or("unknown rule in record")?;
    let mut p = QPosition::empty(rule, r[120]);
    for w in 0..2 {
        for i in 0..MAX_PIECES {
            let id = w * MAX_PIECES + i;
            if r[id * 3 + 1] & 0x80 == 0 {
                continue;
            }
            p.add(
                w,
                super::Piece {
                    sq: r[id * 3],
                    owner: r[id * 3 + 1] & 1,
                    promoted: r[id * 3 + 1] & 2 != 0,
                    mask: r[id * 3 + 2],
                },
            );
        }
    }
    p.rehash();
    let score = i16::from_le_bytes([r[122], r[123]]);
    let ply = u16::from_le_bytes([r[126], r[127]]);
    Ok((p, score, r[124] as i8, ply))
}

// --------------------------------------------------------------- datagen

/// SplitMix64: small, seedable and dependency free.
pub struct Rng(pub u64);
impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        ((u128::from(self.next_u64()) * u128::from(n)) >> 64) as u64
    }
}

pub struct DatagenConfig {
    pub nodes: u32,
    pub stop_factor: Option<u32>,
    /// Uniformly random plies before searching, inclusive range.
    pub random_plies: (u32, u32),
    pub max_plies: u32,
    /// Retry the random opening while a depth-1 search scores it beyond
    /// this (0 keeps every opening).
    pub balance: i32,
    /// Rule ids with weights.
    pub rules: Vec<(u32, u32)>,
}

pub struct GameRecord {
    pub rows: Vec<[u8; RECORD_BYTES]>,
    pub rule: u32,
    pub plies: u32,
    /// Winner, or None for a draw or a capped game.
    pub winner: Option<u8>,
    pub capped: bool,
    pub nodes: u64,
}

/// A random, balanced opening of a rule drawn from `cfg.rules`; returns the
/// game and the nodes its balance checks used.
pub fn random_opening(
    cfg: &DatagenConfig,
    rng: &mut Rng,
    searcher: &mut Searcher,
) -> Result<(QGame, u64), String> {
    let total: u32 = cfg.rules.iter().map(|r| r.1).sum();
    let mut pick = rng.below(u64::from(total)) as u32;
    let rule_id = cfg
        .rules
        .iter()
        .find(|r| {
            if pick < r.1 {
                true
            } else {
                pick -= r.1;
                false
            }
        })
        .unwrap()
        .0;
    let rule = super::rule_by_id(rule_id).ok_or("unknown rule")?;
    let (lo, hi) = cfg.random_plies;
    let mut nodes = 0;
    // Random opening, kept only when a shallow search finds it balanced:
    // random quantum moves often hang or collapse pieces, and lopsided
    // games teach little.
    let mut game = QGame::new(rule);
    for attempt in 0.. {
        game = QGame::new(rule);
        let random = lo + rng.below(u64::from(hi - lo + 1)) as u32;
        for _ in 0..random {
            let moves = game.moves();
            if moves.is_empty() {
                break;
            }
            game.push(moves[rng.below(moves.len() as u64) as usize]);
        }
        if game.outcome().kind != "ongoing" {
            continue;
        }
        if attempt >= 50 || cfg.balance == 0 {
            break;
        }
        let r = searcher.run(&game, 1, u32::MAX, cfg.nodes, None)?;
        nodes += r.states;
        if r.score.abs() <= cfg.balance {
            break;
        }
    }
    Ok((game, nodes))
}

/// One self-play game. Positions are kept when the side to move is not in
/// danger, the best move is quiet and the score is not a mate score.
pub fn self_play_game(
    cfg: &DatagenConfig,
    rng: &mut Rng,
    searcher: &mut Searcher,
) -> Result<GameRecord, String> {
    let (mut game, mut nodes) = random_opening(cfg, rng, searcher)?;
    let rule_id = game.current().rule.id;
    let mut kept: Vec<(QPosition, i16, u16)> = vec![];
    let mut winner = None;
    let mut capped = false;
    loop {
        let outcome = game.outcome();
        if outcome.kind != "ongoing" {
            winner = outcome.winner;
            break;
        }
        let ply = game.history.len() as u32 - 1;
        if ply >= cfg.max_plies {
            capped = true;
            break;
        }
        let r = searcher.run(&game, 64, u32::MAX, cfg.nodes, cfg.stop_factor)?;
        nodes += r.states;
        let Some(mv) = r.best_move else { break };
        let p = game.current();
        if r.score.abs() > super::MATE - 1000 {
            // Adjudicate a found mate.
            winner = Some(if r.score > 0 { p.side } else { p.side ^ 1 });
            break;
        }
        if r.completed_depth > 0
            && r.score.abs() < 3000
            && p.capture_value(mv) == 0
            && !p.king_attacked(p.side)
        {
            kept.push((p.clone(), r.score as i16, ply as u16));
        }
        game.push(mv);
    }
    let rows = kept
        .iter()
        .map(|(p, score, ply)| {
            let result = match (capped, winner) {
                (true, _) => RESULT_UNKNOWN,
                (false, None) => 0,
                (false, Some(w)) if w == p.side => 1,
                _ => -1,
            };
            encode_record(p, *score, result, *ply)
        })
        .collect();
    Ok(GameRecord {
        rows,
        rule: rule_id,
        plies: game.history.len() as u32 - 1,
        winner,
        capped,
        nodes,
    })
}
