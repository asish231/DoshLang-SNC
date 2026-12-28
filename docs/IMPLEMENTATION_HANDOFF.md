# SNlang Implementation Handoff & Execution Ledger

**Purpose:** Single source of truth for any coding agent implementing SNlang's compile-speed upgrades and `snc 0.3.x` pre-self-hosting roadmap. Designed so if an agent stops mid-task (quota limit, timeout, crash, context reset), the next agent can resume cleanly without repeating investigation or guessing what already landed.

**Authoritative Companion Specs:**
- Compile speed & incremental architecture: [`docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md`](BOOST_COMPILE_SPEED_ARCHITECTURE.md)
- `snc 0.3.x` roadmap & bug list: [`docs/ZEROTH_VERSION_UPGRADE_PLAN.md`](ZEROTH_VERSION_UPGRADE_PLAN.md)
- RTO cache design: [`approch/rattle_lab/proposals/v2_06_rto_cache.md`](../approch/rattle_lab/proposals/v2_06_rto_cache.md)
- Goalboard & `--gate=contracts`: [`approch/rattle_lab/proposals/h2_checker_loop.md`](../approch/rattle_lab/proposals/h2_checker_loop.md)
- Proof kernel & verification gates: [`approch/rattle_lab/FINAL_BRIEF_V2.md`](../approch/rattle_lab/FINAL_BRIEF_V2.md)
- Runtime C reduction (Phase C): [`docs/PRODUCTION_READY_UPGRADE.md`](PRODUCTION_READY_UPGRADE.md)
- Threat model & security: [`docs/THREAT_MODEL.md`](THREAT_MODEL.md)
- Known language/stdlib gaps: [`docs/GAPS.md`](GAPS.md)

---

## 1. Live Resume Pointer (ALWAYS KEEP UPDATED)

> **Rule for every agent:** Update this section **before ending every turn** where you edited files, completed a slice, hit a blocker, or are running low on quota/context. Never leave this section stale.

- **Overall Goal:** Make `snc 0.3.x` fast enough for tight agentic edit-check-test loops (`<25 ms` check on 10K LOC, `<60 ms` single-file edit-to-binary, per-module `ModAbiHash` rebuilds faster than C/Rust on large projects), close verified soundness/compiler bugs (`Z0.1–Z0.7`), add certificate verification + supply-chain hardening + compiler-authoring stdlib gaps, and prepare the Stage 0 -> Stage 1 -> Stage 2 self-hosting bootstrap.
- **Current Stage / Phase:** **Stage B in progress — `S0.3` + `Track 3` COMPLETE; `S4` is the active item.** (Stage A complete at `bbebb27`.)
- **Starting Point (Where to Start Implementing First):** **Stage B**: `S0.3` (split `check.rs`/`ir.rs`) -> `S4` (per-module incremental `.o` via `ModAbiHash`) -> `Track 3` (security hardening). Track 3's three independent items were delegated to parallel sub-agents at ledger-sync time (they touch disjoint files: `rust-toolchain.toml`/`Cargo.toml`, `pkg.rs`/`main.rs`, `cache.rs`).
- **Where We Stopped:** **Stage A fully complete and verified at commit `bbebb27`** — all of `S0.1`–`S0.2`, `S1.1`–`S1.3`, `S2.1`–`S2.4`, `S3.1`–`S3.2`, and `Z0.1`–`Z0.7` landed with regression tests, plus four post-audit fixes (SNOS `worker.js`+`runtime.sn` gained `sn_str_cmp` with a permanent import-parity gate in `tests/wasm_web.rs`; `--debug-info`/`--freestanding` joined the cache option key; `.deps` stamps `sn.toml`/`sn.lock.toml`; the dead `init_fn_idx` field removed; the load-flaky spawn test made order-insensitive).
  - Campaign commits: `da9aa19` docs, `2e9b267` S0, `fc6a55a` S1, `7e90140` S2, `7eaecb3` S3, `7e68a6c` Track 0, `bbebb27` audit fixes.
  - Key measurements (release `./snc`, this machine, vs `c45a0ab`): 1-line Rust release rebuild `18.4 s -> 0.70 s`; `llm-dump project/os` `576 ms -> 29-30 ms`; unchanged rebuild `640 ms -> 4 ms` (`.deps`); 1-line `.sn` edit rebuild `634 ms -> ~40 ms` (`.rto`); wasm warm `635 ms -> 4 ms`; `-O2` `.ll` `-36.9%` bytes with zero `!dbg`; 214-golden suite `92 s -> 5.8 s`.
- **Exact Next Step:** **S4 — per-module incremental compilation** (design locked; see `docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md` §4):
  1. `S4.1` determinism: canonical `sn_m_<modpath>__<fn>` module symbols (`@symbol`/`@export`/`main` keep their ABI names), content-addressed `@.str.<fnv>` `linkonce_odr` strings, `@vtab_*` in the glue unit with SORTED slot order, per-module `@sn_init_mod_<mod>()` called topologically from glue's `@sn_init_globals`, `db.instantiated`/`instantiated_funcs` iterated in sorted key order.
  2. `S4.2` cutoff: `mod_abi_hash` (signatures/records/enums/contracts/blueprints/externs/global types + transitive dep hashes, bodies EXCLUDED) and `mod_body_hash` (bodies + abi + opt_key + triple); per-module `<bodyhash>.mo` cache; compile dirty modules in PARALLEL (`thread::scope`, `.rto` pre-warmed first); link glue.mo + all .mo + .rto with `-Wl,-dead_strip`/`--gc-sections`; wasm + `--emit-llvm` keep the whole-program paths.
  3. `S4.3` gates: a body-only edit in 1 module recompiles exactly that `.mo` (assert via cache-dir mtimes); benchmarks on doshvibe (native multi-file) + `project/os` (wasm); full suite + `make snc` + `tests/wasm_web` + `./project/build.sh`.
  4. S4 design gate: PASSED (persistent-code Phase 1-2 complete). `.persistent-code/CONTEXT_MAP.md` (165 post-split anchors), `SPEC.md` (AC1-AC8), `ARCH.md` **v4 FINAL** — 3 adversarial critique rounds, 30 findings folded (F1 type-id hashing, F2 external blocks, F3 .moll+merge+reorder, F4 gate propagation, F5/F22 owner-llvm+shared-ordinal child names, F6 odr children, F7 global_layout_hash, F8 MonoSet closure, F21 merge semantics, F23 two-phase init), **VERDICT: GO**. Implementation wave order: S4.1 determinism (NameCtx symbols, type-ids, content strings, vtab sort, child naming, MonoSet, external blocks, per-module dbg) -> S4.2 hashes + .mo store + pipeline -> S4.3 tests/benchmarks.
  5. Merged Stage B base: main is at `9629d5a` — `326/326` tests, zero warnings, `rustup target add wasm32-unknown-unknown` was required once for the pinned toolchain (done).
- **Active Partial Edits / Blockers:** None at ledger sync. (`snlang.pem` relocation is deferred until the user confirms — it is a private key.)
- **Files Modified in Current Implementation Campaign:** `compiler/src/{lexer,ir,llvm,driver,cache,check,ecodes,main,test,wasm_emit}.rs`, `compiler/runtime.c`, `compiler/runtime_freestanding.c`, `compiler/Cargo.toml`, `Makefile`, `compiler/tests/*` (new: `lexer_loc.rs`, `exit_code.rs`, `wasm_web.rs`), `stdlib/std/db.sn`, `examples/ffi_extern.sn`, `project/boot/worker.js`, `project/os/runtime.sn` (both `project/` files are gitignored — on disk only), and sibling repo `doshvibe/src/shim.sn` (`c_time(none)`; no git history there).
- **Last Known Test & Baseline State (verified `HEAD bbebb27`):**
  - `cargo test --manifest-path compiler/Cargo.toml`: **311 / 311 passed**, zero compiler warnings (baseline was `289/289` at `c45a0ab`).
  - `examples/*.sn` compile sweep: **88 pre-existing failures, identical to the baseline binary** (zero new; `db.sn`/`ffi_extern.sn` migrated to the `none` null idiom).
  - `./project/build.sh` runs green end-to-end (`snos.wasm`, `snc_web.wasm`, relay binaries).
  - doshvibe compiles and runs against the new `./snc`.

---

## 2. Open Lead Decisions (Check Before Implementing Flagged Slices)

Do **not** guess silently on these three product-level decisions if the user has not explicitly picked one yet. The recommended non-breaking defaults are marked `(Recommended)`:

| ID | Slice Affected | Question | Options | Default If Unanswered |
|---|---|---|---|---|
| **D1** (SETTLED: A) | `Z0.4` ([`check.rs:8112-8119`](../compiler/src/check.rs#L8112-L8119)) | Ordered string comparisons (`"abc" < "abd"`) currently pass typecheck and crash in clang | **A:** Implement `sn_str_cmp(ptr, ptr) -> i64` in `runtime.c` + IR lowering.<br>**B:** Reject `<`, `>`, `<=`, `>=` cleanly on `str` in `check.rs`. | **A (`sn_str_cmp`)** — strings compare lexicographically in idiomatic languages and examples expect clear behavior; ask user if breaking change concerns exist |
| **D2** (SETTLED: A) | `Z0.1` ([`main.rs:308-313`](../compiler/src/main.rs#L308-L313)) | `REFUTED` contracts currently emit `W-CONTRACT` warning and return `PASSED` / exit `0` | **A (Recommended):** Add `--gate=contracts` flag + make `REFUTED` fail (`exit 2` / hard error) per `h2_checker_loop.md` Deliverable 0.<br>**B:** Only gate inside `--gate=contracts` while keeping default behavior untouched. | **A (`--gate=contracts` + `REFUTED` exit non-zero)** — matches `h2_checker_loop.md` Deliverable 0, re-checking `examples/*.sn` sweep impact |
| **D3** (SETTLED: A) | `S3` ([`main.rs:79`](../compiler/src/main.rs#L79), [`test.rs`](../compiler/src/test.rs)) | Default optimization level for `snc test` | **A (Recommended):** Switch `snc test` default to `-O0` (keep `snc` single-file binary default at `-O2`, add `--dev` flag).<br>**B:** Switch `snc test` default to `-O1` (keeps inline lane fast path active). | **A (`-O0` for `snc test`, `-O2` for `snc <file.sn>`, add `--dev`)** |

---

## 3. Mandatory Handoff Protocol for Any Agent

1. **Before coding a slice:**
   - Re-read the target lines in the actual files (do not rely on memorized line numbers after edits shift files).
   - Mark the slice `[~]` (`IN PROGRESS`) in Section 4 and record the slice ID in Section 1.
2. **Workspace hygiene:**
   - Leave pre-existing untracked root files untouched (`g2.sn`, `t.sn`, `t.txt`, `.perch/`, `.workbuddy-ai/`).
   - Do **not** weaken assertions or `W-CONTRACT` / golden tests to make a change pass; add dedicated failing-then-passing regression tests for every bug fix (`Z0.1–Z0.7`) and speed optimization (`S0–S5`).
3. **After finishing each slice (mandatory gate):**
   - Run `cargo test --manifest-path compiler/Cargo.toml` and any slice-specific benchmark/sweep (`./snc` on `examples/hello_world.sn` and `project/os/main.sn`).
   - Rebuild release `./snc` (`make snc`) whenever updating binaries tested end-to-end.
   - Update **Section 1 (Live Resume Pointer)** and flip `[~]` -> `[x]` in **Section 4**, recording exact measured numbers observed after your edit.
4. **If stopping early or hitting quota/token limits mid-slice:**
   - Stop cleanly, keep `git status` clear about any partial files, set **Where We Stopped** in Section 1 to the exact file, function, and remaining sub-step, and state what compiled vs what did not run yet.

---

## 4. Step-by-Step Implementation Checklist (Exact Execution Order)

Legend: `[ ]` Pending · `[~]` In Progress · `[x]` Done & Verified · `[!]` Blocked

### Stage A — Inner-Loop Speed (`S0–S3`) + Immediate Soundness (`Track 0`) — **COMPLETE (verified `bbebb27`, 311/311)**

#### Phase S0 — Fix Rust Compiler Rebuild Time First (Unblocks All Compiler Work)
- [x] **S0.1** Add `[profile.release]\nincremental = true` to [`compiler/Cargo.toml`](../compiler/Cargo.toml) (CI in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) can keep `CARGO_INCREMENTAL=0` if deterministic release CI artifacts are desired).
  - *Check:* Clean `make snc`, then make a trivial stmt edit in `compiler/src/driver.rs` -> release rebuild finishes in `< 2 s` (baseline `18.39 s`).
- [x] **S0.2** Add a `dev` target (`cargo build` + copy `compiler/target/debug/snc` -> `./snc`) to [`Makefile`](../Makefile) for fast compiler debugging.
  - *Gate:* `make dev` builds cleanly and `make snc` + `cargo test --manifest-path compiler/Cargo.toml` passes `289/289`.

#### Phase S1 — Fix Front-End $O(N^2)$ & Unconditional `!dbg` Bloat
- [x] **S1.1** Fix $O(N^2)$ `Lexer::loc` in [`compiler/src/lexer.rs:444-469`](../compiler/src/lexer.rs#L444-L469) (cursor-based incremental `loc_line`/`loc_col`/`loc_pos` or precomputed `line_starts` inside `Lexer::new`, preserving exact `(line, col)` compatibility with `Parser::parse_file` at `parser.rs:14`).
  - *Test:* Unit test asserting token-by-token `(line, col)` equality vs `SourceFile::loc` across `project/os/main.sn` modules and a 5K+ line single-file source.
- [x] **S1.2** Fix $O(L)$ linear scan in `DbgInfo::diloc` and `DbgInfo::file_id` ([`compiler/src/ir.rs:76-127`](../compiler/src/ir.rs#L76-L127)) using `HashMap` lookup.
- [x] **S1.3** Gate `!dbg` / `!DIFile` / `!DISubprogram` / `!DILocation` emission (`ir::emit_debug_info_enabled(bool)`) in `ir.rs`, `llvm.rs`, and `driver.rs` so debug metadata emits **only** for `compile_debug()`, `opt == "0"`, or explicit `-g`/`--debug-info` (also initializing `cur_loc` on prologue entry when enabled to silence clang debug-info warnings).
  - *Gate:* `cargo test` green (including `debug_drives_lldb_with_sn_source_lines`); `snc llm-dump project/os/main.sn` drops from `~576 ms` to `< 35 ms`; `--emit-llvm` on `-O2` omits `!dbg` (`~37%` smaller `.ll`).

#### Phase S2 — RTO `.rto` Runtime Object Cache + Clang Probe Caching
- [x] **S2.1** Thread-safe cache writes & extension-aware prune in [`compiler/src/cache.rs:171-224`](../compiler/src/cache.rs#L171-L224): include an `AtomicU64` sequence counter in `write_atomic` temp paths (prevents parallel `snc test` races) and give `.rto`/`.deps` bounded pruning budgets.
- [x] **S2.2** Add `cache::runtime_fingerprint(runtime_bytes, clang, triple, opt, coverage, debug_g, freestanding_flag)` in `cache.rs` (excluding `compiler_id()` per [`v2_06_rto_cache.md`](../approch/rattle_lab/proposals/v2_06_rto_cache.md), folding SDK/sysroot identity into `clang_id` so Xcode/OS SDK upgrades invalidate `.rto`).
  - *Test:* `runtime_fingerprint_covers_*` unit tests toggling each key field and verifying `compiler_id()` exclusion.
- [x] **S2.3** Wire `.rto` caching across all 3 clang call sites in [`compiler/src/driver.rs`](../compiler/src/driver.rs): `compile()` (`317-360`), `compile_wasm()` (`462-484`), and `compile_debug()` (`758-765`). Respect `SNC_CACHE=0` and `--no-runtime`.
- [x] **S2.4** Fix `opaque_pointer_flag()` probe order in [`compiler/src/driver.rs:590-677`](../compiler/src/driver.rs#L590-L677): probe `&[]` first, then `&["-Xclang", "-opaque-pointers"]`, then `&["-opaque-pointers"]`, and persist result to `$SNC_CACHE_DIR/clang-opaque-<hash>.probe`.
  - *Gate:* Cold `examples/hello_world.sn` `-O2` rebuild (`SNC_CACHE` enabled, 1-line source edit) drops from `~634 ms` to `< 80 ms`.

#### Phase S3 — Early Pre-Front-End Cache Lookup + Parallel Dev `snc test`
- [x] **S3.1** Add `<pre_key>.deps` pre-check in `driver::compile()` **before** `load_recursive()` ([`driver.rs:184-297`](../compiler/src/driver.rs#L184-L297)): record transitive `.sn` + linked `.o` `(path, len, mtime_ns)`, `content_fp`, `can_link`, and rendered `warnings`; bypass front-end + IR on `stat` match (with strict `mtime < deps_created_at` guard); handle `--coverage` honestly by skipping fast path when `coverage == true`.
  - *Test:* Unchanged rebuild of `project/os/main.sn` drops from `~635 ms` to `< 15 ms`; negative tests confirm warning replay, modified imported file invalidation, and `can_link` enforcement.
- [x] **S3.2** Parallelize `snc test` ([`compiler/src/test.rs:135-234`](../compiler/src/test.rs#L135-L234)) with `-j/--jobs` via `std::thread::scope` (pre-warming shared `.rto` once on main thread first), switch `snc test` default optimization per **Decision D3** (`-O0` vs `-O1`), and add `--dev` flag to root `snc` CLI (`main.rs`). Also stabilize pre-existing async stdout timing flakiness in `compiler/tests/fixes.rs` spawn tests if observed.
  - *Gate:* All `289+` tests pass under `cargo test`; `snc test` multi-file timing improves measurably.

#### Track 0 — Verified Soundness & Compiler Correctness Fixes (`ZEROTH_VERSION_UPGRADE_PLAN.md` §2)
- [x] **Z0.1** Implement `GoalRecord`, `snc llm-dump --gate=contracts`, `LocalFact` rendering, and `REFUTED` non-zero failure per [`h2_checker_loop.md`](../approch/rattle_lab/proposals/h2_checker_loop.md) and **Decision D2** (`check.rs:4052-4073, 10319-10343`, `ecodes.rs`, `driver.rs:163-179`, `main.rs:295-325`).
- [x] **Z0.2** Replace wrapping arithmetic (`wrapping_add`/`sub`/`mul`/`div`) in `local_fact_of` ([`check.rs:3232-3243`](../compiler/src/check.rs#L3232-L3243)) with `checked_*` (dropping fact on overflow) and attach no-overflow premises to product discharges ([`FINAL_BRIEF_V2.md`](../approch/rattle_lab/FINAL_BRIEF_V2.md) §1.4, §4 P0).
- [x] **Z0.3** Fix `Dec` literals passed to `extern fn(..., float)` in `ffi_call` ([`ir.rs:3763-3771`](../compiler/src/ir.rs#L3763-L3771)) by calling `self.coerce(v, t, &Type::Float)`.
  - *Test:* Calling `sqrt(2.0)` prints `1.414213...`, matching `sqrt(2.0f)`.
- [x] **Z0.4** Fix ordered string comparisons (`"a" < "b"`) per **Decision D1** ([`check.rs:8112-8119`](../compiler/src/check.rs#L8112-L8119), [`ir.rs:3426-3442`](../compiler/src/ir.rs#L3426-L3442)).
- [x] **Z0.5** Reject uncast integer literals (`0`) passed as `extern ptr` callbacks in `check.rs`/`ir.rs:3742-3750` (allow `none` for null pointer or explicit `cast(..., ptr)`).
- [x] **Z0.6** Fix in-browser WASM global init order in [`wasm_emit.rs:949-955, 1138-1143`](../compiler/src/wasm_emit.rs#L949-L955): emit `init_fn_idx` call at **entry** of `main()` before `emit_stmts`, not inside `finish()`.
  - *Test:* Expand `tests/wasm.rs` (or `node` check) verifying `int G = 42; fn main() { print(G) }` prints `42`.
- [x] **Z0.7** Preserve `main() -> int` exit code in native LLVM wrapper [`llvm.rs:125-142`](../compiler/src/llvm.rs#L125-L142) instead of hardcoding `ret i32 0`.

---

### Stage B — Modular Incremental Architecture (`S4`), Crate Split (`S0.3`), & Hardening (`Track 3`) — **IN PROGRESS**

- [x] **S0.3** Split `check.rs` (12,338 lines) and `ir.rs` (8,286 lines) into cohesive submodules — COMPLETE (merged to main; commit `97295a5`, pure-move split with a byte-comparison purity proof).
  - `compiler/src/check/`: `mod.rs` 1875 (CheckDb/Checker core, entry, tests) · `stmt.rs` 1840 · `expr.rs` 3359 · `borrow.rs` 1249 · `contracts.rs` 1899 (SiteSolver/DBM engine + goal walk) · `waves.rs` 924 · `collect.rs` 1226.
  - `compiler/src/ir/`: `mod.rs` 882 (IrModule/DbgInfo/Cx, lower) · `expr_stmt.rs` 2703 · `call.rs` 3332 · `ffi.rs` 402 · `fn_lower.rs` 700 · `lanes.rs` 301.
  - Gates: **326/326** on merged main, zero warnings, `--stat` shows only check/ir paths, hello + `llm-dump project/os` + `tests/wasm_web` 2/2; 1-line edit rebuild ~2.3x faster (2.4s -> ~1.0s dev, median of 3).
  - Post-merge incident (fixed): `./project/build.sh` initially FAILED at its wasm32 step with E0463 — the new `rust-toolchain.toml` pin switched the build to the 1.97.1 toolchain, whose `wasm32-unknown-unknown` std component was not installed (pre-pin builds used the default toolchain, which had it). Fixed with `rustup target add wasm32-unknown-unknown`; build.sh re-verified green (rc 0, `snos.wasm` + `snc_web.wasm` + relay binaries). CI is unaffected (`release.yml` already runs `rustup target add`).
- [x] **S4.1–S4.5** — COMPLETE (merged to main through `b23d08d`; see `.persistent-code/REPORT.md` + `EVIDENCE.md` for the full record):
  - Canonical `sn_f_{modpath}__{name}` symbols (ONE shared `llvm_fn_name(NameCtx)` at all 3 historical mangling sites; `@symbol`/`@export`/root-`main` verbatim; duplicate `module_path` hard error), hash-based type ids, content-addressed `@.str.{fnv}_{len}` linkonce_odr strings (dedup interner, all 10 sites), sorted invariant-asserted vtable slots, owner-keyed child-fn names with subtree-shared ordinals (zero global counters), sorted linkonce_odr monomorphization with per-module MonoSet transitive closure.
  - `ModAbiHash`/`ModBodyHash` (canonical item canon; bodies excluded from ABI; `global_layout_hash` in every body hash; bare-name globals/extern-consts/owndrop folds — the critic's F31 blocker class), glue hash (program-order module list + declared-bp surface + storage), `<hash>.mo`+`.moll` store (KEEP_MO=64), parallel dirty-module compiles (LowerGates snapshot per worker incl. ALGEBRAIC_ENUMS; `.rto` pre-warmed), dead-strip/gc-sections link, merged-IrModule whole-program `.ll` for the content cache (DWARF id renumber; ONE DICompileUnit).
  - **The headline: doshvibe (10+ modules) 1-file body edit 87 ms vs 1465 ms pre-S4 = 16.8×**; cold 2253 vs 3502 ms (1.6×, parallel `.mo`); warm 4 ms unchanged; os-wasm path unchanged (cold 2692/warm 4); llm-dump 32 ms. Honest tradeoffs recorded: single-file cold/edit pay 2 small .mo compiles (1341/73 ms vs ~700/40 S3-era), `-O2` loses cross-module inlining (semantics unchanged, goldens byte-identical).
  - Gates: **cargo test 332/332** (326 untouched + 6 new module_cache tests: cutoff ==1 fresh .mo body-edit / ≥2 ABI-edit / bare-name-global-referrer / merged-.ll parse+dedup / -O0-DWARF determinism / cross-cold-build determinism + duplicate-path error), zero warnings host, wasm32 lib green (`check/modhash.rs` extraction + `fnv1a64`→`types.rs` — the incident my merge verification caught after the implementer's native-only gates), `./project/build.sh` green, `tests/wasm_web` 2/2.
  - Process: 3-round adversarial design review (GO) → delegated implementation → critic implementation review (F31 blocker + F32-F34 remediated in `b0251ed`) → my independent execution verification of every gate.

  - Canonical module-path function mangling (`sn_m_<mod>__<fn>` instead of DFS `file: u32`)
  - Content-addressed `linkonce_odr` string constants (`@.str.<hash>`)
  - Canonical `@vtab_*` + topological per-module `sn_init_mod_<mod>()` + deterministic monomorphization cache
  - `ModAbiHash` + `ModBodyHash` computation so body-only edits recompile **only that 1 module `.o`**, compile dirty `.o`s in parallel, and link cached `.o`s + `.rto` via `lld`/dead-stripping (`-Wl,-dead_strip` / `--gc-sections`).
- [x] **Track 3 (Supply Chain & Security):** COMPLETE (merged to main; commits `bc81f68`, `9509b34`, `7e10235`).
  - `rust-toolchain.toml` (channel `1.97.1`) + `rust-version = "1.97"`; CI verified unaffected.
  - `pkg.rs`: registry fetch now REQUIRES `sha256` in `index.json`, verifies downloaded bytes (naming both digests on mismatch), refuses tar archives with absolute/`..` members or escaping symlinks (fail-closed `tar -tzf`/`-tvzf` correlation); `SN_HTTP_INSECURE` deleted, replaced by a warned `--insecure` flag on `pkg add`/`pkg build`; `pkg publish` prints the digest for operators. 10 unit tests + real local-registry end-to-end evidence (tampered archive, traversal, symlink-escape, self-signed TLS all refused). `sha2 = "0.10"` added (audited RustCrypto, pure Rust).
  - `cache.rs`: `clang_id` = cheap metadata (path/size/mtime) as probe key + persisted `clang-id-<fnv>.probe` carrying `clang --version` + macOS SDK version (`xcrun --show-sdk-version`), in-process memoized — zero subprocesses on the warm path. 5 unit tests; warm `.deps` gate re-measured on merged main: **6.4–7.9 ms** (gate <10 ms).
  - Deferred: `snlang.pem` relocation (private key — awaiting user confirmation); `runtime.c`'s own `SN_HTTP_INSECURE` read for `std.http` (different surface, Track 4 territory); `docs/PACKAGES.md` index.json format doc update.
  - Suite: **326/326** on merged main (311 + 10 pkg + 5 clang_id).

---

### Stage C — Strict Proof Kernel (`Track 2`), Runtime Diet & Language Gaps (`Track 4`)

- [x] **Track 2 P2 — COMPLETE** (merged to main through `953bc45`; see `.persistent-code/p2/REPORT.md` + `EVIDENCE.md`):
  - The strict proof kernel core cut: certificate emitters (SiteSolver.retained_edges with EdgeKind provenance at every capture point, per-site traced zones through the join), the closure-free kernel `cert.rs` (~2.3k lines, ungated — pure math + SHA-256), `snc verify <entry.sn>` (re-parse + front half + store read + re-derivation + kernel), `snc --certify` (kernel between check and content-GET, .deps bypass, exit 1 on E1206), the content-keyed proof store (`sn.proof.toml` with SHA-256 OIDs, stable_since, canonical sort, atomic writes, byte-identical double builds), the planted-bug rig (M3 join max→min caught via witness-cover, M1 implies→true caught ×3, both fail-provable), the fuzz oracle (traced closure ≡ brute-force + witness completeness + sum soundness + cycle validity).
  - 3 adversarial design review rounds + 1 implementation review: 7 + 4 + 2 blockers all caught and fixed. The 2 implementation blockers were both soundness holes (BLK-1: vacuous/fallback arms accepted forged refutations on zero checkable evidence — now fail closed; BLK-2: snc verify used the store's own count for the cross-check — now uses the fresh re-run's).
  - Gates: cargo test **346/346** (332 + 14 new, zero existing weakened), zero warnings, wasm32 lib green, build.sh green, wasm_web 2/2, S3/S4 speed gates hold (llm-dump 27ms, hello warm 3ms). Kernel benchmark: snc verify 2.5-2.7ms for 17 certs (well under the 5µs/obligation check-step budget).
  - P3/P5-P7 remain (see REPORT.md).
  - **Resolved P2 quality items (SF-3 / SF-4 / SF-5):**
    - [x] SF-3: vacuous discharges/refutations (contradictory assumptions like `x >= 0 and x < 0`) now emit a checkable Bellman-Ford pure-assumption negative cycle (`vacuous = true` + closed negative loop) verified by `cert.rs` (forged/empty vacuous markers still fail closed with E1206).
    - [x] SF-4: `snc verify` now surfaces check-pass errors directly (`!diag.is_empty()`) before reading/checking `sn.proof.toml`.
    - [x] SF-5: `proof_corpus.rs` now calls `crate::cert::reduce_atom` directly (single source of truth; duplicate `atom_of` deleted).
  - **Other doc gaps:** `docs/PACKAGES.md` doesn't document the sha256 index.json format (Track 3's breaking change); `cache::fingerprint` still folds `f.id` (spurious content-cache miss on use-additions — an S4 follow-up).
 `P2–P6` per [`FINAL_BRIEF_V2.md`](../approch/rattle_lab/FINAL_BRIEF_V2.md)):**
  - `P2`: Strict offline cert checker + DBM witness/negative-cycle emitters + `snc verify` + SHA-256 proof store (`sn.proof.toml`, `stable_since`) + in-tree fuzz oracle (`dbm.rs:246`) & planted-bug corpus CI gate (`M3` join mutation `0/9 -> 9/9`).
  - `P3`: Obligation DAG + frame rule + content-addressed proof cache (`recheck-on-hit`, `<=5 us/obligation`).
  - `P5–P6`: Witness engine + T1 Octagon + T2 Sign/corner redeemer + T3 Fold tier (`100%` measured atom coverage) + Ratchet gate (`E0712`).
- [ ] **Track 4.1 (Phase C Runtime Diet per [`PRODUCTION_READY_UPGRADE.md`](PRODUCTION_READY_UPGRADE.md)):**
  - `C1`: Migrate `sn_json_*` to pure `.sn` (`std.json`), byte-identical golden parity.
  - `C2`: Migrate HTTP/TCP (`std.http`, `std.net`) over `std.sys` + `poll` with green-scheduler yielding.
  - `C3–C4`: Benchmark `std.crypto` migration; keep C for USP collections (`lanes`/`lcell`/`morton`/`hilbert`/`tape`/`pool`/`zfix`) unless parity holds; add `--minimal-runtime` / complete `runtime_freestanding.c`.
- [ ] **Track 4.2 (Compiler-Authoring Stdlib & Language Surface):**
  - Compound map keys (`(str, ScopeId)`, records/enums with hash/eq) + `Enum` keys + automatic `Set<T>` key dispatch
  - `@variadic(n)` C extern attribute (`GAPS.md` §3.12) + multi-platform `std.sys` (Linux/Windows `termios`/`TIOCGWINSZ`)
  - `str.byte_at(i)`, promote `starts_with`/`ends_with`/`trim` to `stdlib/std/string.sn`, checked `parse_int`/`parse_float -> (T, error)`
  - `std.io` (`eprint`/`eprintln`, unprompted `read_line`, `read_all`), `std.os` (`posix_spawn`-based `exec`, `cwd`/`chdir`/`setenv`/`env_list`), `std.file` (`stat`/`canonicalize`/`atomic_write`)
  - Structured errors (`GAPS.md` §4.1), nested match destructuring (`GAPS.md` §3.4), `snc explain <CODE>`, `snc fmt --check`, multi-file `lsp.rs`, and triage of the `105` non-compiling top-level `examples/*.sn` files (`6` broken `main` examples).

---

### Stage D — Resident Daemon, Native Dev Backend (`S5`), & Self-Hosting Bootstrap (`Track 5`)

- [ ] **S5** Persistent compiler daemon `sncd` (in-RAM ASTs, `ModAbiHash`, `ZoneMemo`, multi-file `lsp`, `<5 ms` check) + optional **Cranelift** `-O0` in-process native object backend (differential-tested against LLVM `-O2`).
- [ ] **Track 5 (Phase D Self-Hosting Bootstrap `compiler_sn/`):**
  - Replace the 10-line `examples/selfhost_lexer.sn` stub with real `lexer.sn` diff-tested token-for-token against Rust `Lexer` across `examples/` and `project/`.
  - Implement `ast.sn` + `parser.sn` -> `types.sn` + `check.sn` -> `ir.sn` + `llvm.sn` + `driver.sn` (retaining LLVM IR + `clang`/`lld` backend and thin `sn_sys.c` per settled ruling).
  - Run 3-stage bootstrap check: `snc0 (Rust)` builds `snc1 (.sn)`, `snc1` compiles `compiler_sn/` -> `snc2`, `snc2` compiles `compiler_sn/` -> `snc3`, verifying bit/IR fixpoint (`snc2 == snc3`).

---

## 5. End-State Acceptance Checklist ("If Completed, What Must Have Been Done")

A future reviewer or orchestrator should only declare the **full Zeroth-Version Speed + Self-Hosting Ready Upgrade** complete when every row below is measured and verified:

| Category | Metric / Gate | Baseline (`HEAD c45a0ab`) | Required Completion Target |
|---|---|---|---|
| **Rust compiler rebuild (`S0`)** | 1-line edit rebuild (`driver.rs` / checker module) | `18.39 s` | `< 1.5 s` with `make dev` / incremental release |
| **Front-end check (`S1`)** | `snc llm-dump project/os/main.sn` (10.7K LOC) | `576.43 ms` | `< 30 ms` (one-shot CLI), `< 5 ms` (`sncd`) |
| **Cold single-file edit (`S2`)** | Edit `examples/hello_world.sn`, rebuild `-O2` | `634.27 ms` | `< 80 ms` via `.rto` + persisted clang probe |
| **Warm unchanged rebuild (`S3`)** | Rebuild `project/os/main.sn` with no edits | `639.75 ms` | `< 15 ms` via `.deps` early cutoff |
| **Multi-module body edit (`S4`)** | Edit 1 function body in 1 of the 7 `project/os` files (this tree; the `18` in earlier docs was a fuller checkout) | Recompiles all `67,245` `.ll` lines (`2.30 s` wasm cold) | Recompiles **only that 1 module `.o`**, `< 120 ms` link (`< 50 ms` under `S5` Cranelift) |
| **Soundness (`Track 0 + Track 2`)** | `Z0.1–Z0.7`, certificate kernel, fuzz + planted-bug corpus | `REFUTED` exits `0`; wrap-vs-`ℤ`, `sqrt(2.0)`, wasm init bugs live | `0` known soundness holes; `100%` planted-bug catch; `<=5 us/obligation` recheck |
| **Security (`Track 3`)** | `pkg` downloads, `clang_id`, secrets, Rust toolchain pin | Unverified `.tar.gz`, `curl -k`, unpinned `rustc`, `snlang.pem` in root | SHA-256 + traversal guard, pinned toolchain, relocated key |
| **C Runtime & Compiler Stdlib (`Track 4`)** | `runtime.c` size + `.sn` compiler-writing primitives | `10,759L` `runtime.c`; no compound map keys, `@variadic`, or Linux `std.sys` | JSON/HTTP/sys cleanly in `.sn` over ~1–1.5K `sn_sys.c`; compiler stdlib complete |
| **Self-Hosting (`Track 5`)** | Multi-stage compiler in `.sn` | Only 10-line `selfhost_lexer.sn` stub | `snc1 -> snc2 -> snc3` fixed-point build passes full regression + golden suite |
| **Regression Suite** | `cargo test` + `examples/*.sn` sweep + `project/build.sh` | `289/289` Rust tests; `226/105` examples (`6` broken mains) | All existing + new Track 0/S0–S5/Track 2 tests green (`0` skipped/relaxed) |


---

## Completed Rabbit-Hole Upgrades (Worktree Integration Pass)

All three rabbit-hole implementation tracks were built and verified in isolated git worktrees, merged into `main`, and verified with `cargo test` (0 warnings), `planted-m1` / `planted-m3` rigs, all 29 sections of `tests/systems/run_all.sh` (including ASan), and ThreadSanitizer (`test_nursery_carve.c`, `test_wave.c`):

1. **Wave Slice-2 (`feat/wave-slice2`):**
   - Parallel multi-tile syntax `wave (tid in lo..hi) { ... }` wired end-to-end through lexer (`..`), AST (`WaveTileRange`), parser, checker (immutable `tid`, `E0812` guard against mutating outer locals inside parallel tiles), and LLVM IR (outlined `@__sn_wave_tile_*` + `@sn_wave_run_tiles` + `@sn_wave_join`).
   - Deterministic `(sender, seq)` k-way ordered stream merge (`sn_wave_stream_new`, `sn_wave_emit`, `sn_wave_stream_drain`, `sn_wave_stream_free`) and `sn_wave_tile_range`.
   - Verified with `tests/concurrency/test_wave_parallel_tiles.sn` and `tests/systems/test_wave.c` (ASan + TSan 0 warnings).

2. **SFC Slice-2 (`feat/sfc-slice2`):**
   - Lawder–King $\Theta(k)$ iterative `BIGMIN` Hilbert box-query descent + galloping `lower_bound_from` replacing perimeter-scan box range and linear out-of-box skipping.
   - Out-of-order Hilbert inserts + rebuild-epoch policy (`hilbert_insert_unordered`, `hilbert_rebuild`, `hilbert_is_dirty`, `hilbert_epoch`, auto-rebuild on read, latest-value deduplication on duplicate keys).
   - Non-square / padded Morton reservations (`morton_new_padded`, `morton_from_lex_padded`, `morton_from_bytes_padded`, `morton_logical_len`).
   - Verified with `tests/systems/test_sfc.c` (ASan + UBSan) and end-to-end SNlang execution.

3. **Proof Kernel P3 + P5–P6 (`feat/cert-p3-p6`):**
   - Content-addressed `.pcert` proof certificate cache with mandatory closure-free `recheck-on-hit` (`check_all_cached`, `recheck_cached_record`) + `.pdag` obligation DAG (`ObligationNode`, `build_obligation_dag`, `render_dag`) and bounded prune budgets in `cache.rs`.
   - `--ratchet` CLI flag and `E0712` promoted from `Allocated` to `Emitted` (`check_ratchet` detects dropped/regressed discharged obligations against baseline `sn.proof.toml`).
   - T2 `%` non-negative dividend sign axiom (`a >= 0 && m >= 1 => a % m >= 0`) and T3 constant `BinOp::Div` fold (`checked_div`) in `contracts.rs`.
   - Verified with 11/11 `cert_kernel` tests, `planted-m1` (3/3), `planted-m3` (3/3), and `ecodes` registry tests (3/3).
