# P2 REPORT — the strict proof kernel core cut

SPEC: `.persistent-code/p2/SPEC.md` · ARCH: v3 (2 design critique rounds + 1 implementation review) · Evidence: `EVIDENCE.md`

## What was built (per AC)

- **AC1 ✓**: every Discharged/Refuted verdict at both DBM walks (ensures exit + call-site) gets a certificate with full identity (fn key, ordinal, caller, span, vertex names, EdgeKind-tagged assumption set, per-site witnesses/cycles). Degraded gets none.
- **AC2 ✓**: `cert.rs` (2315 lines, ungated) — the closure-free kernel: canonical parse → OID re-derivation → assumption-set exact match (per-site fresh SiteSolver replay) → witness telescoping/saturating sums → cycle closure/sum<0 → fold re-fold → count cross-check. After BLK-1: refutation arms fail closed (no cycle = no accept).
- **AC3 ✓**: `snc verify <entry.sn>` re-parses the source + front half + reads the sibling store + re-derives + checks. After BLK-2: the count comes from the fresh re-run, not the store.
- **AC4 ✓**: `--certify` flag on `snc <file.sn>` — bypasses .deps, kernel between check and content-GET/compile_mo, exit 1 via diag on any kernel event. Default builds unchanged.
- **AC5 ✓**: `sn.proof.toml` — SHA-256 content-keyed OIDs, `stable_since`, atomic writes, canonical sort, byte-identical across double builds (AC5b ✓).
- **AC5c ✓**: forge tests — field mutations die with E1206, foreign assumptions refuse.
- **AC6 ✓**: the planted-bug rig — M3 (join max→min) caught via the witness-cover arm on the join example (4 E1206 events); M1 (implies→true) caught on 3 examples; both fail-provable (green baseline).
- **AC7 ✓**: the fuzz oracle — traced closure ≡ brute-force fixpoint + witness completeness + sum soundness + cycle validity, deterministic LCG.
- **AC8 ✓**: 346/346 (all 214 goldens + all pre-existing untouched), zero warnings, wasm32 green, build.sh green, S3/S4 speed gates hold.

## What this means for SNlang

"Wrong code cannot hide" now has a receipt: every `Discharged` verdict on a contract atom is a **checkable certificate** — a small, auditable proof that an independent, closure-free kernel re-verifies. A tampered proof file, a corrupted solver, or a hostile generator all die with E1206. The planted-bug rig proves the kernel catches real solver mutations (M3's lattice-join corruption, M1's gross-lie implies) that 0/9 goldens caught before.

## Remaining (Stage C continuation)

- P3: obligation DAG + frame rule + recheck-on-hit cache (the Mathlib-style CI win)
- P5-P6: witness engine + T1 octagon + T2 sign/corner redeemer + T3 fold tier → 100% measured atom coverage
- P7: Z3 oracle (gated, zero measured need today)
- The trust-ladder REPORT (`--trust-report`) — a rendering, not a mechanism
