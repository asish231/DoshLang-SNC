# SPEC — S4: per-module incremental compilation (Stage B completion)

**Goal (verbatim):** "complete it then S4 make sure to heavily test if nothing is breaking and so on .. adn wel laslo make benchmarks"

**Upstream spec:** `docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md` §4 (S4) — canonical
symbols, content-addressed strings, deterministic vtables/init/monomorphization,
`ModAbiHash`/`ModBodyHash` cutoff, per-module `.o`, dead-strip link.
**Resume anchor:** `docs/IMPLEMENTATION_HANDOFF.md` Stage B / Exact Next Step.
Base commit: `9629d5a` (326/326 tests, zero warnings).

## Acceptance criteria (all testable; each needs evidence in EVIDENCE.md)

- **AC1 — Deterministic, module-independent symbols.** Function LLVM names
  derive from the module path (`sn_m_<modpath>__<fn>`; root file = `root`), not
  the DFS `file: u32`. Test: a multi-module program compiles to module `.ll`s;
  adding an unrelated `use` of a NEW module (which shifts DFS file ids) leaves
  every pre-existing module's `.ll` byte-identical. `@symbol`, `@export`, and
  `main` keep their exact ABI names (worker.js, hal externs, the `@main`
  wrapper, and `sn_fn_main` are load-bearing).
- **AC2 — Content-addressed strings.** Identical literals share one
  `@.str.<fnv64>` `linkonce_odr unnamed_addr constant` (dedup at link);
  inserting a new literal in module A changes no `@.str` name in module B.
  Test: byte-compare module `.ll`s across the insertion.
- **AC3 — Deterministic vtables + init.** `@vtab_*` arrays live in the glue
  unit with SORTED slot order (a pure function of each blueprint definition);
  each module emits `@sn_init_mod_<mod>()` guarded by its own done-flag;
  glue emits `@sn_init_globals()` calling them in use-graph topological
  order; the `@main` wrapper is unchanged. Tests: two runs → byte-identical
  glue; golden program outputs byte-identical (214 goldens).
- **AC4 — Sorted monomorphization.** `db.instantiated`/`instantiated_funcs`
  iterate in sorted-key order; instance bodies are `linkonce_odr` so the same
  instance emitted by multiple referrer modules dedups at link. Test: two
  builds → identical instance symbol set; goldens green.
- **AC5 — The cutoff (the headline).** For a multi-module native build:
  a **body-only edit in one imported module recompiles exactly that one
  `.mo`** (asserted by cache-dir inspection: exactly 1 fresh `.mo` + fresh
  link; all sibling `.mo` mtimes untouched); a **signature/ABI edit** in one
  module recompiles that module **and its dependents** (≥ 2 fresh `.mo`s).
  The body-only test must be **proven able to fail**: pre-S4 there are no
  `.mo` files at all, and an implementation without the ABI cutoff would
  recompile all modules on any edit — the test counts fresh `.mo`s, so a
  broken cutoff fails it.
- **AC6 — Nothing breaks (heavy).** Full `cargo test` 326+/326+ green;
  `make snc` clean; `tests/wasm_web` 2/2 (worker.js import parity);
  `./project/build.sh` green; `examples/*.sn` sweep failure set identical
  (88); doshvibe compiles AND runs; goldens byte-identical outputs;
  `.deps` warm rebuild gate still <10 ms; `--emit-llvm` (whole-program `.ll`
  + content cache) and the wasm path unchanged and green.
- **AC7 — Benchmarks (recorded in REPORT.md).** On doshvibe (native,
  multi-file): cold full build, then a **1-function body edit in one
  module** (the S4 headline number), then warm unchanged rebuild. On
  project/os (wasm): cold/warm unchanged vs the Stage A numbers. hello_world
  edit-loop regression check (~40 ms class). All min-of-3.
- **AC8 — Coverage & freestanding honesty.** Coverage builds skip the `.mo`
  pipeline (their cov_slots need the full lower) — same rule as `.deps`.
  Freestanding/`--no-runtime` native builds take the same `.mo` pipeline.

## Non-goals (this slice)

- S5 (`sncd`, Cranelift), lld/mold probing (clang driver + dead-strip flags
  only), wasm per-module splitting (wasm stays whole-program), the proof
  kernel (Stage C), runtime diet (Stage C), `snlang.pem` move (user
  confirmation pending).

## Edge cases to cover

- A module with no functions/globals (empty glue contribution).
- Two modules defining the same fn name (contract_key isolation exists;
  symbols must not collide — the module path disambiguates).
- Cyclic `use` graphs for init order (topological order must terminate;
  today load_recursive is a DAG by construction — assert in test).
- `@export`ed wasm fns and `@symbol` fns keep exact names.
- Deep `use` chains (module path escaping: `os.hal` → `os_hal`).
- First build on a cold cache (all `.mo`s compile in parallel; `.rto`
  pre-warmed first to avoid N-way runtime races — S3b's proven pattern).
