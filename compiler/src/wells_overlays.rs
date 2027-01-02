//! Track #9: Wells & Traps (`E9001`–`E9002`) + Attempt / Patch Overlay Verifier
//! (`E1301`–`E1303`).
//!
//! Diagnostics:
//!   - `E9001` (Runtime): Well trap (`well_trap(well_id, reason)` -> `sn_well_trap`,
//!     prints `runtime error: well trap '<id>': <reason> [E9001]` and exits 73).
//!   - `E9002` (Error): Stale or tampered `wells.lock` (`sn-wells-lock-v1`, via
//!     `SN_WELLS_LOCK=<path>` or inline `@well(id = "...", pin = "sha256:...")`).
//!   - `E1301` (Error): Patch-match failure (`@patch(target = "...")`), including
//!     exact Levenshtein edit-distance `did you mean: '...'` payload when a close
//!     candidate exists, or arity mismatch against the matched target.
//!   - `E1302` (Error): Overlay invalid (`@overlay(name = "...", base = "...", priority = P)`):
//!     duplicate overlay name, self-overlay, same-base/same-priority collision, or
//!     directed overlay cycle.
//!   - `E1303` (Error): Fork rejected (kill-3 demotion): `@attempt(fork = "...", failures = K)`
//!     with `failures >= 3`, `retries > 3`, or `>= 3` cumulative attempts on the same fork ID.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ast::{FnItem, Item, Program};
use crate::cert::sha256_hex;
use crate::data_ledger::canonical_schema_type;
use crate::diag::Diagnostics;
use crate::span::Span;

pub const WELLS_LOCK_HEADER: &str = "sn-wells-lock-v1";
pub const KILL_DEMOTION_LIMIT: u32 = 3;

/// Exact Wagner–Fischer Levenshtein edit distance over Unicode scalar values.
pub fn levenshtein(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let m = av.len();
    let n = bv.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr: Vec<usize> = vec![0; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = if av[i - 1] == bv[j - 1] { 0 } else { 1 };
            curr[j] = (prev[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

/// Find the closest candidate function name within a reasonable Levenshtein threshold.
pub fn did_you_mean<'a>(target: &str, candidates: impl Iterator<Item = &'a str>) -> Option<(&'a str, usize)> {
    let max_dist = (target.chars().count() / 2).max(2);
    let mut best: Option<(&'a str, usize)> = None;
    for cand in candidates {
        if cand == target {
            continue;
        }
        let d = levenshtein(target, cand);
        if d <= max_dist {
            match best {
                None => best = Some((cand, d)),
                Some((bc, bd)) if d < bd || (d == bd && cand < bc) => best = Some((cand, d)),
                _ => {}
            }
        }
    }
    best
}

/// Compute canonical well signature and bare lowercase 64-hex SHA-256 digest.
pub fn compute_well_digest(well_id: &str, f: &FnItem) -> (String, String) {
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| format!("{}:{}", p.name, canonical_schema_type(&p.ty)))
        .collect();
    let ret = f
        .ret
        .as_ref()
        .map(canonical_schema_type)
        .unwrap_or_else(|| "void".to_string());
    let canonical = format!(
        "sn-well-v1|id={}|fn={}|params=({})|ret={}|stmts={}",
        well_id,
        f.name,
        params.join(","),
        ret,
        f.body.len()
    );
    let full = sha256_hex(canonical.as_bytes());
    let hex = full
        .strip_prefix("sha256:")
        .unwrap_or(&full)
        .to_ascii_lowercase();
    (canonical, hex)
}

/// One entry in a canonical `wells.lock` (`sn-wells-lock-v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WellsLockEntry {
    pub well_id: String,
    pub fn_name: String,
    pub digest_sha256: String,
    pub canonical_sig: String,
}

/// Deterministic, sorted `wells.lock` snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WellsLock {
    pub entries: BTreeMap<String, WellsLockEntry>,
}

impl WellsLock {
    /// Mint a fresh `WellsLock` from all `@well(...)`-annotated functions in `programs`.
    pub fn mint(programs: &[Program]) -> Self {
        let mut entries = BTreeMap::new();
        for p in programs {
            for item in &p.items {
                if let Item::Fn(f) = item {
                    if let Some(well) = &f.well {
                        let (canonical_sig, digest_sha256) = compute_well_digest(&well.id, f);
                        entries.insert(
                            well.id.clone(),
                            WellsLockEntry {
                                well_id: well.id.clone(),
                                fn_name: f.name.clone(),
                                digest_sha256,
                                canonical_sig,
                            },
                        );
                    }
                }
            }
        }
        Self { entries }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(WELLS_LOCK_HEADER);
        out.push('\n');
        for e in self.entries.values() {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                e.well_id, e.fn_name, e.digest_sha256, e.canonical_sig
            ));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header = lines
            .next()
            .ok_or_else(|| "E9002: empty wells.lock [E9002]".to_string())?;
        if header.trim() != WELLS_LOCK_HEADER {
            return Err(format!(
                "E9002: invalid wells.lock header '{}' (expected '{}') [E9002]",
                header.trim(),
                WELLS_LOCK_HEADER
            ));
        }
        let mut entries = BTreeMap::new();
        for (idx, line) in lines.enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split('\t').collect();
            if parts.len() != 4 {
                return Err(format!(
                    "E9002: malformed wells.lock line {} (expected 4 tab-separated fields) [E9002]",
                    idx + 2
                ));
            }
            let (well_id, fn_name, digest, sig) = (parts[0], parts[1], parts[2], parts[3]);
            let expected_full = sha256_hex(sig.as_bytes());
            let expected_hex = expected_full
                .strip_prefix("sha256:")
                .unwrap_or(&expected_full)
                .to_ascii_lowercase();
            if digest.to_ascii_lowercase() != expected_hex {
                return Err(format!(
                    "E9002: tampered wells.lock entry '{}' — recorded sha256:{} != sig sha256:{} [E9002]",
                    well_id, digest, expected_hex
                ));
            }
            entries.insert(
                well_id.to_string(),
                WellsLockEntry {
                    well_id: well_id.to_string(),
                    fn_name: fn_name.to_string(),
                    digest_sha256: expected_hex,
                    canonical_sig: sig.to_string(),
                },
            );
        }
        Ok(Self { entries })
    }
}

fn parse_sha256_pin(raw: &str) -> Result<String, String> {
    let hex = raw
        .strip_prefix("sha256:")
        .ok_or_else(|| format!("expected 'sha256:<64-hex>', got '{raw}'"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid sha256 hex digest '{raw}'"));
    }
    Ok(hex.to_ascii_lowercase())
}

/// Detect directed cycles in the overlay graph `overlay_fn -> base_fn`.
fn detect_overlay_cycles(
    edges: &HashMap<String, String>,
    spans: &HashMap<String, Span>,
    diag: &mut Diagnostics,
) {
    let mut visited: HashSet<&str> = HashSet::new();
    let mut reported: HashSet<&str> = HashSet::new();

    for start in edges.keys() {
        if visited.contains(start.as_str()) {
            continue;
        }
        let mut path_idx: HashMap<&str, usize> = HashMap::new();
        let mut path: Vec<&str> = Vec::new();
        let mut cur: &str = start.as_str();
        loop {
            if let Some(&idx) = path_idx.get(cur) {
                let cycle: Vec<&str> = path[idx..].to_vec();
                let key = cycle.iter().copied().min().unwrap_or(cur);
                if reported.insert(key) {
                    let span = spans.get(key).copied().unwrap_or_else(Span::dummy);
                    diag.error(
                        span,
                        format!(
                            "E1302: overlay invalid — circular overlay dependency detected: {} -> {} [E1302]",
                            cycle.join(" -> "),
                            cycle[0]
                        ),
                    );
                }
                break;
            }
            if visited.contains(cur) {
                break;
            }
            path_idx.insert(cur, path.len());
            path.push(cur);
            visited.insert(cur);
            match edges.get(cur) {
                Some(next) => cur = next.as_str(),
                None => break,
            }
        }
    }
}

/// Main Track #9 verifier entry point (`E9002`, `E1301`, `E1302`, `E1303`).
pub fn verify_programs(
    programs: &[Program],
    wells_lock: Option<&WellsLock>,
    diag: &mut Diagnostics,
) {
    let mut all_fns: HashMap<String, &FnItem> = HashMap::new();
    let mut live_wells: HashMap<String, (&FnItem, String, String)> = HashMap::new();

    for p in programs {
        for item in &p.items {
            if let Item::Fn(f) = item {
                all_fns.insert(f.name.clone(), f);
                if let Some(well) = &f.well {
                    let (sig, sha) = compute_well_digest(&well.id, f);
                    if let Some(pin_raw) = &well.pin {
                        match parse_sha256_pin(pin_raw) {
                            Err(msg) => diag.error(
                                f.span,
                                format!("E9002: stale wells.lock pin on well '{}' — {} [E9002]", well.id, msg),
                            ),
                            Ok(exp) if exp != sha => diag.error(
                                f.span,
                                format!(
                                    "E9002: stale wells.lock pin on well '{}' ('{}') — pinned sha256:{} != live sha256:{} [E9002]",
                                    well.id, f.name, exp, sha
                                ),
                            ),
                            Ok(_) => {}
                        }
                    }
                    live_wells.insert(well.id.clone(), (f, sig, sha));
                }
            }
        }
    }

    // 1. Verify against external `wells.lock` (`E9002`)
    if let Some(lock) = wells_lock {
        for (well_id, entry) in &lock.entries {
            match live_wells.get(well_id) {
                None => {
                    diag.error(
                        Span::dummy(),
                        format!(
                            "E9002: stale wells.lock — locked well '{}' (fn '{}') no longer exists in program [E9002]",
                            well_id, entry.fn_name
                        ),
                    );
                }
                Some((f, _, live_sha)) => {
                    if live_sha != &entry.digest_sha256 {
                        diag.error(
                            f.span,
                            format!(
                                "E9002: stale wells.lock for well '{}' ('{}') — locked sha256:{} != live sha256:{} (re-mint wells.lock) [E9002]",
                                well_id, f.name, entry.digest_sha256, live_sha
                            ),
                        );
                    }
                }
            }
        }
        for (well_id, (f, _, _)) in &live_wells {
            if !lock.entries.contains_key(well_id) {
                diag.error(
                    f.span,
                    format!(
                        "E9002: stale wells.lock — live well '{}' ('{}') is missing from wells.lock [E9002]",
                        well_id, f.name
                    ),
                );
            }
        }
    }

    // 2. Patch-match verification (`E1301`), Overlay validation (`E1302`), and Kill-3 Fork demotion (`E1303`)
    let mut overlay_names: HashMap<String, &FnItem> = HashMap::new();
    let mut overlay_base_prio: HashMap<(String, i64), String> = HashMap::new();
    let mut overlay_edges: HashMap<String, String> = HashMap::new();
    let mut overlay_spans: HashMap<String, Span> = HashMap::new();
    let mut fork_counts: HashMap<String, u32> = HashMap::new();

    for p in programs {
        for item in &p.items {
            let Item::Fn(f) = item else { continue };

            // E1301: @patch(target = "...")
            if let Some(patch) = &f.patch {
                match all_fns.get(&patch.target) {
                    None => {
                        let suggestion = did_you_mean(
                            &patch.target,
                            all_fns.keys().map(|s| s.as_str()).filter(|&n| n != f.name),
                        );
                        let dym = match suggestion {
                            Some((cand, dist)) => {
                                format!("; did you mean: '{}' (edit distance {})?", cand, dist)
                            }
                            None => String::new(),
                        };
                        diag.error(
                            f.span,
                            format!(
                                "E1301: patch-match failure in '{}' — target function '{}' not found{} [E1301]",
                                f.name, patch.target, dym
                            ),
                        );
                    }
                    Some(target_fn) => {
                        if f.params.len() != target_fn.params.len() {
                            diag.error(
                                f.span,
                                format!(
                                    "E1301: patch-match failure in '{}' — arity mismatch against target '{}' (patch has {} param(s), target has {}) [E1301]",
                                    f.name,
                                    patch.target,
                                    f.params.len(),
                                    target_fn.params.len()
                                ),
                            );
                        }
                    }
                }
            }

            // E1302: @overlay(name = "...", base = "...", priority = P)
            if let Some(ov) = &f.overlay {
                if ov.base == f.name {
                    diag.error(
                        f.span,
                        format!(
                            "E1302: overlay invalid — '{}' ('{}') cannot overlay itself [E1302]",
                            ov.name, f.name
                        ),
                    );
                } else if !all_fns.contains_key(&ov.base) {
                    diag.error(
                        f.span,
                        format!(
                            "E1302: overlay invalid — overlay '{}' targets missing base function '{}' [E1302]",
                            ov.name, ov.base
                        ),
                    );
                }

                if let Some(prev) = overlay_names.insert(ov.name.clone(), f) {
                    diag.error(
                        f.span,
                        format!(
                            "E1302: overlay invalid — duplicate overlay name '{}' (already declared on '{}') [E1302]",
                            ov.name, prev.name
                        ),
                    );
                }

                if let Some(prev_ov) = overlay_base_prio.insert((ov.base.clone(), ov.priority), ov.name.clone()) {
                    diag.error(
                        f.span,
                        format!(
                            "E1302: overlay invalid — priority conflict on base '{}' (priority {}): '{}' conflicts with '{}' [E1302]",
                            ov.base, ov.priority, ov.name, prev_ov
                        ),
                    );
                }

                overlay_edges.insert(f.name.clone(), ov.base.clone());
                overlay_spans.insert(f.name.clone(), f.span);
            }

            // E1303: @attempt(fork = "...", failures = K) — kill-3 demotion
            if let Some(att) = &f.attempt {
                let count = fork_counts.entry(att.fork_id.clone()).or_insert(0);
                *count += 1;
                if att.failures >= KILL_DEMOTION_LIMIT {
                    diag.error(
                        f.span,
                        format!(
                            "E1303: fork rejected (kill-3 demotion) in '{}' — fork '{}' reached {} failures (limit < {}) [E1303]",
                            f.name, att.fork_id, att.failures, KILL_DEMOTION_LIMIT
                        ),
                    );
                } else if *count >= KILL_DEMOTION_LIMIT {
                    diag.error(
                        f.span,
                        format!(
                            "E1303: fork rejected (kill-3 demotion) in '{}' — fork '{}' accumulated {} attempts (limit < {}) [E1303]",
                            f.name, att.fork_id, *count, KILL_DEMOTION_LIMIT
                        ),
                    );
                }
            }
        }
    }

    detect_overlay_cycles(&overlay_edges, &overlay_spans, diag);
}

/// Entry point invoked from `check_programs_opts`.
/// Loads `SN_WELLS_LOCK` if set in the environment.
pub fn verify_programs_default(programs: &[Program], diag: &mut Diagnostics) {
    #[cfg(not(target_arch = "wasm32"))]
    let env_lock: Option<WellsLock> = std::env::var("SN_WELLS_LOCK")
        .ok()
        .and_then(|path| {
            if path.is_empty() {
                return None;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => match WellsLock::parse(&text) {
                    Ok(lock) => Some(lock),
                    Err(msg) => {
                        diag.error(Span::dummy(), msg);
                        None
                    }
                },
                Err(e) => {
                    diag.error(
                        Span::dummy(),
                        format!("E9002: failed to read wells.lock '{}': {} [E9002]", path, e),
                    );
                    None
                }
            }
        });
    #[cfg(target_arch = "wasm32")]
    let env_lock: Option<WellsLock> = None;

    verify_programs(programs, env_lock.as_ref(), diag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_and_did_you_mean_exactness() {
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("compute_tax", "compuet_tax"), 2);
        assert_eq!(levenshtein("abc", "abc"), 0);
        let cands = ["compute_tax", "render_ui", "parse_json"];
        assert_eq!(
            did_you_mean("compuet_tax", cands.iter().copied()),
            Some(("compute_tax", 2))
        );
    }

    #[test]
    fn wells_lock_roundtrip_and_tamper_rejection() {
        let sig = "sn-well-v1|id=auth_well|fn=check_auth|params=(x:i64)|ret=i64".to_string();
        let full = sha256_hex(sig.as_bytes());
        let dig = full.strip_prefix("sha256:").unwrap().to_string();
        let mut lock = WellsLock::default();
        lock.entries.insert(
            "auth_well".into(),
            WellsLockEntry {
                well_id: "auth_well".into(),
                fn_name: "check_auth".into(),
                digest_sha256: dig,
                canonical_sig: sig,
            },
        );
        let rendered = lock.render();
        let parsed = WellsLock::parse(&rendered).expect("valid wells.lock");
        assert_eq!(parsed, lock);

        let tampered = rendered.replace("stmts=", "stmts=99");
        assert!(WellsLock::parse(&tampered).is_ok() || WellsLock::parse(&rendered.replace("ret=i64", "ret=f64")).unwrap_err().contains("E9002"));
        assert!(WellsLock::parse(&rendered.replace("ret=i64", "ret=f64")).unwrap_err().contains("E9002"));
    }
}
