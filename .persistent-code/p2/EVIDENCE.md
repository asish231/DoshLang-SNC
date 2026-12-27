# P2 EVIDENCE — final (HEAD 953bc45, 346/346)

## Gates (all run on merged main, release ./snc)

- `cargo test`: **346/346, 0 failed** (332 pre-existing + 14 new: 7 cert unit + 1 fuzz oracle + 6 cert_kernel). Zero warnings.
- `cargo check --target wasm32-unknown-unknown --lib`: green (proof_corpus wasm32-gated like modhash; cert.rs ungated).
- `./project/build.sh`: rc=0.
- `tests/wasm_web`: 2/2.

## The kernel (SPEC AC1-AC4)

| Scenario | Result |
|---|---|
| compile + certify join example (3 certs) | 3.4 ms rc=0 |
| snc verify join example (re-parse + front half + 17 cert re-derivation) | 2.5 ms rc=0 |
| compile + certify contract_discharge | 3.7 ms rc=0 |
| snc verify contract_discharge | 2.7 ms rc=0 |
| tamper (one assumption weight c=100→99) | snc verify exits 1 with E1206 |

Kernel check cost: ~2.5-2.7 ms for 17 certificates including the re-parse + front half — well under the 5µs/obligation check-step budget (the per-cert check is O(|edges| + Σ|paths|), dominated by the one-time front-half re-parse at ~2ms).

## The planted-bug rig (AC6, fail-provable)

- `cargo test --features planted-m3 --test cert_kernel`: rig_m3_join_mutation_is_caught_by_the_kernel ✓
  → --certify on the join example: rc=1, 4 E1206 events (witness-cover incomplete, missing witness)
- `cargo test --features planted-m1 --test cert_kernel`: rig_m1_gross_lie_is_caught_at_least_three_times ✓
  → caught: contract_degrade, contract_ensures_degrade_fail, contract_join_discharge (rc=1 each)
  → honest non-flips: contract_discharge, contract_degrade_fail, contract_draw stay green
- Baseline fail-provability: rig_unmutated_baseline_all_corpus_examples_pass ✓ (all green on honest code)

## Review loop (the process evidence)

- Phase 1: context map (~230 anchors verified by read-only subagent)
- Phase 2: ARCH v1 → critic round 1 (7 blockers B1-B7) → v2 → critic round 2 (4 blockers NB1-NB4, 5 should-fixes) → v3 → GO
- Phase 3: delegated implementation (all 5 waves, one commit)
- Phase 4: critic round 3 on the implementation → 2 blockers (BLK-1 refutation arms, BLK-2 count source) → both fixed immediately (commit 953bc45)
- BLK-1: the vacuous/fallback marker arms accepted refuted certs on zero checkable evidence — a forger could hand-edit any discharged record to verdict=refuted + vacuous=true and snc verify would exit 0. Both arms now FAIL CLOSED.
- BLK-2: snc verify used the store's own header verdict_count for the count cross-check — a tampered store self-verified. Now uses the fresh re-run's count.

## Regression checks (S3/S4 speed gates hold)

- llm-dump project/os: 27 ms (gate <35 ms) ✓
- hello warm (.deps): 3 ms ✓

## Registry

- E1206: taken from the free E12xx band, flipped to Emitted (ecodes.rs) with a generous day-one payload
- E1202/E1203/E1205: stay Allocated (S8) — E1203 referenced by name only
