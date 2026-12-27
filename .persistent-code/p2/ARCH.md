# ARCH — P2: the strict proof kernel core cut (v2 — post-critique B1-B7, S1-S8)

Anchors: `.persistent-code/p2/CONTEXT_MAP_HEAD.md` (~230 verified). Seed: v2_01 (binding).
v1 → v2: 7 blockers + 8 should-fixes folded. Delta markers **[B#]**.

## Component map (revised per B7)

```
compiler/src/dbm.rs           + Dbm::close_traced() (~40 LOC opt-in pred-walk) **[B3]**
compiler/src/check/contracts.rs  + emit hooks at the two verdict walks (~120 LOC) **[B3]**
compiler/src/cert.rs           NEW — the closure-free kernel check steps (~400-700 LOC)
compiler/src/proof_corpus.rs    NEW — emitters + OID + store (~500-700 LOC, wasm32-gated)
compiler/src/driver.rs          + CompileOptions.certify, pre=None bypass, post-check
                                 kernel invocation, store write (~30 LOC) **[B7]**
compiler/src/main.rs            + Cmd::Verify + --certify flag (~40 LOC)
compiler/src/ecodes.rs          + E1206 entry (flipping from Allocated to Emitted)
compiler/tests/cert_kernel.rs   NEW — kernel unit tests + planted-bug rig + fuzz gate
examples/contract_join_discharge.sn  NEW — the multi-return-site join corpus entry **[B5]**
compiler/src/lib.rs            + (nothing — proof_corpus wasm32-gated in check/mod.rs)
```

## Design rulings (v2 — all context-map open questions + critique findings resolved)

1. **[B2] Kernel re-derivation input contract — THE ruling.** `snc verify <entry.sn>` (NOT `<record>`): the CLI re-parses the source (`load_recursive` + parse), runs the trusted front half (`check_programs_opts` into a scratch `Diagnostics` — E0701 etc. discarded per S7), then the kernel re-runs `contract_collect_fn` + `contract_build_ctx` **into scratch tables** (scratch `ZoneMemo`, scratch `Diagnostics`) for each contracted fn. The kernel re-seeds a fresh `SiteSolver` per verdict site (the same `SiteSolver::new` + `resolve` flow the generator used) and produces its OWN edge list; the cert's assumption list must match the kernel's re-derived list exactly. **"Closure-free" refers to the CHECK steps only** (membership + saturating sums, no closure, no memo in the kernel's checks); re-derivation legitimately uses one unmemoized closure per contracted fn (the `contract_build_ctx` entry zone). **The cert record carries**: callee key, caller key, call-site span (for call sites) / fn name + return-site ordinal (for exit), and a vertex-name table (`Vec<String>` matching the SiteSolver's `names` field order). Without these the kernel cannot identify which fn's context to rebuild.

2. **[B1] The count cross-check — a generator-side emission invariant (S4).** `db.verdict_count: u64` incremented at BOTH `contract_verdict` call sites (the ensures pass and the call-site walk) for every Discharged/Refuted verdict (NOT Degraded). The emitter's post-pass sync point (end of `check_programs_opts`) asserts `db.certificates.len() == db.verdict_count as usize`. `goal_report` is a deduped VIEW and stays out of the kernel entirely. Discharged-without-cert = E1203 (generator silence); cert-without-verdict = E1206.

3. **[B3] Emitter data retention — the complete edge capture.** `SiteSolver` gains `retained_edges: Vec<(usize, usize, i64, EdgeKind)>` where `EdgeKind = Seed | Ctx | Fact | Axiom | Binding | Join`. Capture points (ALL five kinds):
   - `Seed/Fact/Axiom`: the existing `seed`/`seed_lb`/`seed_ub` sites tag into BOTH `edges` (drained as today) and `retained_edges`.
   - `Ctx`: **inside `finish()`** (:1108-1122) — the context projection loop tags each projected cell as `Ctx` into `retained_edges` (this is the HashMap-iteration site the canonical sort must fix per B6).
   - `Binding`: the per-return-site loop (:1495-1515) — each `z.seed(ridx, vi, k)` and `z.seed(vi, ridx, -k)` also pushes `(ridx, vi, k, Binding)` into a per-site edge list that rides alongside the site's traced zone.
   - `Join`: the join of per-site zones produces no new EDGES (it's a cellwise max); the cert records one witness PER OPERAND SITE (witness-cover), not a path through the joined matrix.

   **Per-site zones and traces are retained** (B3(b)): the ensures pass retains `(per_site_zone_traced, per_site_edges)` for each return site inside the join loop; Discharged exit certs carry one witness per site (each site's path through its own traced zone); Refuted exit certs carry one cycle PER SITE (each site's conjoined zone is independently empty — the honest shape, not a mixed-site walk over the joined zone).

4. **[B4] `close_traced` + the negative-cycle extraction.** `Dbm::close_traced(&mut self) -> (Dbm, Vec<usize>)` — the FW loop with `pred[cell] = k` on improving triples; **returns the closed matrix AND the pred matrix** (the caller keeps both). For Refuted: the emitter replays `zone.conjoined(i, j, c)` with `close_traced` on the clone (deterministic: the same k-order, the same `||` evaluation order for Eq per S1); then the **bounded pred-walk**: ≤ n+1 steps from the negative diagonal `d[v][v] < 0`, extracting the closed walk by pigeonhole (the first repeated vertex closes the cycle), sum re-verified < 0, rotate-and-retry up to n times if the sum ≥ 0; **if the walk stalls or the cycle sum ≥ 0 after all retries, the fallback**: emit `cycle = []` + the satisfying assignment `w[v] = d[v][0]` from the PRE-CONJOIN site zone (not the empty conjoined zone) + a `fallback = true` marker; the kernel accepts a fallback cert ONLY via the assignment self-check (each seed edge `w[i] - w[j] <= c` verified). **Vacuous refutation** (the assumptions zone itself is empty — no satisfying assignment exists): emit `vacuous = true`; the kernel accepts vacuous as a valid refutation shape (the zone is trivially contradictory).

5. **[B6] Canonical order — every list in the format is sorted.** The assumptions list is sorted by `(kind_rank, i, j, c)` where kind_rank: Seed=0, Ctx=1, Fact=2, Axiom=3, Binding=4. Witness paths and cycle indices are re-indexed against the sorted list. The vertex-name table is the SiteSolver's `names` Vec (AST-walk order — deterministic by construction, NOT sorted; it defines the vertex indices and must be identical between emitter and kernel by construction of the replay). The TOML record's fields are rendered in a fixed order (the struct's declaration order); the assumptions array is rendered in the canonical sort. **Double-build byte-identity is an explicit AC** (the seed's test plan item 5, now SPEC AC5b).

6. **[B7] `--certify` wiring — the driver contract.** `CompileOptions.certify: bool` (driver.rs:23-44). When true: (a) `pre = None` (the `--coverage` bypass precedent, driver.rs:404-409 — the `.deps` fast path is skipped); (b) after `check_programs_opts` (driver.rs:470-476) and BEFORE the content-cache GET / `compile_mo` (the check pass runs once for the whole program; the `.mo` path is safe because the kernel invocation sits between check and lowering), the kernel runs on every emitted certificate; (c) on any kernel event: render E1206 through the `diag` error path → the build exits FAILURE(1); (d) the proof store ALWAYS writes (default builds too — it's a rendered artifact, not a gate; `--certify` only controls refusal). **Exit code on kernel refusal: 1** (the existing failure path — E1206 is an error diagnostic, not a separate exit code). Warm `.deps` builds skip check → the store is not regenerated (stale-by-design, same-source-identical — documented).

7. **[B5] The planted-bug rig — the honest corpus and the mechanism.** **New example `examples/contract_join_discharge.sn`**: a fn with TWO return sites (e.g., `fn classify(int x) -> int ensures(result >= 0) { if x > 0 { return x } return 0 }`) — the join path fires (`sites.len() == 2` → `j.join(&z)` at :1518), the honest-join verdict is Discharged, and a min-join mutation produces a *different* joined zone that the kernel's witness-cover re-check catches. The rig's assertion: **the M3 mutation (`max`→`min` at dbm.rs:178) seeded via a `#[cfg(feature="planted-m3")]` compile-time swap + `cargo test --features planted-m3` CI job; the NEW join example + the corpus examples that DO produce certificates (contract_discharge, contract_degrade, contract_degrade_fail, contract_ensures_degrade_fail) must produce E1206-diff vs the unmutated baseline per example** (the E0701 examples are E0701 in baseline — their diff is the verdict flip, not a "pass → fail"; the rig's assertion is per-example: "unmutated: expected verdict class; mutated: E1206 or verdict-flip"). **The no-witness arm**: when the verdict says Discharged but no seed path exists (exactly what M1/M3 produce), the emitter emits the cert with a `missing_witness = true` marker → the kernel rejects it with E1206 — **never skip, never panic, fail closed**. M1 (`implies` → `true`): same mechanism, `#[cfg(feature="planted-m1")]`, expected ≥3 of the examples flip.

8. **[S1] Eq witness pairing.** Eq-Discharged: 2 witnesses, 2 atom_edges (`edge_index(f, Le)` and `edge_index(f, Ge)`); witness k certifies atom_edges[k] (the pairing is positional). Eq-Refuted: the engine refutes via ONE conjoined direction (the `||` order at :1293 — `le` first); the cycle uses that ONE eq edge; the kernel checks membership against the re-derived set ∪ {that one eq edge}. The emitter replays the `le`-then-`ge` order to reproduce which conjoined zone was empty.

9. **[S2] OID tamper-hardening.** Context/assumption OIDs hash **sorted (vertex-name-i, vertex-name-j, c) triples** (with the B2 vertex-name table), NOT bare sorted values — positional information is preserved through the names.

10. **[S3] Budget boundaries.** The ≤5µs/obligation gate covers the CHECK steps only (parse + OID re-derivation + assumption matching + witness/cycle checks). Re-derivation (one collection pass per `snc verify` invocation) is benchmarked separately and reported honestly (expected ~ms-scale for small programs — the cost of independence).

11. **[S5] Multi-file store.** ONE store per build at the ENTRY FILE's directory (not per module); the store collects all certificates from all modules' verdict sites (a call in main.sn discharging std.math's requires lives in main.sn's store). `snc verify` re-loads the same import closure. The store is regenerated per build.

12. **[S6] Forge tests (seed's test plan, now explicit in SPEC).** (a) Mutate one field per record kind (oid, version, assumption, witness index, cycle) → E1206; (b) forge an assumption not in the re-derived set → re-derivation refusal; (c) double-build byte-identity (AC5b); (d) the fail-provable rig (AC6).

13. **[S8] Registry non-goals.** E0712 (verified-fn proof gate) and E1202 (refutation payload rendering) stay Allocated — this cut only takes E1206 (the kernel check failure) and flips it to Emitted. E1203 is referenced as a name (generator silence = an open goal, the existing goalboard flow) but is NOT flipped in this cut.

14. **[N3] Store hygiene.** The always-write store means `sn.proof.toml` appears next to every compiled example — the examples sweep must not treat it as a failure (it's a generated artifact, not source code; it should be `.gitignore`d or at least documented as non-source).

15. **[N1] The `site` field.** The format keeps `site = "exit" | "call"` (no "entry" — the engine judges ensures at exit and requires at call sites; nothing judges at entry).

16. **[S12] Fold-cert shape.** Fold atoms carry no edge and no vertex pair: the cert's `atom` field becomes a sum type — `Cmp {i, j, c, op}` (the existing shape) or `Fold {val: i64, op: String}` where `op` is the folded boolean op (`"le"`, `"lt"`, `"ge"`, `"gt"`, `"eq"`, `"ne"`) and `val` is the folded constant. The kernel re-folds: re-resolve the atom's NormForm via the re-derived facts (the same `local_fact_of` fold), compare with the cert's `val`+`op`. Fold-Discharged = the constant satisfies the op; Fold-Refuted = it doesn't. No witnesses, no cycle — the re-fold IS the proof. The count cross-check includes Fold verdicts (ruling 2).

17. **[S13] Binding-edge naming + exit-cert identity.** The Binding capture at the per-site loop (:1495-1515) covers BOTH the variable-binding case (`result := v + k` → the offset pair) and the constant-binding case (`result := k` → the interval pair including the fallthrough `result := 0`). Exit cert identity = `(fn_name, ensures_atom_ordinal)` — NOT a return-site ordinal (return sites index the WITNESSES within one cert, not the certs). The `Join` EdgeKind variant is dropped (ruling 3 says joins produce no edges).

## Implementation waves (one implementer — the files are entangled through SiteSolver)

- **Wave 1:** `SiteSolver.retained_edges` + `EdgeKind` tagging at ALL capture points (including finish()'s Ctx loop + the per-site Binding loop). `Dbm::close_traced()`. Zero behavior change — `cargo test` green.
- **Wave 2:** `proof_corpus.rs` — per-site traced zones + edges retained through the join; emit hooks at both verdict walks; `CertRecord` with the full identity fields (B2); OID; TOML renderer with the canonical sort (B6); `write_atomic` store.
- **Wave 3:** `cert.rs` — the check steps (parse → canonical-order check → OID re-derivation → assumption-set matching → witness/cycle checks → the assignment fallback). The kernel's re-derivation = a fresh scratch collection pass.
- **Wave 4:** `driver.rs` (`certify` field + `pre=None` + post-check kernel invocation) + `main.rs` (`Cmd::Verify` + `--certify`) + `ecodes.rs` (E1206 Emitted).
- **Wave 5:** `examples/contract_join_discharge.sn` + `tests/cert_kernel.rs` (unit + planted-bug rig with the feature-flag mechanism + fuzz gate + forge tests + double-build determinism).
- **Wave 6:** adversarial verification (critic round 2) + benchmarks + ledger.
