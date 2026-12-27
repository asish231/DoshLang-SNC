# S4 REPORT — per-module incremental compilation (Stage B complete)

Spec: `.persistent-code/SPEC.md` (AC1-AC8) · Design: `ARCH.md` v4 (3
adversarial critique rounds, 30 findings folded) · Map: `CONTEXT_MAP.md`
(165 anchors) · Evidence: `EVIDENCE.md`.

## Per acceptance criterion

- **AC1 Symbols ✓** — `sn_f_{modpath}__{name}` via ONE shared
  `llvm_fn_name(NameCtx)` at all three historical sites; `@symbol`/
  `@export`/root-`main` verbatim; duplicate `module_path` hard-errors.
  Verified in real IR (`sn_f_std_math__abs`; zero `sn_fn_m{N}` names).
- **AC2 Strings ✓** — `@.str.{fnv}_{len}` `linkonce_odr` via the dedup
  interner at all 10 sites; sorted emission; verified
  (`@.str.7993990320990026836_13` = "Hello, World!").
- **AC3 Vtables + init ✓** — sorted slot layout (invariant-asserted);
  glue unit owns declared `@vtab_*` + global storage + the two-phase
  `@sn_init_globals` (pools phase for ALL modules, then stmts phase,
  program order — today's semantics preserved exactly); per-module
  `@sn_init_pools_{mod}`/`@sn_init_mod_{mod}` + done-flags.
- **AC4 Mono ✓** — sorted emission; instances + children
  `linkonce_odr`; `MonoSet` = per-module transitive closure
  (template-file attribution invariant documented); byte-identical
  across cold builds (test-proven, with and without DWARF).
- **AC5 Cutoff ✓ — the headline** — doshvibe (10+ modules): 1-file
  body edit **87 ms vs 1465 ms pre-S4 (16.8×)**; ABI edit recompiles
  module + dependents (≥2, observed 3); fail-provable tests.
- **AC6 Nothing breaks ✓** — 332/332 (all 214 goldens byte-identical),
  zero warnings, wasm32 lib green, `./project/build.sh` green,
  wasm_web parity 2/2, examples sweep at baseline parity, doshvibe
  compiles + runs.
- **AC7 Benchmarks ✓** — recorded in EVIDENCE.md (incl. the honest
  single-file tradeoff and the `-O2` cross-module-inlining note).
- **AC8 Coverage/freestanding ✓** — coverage keeps the whole-program
  path (content GET post-lower, real cov_slots); freestanding and
  `--no-runtime` ride the `.mo` path with `.rto` omitted / `-pthread`
  dropped per flag.

## Incidents (honest ledger)

1. The implementer's gates missed the wasm32 target (native-only runs);
   my merge verification caught it (build.sh red), fixed by the
   modhash.rs extraction + fnv1a64 relocation (commit b23d08d).
2. First benchmark harness used min-of-3 across stateful transitions —
   reported warm numbers as cold; corrected to per-transition n=1.
3. A ledger "green" claim was amended once (S0.3 wasm32-std incident,
   earlier) — both now recorded truthfully.

## Commits (this Stage-B S4 arc)

`31c5149` design gate · `b61136e` symbols+type-ids · `d871d51` strings ·
`burst 3` vtab sort · `d3c2bb9` child naming · `3550719` S4.2 core ·
`b0251ed` review round (F31/F32/F34/tests) · `b23d08d` wasm32 fix ·
ledger/doc commits between.

## Remaining (Stage C — not this scope)

Proof kernel (Track 2 P2-P6), runtime diet + stdlib gaps (Track 4),
`sncd`/Cranelift (S5), self-hosting (Track 5), `snlang.pem` move
(awaiting user), `f.id` removal from `fingerprint` (follow-up).
