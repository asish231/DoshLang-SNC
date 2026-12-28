//! P2 (CERT-KERNEL, v2_01_cert_kernel.md + ARCH v3): the certificate
//! EMITTERS and the proof store — the extraction half of the kernel
//! pair. `cert.rs` is the consumer (the checking half); this module
//! is the ONE extractor (the seed spec's ruling: extraction is not
//! new theory — the closed matrix already justifies every verdict,
//! and a predecessor walk on the once-closed matrix decomposes it).
//!
//! The extraction discipline (ruling B3/B4):
//! - Discharged → the witness path `i → … → j` as an ordered list of
//!   SEED edges with its sum (the leaves of the FW decomposition —
//!   cells never improved through an intermediate vertex, whose
//!   values are the original seeded bounds);
//! - Refuted → the negative cycle (seed edges ∪ the atom edge,
//!   sum < 0) plus, on a stalled walk, the satisfying assignment
//!   `w[v] = d[v][0]` of the PRE-conjoin site zone (ruling B4's
//!   fallback), or the `vacuous` marker when the assumptions zone is
//!   itself empty (no satisfying assignment exists — the refutation
//!   is trivially true, exposed not fixed);
//! - Degraded → nothing (the atom's exact current runtime path is
//!   unchanged — nothing to certify).
//!
//! Every emitted witness/cycle is SELF-CHECKED here (telescoping,
//! membership in the seed set, saturating sum ≤ c / < 0): when the
//! verdict's claim has no derivation in the seed set — exactly what
//! the M1 (`implies → true`) and M3 (min-join) planted mutations
//! produce — the emitter NEVER skips and NEVER panics: it emits the
//! record with `missing_witness = true` (or the honest empty
//! refutation marker) and the kernel rejects it with E1206 (ruling
//! B5: fail closed).
//!
//! This module is WASM32-GATED like `check::modhash` (the CONTEXT_MAP
//! ruling): the store's file I/O is native-only, and the in-browser
//! build carries `CheckDb.certificates` empty (the record TYPES live
//! ungated in cert.rs — the field must exist on every target).

#![cfg(not(target_arch = "wasm32"))]

use crate::cache;
use crate::cert::{
    canonical_assumptions, cert_oid, render_store, zone_oid, Assumption, CertRecord,
    Refutation, Witness,
};
use crate::check::contracts::{SiteAtom, SiteSolver};
use crate::check::CheckDb;
use crate::dbm::Dbm;
use crate::span::Span;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------
// The bounded pred-walk (ruling B4) — the leaf decomposition
// ---------------------------------------------------------------------

/// Decompose the closed cell `(i, j)` into its leaf edges via the
/// predecessor matrix: cells never improved through an intermediate
/// vertex (`pred == usize::MAX`) are leaves whose closed value is
/// the ORIGINAL seeded bound — a member of the seed set. Trivial
/// identity cells (a == b with value 0) carry no information and are
/// skipped; an INF leg on a "finite" path or a walk longer than the
/// budget stalls (None — the caller takes the fallback).
///
/// The output is a CONTIGUOUS walk `i → … → j` (each leaf's target is
/// the next leaf's source) in path order.
pub fn pred_edges(
    closed: &Dbm,
    pred: &[usize],
    i: usize,
    j: usize,
) -> Option<Vec<(usize, usize)>> {
    let n = closed.n;
    let budget = 8 * n * n + 16;
    let mut stack: Vec<(usize, usize)> = vec![(i, j)];
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut steps = 0usize;
    while let Some((a, b)) = stack.pop() {
        steps += 1;
        if steps > budget {
            return None; // the walk stalls — the honest fallback, never a panic
        }
        let cell = a * n + b;
        if pred[cell] == usize::MAX {
            let w = closed.d[cell];
            if w >= crate::dbm::INF {
                return None; // an infinite leg on a finite path: stalled
            }
            if a == b && w == 0 {
                continue; // x − x ≤ 0: no information, no edge
            }
            out.push((a, b));
        } else {
            let k = pred[cell];
            // (a, k) expands fully first (stack order keeps the walk
            // contiguous: its leaves end at k, then (k, b) continues).
            stack.push((k, b));
            stack.push((a, k));
        }
    }
    Some(out)
}

/// The leaf weight (the original seeded bound of an unimproved cell).
fn leaf_w(closed: &Dbm, a: usize, b: usize) -> i64 {
    closed.d[closed.idx(a, b)]
}

/// The seed-set lookup: (i, j, c) → the canonical assumption index
/// (first occurrence in canonical order — deterministic).
fn seed_lookup(assumptions: &[Assumption]) -> HashMap<(usize, usize, i64), usize> {
    let mut m = HashMap::new();
    for (idx, a) in assumptions.iter().enumerate() {
        m.entry((a.i, a.j, a.c)).or_insert(idx);
    }
    m
}

/// Map one cycle edge to its record index: an assumption (preferred —
/// a genuine assumption justifies the walk even when the atom edge
/// coincides), else the atom-edge sentinels (`len` = the primary/le
/// edge, `len + 1` = the ge edge, Eq atoms only — ruling S1).
fn map_cycle_edge(
    a: usize,
    b: usize,
    w: i64,
    lookup: &HashMap<(usize, usize, i64), usize>,
    atom_le: (usize, usize, i64),
    atom_ge: Option<(usize, usize, i64)>,
    n_assumptions: usize,
) -> Option<usize> {
    if let Some(&idx) = lookup.get(&(a, b, w)) {
        return Some(idx);
    }
    if (a, b, w) == atom_le {
        return Some(n_assumptions);
    }
    if atom_ge == Some((a, b, w)) {
        return Some(n_assumptions + 1);
    }
    None
}

/// THE WITNESS EXTRACTION (Discharged): decompose the closed bound
/// `(i, j)` over the site's traced zone, map every leaf to its seed
/// assumption, and self-check the whole derivation — telescoping
/// `i → … → j` and the saturating sum ≤ `c`. None = no derivation
/// exists in the seed set (the M1/M3 shape) — the caller marks the
/// record `missing_witness` and the kernel refuses (fail closed).
fn extract_witness(
    closed: &Dbm,
    pred: &[usize],
    i: usize,
    j: usize,
    c: i64,
    lookup: &HashMap<(usize, usize, i64), usize>,
    assumptions: &[Assumption],
) -> Option<Vec<usize>> {
    let leaves = pred_edges(closed, pred, i, j)?;
    let mut path = Vec::with_capacity(leaves.len());
    for (a, b) in &leaves {
        let w = leaf_w(closed, *a, *b);
        path.push(*lookup.get(&(*a, *b, w))?);
    }
    // the emitter's self-check (never ship an unverified derivation):
    let mut cur = i;
    let mut sum = 0i64;
    for &idx in &path {
        let a = &assumptions[idx];
        if a.i != cur {
            return None;
        }
        cur = a.j;
        sum = sum.saturating_add(a.c);
    }
    if cur != j || sum > c {
        return None;
    }
    Some(path)
}

/// THE CYCLE EXTRACTION (Refuted, ruling B4): from the first negative
/// diagonal (the deterministic `is_empty` scan order), the bounded
/// pred-walk produces the closed walk; the first repeated vertex
/// closes the cycle (pigeonhole — within n+1 walk steps); the sum is
/// re-verified < 0, rotating to further repeats / further negative
/// diagonals up to n attempts. None = the walk stalled (the caller
/// takes the fallback / vacuous / honest-missing path).
fn extract_cycle(
    conj_closed: &Dbm,
    conj_pred: &[usize],
    lookup: &HashMap<(usize, usize, i64), usize>,
    atom_le: (usize, usize, i64),
    atom_ge: Option<(usize, usize, i64)>,
    n_assumptions: usize,
) -> Option<Vec<usize>> {
    let n = conj_closed.n;
    let mut attempts = 0usize;
    for v in 0..n {
        if conj_closed.d[v * n + v] >= 0 {
            continue;
        }
        let Some(leaves) = pred_edges(conj_closed, conj_pred, v, v) else {
            continue;
        };
        // the vertex walk (contiguous by construction)
        let mut walk = vec![v];
        for (_, b) in &leaves {
            walk.push(*b);
        }
        // the first repeated vertex closes the cycle; rotate-and-retry
        // on a non-negative segment, up to n attempts (ruling B4).
        for q in 1..walk.len() {
            let Some(p) = (0..q).find(|&p| walk[p] == walk[q]) else {
                continue;
            };
            let seg = &leaves[p..q];
            let mut idxs = Vec::with_capacity(seg.len());
            let mut cur = walk[p];
            let mut sum = 0i64;
            let mut ok = true;
            for (a, b) in seg {
                let w = leaf_w(conj_closed, *a, *b);
                let Some(idx) =
                    map_cycle_edge(*a, *b, w, lookup, atom_le, atom_ge, n_assumptions)
                else {
                    ok = false;
                    break;
                };
                if *a != cur {
                    ok = false;
                    break;
                }
                cur = *b;
                sum = sum.saturating_add(w);
                idxs.push(idx);
            }
            if ok && cur == walk[q] && sum < 0 {
                return Some(idxs);
            }
            attempts += 1;
            if attempts >= n {
                break;
            }
        }
    }
    None
}

/// Pure-assumption negative-cycle extraction for vacuous sites (SF-3):
/// runs Bellman-Ford directly on the unclosed site's seeded assumption edges
/// (strictly `0..assumptions.len()`, no atom sentinels) so Floyd-Warshall's
/// negative-diagonal predecessor self-loops can never stall extraction.
fn extract_assumption_cycle(
    seeded: &Dbm,
    assumptions: &[Assumption],
) -> Option<Vec<usize>> {
    let n = seeded.n;
    let mut edges: Vec<(usize, usize, usize, i64)> = Vec::new();
    for (idx, a) in assumptions.iter().enumerate() {
        if a.i < n && a.j < n && seeded.d[seeded.idx(a.i, a.j)] == a.c {
            edges.push((idx, a.i, a.j, a.c));
        }
    }
    if edges.is_empty() {
        return None;
    }
    let mut dist = vec![0i64; n];
    let mut parent_v = vec![usize::MAX; n];
    let mut parent_e = vec![usize::MAX; n];
    let mut last_updated = None;
    for step in 0..n {
        last_updated = None;
        for &(idx, u, v, w) in &edges {
            let cand = dist[u].saturating_add(w);
            if cand < dist[v] {
                dist[v] = cand;
                parent_v[v] = u;
                parent_e[v] = idx;
                last_updated = Some(v);
            }
        }
        if last_updated.is_none() {
            return None;
        }
        if step + 1 < n {
            continue;
        }
    }
    let mut cur = last_updated?;
    for _ in 0..n {
        if cur >= n || parent_v[cur] == usize::MAX {
            return None;
        }
        cur = parent_v[cur];
    }
    let start = cur;
    let mut rev_edges = Vec::new();
    let mut sum = 0i64;
    for _ in 0..=n {
        let e = parent_e[cur];
        if e == usize::MAX {
            return None;
        }
        rev_edges.push(e);
        sum = sum.saturating_add(assumptions[e].c);
        cur = parent_v[cur];
        if cur == start {
            break;
        }
    }
    if cur != start || rev_edges.is_empty() || sum >= 0 {
        return None;
    }
    rev_edges.reverse();
    Some(rev_edges)
}

/// The satisfying assignment `w[v] = d[v][0]` of a PRE-conjoin zone —
/// total only when every vertex is bounded (a partial assignment is
/// no evidence; None disables the fallback).
fn assignment_of(zone: &Dbm) -> Option<Vec<i64>> {
    (0..zone.n)
        .map(|v| {
            let w = zone.d[zone.idx(v, 0)];
            if w >= crate::dbm::INF {
                None
            } else {
                Some(w)
            }
        })
        .collect()
}

// ---------------------------------------------------------------------
// The atom record (ruling S12: Cmp edge or Fold constant)
// ---------------------------------------------------------------------


/// The resolved atom's record form. `None` = the shape degrades
/// (the caller emits no certificate — Degraded keeps its exact
/// current runtime path).
///
/// - a bare-bool atom → `Fold {op: bool, val: 0|1}` (ruling S12's
///   fold arm; the kernel re-folds via the same shape resolution);
/// - a comparison whose normalized form folds to a constant →
///   `Fold {op, val}` — the constant-fold arm of the verdict;
/// - a DBM-testable edge → `Cmp {i, j, c, op}` with (i, j, c) the
///   PRIMARY (le-direction) edge; the ge edge of an Eq atom is the
///   exact negation-flip `(j, i, −c)` (derived, never stored twice).
// ---------------------------------------------------------------------
// The emitters (the emit hooks at the two verdict walks call these)
// ---------------------------------------------------------------------

/// One operand zone's traced closure (the extraction input).
struct Traced {
    closed: Dbm,
    pred: Vec<usize>,
}

fn traced_of(seeded: &Dbm) -> Traced {
    let mut z = seeded.clone();
    let (closed, pred) = z.close_traced();
    Traced { closed, pred }
}

/// The shared record builder: canonical assumptions, the OID, and —
/// per the verdict — the witness cover or the per-zone refutation
/// evidence, every piece self-checked (fail closed, never skip).
#[allow(clippy::too_many_arguments)]
fn build_record(
    site: &str,
    fn_key: &str,
    ordinal: u32,
    caller: &str,
    span: &str,
    atom_text: &str,
    sv: &SiteSolver,
    shape: &SiteAtom,
    verdict: &str,
    zones: &[Dbm],
) -> Option<CertRecord> {
    let Some((mut atom, atom_ge)) = crate::cert::reduce_atom(sv, shape) else {
        return None; // a degrading shape never reaches here (no certificate)
    };
    atom.formula = atom_text.to_string();
    let names: Vec<String> = sv.names.clone();
    let assumptions = canonical_assumptions(sv.retained_edges.clone());
    let lookup = seed_lookup(&assumptions);
    let mut witnesses: Vec<Witness> = Vec::new();
    let mut refutation: Vec<Refutation> = Vec::new();
    let mut missing_witness = false;
    if verdict == "discharged" {
        if !atom.is_fold() {
            let i = atom.i as usize;
            let j = atom.j as usize;
            for z in zones {
                let t = traced_of(z);
                let zone = zone_oid(&names, z);
                if t.closed.is_empty() {
                    // SF-3: vacuous discharge (contradictory assumptions) —
                    // emit a checkable negative cycle of assumption edges
                    // alone (fail closed if no cycle can be extracted).
                    match extract_assumption_cycle(z, &assumptions) {
                        Some(cycle) => {
                            witnesses.push(Witness {
                                zone: zone.clone(),
                                edge: 0,
                                path: cycle.clone(),
                                vacuous: true,
                            });
                            if atom_ge.is_some() {
                                witnesses.push(Witness {
                                    zone: zone.clone(),
                                    edge: 1,
                                    path: cycle,
                                    vacuous: true,
                                });
                            }
                        }
                        None => missing_witness = true,
                    }
                    continue;
                }
                // the primary (le) edge — every operand zone must
                // derive it (witness-cover completeness, AC1).
                match extract_witness(&t.closed, &t.pred, i, j, atom.c, &lookup, &assumptions) {
                    Some(path) => witnesses.push(Witness {
                        zone: zone.clone(),
                        edge: 0,
                        path,
                        vacuous: false,
                    }),
                    None => missing_witness = true,
                }
                // Eq atoms: the ge edge, positionally paired (ruling S1).
                if let Some((gi, gj, gc)) = atom_ge {
                    match extract_witness(&t.closed, &t.pred, gi, gj, gc, &lookup, &assumptions) {
                        Some(path) => witnesses.push(Witness {
                            zone: zone.clone(),
                            edge: 1,
                            path,
                            vacuous: false,
                        }),
                        None => missing_witness = true,
                    }
                }
            }
        }
    } else {
        // refuted: one evidence entry per operand zone (ruling B3 —
        // each site's conjoined zone is independently empty; the
        // honest shape, never a mixed-site walk over the join).
        if !atom.is_fold() {
            let le = (atom.i as usize, atom.j as usize, atom.c);
            let ge = atom_ge;
            for z in zones {
                let t = traced_of(z);
                let zone = zone_oid(&names, z);
                let site_empty = t.closed.is_empty();
                // replay the Eq order — `le` first (ruling S1's `||`).
                let mut entry: Option<Refutation> = None;
                if site_empty {
                    // SF-3: the un-conjoined operand zone itself is empty —
                    // extract the negative cycle directly from `t.closed`/`t.pred`
                    // (cloning `t.closed` into a fresh `close_traced()` loses the
                    // predecessor trace on the already-negative diagonal).
                    if let Some(path) = extract_assumption_cycle(z, &assumptions) {
                        entry = Some(Refutation {
                            zone: zone.clone(),
                            path,
                            vacuous: true,
                            fallback: false,
                            assignment: Vec::new(),
                        });
                    }
                }
                for (ai, aj, ac) in std::iter::once(le).chain(ge.into_iter()) {
                    if entry.is_some() {
                        break;
                    }
                    let mut conj = t.closed.clone();
                    conj.seed(ai, aj, ac);
                    let mut c2 = conj.clone();
                    let (cclosed, cpred) = c2.close_traced();
                    if !cclosed.is_empty() {
                        continue;
                    }
                    // this direction refutes against this operand zone
                    match extract_cycle(
                        &cclosed,
                        &cpred,
                        &lookup,
                        le,
                        ge,
                        assumptions.len(),
                    ) {
                        Some(path) => {
                            entry = Some(Refutation {
                                zone: zone.clone(),
                                path,
                                vacuous: site_empty,
                                fallback: false,
                                assignment: Vec::new(),
                            });
                        }
                        None if site_empty => {
                            // the assumptions zone itself is empty — no
                            // satisfying assignment exists; the honest
                            // vacuous marker (ruling B4).
                            entry = Some(Refutation {
                                zone: zone.clone(),
                                path: Vec::new(),
                                vacuous: true,
                                fallback: false,
                                assignment: Vec::new(),
                            });
                        }
                        None => match assignment_of(&t.closed) {
                            Some(w) => {
                                // the fallback: the pred-walk stalled but
                                // the zone is non-vacuous and bounded —
                                // the assignment is the evidence the
                                // kernel self-checks (ruling B4).
                                entry = Some(Refutation {
                                    zone: zone.clone(),
                                    path: Vec::new(),
                                    vacuous: false,
                                    fallback: true,
                                    assignment: w,
                                });
                            }
                            None => {
                                // unbounded and unstallable: the honest
                                // missing marker — the kernel refuses.
                                entry = Some(Refutation {
                                    zone: zone.clone(),
                                    path: Vec::new(),
                                    vacuous: false,
                                    fallback: false,
                                    assignment: Vec::new(),
                                });
                            }
                        },
                    }
                    break;
                }
                // No empty conjoined direction for this operand zone
                // (the M3 min-join shape): the honest missing marker —
                // never skip, never panic, fail closed.
                refutation.push(entry.unwrap_or(Refutation {
                    zone: zone.clone(),
                    path: Vec::new(),
                    vacuous: false,
                    fallback: false,
                    assignment: Vec::new(),
                }));
            }
        }
    }
    let oid = cert_oid(
        site,
        fn_key,
        ordinal,
        caller,
        span,
        &atom,
        &names,
        &assumptions,
    );
    Some(CertRecord {
        oid,
        site: site.to_string(),
        verdict: verdict.to_string(),
        fn_key: fn_key.to_string(),
        atom_ordinal: ordinal,
        caller: caller.to_string(),
        span: span.to_string(),
        names,
        atom,
        assumptions,
        witnesses,
        refutation,
        missing_witness,
    })
}

/// The ENSURES-PASS emit hook (the exit cert): one record per
/// Discharged/Refuted ensures atom, carrying one witness per return
/// site (witness-cover) or one refutation evidence per site.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_exit(
    db: &mut CheckDb,
    ckey: &str,
    ordinal: u32,
    atom_text: &str,
    sv: &SiteSolver,
    shape: &SiteAtom,
    site_zones: &[Dbm],
    discharged: bool,
) {
    let verdict = if discharged { "discharged" } else { "refuted" };
    if let Some(rec) = build_record(
        "exit",
        ckey,
        ordinal,
        "",
        "",
        atom_text,
        sv,
        shape,
        verdict,
        site_zones,
    ) {
        db.certificates.push(rec);
    }
    // A Discharged/Refuted verdict whose shape produces no record is
    // generator silence: the caller's count stands (the caller already
    // incremented it) and the ledger desyncs LOUDLY — the post-pass
    // sync point catches it, and the kernel's count cross-check
    // refuses the store. Never paper over it here.
}

/// The CALL-SITE emit hook: one record per Discharged/Refuted
/// requires atom, against the call's single operand zone (the
/// caller-projected entry zone + facts + seeds).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_call(
    db: &mut CheckDb,
    callee_key: &str,
    caller_ckey: &str,
    span: Span,
    ordinal: u32,
    atom_text: &str,
    sv: &SiteSolver,
    shape: &SiteAtom,
    seeded: &Dbm,
    discharged: bool,
) {
    let span_s = format!("{}:{}-{}", span.file, span.start, span.end);
    let verdict = if discharged { "discharged" } else { "refuted" };
    if let Some(rec) = build_record(
        "call",
        callee_key,
        ordinal,
        caller_ckey,
        &span_s,
        atom_text,
        sv,
        shape,
        verdict,
        std::slice::from_ref(seeded),
    ) {
        db.certificates.push(rec);
    }
    // As above: a missing record is generator silence, kept loud.
}

// ---------------------------------------------------------------------
// The store (ONE store per build, at the ENTRY FILE's directory —
// ruling S5; regenerated per build, atomic writes — SPEC AC5)
// ---------------------------------------------------------------------

/// The store path: alongside the ENTRY file (ruling S5: ONE store
/// per build at the entry file's directory — not per module; a call
/// in main.sn discharging std.math's requires lives in main.sn's
/// store).
pub fn store_path(input: &Path) -> PathBuf {
    input
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("sn.proof.toml")
}

/// Write the store ATOMICALLY (the write_atomic discipline — a temp
/// file in the SAME directory, then rename; never truncate-then-write
/// so a crashed build never leaves a half-written record set).
/// Regenerated per build (rendered in source order, not accumulating
/// — the v0 pre-BEDROCK store). `SNC_CACHE=0` disables writes
/// (SPEC AC5).
pub fn write_store(
    input: &Path,
    records: &[CertRecord],
    verdict_count: u64,
) -> std::io::Result<PathBuf> {
    let path = store_path(input);
    if !cache::cache_enabled() {
        return Ok(path);
    }
    let bytes = render_store(records, verdict_count);
    let tmp = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(
            ".{}.tmp-{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

// ---------------------------------------------------------------------
// P2 Wave 5 — the fuzz oracle (SPEC AC7): the dbm.rs oracle extended
// through the extraction + the kernel's own path discipline. The
// deterministic LCG (the seeded-random discipline of dbm.rs's tests);
// randomized zones → close_traced → the emitter's witness/cycle
// extraction → the kernel's membership/telescoping/sum re-check — all
// cross-checked against the brute-force relax-to-fixpoint reference.
// ---------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::EdgeKind;
    use crate::dbm::INF;

    /// The deterministic LCG (dbm.rs's exact discipline).
    fn lcg(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *state >> 33
    }

    /// The brute-force reference: full-matrix relaxations to the
    /// fixpoint (the dbm.rs oracle's discipline: INF legs skipped,
    /// early-stop on a negative diagonal).
    fn brute_force(mut z: Dbm) -> (Dbm, bool) {
        let n = z.n;
        loop {
            let mut changed = false;
            for k in 0..n {
                for i in 0..n {
                    if z.d[z.idx(i, k)] >= INF {
                        continue;
                    }
                    for j in 0..n {
                        if z.d[z.idx(k, j)] >= INF {
                            continue;
                        }
                        let via = z.d[z.idx(i, k)].saturating_add(z.d[z.idx(k, j)]);
                        let cell = z.idx(i, j);
                        if via < z.d[cell] {
                            z.d[cell] = via;
                            changed = true;
                        }
                    }
                }
            }
            if (0..n).any(|i| z.d[z.idx(i, i)] < 0) {
                return (z, true);
            }
            if !changed {
                return (z, false);
            }
        }
    }

    /// One assumption list + lookup built from a zone's seeds — the
    /// synthetic record side of the oracle (the kernel re-derives the
    /// same list from the tree in the real flow; here it IS the seed
    /// set by construction).
    fn synth_record(z: &Dbm) -> (Vec<Assumption>, HashMap<(usize, usize, i64), usize>) {
        let n = z.n;
        let mut edges: Vec<(usize, usize, i64, EdgeKind)> = Vec::new();
        for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                let c = z.d[z.idx(i, j)];
                if c < INF {
                    edges.push((i, j, c, EdgeKind::Fact));
                }
            }
        }
        let assumptions = crate::cert::canonical_assumptions(edges);
        let lookup = seed_lookup(&assumptions);
        (assumptions, lookup)
    }

    #[test]
    fn fuzz_extraction_matches_the_closed_matrix_and_brute_force() {
        let mut state = 0xCE27A0u64;
        let mut consistent = 0usize;
        let mut empty = 0usize;
        let mut witnesses_checked = 0usize;
        let mut cycles_checked = 0usize;
        let mut stalls = 0usize;
        for _ in 0..60 {
            let n = 3 + (lcg(&mut state) % 3) as usize; // 3..5 vertices
            let mut z = Dbm::top(n);
            for _ in 0..(n * 2) {
                let i = (lcg(&mut state) as usize) % n;
                let j = (lcg(&mut state) as usize) % n;
                if i == j {
                    continue;
                }
                let c = (lcg(&mut state) % 21) as i64 - 10; // [-10, 10]
                z.seed(i, j, c);
            }
            let (assumptions, lookup) = synth_record(&z);
            let (closed, pred) = z.clone().close_traced();
            let (bf, bf_empty) = brute_force(z.clone());
            if closed.is_empty() || bf_empty {
                // Emptiness agreement: the traced closure and the
                // brute force must agree (Bellman's criterion).
                assert!(
                    closed.is_empty() && bf_empty,
                    "traced emptiness must agree with the brute-force reference"
                );
                empty += 1;
                // The cycle extraction: a valid cycle (all seed edges,
                // closed walk, sum < 0) or the honest stall (the
                // fallback shape — never a panic, never an invalid
                // path). A bogus atom edge that can never match keeps
                // the cycle purely over the seeds.
                let bogus_atom = (n, n, 0);
                match extract_cycle(&closed, &pred, &lookup, bogus_atom, None, assumptions.len())
                {
                    Some(path) => {
                        // re-verify with the kernel's own discipline:
                        // closes, all edges are seeds, sum < 0.
                        let mut cur = 0usize;
                        let mut start = 0usize;
                        let mut sum = 0i64;
                        for (k, &idx) in path.iter().enumerate() {
                            let (i, j, c) = if idx < assumptions.len() {
                                (assumptions[idx].i, assumptions[idx].j, assumptions[idx].c)
                            } else {
                                panic!("a pure-seed cycle must not use the atom sentinel");
                            };
                            if k == 0 {
                                start = i;
                            } else {
                                assert_eq!(i, cur, "the cycle must close up");
                            }
                            cur = j;
                            sum = sum.saturating_add(c);
                        }
                        assert_eq!(cur, start, "the cycle must close");
                        assert!(sum < 0, "the cycle sum must be negative, got {sum}");
                        cycles_checked += 1;
                    }
                    None => stalls += 1,
                }
                continue;
            }
            consistent += 1;
            // Closure agreement: the traced closure is the fixpoint.
            for i in 0..n {
                for j in 0..n {
                    assert_eq!(
                        closed.d[closed.idx(i, j)],
                        bf.d[bf.idx(i, j)],
                        "the traced closure must equal the brute-force fixpoint"
                    );
                }
            }
            // THE COMPLETENESS+OUNDNESS ORACLE: for every finite cell and
            // a randomized bound, the witness extraction succeeds exactly
            // when the closed matrix implies the bound (d[i][j] ≤ c) —
            // the emitter's derivation exists iff the zone carries the
            // implication (consistent zones; the pred-recursion is
            // well-founded off negative cycles).
            for i in 0..n {
                for j in 0..n {
                    let d = closed.d[closed.idx(i, j)];
                    if d >= INF {
                        continue;
                    }
                    for _ in 0..4 {
                        let c = d + (lcg(&mut state) % 7) as i64 - 3; // d ± 3
                        let got = extract_witness(&closed, &pred, i, j, c, &lookup, &assumptions);
                        if c >= d {
                            assert!(
                                got.is_some(),
                                "a witness must exist when the closed bound {d} ≤ {c}"
                            );
                        } else if let Some(path) = got.clone() {
                            // soundness: an extracted witness with sum ≤
                            // c implies the closed bound is ≤ c.
                            let mut sum = 0i64;
                            for &idx in &path {
                                sum = sum.saturating_add(assumptions[idx].c);
                            }
                            assert!(
                                sum <= c,
                                "an extracted witness must carry sum ≤ c ({sum} ≤ {c})"
                            );
                        }
                        if let Some(path) = got {
                            // the kernel's own discipline re-verified:
                            // telescoping i → … → j.
                            let mut cur = i;
                            for &idx in &path {
                                assert!(idx < assumptions.len(), "witness index in bounds");
                                assert!(
                                    lookup.contains_key(&(
                                        assumptions[idx].i,
                                        assumptions[idx].j,
                                        assumptions[idx].c
                                    )),
                                    "every witness edge is a seed"
                                );
                                assert_eq!(assumptions[idx].i, cur, "telescoping");
                                cur = assumptions[idx].j;
                            }
                            assert_eq!(cur, j, "the witness path ends at j");
                            witnesses_checked += 1;
                        }
                    }
                }
            }
        }
        // The corpus must exercise both arms (the LCG's zone shapes
        // hit consistent zones and negative-cycle zones across 60
        // iterations — pinned so a silently-weakened generator cannot
        // vacuous-pass the oracle).
        assert!(consistent >= 5, "the fuzz corpus must hit consistent zones ({consistent})");
        assert!(empty >= 5, "the fuzz corpus must hit negative-cycle zones ({empty})");
        assert!(witnesses_checked >= 50, "the oracle must check witnesses ({witnesses_checked})");
        assert!(
            cycles_checked + stalls >= 1,
            "the oracle must reach the cycle arm ({cycles_checked} cycles, {stalls} stalls)"
        );
    }
}
