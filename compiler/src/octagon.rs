//! T1 Octagon Abstract Domain (Miné, HOSC 19(1):31–109, 2006;
//! Bagnara–Hill–Zaffanella, SAS 2008) with Certifying Proof Extraction
//! and Closure-Free Proof Verification.
//!
//! Represents conjunctions of octagonal constraints over integer variables
//! x_0 .. x_{n-1}:
//!   ±x_i ± x_j ≤ c    (c ∈ ℤ)
//!
//! Split-variable encoding (2n signed vertices):
//!   pos(v) = 2*v      represents +x_v
//!   neg(v) = 2*v + 1  represents -x_v
//!   bar(u) = u ^ 1    (complement: bar(+x_v) = -x_v, bar(-x_v) = +x_v)
//!
//! Every cell m[u, v] bounds (u - v) ≤ m[u, v]:
//!   x_i - x_j ≤ c   ⟺  m[2i, 2j]     ≤ c   ∧  m[2j+1, 2i+1] ≤ c
//!   x_i + x_j ≤ c   ⟺  m[2i, 2j+1]   ≤ c   ∧  m[2j, 2i+1]   ≤ c
//!  -x_i - x_j ≤ c   ⟺  m[2i+1, 2j]   ≤ c   ∧  m[2j+1, 2i]   ≤ c
//!   x_i ≤ c         ⟺  m[2i, 2i+1]   ≤ 2c
//!   x_i ≥ c         ⟺  m[2i+1, 2i]   ≤ -2c
//!
//! Integer Tightening Closure (sound & complete for ℤ-octagons):
//!   1. All-pairs shortest paths (Floyd–Warshall over 2n vertices)
//!   2. Rational emptiness check: ∃ u. m[u, u] < 0
//!   3. Integer parity tightening: m[u, bar(u)] ← 2 * floor(m[u, bar(u)] / 2)
//!   4. Integer emptiness check: ∃ i. m[2i, 2i+1] + m[2i+1, 2i] < 0
//!   5. Strengthening: m[u, v] ← min(m[u, v], (m[u, bar(u)] + m[bar(v), v]) / 2)
//!
//! Every derived bound (and every emptiness refutation) emits an `OctProof`
//! derivation tree verified by `verify_oct_proof` using ONLY seed membership,
//! parity floor, and saturating sums — never calling `tight_close()`.

use crate::dbm::INF;

#[inline]
pub fn pos(v: usize) -> usize {
    2 * v
}

#[inline]
pub fn neg(v: usize) -> usize {
    2 * v + 1
}

#[inline]
pub fn bar(u: usize) -> usize {
    u ^ 1
}

/// Floor division by 2 for signed i64 (exact for negative odd numbers:
/// floor_div2(-1) == -1, floor_div2(-3) == -2, floor_div2(3) == 1).
#[inline]
pub fn floor_div2(x: i64) -> i64 {
    x.div_euclid(2)
}

/// Round down to the nearest even integer: 2 * floor(x / 2).
#[inline]
pub fn tighten_even(x: i64) -> i64 {
    floor_div2(x).saturating_mul(2)
}

/// A seeded octagonal constraint edge `(u, v, c)` meaning `u - v <= c`
/// in split-variable space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OctSeed {
    pub u: usize,
    pub v: usize,
    pub c: i64,
}

/// Closure-free, independently checkable derivation tree for any bound
/// `u - v <= c` derived by an integer octagon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OctProof {
    /// Reflexive identity `u - u <= 0`.
    Refl { u: usize },
    /// Direct membership in the seed set (or its coherent mirror `bar(v) -> bar(u)`).
    Seed { u: usize, v: usize, c: i64 },
    /// Transitivity: `(u -> k <= c1)` + `(k -> v <= c2)` => `(u -> v <= c1 + c2)`.
    Trans {
        left: Box<OctProof>,
        right: Box<OctProof>,
    },
    /// Integer parity tightening: `(u -> bar(u) <= c)` => `(u -> bar(u) <= 2*floor(c/2))`.
    Tighten { inner: Box<OctProof> },
    /// Strengthening: `(u -> bar(u) <= 2a)` + `(bar(v) -> v <= 2b)` => `(u -> v <= a + b)`.
    Strengthen {
        lhs: Box<OctProof>,
        rhs: Box<OctProof>,
    },
}

/// Closure-free refutation proof for an empty integer octagon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OctRefutation {
    /// Rational negative cycle: `u -> u <= c` with `c < 0`.
    NegCycle { u: usize, proof: OctProof },
    /// Integer parity contradiction: `(2i -> 2i+1 <= 2a)` + `(2i+1 -> 2i <= 2b)` with `2a + 2b < 0`.
    IntContradiction {
        var: usize,
        upper: OctProof,
        lower: OctProof,
    },
}

/// Verify an `OctProof` against `seeds` WITHOUT running closure.
/// Returns `Ok((u, v, c))` proving `u - v <= c`, or `Err(reason)` on any tamper.
pub fn verify_oct_proof(
    seeds: &[OctSeed],
    proof: &OctProof,
) -> Result<(usize, usize, i64), String> {
    match proof {
        OctProof::Refl { u } => Ok((*u, *u, 0)),
        OctProof::Seed { u, v, c } => {
            let direct = OctSeed { u: *u, v: *v, c: *c };
            let mirror = OctSeed {
                u: bar(*v),
                v: bar(*u),
                c: *c,
            };
            if seeds.contains(&direct) || seeds.contains(&mirror) {
                Ok((*u, *v, *c))
            } else {
                Err(format!(
                    "octagon seed ({u}, {v}, {c}) is not in the admissible seed set"
                ))
            }
        }
        OctProof::Trans { left, right } => {
            let (u1, k1, c1) = verify_oct_proof(seeds, left)?;
            let (k2, v2, c2) = verify_oct_proof(seeds, right)?;
            if k1 != k2 {
                return Err(format!(
                    "octagon transitivity mismatch: left ends at {k1}, right starts at {k2}"
                ));
            }
            Ok((u1, v2, c1.saturating_add(c2)))
        }
        OctProof::Tighten { inner } => {
            let (u, v, c) = verify_oct_proof(seeds, inner)?;
            if v != bar(u) {
                return Err(format!(
                    "octagon tighten requires complement pair (u, bar(u)), got ({u}, {v})"
                ));
            }
            Ok((u, v, tighten_even(c)))
        }
        OctProof::Strengthen { lhs, rhs } => {
            let (u, ub, c1) = verify_oct_proof(seeds, lhs)?;
            let (vb, v, c2) = verify_oct_proof(seeds, rhs)?;
            if ub != bar(u) {
                return Err(format!(
                    "octagon strengthen lhs must bound (u, bar(u)), got ({u}, {ub})"
                ));
            }
            if vb != bar(v) {
                return Err(format!(
                    "octagon strengthen rhs must bound (bar(v), v), got ({vb}, {v})"
                ));
            }
            if c1 & 1 != 0 || c2 & 1 != 0 {
                return Err(format!(
                    "octagon strengthen requires tightened even unary bounds, got ({c1}, {c2})"
                ));
            }
            let sum = (c1 / 2).saturating_add(c2 / 2);
            Ok((u, v, sum))
        }
    }
}

/// Verify an `OctRefutation` against `seeds` WITHOUT running closure.
pub fn verify_oct_refutation(
    seeds: &[OctSeed],
    refut: &OctRefutation,
) -> Result<(), String> {
    match refut {
        OctRefutation::NegCycle { u, proof } => {
            let (a, b, c) = verify_oct_proof(seeds, proof)?;
            if a != *u || b != *u {
                return Err(format!(
                    "octagon negative cycle must close at {u}, got ({a} -> {b})"
                ));
            }
            if c >= 0 {
                return Err(format!(
                    "octagon negative cycle has non-negative sum {c}"
                ));
            }
            Ok(())
        }
        OctRefutation::IntContradiction { var, upper, lower } => {
            let (u1, v1, c1) = verify_oct_proof(seeds, upper)?;
            let (u2, v2, c2) = verify_oct_proof(seeds, lower)?;
            if u1 != pos(*var) || v1 != neg(*var) {
                return Err(format!(
                    "int contradiction upper must bound ({}, {}), got ({u1}, {v1})",
                    pos(*var),
                    neg(*var)
                ));
            }
            if u2 != neg(*var) || v2 != pos(*var) {
                return Err(format!(
                    "int contradiction lower must bound ({}, {}), got ({u2}, {v2})",
                    neg(*var),
                    pos(*var)
                ));
            }
            if c1.saturating_add(c2) >= 0 {
                return Err(format!(
                    "int contradiction bounds are consistent: {c1} + {c2} >= 0"
                ));
            }
            Ok(())
        }
    }
}

/// Traced closure parent record for reconstructing `OctProof` trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OctStep {
    None,
    Seed,
    Via(usize),
}

/// Integer Octagon over `n_vars` variables (`dim = 2 * n_vars` signed vertices).
/// Maximum magnitude `|c|` such that `±2*c` is strictly representable
/// inside the octagonal DBM (`|2*c| < INF`, avoiding `i64::MIN` saturation).
const OCT_MAX_UNARY: i64 = (INF - 1) / 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Octagon {
    pub n_vars: usize,
    pub dim: usize,
    pub d: Vec<i64>,
    pub seeds: Vec<OctSeed>,
    pub exact_lb: Vec<Option<i64>>,
    pub exact_ub: Vec<Option<i64>>,
}

impl Octagon {
    pub fn top(n_vars: usize) -> Self {
        let dim = 2 * n_vars;
        let mut d = vec![INF; dim * dim];
        for u in 0..dim {
            d[u * dim + u] = 0;
        }
        Octagon {
            n_vars,
            dim,
            d,
            seeds: Vec::new(),
            exact_lb: vec![None; n_vars],
            exact_ub: vec![None; n_vars],
        }
    }

    #[inline]
    pub fn idx(&self, u: usize, v: usize) -> usize {
        u * self.dim + v
    }

    /// Seed raw split-variable constraint `u - v <= c` AND its coherent mirror `bar(v) - bar(u) <= c`.
    pub fn seed_raw(&mut self, u: usize, v: usize, c: i64) {
        let k1 = self.idx(u, v);
        if c < self.d[k1] {
            self.d[k1] = c;
        }
        let mu = bar(v);
        let mv = bar(u);
        let k2 = self.idx(mu, mv);
        if c < self.d[k2] {
            self.d[k2] = c;
        }
        self.seeds.push(OctSeed { u, v, c });
        if mu != u || mv != v {
            self.seeds.push(OctSeed { u: mu, v: mv, c });
        }
    }

    /// `x_i <= c`  (encoded as `(+x_i) - (-x_i) <= 2c`).
    pub fn seed_ub(&mut self, i: usize, c: i64) {
        if i < self.exact_ub.len() {
            self.exact_ub[i] = Some(match self.exact_ub[i] {
                Some(prev) => prev.min(c),
                None => c,
            });
        }
        if (-OCT_MAX_UNARY..=OCT_MAX_UNARY).contains(&c) {
            self.seed_raw(pos(i), neg(i), c * 2);
        }
    }

    /// `x_i >= c`  (encoded as `(-x_i) - (+x_i) <= -2c`).
    pub fn seed_lb(&mut self, i: usize, c: i64) {
        if i < self.exact_lb.len() {
            self.exact_lb[i] = Some(match self.exact_lb[i] {
                Some(prev) => prev.max(c),
                None => c,
            });
        }
        if (-OCT_MAX_UNARY..=OCT_MAX_UNARY).contains(&c) {
            self.seed_raw(neg(i), pos(i), (-c) * 2);
        }
    }

    /// `x_i - x_j <= c`.
    pub fn seed_diff(&mut self, i: usize, j: usize, c: i64) {
        self.seed_raw(pos(i), pos(j), c);
    }

    /// `x_i + x_j <= c`  (encoded as `(+x_i) - (-x_j) <= c`).
    pub fn seed_sum_ub(&mut self, i: usize, j: usize, c: i64) {
        self.seed_raw(pos(i), neg(j), c);
    }

    /// `x_i + x_j >= c`  (i.e. `-x_i - x_j <= -c`, encoded as `(-x_i) - (+x_j) <= -c`).
    pub fn seed_sum_lb(&mut self, i: usize, j: usize, c: i64) {
        self.seed_raw(neg(i), pos(j), c.saturating_neg());
    }

    /// Miné integer tightening closure in place. Returns `true` iff non-empty.
    pub fn tight_close(&mut self) -> bool {
        for i in 0..self.n_vars {
            if let (Some(lo), Some(hi)) = (self.exact_lb[i], self.exact_ub[i]) {
                if lo > hi {
                    return false;
                }
            }
        }
        let dim = self.dim;
        // 1. Floyd-Warshall shortest-path closure
        for k in 0..dim {
            let dk: Vec<i64> = self.d[k * dim..(k + 1) * dim].to_vec();
            for i in 0..dim {
                let dik = self.d[i * dim + k];
                if dik >= INF {
                    continue;
                }
                for j in 0..dim {
                    if dk[j] >= INF {
                        continue;
                    }
                    let via = dik.saturating_add(dk[j]);
                    let cell = i * dim + j;
                    if via < self.d[cell] {
                        self.d[cell] = via;
                    }
                }
            }
        }
        // 2. Rational emptiness check
        for u in 0..dim {
            if self.d[u * dim + u] < 0 {
                return false;
            }
        }
        // 3. Integer parity tightening on unary bounds (u, bar(u))
        for u in 0..dim {
            let cell = u * dim + bar(u);
            if self.d[cell] < INF {
                self.d[cell] = tighten_even(self.d[cell]);
            }
        }
        // 4. Integer emptiness check: 2x_i <= 2a and -2x_i <= 2b => 2a + 2b < 0 is empty
        for v in 0..self.n_vars {
            let ub = self.d[pos(v) * dim + neg(v)];
            let lb = self.d[neg(v) * dim + pos(v)];
            if ub < INF && lb < INF && ub.saturating_add(lb) < 0 {
                return false;
            }
        }
        // 5. Strengthening: m[u, v] = min(m[u, v], (m[u, bar(u)] + m[bar(v), v]) / 2)
        for u in 0..dim {
            let u_ub = self.d[u * dim + bar(u)];
            if u_ub >= INF {
                continue;
            }
            for v in 0..dim {
                let v_lb = self.d[bar(v) * dim + v];
                if v_lb >= INF {
                    continue;
                }
                let s = (u_ub / 2).saturating_add(v_lb / 2);
                let cell = u * dim + v;
                if s < self.d[cell] {
                    self.d[cell] = s;
                }
            }
        }
        for val in &mut self.d {
            if *val > INF {
                *val = INF;
            }
        }
        true
    }

    /// Traced integer tightening closure: computes the exact same closed matrix
    /// as `tight_close()`, plus a proof trace allowing $O(|proof|)$ extraction of
    /// `OctProof` or `OctRefutation` verifiable by `verify_oct_proof`.
    pub fn tight_close_traced(&mut self) -> Result<OctTrace, OctRefutation> {
        let dim = self.dim;
        let mut fw_d = self.d.clone();
        let mut fw_step = vec![OctStep::None; dim * dim];
        for u in 0..dim {
            for v in 0..dim {
                if u != v && fw_d[u * dim + v] < INF {
                    fw_step[u * dim + v] = OctStep::Seed;
                }
            }
        }
        // Store the exact initial matrix before FW for leaf recovery
        let init_d = fw_d.clone();

        // 1. Traced Floyd-Warshall
        for k in 0..dim {
            let dk: Vec<i64> = fw_d[k * dim..(k + 1) * dim].to_vec();
            for i in 0..dim {
                let dik = fw_d[i * dim + k];
                if dik >= INF {
                    continue;
                }
                for j in 0..dim {
                    if dk[j] >= INF {
                        continue;
                    }
                    let via = dik.saturating_add(dk[j]);
                    let cell = i * dim + j;
                    if via < fw_d[cell] {
                        fw_d[cell] = via;
                        fw_step[cell] = OctStep::Via(k);
                    }
                }
            }
        }

        // Helper to reconstruct pure FW proof before tightening/strengthening
        let trace_fw = OctTrace {
            dim,
            init_d: init_d.clone(),
            fw_step: fw_step.clone(),
            tightened: vec![false; dim],
            strengthened: vec![false; dim * dim],
        };

        // 2. Rational emptiness check — exact Bellman-Ford negative cycle extraction
        // over `self.seeds` (immune to Floyd-Warshall in-place parent cycles).
        if (0..dim).any(|u| fw_d[u * dim + u] < 0) {
            self.d = fw_d;
            if let Some(refut) = self.bellman_ford_neg_cycle() {
                return Err(refut);
            }
            // Fallback (unreachable when any fw_d[u,u] < 0)
            let u = (0..dim).find(|&u| self.d[u * dim + u] < 0).unwrap();
            let proof = trace_fw.reconstruct_fw(u, u, 0);
            return Err(OctRefutation::NegCycle { u, proof });
        }

        // 3. Integer parity tightening
        let mut cur_d = fw_d.clone();
        let mut tightened = vec![false; dim];
        for u in 0..dim {
            let cell = u * dim + bar(u);
            if cur_d[cell] < INF {
                let t = tighten_even(cur_d[cell]);
                if t < cur_d[cell] {
                    cur_d[cell] = t;
                    tightened[u] = true;
                }
            }
        }

        let trace_mid = OctTrace {
            dim,
            init_d: init_d.clone(),
            fw_step: fw_step.clone(),
            tightened: tightened.clone(),
            strengthened: vec![false; dim * dim],
        };

        // 4. Integer emptiness check
        for v in 0..self.n_vars {
            let ub = cur_d[pos(v) * dim + neg(v)];
            let lb = cur_d[neg(v) * dim + pos(v)];
            if ub < INF && lb < INF && ub.saturating_add(lb) < 0 {
                self.d = cur_d;
                let upper = trace_mid.reconstruct_unary(pos(v));
                let lower = trace_mid.reconstruct_unary(neg(v));
                return Err(OctRefutation::IntContradiction {
                    var: v,
                    upper,
                    lower,
                });
            }
        }

        // 5. Strengthening
        let mut strengthened = vec![false; dim * dim];
        for u in 0..dim {
            let u_ub = cur_d[u * dim + bar(u)];
            if u_ub >= INF {
                continue;
            }
            for v in 0..dim {
                let v_lb = cur_d[bar(v) * dim + v];
                if v_lb >= INF {
                    continue;
                }
                let s = (u_ub / 2).saturating_add(v_lb / 2);
                let cell = u * dim + v;
                if s < cur_d[cell] {
                    cur_d[cell] = s;
                    strengthened[cell] = true;
                }
            }
        }
        for val in &mut cur_d {
            if *val > INF {
                *val = INF;
            }
        }
        self.d = cur_d;
        Ok(OctTrace {
            dim,
            init_d,
            fw_step,
            tightened,
            strengthened,
        })
    }

    /// Exact Bellman-Ford negative cycle extractor over `self.seeds`.
    /// Guaranteed to return a simple closed negative cycle of pure `OctProof::Seed`
    /// edges whenever any negative cycle exists in the split-variable graph.
    fn bellman_ford_neg_cycle(&self) -> Option<OctRefutation> {
        let dim = self.dim;
        // Deduplicate best edge per (u, v) from self.seeds
        let mut edges: Vec<OctSeed> = Vec::new();
        let mut best = vec![INF; dim * dim];
        for s in &self.seeds {
            let idx = s.u * dim + s.v;
            if s.c < best[idx] {
                best[idx] = s.c;
            }
        }
        for u in 0..dim {
            for v in 0..dim {
                if best[u * dim + v] < INF {
                    edges.push(OctSeed {
                        u,
                        v,
                        c: best[u * dim + v],
                    });
                }
            }
        }

        // Relax edges `dim` times from multi-source 0; edge (u -> v, c) relaxes dist[v] = dist[u] + c.
        let mut dist = vec![0i64; dim];
        let mut pred_node = vec![usize::MAX; dim];
        let mut pred_edge: Vec<Option<OctSeed>> = vec![None; dim];
        let mut last_relaxed = usize::MAX;
        for _ in 0..dim {
            last_relaxed = usize::MAX;
            for &e in &edges {
                let cand = dist[e.u].saturating_add(e.c);
                if cand < dist[e.v] {
                    dist[e.v] = cand;
                    pred_node[e.v] = e.u;
                    pred_edge[e.v] = Some(e);
                    last_relaxed = e.v;
                }
            }
            if last_relaxed == usize::MAX {
                return None;
            }
        }
        // Step back `dim` times to guarantee landing inside the negative cycle
        let mut cur = last_relaxed;
        for _ in 0..dim {
            cur = pred_node[cur];
        }
        let start = cur;
        let mut cyc_edges: Vec<OctSeed> = Vec::new();
        loop {
            let e = pred_edge[cur]?;
            cyc_edges.push(e);
            cur = pred_node[cur];
            if cur == start {
                break;
            }
        }
        cyc_edges.reverse();
        let mut iter = cyc_edges.into_iter();
        let first = iter.next()?;
        let mut proof = OctProof::Seed {
            u: first.u,
            v: first.v,
            c: first.c,
        };
        for e in iter {
            proof = OctProof::Trans {
                left: Box::new(proof),
                right: Box::new(OctProof::Seed {
                    u: e.u,
                    v: e.v,
                    c: e.c,
                }),
            };
        }
        Some(OctRefutation::NegCycle { u: start, proof })
    }

    /// Query whether a tightly-closed octagon implies `u - v <= c`.
    pub fn implies_raw(&self, u: usize, v: usize, c: i64) -> bool {
        self.d[self.idx(u, v)] <= c
    }

    /// Query implied upper bound on `x_i`.
    pub fn ub(&self, i: usize) -> Option<i64> {
        let v = self.d[self.idx(pos(i), neg(i))];
        let dbm_ub = if v >= INF { None } else { Some(floor_div2(v)) };
        match (dbm_ub, self.exact_ub.get(i).copied().flatten()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Query implied lower bound on `x_i`.
    pub fn lb(&self, i: usize) -> Option<i64> {
        let v = self.d[self.idx(neg(i), pos(i))];
        let dbm_lb = if v >= INF { None } else { Some(floor_div2(v).saturating_neg()) };
        match (dbm_lb, self.exact_lb.get(i).copied().flatten()) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Construct a concrete integer model `x ∈ ℤ^n` satisfying EVERY constraint
    /// of a non-empty tightly-closed octagon (Miné 2006 §4.3 incremental
    /// instantiation). Useful for both fuzzing and `E1202` counterexamples.
    pub fn extract_model(&self) -> Option<Vec<i64>> {
        let mut work = self.clone();
        if !work.tight_close() {
            return None;
        }
        let mut model = vec![0i64; self.n_vars];
        for i in 0..self.n_vars {
            let (lo, hi) = match (work.lb(i), work.ub(i)) {
                (Some(l), Some(h)) => (l, h),
                (Some(l), None) => (l, l.saturating_add(1_000_000)),
                (None, Some(h)) => (h.saturating_sub(1_000_000), h),
                (None, None) => (-1_000_000, 1_000_000),
            };
            if lo > hi {
                return None;
            }
            // Pick a clean integer inside [lo, hi] (0 if in range, else nearest endpoint)
            let val = if lo <= 0 && 0 <= hi {
                0
            } else if lo > 0 {
                lo
            } else {
                hi
            };
            model[i] = val;
            work.seed_ub(i, val);
            work.seed_lb(i, val);
            if !work.tight_close() {
                return None;
            }
        }
        Some(model)
    }

    /// Wave C (Track 3): Miné 2006 §4.3 multi-model octagon sampler for
    /// `--fuzz-contracts`. Generates up to `count` distinct concrete integer
    /// models `x ∈ ℤ^n` satisfying EVERY constraint of this octagon:
    ///   - Boundary/vertex probes (zero-anchored, all-min, all-max, alternating
    ///     extremes, near-boundary `lo+1` / `hi-1`)
    ///   - Deterministic SplitMix64 interior + wide-range samples across
    ///     rotated variable instantiation orders, re-closing with
    ///     `tight_close()` after every variable assignment.
    /// Exact membership check: returns `true` iff `pt` satisfies every finite
    /// constraint in the octagonal DBM (`±x_i ± x_j <= c`).
    pub fn contains_point(&self, pt: &[i64]) -> bool {
        if pt.len() != self.n_vars {
            return false;
        }
        for i in 0..self.n_vars {
            if let Some(lo) = self.exact_lb.get(i).copied().flatten() {
                if pt[i] < lo {
                    return false;
                }
            }
            if let Some(hi) = self.exact_ub.get(i).copied().flatten() {
                if pt[i] > hi {
                    return false;
                }
            }
        }
        let dim = self.dim;
        for u in 0..dim {
            let vu: i128 = if u % 2 == 0 { pt[u / 2] as i128 } else { -(pt[u / 2] as i128) };
            for v in 0..dim {
                let bound = self.d[u * dim + v];
                if bound < INF {
                    let vv: i128 = if v % 2 == 0 { pt[v / 2] as i128 } else { -(pt[v / 2] as i128) };
                    // Edge u -> v <= c encodes (v_u - v_v <= c).
                    if vu - vv > (bound as i128) {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub fn sample_models(&self, count: usize, seed: u64) -> Vec<Vec<i64>> {
        if count == 0 {
            return Vec::new();
        }
        let mut base = self.clone();
        if !base.tight_close() {
            return Vec::new();
        }
        if self.n_vars == 0 {
            return vec![Vec::new()];
        }

        let mut seen: std::collections::BTreeSet<Vec<i64>> = std::collections::BTreeSet::new();
        let mut out: Vec<Vec<i64>> = Vec::new();

        fn splitmix64(state: &mut u64) -> u64 {
            *state = state.wrapping_add(0x9e3779b97f4a7c15);
            let mut z = *state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
            z ^ (z >> 31)
        }

        let instantiate = |strategy: usize, rng: &mut u64| -> Option<Vec<i64>> {
            let mut work = base.clone();
            let mut model = vec![0i64; self.n_vars];
            let n = self.n_vars;
            // Rotate variable instantiation order across strategies so coupled
            // constraints `x_i ± x_j <= c` explore all extreme corners.
            let rot = strategy % n;
            for step in 0..n {
                let i = (step + rot) % n;
                let clamp_lim = if strategy % 7 == 6 { 100_000i64 } else { 1024i64 };
                let (lo, hi) = match (work.lb(i), work.ub(i)) {
                    (Some(l), Some(h)) => (l, h),
                    (Some(l), None) => (l, l.saturating_add(clamp_lim)),
                    (None, Some(h)) => (h.saturating_sub(clamp_lim), h),
                    (None, None) => (-clamp_lim, clamp_lim),
                };
                if lo > hi {
                    return None;
                }
                let val = match strategy {
                    0 => {
                        if lo <= 0 && 0 <= hi { 0 } else if lo > 0 { lo } else { hi }
                    }
                    1 => lo,
                    2 => hi,
                    3 => if step % 2 == 0 { lo } else { hi },
                    4 => if step % 2 == 0 { hi } else { lo },
                    5 => lo.saturating_add(1).min(hi),
                    6 => hi.saturating_sub(1).max(lo),
                    _ => {
                        let span = (hi as i128) - (lo as i128);
                        if span <= 0 {
                            lo
                        } else if span >= (u64::MAX as i128) {
                            let r = splitmix64(rng) as i64;
                            r.clamp(lo, hi)
                        } else {
                            let r = splitmix64(rng) % ((span as u64) + 1);
                            (lo as i128 + r as i128) as i64
                        }
                    }
                };
                model[i] = val;
                work.seed_ub(i, val);
                work.seed_lb(i, val);
                if !work.tight_close() {
                    return None;
                }
            }
            Some(model)
        };

        let mut rng = seed ^ 0x5EED_C0DE_5A4B_1234;
        let max_attempts = count.saturating_mul(6).max(32);
        for attempt in 0..max_attempts {
            if out.len() >= count {
                break;
            }
            if let Some(m) = instantiate(attempt, &mut rng) {
                if seen.insert(m.clone()) {
                    out.push(m);
                }
            }
        }
        out
    }
}

/// Proof trace produced by `Octagon::tight_close_traced()`.
#[derive(Clone, Debug)]
pub struct OctTrace {
    dim: usize,
    init_d: Vec<i64>,
    fw_step: Vec<OctStep>,
    tightened: Vec<bool>,
    strengthened: Vec<bool>,
}

impl OctTrace {
    fn reconstruct_fw(&self, u: usize, v: usize, depth: usize) -> OctProof {
        if depth > self.dim + 2 {
            // Bounded recursion guard (impossible on non-negative cycles, safe fallback)
            return OctProof::Seed {
                u,
                v,
                c: self.init_d[u * self.dim + v],
            };
        }
        match self.fw_step[u * self.dim + v] {
            OctStep::None => OctProof::Refl { u },
            OctStep::Seed => OctProof::Seed {
                u,
                v,
                c: self.init_d[u * self.dim + v],
            },
            OctStep::Via(k) => OctProof::Trans {
                left: Box::new(self.reconstruct_fw(u, k, depth + 1)),
                right: Box::new(self.reconstruct_fw(k, v, depth + 1)),
            },
        }
    }

    fn reconstruct_unary(&self, u: usize) -> OctProof {
        let base = self.reconstruct_fw(u, bar(u), 0);
        if self.tightened[u] {
            OctProof::Tighten {
                inner: Box::new(base),
            }
        } else {
            base
        }
    }

    /// Reconstruct a closure-free `OctProof` justifying the closed bound `u - v <= d[u, v]`.
    pub fn prove(&self, u: usize, v: usize) -> OctProof {
        let cell = u * self.dim + v;
        if self.strengthened[cell] {
            OctProof::Strengthen {
                lhs: Box::new(self.reconstruct_unary(u)),
                rhs: Box::new(self.reconstruct_unary(bar(v))),
            }
        } else if v == bar(u) && self.tightened[u] {
            self.reconstruct_unary(u)
        } else {
            self.reconstruct_fw(u, v, 0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_split(model: &[i64], u: usize) -> i64 {
        let v = u / 2;
        if u & 1 == 0 { model[v] } else { -model[v] }
    }

    #[test]
    fn octagon_sum_bound_and_certifying_proof() {
        // x + y <= 10, x >= 3 => y <= 7
        let mut oct = Octagon::top(2);
        oct.seed_sum_ub(0, 1, 10);
        oct.seed_lb(0, 3);
        let trace = oct.tight_close_traced().expect("satisfiable");
        assert_eq!(oct.ub(1), Some(7));
        let proof = trace.prove(pos(1), neg(1));
        let (u, v, c) = verify_oct_proof(&oct.seeds, &proof).expect("valid proof");
        assert_eq!((u, v, c), (pos(1), neg(1), 14)); // 2*y <= 14 => y <= 7
    }

    #[test]
    fn octagon_integer_parity_emptiness_caught_with_proof() {
        // Rational solution (0.5, 0.5) exists, but NO integer solution exists!
        // x + y <= 1, x - y <= 0, -x + y <= 0, -x - y <= -1
        // => 2x <= 1 (tightens to 2x <= 0 => x <= 0)
        // => -2x <= -1 (tightens to -2x <= -2 => x >= 1) => CONTRADICTION!
        let mut oct = Octagon::top(2);
        oct.seed_sum_ub(0, 1, 1);
        oct.seed_diff(0, 1, 0);
        oct.seed_diff(1, 0, 0);
        oct.seed_sum_lb(0, 1, 1);
        let refut = oct
            .tight_close_traced()
            .expect_err("must detect integer-only emptiness");
        assert!(matches!(refut, OctRefutation::IntContradiction { .. }));
        verify_oct_refutation(&oct.seeds, &refut).expect("refutation proof must verify");
    }

    #[test]
    fn octagon_mine_43_sample_models_all_satisfy_coupled_constraints() {
        // 0 <= x <= 20, 0 <= y <= 20, x + y <= 15, |x - y| <= 5
        let mut oct = Octagon::top(2);
        oct.seed_lb(0, 0);
        oct.seed_ub(0, 20);
        oct.seed_lb(1, 0);
        oct.seed_ub(1, 20);
        oct.seed_sum_ub(0, 1, 15);
        oct.seed_diff(0, 1, 5);
        oct.seed_diff(1, 0, 5);
        let models = oct.sample_models(24, 42);
        assert!(models.len() >= 10, "expected diverse octagon models, got {}", models.len());
        for m in &models {
            let (x, y) = (m[0], m[1]);
            assert!((0..=20).contains(&x), "x out of bounds: {m:?}");
            assert!((0..=20).contains(&y), "y out of bounds: {m:?}");
            assert!(x + y <= 15, "x + y <= 15 violated: {m:?}");
            assert!((x - y).abs() <= 5, "|x - y| <= 5 violated: {m:?}");
        }
    }

    #[test]
    fn octagon_tampered_proof_is_rejected() {
        let mut oct = Octagon::top(2);
        oct.seed_sum_ub(0, 1, 10);
        oct.seed_lb(0, 3);
        let _ = oct.tight_close_traced().unwrap();

        // Forged seed not in seed set
        let forged = OctProof::Seed {
            u: pos(1),
            v: neg(1),
            c: 10,
        };
        assert!(verify_oct_proof(&oct.seeds, &forged).is_err());

        // Invalid tighten on non-complement pair
        let bad_tighten = OctProof::Tighten {
            inner: Box::new(OctProof::Seed {
                u: pos(0),
                v: neg(1),
                c: 10,
            }),
        };
        assert!(verify_oct_proof(&oct.seeds, &bad_tighten).is_err());
    }

    #[test]
    fn octagon_fuzz_oracle_500_random_systems() {
        // Deterministic LCG fuzz oracle over 500 random 4-variable integer octagons:
        // verifies tight_close == tight_close_traced, every derived bound's proof
        // verifies closure-free, every empty system's refutation verifies, and
        // every non-empty system yields a concrete integer model satisfying all seeds.
        let mut rng: u64 = 0x5EED_0C7A_6041_1234;
        let mut next = || -> u64 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            rng >> 16
        };

        let mut sat_count = 0usize;
        let mut unsat_count = 0usize;

        for _ in 0..2000 {
            let n_vars = 4;
            let mut oct1 = Octagon::top(n_vars);
            let n_edges = (next() % 10) as usize + 2;
            for _ in 0..n_edges {
                let u = (next() as usize) % (2 * n_vars);
                let v = (next() as usize) % (2 * n_vars);
                let c = ((next() % 21) as i64) - 8; // [-8, 12]
                if u != v {
                    oct1.seed_raw(u, v, c);
                }
            }
            let mut oct2 = oct1.clone();
            let non_empty = oct1.tight_close();
            let traced = oct2.tight_close_traced();

            assert_eq!(non_empty, traced.is_ok(), "tight_close vs tight_close_traced emptiness mismatch");
            match traced {
                Ok(trace) => {
                    sat_count += 1;
                    assert_eq!(oct1.d, oct2.d, "closed matrix mismatch");
                    // Verify EVERY finite derived bound has a valid closure-free OctProof!
                    for u in 0..oct2.dim {
                        for v in 0..oct2.dim {
                            let bound = oct2.d[oct2.idx(u, v)];
                            if bound < INF {
                                let proof = trace.prove(u, v);
                                let (pu, pv, pc) = verify_oct_proof(&oct2.seeds, &proof)
                                    .expect("derived bound proof must verify");
                                assert_eq!((pu, pv), (u, v));
                                assert!(
                                    pc <= bound,
                                    "proof weight {pc} must be <= closed bound {bound}"
                                );
                            }
                        }
                    }
                    // Extract a concrete integer model and verify ALL seeds hold!
                    let model = oct2
                        .extract_model()
                        .expect("non-empty tightly closed integer octagon must have an integer model");
                    for s in &oct2.seeds {
                        let lhs = eval_split(&model, s.u) - eval_split(&model, s.v);
                        assert!(
                            lhs <= s.c,
                            "model {:?} violated seed ({}, {}, {}): lhs={lhs}",
                            model, s.u, s.v, s.c
                        );
                    }
                }
                Err(refut) => {
                    unsat_count += 1;
                    verify_oct_refutation(&oct2.seeds, &refut)
                        .expect("emptiness refutation must verify closure-free");
                }
            }
        }
        assert!(sat_count > 50 && unsat_count > 50, "fuzz must hit both SAT ({sat_count}) and UNSAT ({unsat_count})");
    }
}
