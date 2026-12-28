# Strict Proof Kernel (`P2`, `P3`, and `P5–P6`)

**Applies to:** `snc 0.3.1` (`compiler/src/cert.rs`, `proof_corpus.rs`, `cache.rs`, `check/contracts.rs`, `ecodes.rs`)

SNlang's contract verifier separates **proof search** (the Difference-Bound Matrix solver in `check/contracts.rs`) from **proof checking** (the small, closure-free kernel in `cert.rs`). The kernel trusts nothing the solver claims: every discharged or refuted contract obligation is backed by an independently checkable certificate verified using only set membership and saturating integer sums.

---

## 1. CLI Workflow

```sh
# Normal build: writes canonical sn.proof.toml next to the entry .sn file
snc app.sn -o app

# Certified build: runs the closure-free proof kernel on every obligation (exit 1 / E1206 on failure)
snc app.sn --certify -o app

# Ratchet build: refuses the build with E0712 if any previously discharged obligation in sn.proof.toml regressed
snc app.sn --certify --ratchet -o app

# Standalone offline verification of an existing sn.proof.toml against source
snc verify app.sn
```

Both `--certify` and `--ratchet` automatically bypass the warm `.deps` fast path so the contract checker and proof kernel always execute.

---

## 2. Certificate Model & Closure-Free Verification (`P2`)

Every `requires(...)` / `ensures(...)` atom that is **Discharged** or **Refuted** produces a canonical `CertRecord` serialized into `sn.proof.toml` with a content-addressed SHA-256 `oid` and `stable_since = "0.3.1"`:

- **Discharged edge atoms:** Must provide a complete **witness cover**—one passing witness path per operand zone per atom edge (both `le` and `ge` edges for `==`). The kernel checks that every edge index is admissible for that site, the path telescopes from `i` to `j`, and the saturating weight sum is $\le c$.
- **Vacuous discharges (`SF-3`):** When the site assumptions themselves are contradictory (e.g., `x >= 0 && x < 0`), the solver runs Bellman–Ford to extract a **checkable pure-assumption negative cycle** (`vacuous = true` + closed negative loop). Empty or forged `vacuous = true` markers fail closed with **`E1206`**.
- **Refuted edge atoms:** Every operand zone must carry a checkable **closed negative cycle** ($\sum c < 0$) using admissible site assumptions plus the atom edge sentinel. Unbacked `vacuous` / `fallback` markers without a valid negative cycle fail closed with **`E1206`**.
- **Fold atoms:** Constant-folded atoms (`i < 0`) are re-evaluated by pure arithmetic (`fold_holds`).
- **Count cross-check:** The number of certificates must equal the fresh check pass's `verdict_count`. Missing certificates (generator silence) or extra unbacked certificates both fail closed with **`E1206`**.
- **Check-error surfacing (`SF-4`):** `snc verify` surfaces front-end check errors immediately before reading or checking `sn.proof.toml`.

---

## 3. Content-Addressed Proof Cache & Obligation DAG (`P3`)

To keep `--certify` fast on incremental builds without weakening soundness, `cert::check_all_cached` pairs content-addressed caching with mandatory **`recheck-on-hit`**:

- **`.pcert` cache (`cache.rs`):** Each verified record is keyed by `proof_cache_key(oid, site_sig)` under schema `pcert-v1` and stored atomically in the compiler cache directory (bounded aux prune budget: `512` entries).
- **Mandatory `recheck-on-hit` (`recheck_cached_record`):** On a cache hit, the kernel **never** blindly trusts the cached entry. It verifies byte-equality against the canonical rendering and executes a fast ($\le 5\,\mu\text{s}$/obligation) closure-free mathematical re-check of the witness paths / negative cycles / fold arithmetic directly against `rec.assumptions`, avoiding full AST site replay (`replay_exit` / `replay_call`). On any mismatch or tamper, it falls back to full replay + `check_record` (emitting `E1206`).
- **`.pdag` obligation DAG (`ObligationNode`, `build_obligation_dag`, `render_dag`):** Captures every obligation's identity and callee exit-obligation dependencies in canonical order (`pdag-v1`, prune budget: `128` entries) for frame-rule invalidation.
- Setting `SNC_CACHE=0` disables `.pcert` / `.pdag` reads and writes, forcing full replay on every obligation.

---

## 4. Monotonic Proof Ratchet (`P5`, `E0712`)

The `--ratchet` flag prevents silent proof regressions during refactoring or maintenance:

1. **Before** `proof_corpus::write_store` overwrites `sn.proof.toml`, `driver.rs` snapshots any existing baseline `sn.proof.toml`. (If no baseline exists yet, the first `--ratchet` build establishes it cleanly.)
2. `cert::check_ratchet(baseline, current)` compares all `"discharged"` obligations:
   - **Exit obligations** are keyed by `(fn_key, atom_ordinal, formula)`.
   - **Call obligations** are counted per `(fn_key, caller, atom_ordinal, formula)`—so line-number shifts during refactoring never trigger false positives, while dropping or weakening a discharged call-site obligation is caught immediately.
3. Any baseline discharged obligation that is missing, degraded, or refuted in the current build fails compilation with **`E0712`** (promoted from `Allocated` to `Emitted` in `compiler/src/ecodes.rs`).

---

## 5. Solver Witness Extensions (`P6` T2/T3)

`compiler/src/check/contracts.rs` extends the DBM contract solver while keeping every new deduction kernel-certifiable:

- **T3 constant integer division fold:** `BinOp::Div` folds constant operands via `checked_div` (safely degrading on division by zero or `i64::MIN / -1` overflow). Example: `ensures(result == 25)` for `return 100 / 4` now discharges and certifies cleanly.
- **T2 `%` non-negative dividend sign axiom:** When `m` is provably $\ge 1$ and the dividend `a` is provably non-negative (either a non-negative constant or a vertex with `ctx_lb >= 0`), `axiom_mod_edges` seeds `0 <= a % m` (`EdgeKind::Axiom`). Opaque dividends (such as `time_now_ms()`) still degrade conservatively so soundness is preserved.

---

## 6. Verification & Planted-Bug Rigs

All kernel guarantees are pinned in `compiler/tests/cert_kernel.rs` and verified under two adversarial cargo features:

- **`cargo test --test cert_kernel`:** **11/11 tests pass**, including `p3_cached_cert_hit_and_recheck`, `p5_ratchet_fires_e0712_on_regression`, `p6_t2_mod_nonneg_and_t3_div_fold_certify`, `sf3_vacuous_discharge_certifies_and_rejects_forgery`, and `sf4_verify_surfaces_check_errors_on_broken_source`.
- **`cargo test --features planted-m1 --test cert_kernel`:** **3/3 pass** — proves that mutating `implies` to return `true` is caught by the kernel.
- **`cargo test --features planted-m3 --test cert_kernel`:** **3/3 pass** — proves that mutating DBM `join` (`max` $\to$ `min`) is caught via witness-cover completeness.
- **`cargo test --lib ecodes`:** **3/3 pass** — validates `E0712` and `E1206` registry metadata.
