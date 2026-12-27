# SPEC — P2: the strict proof kernel core cut

**Goal (verbatim):** "complete the p2 then" — per persistent-mode goal: Track 2 P2 per `approch/rattle_lab/proposals/v2_01_cert_kernel.md` + FINAL_BRIEF_V2.md P2, through the full pipeline, heavily tested.

**Seed spec binding** (CONTEXT_MAP_HEAD.md §KEY RULINGS — v2_01 read in full; FINAL_BRIEF_V2 P2 row; ZEROTH Track 2 P2 row).

## Acceptance criteria (all testable, each needs evidence)

- **AC1 — Certificates for every DBM-verdict atom.** At `contract_verdict` (contracts.rs:1243), every Discharged/Refuted verdict gets a certificate; Degraded gets none (Ne, non-convex, 3+-var). Discharged → witness paths (Le/Lt/Ge/Gt: one; Eq: two; Fold: constant re-fold). Refuted → negative cycle + satisfying assignment. Exit site: witness-cover completeness (one witness per operand zone of the joined exit context).
- **AC2 — The kernel re-checks offline, trusting nothing.** `cert.rs` (closure-free, no memo, no verdict logic): canonical-parse → OID re-derivation → **assumption-set re-derivation from the tree** (the kernel re-seeds `SiteSolver.edges` the same way the generator did — contract_collect_fn + LocalFact + Tier-D axiom + result bindings + caller-context projection — and the cert's list must match the re-derived set exactly) → witness path membership + saturating-sum ≤ c → cycle closure + sum < 0 → count cross-check (certs == verdicts; missing = E1203, extra = E1206).
- **AC3 — `snc verify <file>` standalone re-check.** Reads the proof record, runs the kernel, exits 0 (all pass) or 1 (E1206 naming the edge and failing sum). No compiler pass needed — pure `cert.rs` + fs read.
- **AC4 — `snc --certify` opt-in gate.** Runs the kernel on every emitted certificate during a build; refuses on any kernel event (exit 0 or nothing). **Must bypass the `.deps` fast path** (CONTEXT_MAP risk 1: warm builds skip the check pass entirely — `--certify` forces the full pipeline). Default builds unchanged.
- **AC5 — The proof store (`sn.proof.toml`).** Content-keyed (SHA-256 OIDs), atomic writes (`write_atomic` discipline, NOT truncate-then-write), `stable_since` field (the E-code registry model), rendered in source order, regenerated per build (not accumulating — the v0 pre-BEDROCK store). Path: alongside the input file or its `.sn/` dir (Phase-2 ARCH ruling). `SNC_CACHE=0` disables writes.
- **AC6 — The planted-bug rig catches M3 100%.** Seed the M3 join mutation (`join().max` → `.min` at dbm.rs:178), run the numeric-contract examples under `--certify`: **8/8 must fail with E1206** (the honest count — `contract_draw` exercises no DBM atoms, documented in-scope-out). Also verify M1 (`implies` → `true`) fails ≥3 of the 8 (the corrected ledger). The rig must be FAIL-PROVABLE: against the unmutated code, all 8 pass.
- **AC7 — The fuzz CI gate.** Extend the `dbm.rs` oracle: randomized zones → emit certificates → kernel-check them → brute-force cross-check the same claims. Deterministic (the LCG). Runs in `cargo test`.
- **AC8 — Nothing breaks.** Full suite 332+ green (no existing test weakened); zero warnings; wasm32 lib green; `./project/build.sh` green; `make snc` + hello green; examples sweep at baseline parity.

## Non-goals (this cut)

- P3 (frame cache / obligation DAG / recheck-on-hit), P5-P6 (witness engine / T1 octagon / T2 redeemer / T3 fold / ratchet), P7 (Z3 oracle) — Stage C later items.
- BEDROCK / `artifact.rs` — the plain file IS the v0 store.
- Completeness gain (Tier-N stays E0701; Ne stays degraded; the kernel certifies atoms, never progress).
- The ladder REPORT (`--trust-report`), Phase-4 seal/CERTIFIED/telemetry.

## Edge cases

- Empty assumptions (a top zone with no facts) — witness path must still work.
- Single-vertex zones (n=1) — the zero constant only.
- Eq-Refuted: the cycle over assumptions ∪ atom edge where the Eq atom is TWO edges — ARCH must specify the shape.
- `--certify` × `--coverage` (both bypass the fast path — both are opt-in gates).
- `--certify` × `--emit-llvm` (certificates emitted but no binary — the store still writes).
