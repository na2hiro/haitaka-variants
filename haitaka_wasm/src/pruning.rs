//! Runtime-selectable selective search for the Board search.
//!
//! Every technique is off by default, so the default search is unchanged.
//! A spec is a comma-separated list of technique names (`none`, `all`,
//! `recommended` for this rule's measured choice, or
//! any of [`SearchPruning::NAMES`]); `-name` removes one, so `all,-nmp` is
//! everything except null-move pruning. The spec is read per thread when a
//! search starts: `set_search_pruning` for the calling thread, with the
//! `HAITAKA_PRUNING` environment variable as the initial value.

use std::cell::Cell;
use std::fmt;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchPruning {
    /// Principal variation search (zero-window searches after the first move).
    pub pvs: bool,
    /// Logarithmic late move reductions for quiet moves and drops.
    pub lmr: bool,
    /// Null-move pruning.
    pub nmp: bool,
    /// Reverse futility pruning (static null move).
    pub rfp: bool,
    /// Futility pruning of quiet moves near the leaves.
    pub futility: bool,
    /// Late move (move count) pruning of quiet moves near the leaves.
    pub lmp: bool,
    /// Razoring: drop to quiescence when the static eval is far below alpha.
    pub razor: bool,
    /// Internal iterative reduction: one ply less without a TT move.
    pub iir: bool,
    /// Key the TT by position (plus its repetition count) instead of by the
    /// whole game and search history, so transpositions share entries.
    pub poskey: bool,
    /// Diagnostic: turn off qsearch delta pruning.
    pub nodelta: bool,
    /// Diagnostic: histogram of static-eval gains of quiet moves.
    pub swing: bool,
    /// Keep the killer/history tables across searches on this thread (aged).
    pub keephist: bool,
    /// Penalize the quiet moves searched before a quiet beta cutoff.
    pub histmalus: bool,
    /// Margins and limits, settable as `name=value` tokens.
    pub params: PruneParams,
}

/// Tunable margins and limits of the selective search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneParams {
    pub rfp_depth: i32,
    pub rfp_margin: i32,
    pub fut_depth: i32,
    pub fut_base: i32,
    pub fut_slope: i32,
    pub lmp_depth: i32,
    pub lmp_base: i32,
    pub razor_depth: i32,
    pub razor_base: i32,
    pub nmp_depth: i32,
    pub iir_depth: i32,
    /// LMR divisor x100: reduction = 0.75 + ln(depth) ln(move) / (lmr_div / 100).
    pub lmr_div: i32,
}

impl Default for PruneParams {
    fn default() -> Self {
        Self {
            rfp_depth: 6,
            rfp_margin: 120,
            fut_depth: 6,
            fut_base: 200,
            fut_slope: 130,
            lmp_depth: 6,
            lmp_base: 4,
            razor_depth: 3,
            razor_base: 400,
            nmp_depth: 3,
            iir_depth: 4,
            lmr_div: 225,
        }
    }
}

impl PruneParams {
    const NAMES: [&'static str; 12] = [
        "rfpdepth",
        "rfpmargin",
        "futdepth",
        "futbase",
        "futslope",
        "lmpdepth",
        "lmpbase",
        "razordepth",
        "razorbase",
        "nmpdepth",
        "iirdepth",
        "lmrdiv",
    ];

    fn field(&mut self, name: &str) -> Option<&mut i32> {
        Some(match name {
            "rfpdepth" => &mut self.rfp_depth,
            "rfpmargin" => &mut self.rfp_margin,
            "futdepth" => &mut self.fut_depth,
            "futbase" => &mut self.fut_base,
            "futslope" => &mut self.fut_slope,
            "lmpdepth" => &mut self.lmp_depth,
            "lmpbase" => &mut self.lmp_base,
            "razordepth" => &mut self.razor_depth,
            "razorbase" => &mut self.razor_base,
            "nmpdepth" => &mut self.nmp_depth,
            "iirdepth" => &mut self.iir_depth,
            "lmrdiv" => &mut self.lmr_div,
            _ => return None,
        })
    }
}

impl SearchPruning {
    pub const NAMES: [&'static str; 13] = [
        "pvs",
        "lmr",
        "nmp",
        "rfp",
        "fut",
        "lmp",
        "razor",
        "iir",
        "poskey",
        "nodelta",
        "swing",
        "keephist",
        "histmalus",
    ];

    pub const ALL: Self = Self {
        pvs: true,
        lmr: true,
        nmp: true,
        rfp: true,
        futility: true,
        lmp: true,
        razor: true,
        iir: true,
        poskey: true,
        nodelta: false,
        swing: false,
        keephist: false,
        histmalus: false,
        params: PruneParams {
            rfp_depth: 6,
            rfp_margin: 120,
            fut_depth: 6,
            fut_base: 200,
            fut_slope: 130,
            lmp_depth: 6,
            lmp_base: 4,
            razor_depth: 3,
            razor_base: 400,
            nmp_depth: 3,
            iir_depth: 4,
            lmr_div: 225,
        },
    };

    fn flag(&mut self, name: &str) -> Option<&mut bool> {
        Some(match name {
            "pvs" => &mut self.pvs,
            "lmr" => &mut self.lmr,
            "nmp" => &mut self.nmp,
            "rfp" => &mut self.rfp,
            "fut" => &mut self.futility,
            "lmp" => &mut self.lmp,
            "razor" => &mut self.razor,
            "iir" => &mut self.iir,
            "poskey" => &mut self.poskey,
            "nodelta" => &mut self.nodelta,
            "swing" => &mut self.swing,
            "keephist" => &mut self.keephist,
            "histmalus" => &mut self.histmalus,
            _ => return None,
        })
    }

    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut result = Self::default();
        for token in spec.split([',', ' ', '+']).map(str::trim) {
            match token {
                "" | "none" | "off" => {}
                "recommended" => {
                    let params = result.params;
                    result = Self::parse(recommended_spec())?;
                    result.params = params;
                }
                "all" => {
                    let params = result.params;
                    result = Self::ALL;
                    result.params = params;
                }
                _ if token.contains('=') => {
                    let (name, value) = token.split_once('=').expect("contains =");
                    let field = result.params.field(name).ok_or_else(|| {
                        format!(
                            "unknown pruning parameter '{name}' (expected {})",
                            PruneParams::NAMES.join(", ")
                        )
                    })?;
                    *field = value
                        .parse()
                        .map_err(|_| format!("invalid value for {name}: {value}"))?;
                }
                _ => {
                    let (name, value) = match token.strip_prefix('-') {
                        Some(name) => (name, false),
                        None => (token, true),
                    };
                    *result.flag(name).ok_or_else(|| {
                        format!(
                            "unknown pruning '{name}' (expected none, all or {})",
                            Self::NAMES.join(", ")
                        )
                    })? = value;
                }
            }
        }
        Ok(result)
    }

    /// Whether interior nodes need a static evaluation.
    pub fn needs_static_eval(self) -> bool {
        self.lmr || self.nmp || self.rfp || self.futility || self.lmp || self.razor || self.swing
    }
}

impl fmt::Display for SearchPruning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut copy = *self;
        let mut names = Self::NAMES
            .iter()
            .filter(|name| *copy.flag(name).expect("known name"))
            .map(|name| name.to_string())
            .collect::<Vec<_>>();
        let mut defaults = PruneParams::default();
        for name in PruneParams::NAMES {
            let value = *copy.params.field(name).expect("known name");
            if value != *defaults.field(name).expect("known name") {
                names.push(format!("{name}={value}"));
            }
        }
        if names.is_empty() {
            f.write_str("none")
        } else {
            f.write_str(&names.join(","))
        }
    }
}

/// The selective search measured as not harmful for this build's rule
/// (self-play at 100 ms per move against `none`; see
/// `plans/search-pruning/README.md`). `none` for rules where no bundle helped.
pub const fn recommended_spec() -> &'static str {
    RECOMMENDED_SPEC
}

const RECOMMENDED_SPEC: &str = if cfg!(feature = "tennouzan") {
    // poskey,lmr measured +100, the full bundle +66.
    "poskey,lmr"
} else if cfg!(any(
    feature = "yokoneko",
    feature = "tenjiku-mate",
    feature = "nakamaware"
)) {
    // The bundle measured at or below zero here; keep only the position-keyed TT.
    "poskey"
} else if cfg!(any(
    feature = "annan",
    feature = "anhoku",
    feature = "antouzai",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku",
    feature = "anki",
    feature = "oute",
    feature = "sanmaime",
    feature = "inochinotokin",
    feature = "shihonkangen",
    feature = "ningenshogi",
    feature = "igyoku",
    feature = "hitomasuou",
    feature = "minishogi",
    feature = "judkins",
    feature = "gorogoro",
    feature = "gorogoro-plus",
    feature = "minishogi-kingin",
    feature = "heian-8x8",
    feature = "heian-9x8",
    feature = "heian-9x9",
    feature = "fushiyo",
    feature = "share",
    feature = "babanuki",
    feature = "tensuu",
    feature = "suika",
    // +49 [+10, +88] with the small network; -19 with the handcrafted
    // evaluation, which the network replaces.
    feature = "zoshoku",
)) {
    "poskey,lmr,nmp,rfp"
} else if cfg!(not(any(
    feature = "donor-category",
    feature = "plain-king-free",
    feature = "win-condition-category",
    feature = "king-constraint-category",
    feature = "hand-category",
    feature = "variant-board",
    feature = "extended-json"
))) {
    // Standard shogi: +19 [-19, +57], in line with the rules above.
    "poskey,lmr,nmp,rfp"
} else {
    // Board rules without a measurement, 手数将棋 (tesushogi, not
    // measurable), and 対面将棋 (taimen), where every measured bundle stayed
    // at or below zero.
    "none"
};

fn initial_pruning() -> SearchPruning {
    std::env::var("HAITAKA_PRUNING")
        .ok()
        .and_then(|spec| SearchPruning::parse(&spec).ok())
        .unwrap_or_default()
}

thread_local! {
    static SEARCH_PRUNING: Cell<SearchPruning> = Cell::new(initial_pruning());
    static PRUNE_STATS: Cell<PruneStats> = const { Cell::new(PruneStats::ZERO) };
}

/// Select the selective search used by later searches on this thread.
pub fn set_search_pruning(pruning: SearchPruning) {
    SEARCH_PRUNING.with(|cell| cell.set(pruning));
}

pub fn search_pruning() -> SearchPruning {
    SEARCH_PRUNING.with(Cell::get)
}

/// Diagnostic counters of the selective search, summed per thread.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneStats {
    pub rfp: u64,
    pub razor_tries: u64,
    pub razor_cuts: u64,
    pub nmp_tries: u64,
    pub nmp_cuts: u64,
    pub futility: u64,
    pub lmp: u64,
    pub lmr: u64,
    pub lmr_researches: u64,
    pub iir: u64,
    /// Beta cutoffs by the move number that caused them: 1, 2-3, 4-7, 8-15, 16+.
    pub cutoffs_at: [u64; 5],
    /// Beta cutoffs caused by quiet (killer/history) moves, same buckets.
    pub quiet_cutoffs_at: [u64; 5],
    /// Quiet, non-checking moves by static-eval gain for the mover
    /// (child eval negated minus parent eval), in 50-point buckets from 0.
    pub swing_hist: [u64; 16],
}

impl PruneStats {
    const ZERO: Self = Self {
        rfp: 0,
        razor_tries: 0,
        razor_cuts: 0,
        nmp_tries: 0,
        nmp_cuts: 0,
        futility: 0,
        lmp: 0,
        lmr: 0,
        lmr_researches: 0,
        iir: 0,
        cutoffs_at: [0; 5],
        quiet_cutoffs_at: [0; 5],
        swing_hist: [0; 16],
    };
}

pub(crate) fn record_prune(update: impl FnOnce(&mut PruneStats)) {
    PRUNE_STATS.with(|cell| {
        let mut stats = cell.get();
        update(&mut stats);
        cell.set(stats);
    });
}

/// Return and reset this thread's counters.
pub fn take_prune_stats() -> PruneStats {
    PRUNE_STATS.with(|cell| cell.replace(PruneStats::ZERO))
}

pub(crate) fn cutoff_bucket(number: u32) -> usize {
    match number {
        0 | 1 => 0,
        2..=3 => 1,
        4..=7 => 2,
        8..=15 => 3,
        _ => 4,
    }
}

impl SearchPruning {
    /// Base late-move reduction for a node depth and 1-based move number.
    pub(crate) fn lmr_reduction(&self, depth: u8, number: u32) -> i32 {
        if depth < 2 || number < 2 {
            return 0;
        }
        let divisor = f64::from(self.params.lmr_div.max(1)) / 100.0;
        let value = 0.75 + (f64::from(depth)).ln() * (f64::from(number)).ln() / divisor;
        value as i32
    }

    /// Moves searched before late move pruning starts at this depth.
    pub(crate) fn lmp_limit(&self, depth: u8, improving: bool) -> u32 {
        let depth = i32::from(depth);
        let base = (self.params.lmp_base + depth * depth).max(1) as u32;
        if improving { base } else { base / 2 + 1 }
    }

    pub(crate) fn rfp_applies(&self, depth: u8) -> bool {
        i32::from(depth) <= self.params.rfp_depth
    }

    pub(crate) fn rfp_margin(&self, depth: u8, improving: bool) -> i32 {
        self.params.rfp_margin * (i32::from(depth) - i32::from(improving))
    }

    pub(crate) fn lmp_applies(&self, depth: u8) -> bool {
        i32::from(depth) <= self.params.lmp_depth
    }

    pub(crate) fn futility_applies(&self, lmr_depth: i32) -> bool {
        lmr_depth <= self.params.fut_depth
    }

    pub(crate) fn futility_margin(&self, lmr_depth: i32) -> i32 {
        self.params.fut_base + self.params.fut_slope * lmr_depth.max(0)
    }

    pub(crate) fn razor_applies(&self, depth: u8) -> bool {
        i32::from(depth) <= self.params.razor_depth
    }

    pub(crate) fn razor_margin(&self, depth: u8) -> i32 {
        let depth = i32::from(depth);
        self.params.razor_base + 250 * depth * depth
    }

    pub(crate) fn nmp_applies(&self, depth: u8) -> bool {
        i32::from(depth) >= self.params.nmp_depth
    }

    pub(crate) fn iir_applies(&self, depth: u8) -> bool {
        i32::from(depth) >= self.params.iir_depth
    }
}

pub(crate) fn null_move_reduction(depth: u8, eval_minus_beta: i32) -> u8 {
    let extra = (eval_minus_beta / 200).clamp(0, 3);
    (3 + i32::from(depth) / 4 + extra) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommended_spec_by_build() {
        let bundle = "poskey,lmr,nmp,rfp";
        if cfg!(any(
            feature = "taimen",
            feature = "tesushogi"
        )) {
            assert_eq!(recommended_spec(), "none");
        } else if cfg!(any(feature = "ningenshogi", feature = "zoshoku")) {
            assert_eq!(recommended_spec(), bundle);
        } else if cfg!(not(any(
            feature = "donor-category",
            feature = "plain-king-free",
            feature = "win-condition-category",
            feature = "king-constraint-category",
            feature = "hand-category",
            feature = "variant-board",
            feature = "extended-json"
        ))) {
            assert_eq!(recommended_spec(), bundle);
        }
    }

    #[test]
    fn parses_and_prints_specs() {
        assert_eq!(SearchPruning::parse("").unwrap(), SearchPruning::default());
        assert_eq!(SearchPruning::parse("all").unwrap(), SearchPruning::ALL);
        let spec = SearchPruning::parse("all,-nmp").unwrap();
        assert!(!spec.nmp && spec.rfp && spec.poskey);
        assert_eq!(
            SearchPruning::parse("pvs,lmr").unwrap().to_string(),
            "pvs,lmr"
        );
        assert_eq!(SearchPruning::default().to_string(), "none");
        assert!(SearchPruning::parse("bogus").is_err());
        assert_eq!(
            SearchPruning::parse("recommended").unwrap(),
            SearchPruning::parse(recommended_spec()).unwrap()
        );
        let tuned = SearchPruning::parse("lmp,lmpbase=9").unwrap();
        assert_eq!(tuned.params.lmp_base, 9);
        assert_eq!(tuned.to_string(), "lmp,lmpbase=9");
        assert_eq!(
            SearchPruning::parse("lmpbase=9,all")
                .unwrap()
                .params
                .lmp_base,
            9
        );
    }

    #[test]
    fn reductions_grow_with_depth_and_move_number() {
        let pruning = SearchPruning::ALL;
        assert_eq!(pruning.lmr_reduction(1, 30), 0);
        assert_eq!(pruning.lmr_reduction(3, 1), 0);
        assert!(pruning.lmr_reduction(8, 40) > pruning.lmr_reduction(3, 4));
    }
}
