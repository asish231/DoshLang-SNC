# PLAN — S4 workstreams (dependency-ordered waves)

Wave 1 (done): CONTEXT_MAP by s4-mapper (read-only agent).
Wave 2: adversarial critique of SPEC/ARCH (critic agent) → fix design.
Wave 3 (sequential, one implementer — the ir work is entangled):
  - S4.1 determinism in ir/ + llvm.rs (symbols, strings, vtab normalization,
    per-module init, sorted mono) → cargo test 326+ → commit.
  - S4.2 hashes + .mo cache + parallel pipeline in driver (cache.rs,
    check/mod.rs normalization rides with 4.1's vtab pass) → commit.
  - S4.3 tests/module_cache.rs (cutoff + determinism, fail-provable) → commit.
Wave 4: benchmarks (doshvibe, project/os wasm, hello regression) → REPORT.md.
Wave 5: adversarial verify (dimension agents) → EVIDENCE.md → ledger →
persistent_stop.

TODO evidence links get appended in EVIDENCE.md as each wave closes.
