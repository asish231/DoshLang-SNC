# SNlang Compile-Speed Architecture — Beating C and Rust in Agentic & Incremental Builds

**Baseline:** `snc 0.3.1` (`HEAD c45a0ab`) · **Measured on:** macOS (`arm64-apple-darwin27.2.0`), Apple clang `21.0.0`, `rustc`/`cargo` `1.97.1`  
**Scope:** Implementation specification only (no `.rs` or `.sn` files modified in this pass).  
**Companion docs:** [IMPLEMENTATION_HANDOFF.md](IMPLEMENTATION_HANDOFF.md) · [ZEROTH_VERSION_UPGRADE_PLAN.md](ZEROTH_VERSION_UPGRADE_PLAN.md) · [v2_06_rto_cache.md](../approch/rattle_lab/proposals/v2_06_rto_cache.md) · [h4_iterate_speed.md](../approch/rattle_lab/proposals/h4_iterate_speed.md) · [h2_checker_loop.md](../approch/rattle_lab/proposals/h2_checker_loop.md) · [PRODUCTION_READY_UPGRADE.md](PRODUCTION_READY_UPGRADE.md)

---

## 1. Executive Summary & Measured Baseline

Why does `snc` currently pay hundreds of milliseconds to seconds on small edits and warm rebuilds — even though `check_programs_opts` itself finishes in **10.5–14.6 ms** on an 18-file, 10,732-line project (`project/os/main.sn`) and **11.38 ms** on a 5,003-line, 70,014-token synthetic file?

Profiling `snc` stage-by-stage at `HEAD c45a0ab` reveals **six concrete bottlenecks**, every one directly verifiable in the compiler source:

| # | Bottleneck | Source Location | Measured Cost (`HEAD c45a0ab`) | Impact |
|---|---|---|---|---|
| **B1** | Quadratic lexer line/col rescan (`Lexer::loc` scans bytes from offset `0` per token) | [`lexer.rs:444-469`](../compiler/src/lexer.rs#L444-L469) | **546.12 ms** on `project/os` (75,211 tokens, 18 files); **2,360.51 ms** on 5,003-line / 70,014-token `/tmp/ten_k_exact.sn` (2,479.62 ms on 15,003-line dense file) | **~89–98%** of front-end CPU time; `SourceFile::new+loc` does the same lookup in **0.867 ms**; inline byte scan takes **~0.18 ms** |
| **B2** | Cache check runs **after** lex/parse/check/lower/emit | [`driver.rs:184-297`](../compiler/src/driver.rs#L184-L297) | Warm `--emit-llvm` on `project/os`: **639.75 ms** (cold: **648.95 ms**); warm `--target=wasm32`: **634.94 ms** | Unchanged rebuilds on 10K LOC still pay full front-end + lowering |
| **B3** | Full 10,759-line `runtime.c` recompiled by `clang` on every 1-line `.sn` edit | [`driver.rs:317-360`](../compiler/src/driver.rs#L317-L360), [`cache.rs:77-117`](../compiler/src/cache.rs#L77-L117) | `hello_world.sn` cold `-O2`: **634.27 ms**; `clang runtime.c -O2 -c` alone: **569.25 ms** (**89.7%**); `.ll + rt2.o`: **36.72 ms** | Single largest backend tax on edit-compile-run; solved by [RTO (`v2_06_rto_cache.md`)](../approch/rattle_lab/proposals/v2_06_rto_cache.md) |
| **B4** | Unconditional `!dbg` IR bloat + $O(L)$ linear `DbgInfo::diloc` scan | [`ir.rs:117-127`](../compiler/src/ir.rs#L117-L127), [`ir.rs:1048-1051`](../compiler/src/ir.rs#L1048-L1051) | `os_verify.ll`: **36.89%** debug bytes (`1,089,494 / 2,953,733 B`), `7,495` `!DILocation` nodes; `os_wasm.ll`: **36.85%** debug bytes (`1,089,494 / 2,956,309 B`) | Bloats IR by ~37%, slows `lower` (`60.25 ms`), and triggers Apple clang 21 missing-`!dbg` warnings on inlinable prologue calls |
| **B5** | Repeated `opaque_pointer_flag` subprocess probing + wrong probe order | [`driver.rs:590-677`](../compiler/src/driver.rs#L590-L677) | **~44 ms** per `snc` invocation (`-opaque-pointers` **22.47 ms** fail + `-Xclang -opaque-pointers` **21.71 ms**) | Never probes `[]` first (which works on Clang 15+ in **32.56 ms** once) and never persists across CLI runs |
| **B6** | `-O2` default everywhere + sequential `snc test` + non-incremental Rust release build | [`main.rs:28,79,129`](../compiler/src/main.rs#L28), [`test.rs:135-234`](../compiler/src/test.rs#L135-L234), [`Cargo.toml`](../compiler/Cargo.toml) | `os_wasm.ll` `clang -c`: **1,552.48 ms** at `-O2` vs **142.37 ms** at `-O0` (**10.9×**, or **117.18 ms** stripped); Cargo 1-line edit: **18.39 s** default vs **0.80 s** with `incremental = true` (**23.0×**) | Kills agent iteration speed on both user `.sn` test loops and compiler development |

### Measured End-to-End Stage Table (`HEAD c45a0ab`)

All timings below are min-of-3 (or single run for the temp-copy Cargo benchmark) measured on this quiet machine against `compiler/target/release/libsnc.rlib` and `./snc`:

| Workload | Stage / Configuration | Measured Time |
|---|---|---:|
| `project/os/main.sn` (18 files, 10,732 LOC, 353,179 B, 75,211 toks) | `Lexer::tokenize` (current) | **546.12 ms** |
| `project/os/main.sn` | `SourceFile::new` + `SourceFile::loc` × 75,211 (in-tree binary search) | **0.867 ms** |
| `project/os/main.sn` | Raw byte `(line, col)` linear scan over all 18 files | **0.175 ms** |
| `project/os/main.sn` | `Parser::parse_file` (includes `Lexer::tokenize`; parse-only ≈ 4.43 ms) | **550.55 ms** |
| `project/os/main.sn` | `check_programs_opts` (10.52 ms best; 10.5–14.6 ms across runs) | **10.52 ms** |
| `project/os/main.sn` | `ir::lower` | **60.25 ms** |
| `project/os/main.sn` | `llvm::emit_llvm` | **2.86 ms** |
| `project/os/main.sn` | `snc llm-dump` (full CLI check-only) | **576.43 ms** |
| `project/os/main.sn` | `snc --emit-llvm` (`SNC_CACHE=0` cold vs warm hit) | **648.95 ms** / **639.75 ms** |
| `project/os/main.sn` | `snc --target=wasm32 --no-runtime` (cold vs warm hit) | **2,300.35 ms** / **634.94 ms** |
| `project/os/main.sn` (`os_wasm.ll`) | `clang --target=wasm32 -O2 -c` (with `!dbg` / stripped) | **1,552.48 ms** / **1,539.44 ms** |
| `project/os/main.sn` (`os_wasm.ll`) | `clang --target=wasm32 -O0 -c` (with `!dbg` / stripped) | **142.37 ms** / **117.18 ms** |
| `/tmp/ten_k_exact.sn` (5,003 LOC, 70,014 toks) | `lex` / `parse_file` / `check` / `lower` / `emit` | **2,360.51** / **2,407.86** / **11.38** / **18.83** / **4.59 ms** |
| `examples/hello_world.sn` | Cold `-O2` (`SNC_CACHE=0`) vs Cold `-O0` (`SNC_CACHE=0`) vs Warm `-O2` | **634.27** / **205.21** / **3.38 ms** |
| `compiler/runtime.c` (10,759 LOC) | `clang -O2 -c` vs `clang -O0 -c` | **569.25 ms** / **105.48 ms** |
| `hello.ll + rt.o` split link | `clang -O2` vs `clang -O0` | **36.72 ms** / **35.68 ms** |
| `compiler/` Rust rebuild (`cargo build --release`) | Clean / 1-line `driver.rs` edit (`incremental = false`) | **18.63 s** / **18.39 s** |
| `compiler/` Rust rebuild (`[profile.release] incremental = true`) | 1st build / 1-line `driver.rs` edit / 1-line `check.rs` edit (and dev `cargo build` clean/edit: **9.04 s** / **1.17 s**) | **15.61 s** / **0.80 s** / **0.69 s** |

---

## 2. How SNlang's Build Model Compares: Cargo-to-Clang vs Gradle vs Target Architecture

### 2.1 Today's Model (`snc 0.3.1`)
Today `snc` runs as a **monolithic whole-program compiler + single-shot `clang` driver**:
1. [`driver::load_recursive`](../compiler/src/driver.rs#L786-L826) parses the entry file and every transitive `use` module into `files: Vec<SourceFile>` and `programs: Vec<Program>`.
2. [`check::check_programs_opts`](../compiler/src/check.rs#L826-L1052) builds a single whole-program `CheckDb` across all programs.
3. [`ir::lower`](../compiler/src/ir.rs#L297-L510) lowers all programs into one `IrModule` (`strings`, `functions`, `globals`) and [`llvm::emit_llvm`](../compiler/src/llvm.rs#L14-L150) writes one monolithic `.ll` file.
4. [`cache::fingerprint`](../compiler/src/cache.rs#L77-L117) hashes **every** source byte, option, linked `.o`, `clang_id`, `compiler_id`, and `runtime.c` byte into one 64-bit FNV-1a key.
5. [`driver::compile`](../compiler/src/driver.rs#L317-L360) invokes `clang <tmp>.ll compiler/runtime.c -O2 -o <out>` on every single source edit.

### 2.2 Why Whole-Program Lowering Prevents File/Function Incrementalism Today
Moving to file-level or function-level incremental `.o` caching is currently blocked by **five specific couplings** in `ir.rs` and `check.rs`:
1. **Order-dependent file-ID mangling:** [`ir.rs:362`](../compiler/src/ir.rs#L362) and [`ir.rs:799-800`](../compiler/src/ir.rs#L799-L800) emit `sn_fn_m{p.file}_{name}` where `p.file: u32` is assigned by DFS traversal order in `load_recursive`. Adding a `use` above another `use` shifts downstream `file` IDs and invalidates unchanged modules' symbols.
2. **Global sequential string literal table:** [`llvm.rs:51-56`](../compiler/src/llvm.rs#L51-L56) emits `@.str.0`, `@.str.1`, ... from a single module-wide `IrModule.strings` `Vec`. Inserting one string in file A shifts every `@.str.N` index in file B.
3. **Global vtable slot layout (`@vtab_{cls}`):** [`ir.rs:512-536`](../compiler/src/ir.rs#L512-L536) builds vtable arrays indexed by global `db.vtable_methods` discovery order ([`check.rs:2068-2070, 2210-2212`](../compiler/src/check.rs#L2068-L2070)). Adding a new method in any blueprint can shift vtable slot indices globally.
4. **Combined `@sn_init_globals()`:** [`ir.rs:654-783`](../compiler/src/ir.rs#L654-L783) gathers `module_stmts`, `global_pools`, and `lcell_globals` across all modules into one initialization function.
5. **Global non-deterministic iteration over generics:** [`ir.rs:424-447`](../compiler/src/ir.rs#L424-L447) iterates `db.instantiated` and `db.instantiated_funcs` (`HashMap::values()`), mixing monomorphized codegen across arbitrary callers.

### 2.3 Target Model: Hybrid Gradle ABI-Cutoff + Cargo CGU/RTO + Thin Dev Backend
To beat both C (which re-parses headers per TU and pays full `clang` frontend/optimizer time) and Rust (which compiles large monomorphized LLVM bitcode CGUs), `snc` should combine:

| Mechanism | Borrowed From | How It Applies to `snc` |
|---|---|---|
| **Pre-compiled runtime objects (`.rto`)** | Cargo `target/deps` | Compile `runtime.c` once per `(runtime_bytes, clang_id, triple, opt, coverage, debug)` ([`v2_06_rto_cache.md`](../approch/rattle_lab/proposals/v2_06_rto_cache.md)) |
| **Module ABI-signature cutoff** | Gradle / `rustc` `.rmeta` | Hash each module's public interface (`ModAbiHash`). Body-only edits re-emit and recompile **only that module's `.o`** |
| **Per-module / per-function Thin-CGU `.o` + `lld`** | `rustc` CGUs + ThinLTO | Emit canonical module-named IR (`@.str.<hash>`, `sn_m__<mod>__<fn>`), compile changed modules with `-O0`/`-O1`, link via `lld`/`ld` |
| **Check-only & Goalboard agent loop** | `cargo check` / Rattle | Keep `snc llm-dump --gate=contracts` check-only (~15–20 ms on 10K LOC after lexer fix) with zero LLVM/clang invocation |
| **In-memory daemon (`sncd`) / direct dev emitter** | Gradle daemon / `wasm_emit.rs` | Keep parsed ASTs, `ModAbiHash`, and `ZoneMemo` warm in RAM; bypass `clang` via direct machine-code (Cranelift) or fast `-O0` object caching for tests |

---

## 3. Tier 1 — Immediate High-ROI Fixes (S Effort, ~10×–50× Faster Inner Loop)

Every Tier 1 item removes pure waste with **zero language-syntax change** and preserves existing golden semantics.

### 3.1 Fix `Lexer::loc` from $O(N^2)$ to $O(N)$ (`compiler/src/lexer.rs`)
- **Problem:** `Lexer::mk` (`lexer.rs:444-456`) calls `self.loc(start)` (`lexer.rs:458-469`), which iterates `self.bytes[..offset]` from byte `0` for every token. Note that `Parser::parse_file(file, src)` (`parser.rs:14`) constructs `Lexer::new(file, src)` without a `SourceFile`, and `mk(&self, ...)` currently takes `&self`.
- **Concrete Fix (two clean options; Option A avoids allocating `Vec<usize>`):**
  - **Option A (Tracking cursor in `Lexer`):** Maintain `loc_line: u32` (init `1`), `loc_col: u32` (init `1`), and `loc_pos: usize` (init `0`) on `Lexer<'a>`, changing `mk(&mut self, ...)` (or using `Cell`) to advance monotonically to `start` (with a cold fallback if an error ever queries an earlier offset). Every byte in `src` is inspected **at most once** for newlines.
  - **Option B (Precompute `line_starts` in `Lexer::new` / share `SourceFile`):** `SourceFile::new` (`span.rs:39-56`) already builds `line_starts: Vec<usize>` in one linear pass and resolves `loc(offset)` in $O(\log L)$ (**0.867 ms** total for all 75,211 tokens of `project/os`). Computing `line_starts` once inside `Lexer::new` (or passing `&SourceFile`) guarantees $O(N + T \log L)$ while keeping `mk(&self, ...)` immutable.
- **Expected Impact:** Lexing `project/os` drops from **546.12 ms → <1 ms**; `snc llm-dump project/os/main.sn` drops from **576.43 ms → ~15–20 ms** (`check` ~10.5–14.6 ms + `parse` ~4.4 ms).
- **Regression Gate:** Unit test verifying identical `(line, col)` for every token (including multi-line strings, `/* ... */` block comments, `//` line comments, and error messages) against the reference `SourceFile::loc` on `project/os/*.sn` and dense single-file inputs.

### 3.2 Implement RTO (`.rto`) Runtime Object Cache (`compiler/src/cache.rs`, `compiler/src/driver.rs`)
Fully specified in [`approch/rattle_lab/proposals/v2_06_rto_cache.md`](../approch/rattle_lab/proposals/v2_06_rto_cache.md); concrete implementation checklist:
- Add `cache::runtime_fingerprint(runtime_bytes, clang, triple, opt, coverage, debug_g, freestanding_flag) -> String` using FNV-1a-64 (`cache.rs:15-22`).
  - **Must include:** `runtime_bytes` (distinguishes `runtime.c` vs `runtime_freestanding.c`), `clang_id(clang)` (`cache.rs:49-63`), `triple`, `opt`, `coverage`, `debug_g` (`opts.opt == "0"` or `compile_debug`), and `freestanding_flag` (whether `-ffreestanding` is passed to clang, distinguishing wasm vs hosted `--freestanding`).
  - **Must exclude:** `compiler_id()` (`cache.rs:65-75`) so rebuilding `snc` does not invalidate cached runtime objects when `runtime.c` is unchanged.
  - **System-header safeguard:** `runtime.c` includes OS headers (`<sys/event.h>`, `<pthread.h>`, etc. at [`runtime.c:10-50`](../compiler/runtime.c#L10-L50)) and zero local `.h` files. Fold SDK/sysroot identity (e.g., `xcrun --show-sdk-version` or `clang -v` resource/sysroot path) into `clang_id` so Xcode/OS SDK upgrades cannot serve a stale `.rto`.
- Store/fetch `<fp>.rto` in `cache_dir()` (`cache.rs:120-128`), guarded by `cache_enabled()` (`SNC_CACHE=0` bypasses). Two critical fixes to [`cache.rs`](../compiler/src/cache.rs):
  - **Thread-safe `write_atomic` (`cache.rs:171-181`):** currently uses `std::process::id()` only, so worker threads in `snc test -j` would collide on the same temp filename — include an `AtomicU64` sequence counter alongside PID.
  - **Dedicated `prune()` budget (`cache.rs:184-224`):** `prune()` currently ignores non-`.bin`/`.ll` extensions — add a separate `.rto` cap (e.g., keep newest 16 `.rto` files independently of `.bin`/`.ll` churn) and `.deps` cleanup.
- Wire all **3 clang runtime call sites**:
  1. `driver::compile()` (`driver.rs:317-360`): fetch or compile `runtime.c -c -O{opt} [-g] -o <fp>.rto` via `write_atomic`, then run `clang <tmp>.ll <fp>.rto -O{opt} -o <out> ...`.
  2. `driver::compile_wasm()` (`driver.rs:462-484`): consult `<fp>.rto` before compiling `runtime.c` with `--target={triple} -ffreestanding -O{opt} -c`.
  3. `driver::compile_debug()` (`driver.rs:758-765`): consult `<fp>.rto` with `-O0 -g`, passing `<fp>.rto` directly as `rt_o` input to `clang link`.
- **Expected Impact:** Cold single-file edit-compile at `-O2` drops from **634.27 ms → ~40–60 ms** (**>10× speedup**); `-O0` drops from **205.21 ms → ~35–45 ms**.
- **Regression Gate:** `runtime_fingerprint_covers_*` unit tests (each input toggled independently; `compiler_id()` excluded) + parallel race test (`snc test` workers racing on `.rto` miss).

### 3.3 Two-Tier Early Cache Lookup (`compiler/src/driver.rs`, `compiler/src/cache.rs`)
- **Problem:** `compile()` runs `load_recursive` + `check_programs_opts` + `lower` + `emit_llvm` **before** calling `cache::get` (`driver.rs:184-297`). Even on an unchanged rebuild of `project/os`, `snc` wastes **~635–640 ms** before hitting the cache.
- **Concrete Fix:** Add a fast pre-check manifest `<pre_key>.deps` in `cache_dir()`:
  1. Compute `pre_key = fnv(canonical_entry_path, triple, opt_key, opts.libs, opts.coverage, clang_id, compiler_id, runtime_metadata(mtime, size))`.
  2. Read `<pre_key>.deps` (recording `(file_path, byte_len, mtime_secs, mtime_nanos)` for every transitive `.sn` + linked `.o` file, `content_fp`, `can_link: bool`, and any rendered compiler warnings `W-CONTRACT`/`W-SFC-T5B`; skip the fast path when `opts.coverage == true` or store `cov_slots`/`cov_files` in `.deps`).
  3. `stat()` every listed path. If every `(len, mtime)` matches (and `mtime` is strictly older than `.deps` creation time to defeat coarse filesystem timestamp granularity), replay any recorded `stderr` warnings (`driver.rs:202-204`), skip `load_recursive`/`check`/`lower`/`emit_llvm`, and jump straight to `cache::get(&content_fp, !opts.emit_llvm)` (honoring `can_link`).
  4. If any `(len, mtime)` changed or `.deps` is missing, fall through to the exact content-hashed `compile()` pipeline and rewrite `<pre_key>.deps` on success.
- **Expected Impact:** Warm unchanged rebuilds on 10K+ LOC projects drop from **~635–640 ms → <5 ms** (`stat()` on 18 files takes ~0.1 ms).

### 3.4 Gate `!dbg` Metadata & Make `DbgInfo::diloc` $O(1)$ (`compiler/src/ir.rs`, `compiler/src/llvm.rs`, `compiler/src/driver.rs`)
- **Problem:**
  1. `DbgInfo::diloc` (`ir.rs:117-127`) linearly scans `self.lines: Vec<(u32, u32, u32, u32, u32)>` (7,495 entries on `project/os`) on every emitted IR line (`ir.rs:1048-1051`, `1099-1102`).
  2. `emit_llvm` unconditionally writes `!DIFile`/`!DISubprogram`/`!DILocation` and `, !dbg !N` (**36.89%** of `os_verify.ll`, **1.09 MB**), even when `-O2` (or `--target=wasm32 --no-runtime`) never requests DWARF `-g`.
  3. Functions that emit prologue instructions while `self.cur_loc` is `None` trigger clang's `inlinable function call in a function with debug info must have a !dbg location` warning.
- **Concrete Fix:**
  1. Add `line_index: HashMap<(u32, u32, u32, u32), u32>` inside `DbgInfo` (`ir.rs:42-57`) for $O(1)$ deduplication in `diloc()`.
  2. Gate debug metadata emission via `ir::emit_debug_info_enabled(bool)` (paralleling `ir::lane_inline` / `ir::lane_poison` at `ir.rs:261-306`), enabled **only** in `compile_debug()`, when `opts.opt == "0"`, or under an explicit `--debug-info` / `-g` flag. (Verified across `compiler/tests/`: zero tests assert `!dbg`/`DISubprogram`/`DILocation` under `-O2`, while `golden.rs:1064-1091` exercises `snc debug` via `compile_debug()`.)
  3. When debug info IS enabled, initialize `cur_loc` to `(f.span.file, decl_line, 1)` on entry to `lower_fn` (`ir.rs:805-840`), `lower_init_globals` (`ir.rs:660-680`), and child closure/spawn functions so every call inside a `!dbg`-annotated function carries a valid `!dbg` location.
- **Expected Impact:** `lower` drops measurably, release `.ll` shrinks by **~37%**, clang parses 37% fewer IR bytes (**17.7%** faster wasm `-O0` compile: `142.37 ms → 117.18 ms`), and zero LLVM debug verifier warnings fire. Existing `snc debug` test (`golden.rs:1064-1091`) stays green because `compile_debug` keeps `emit_debug_info_enabled(true)`.

### 3.5 Fix `opaque_pointer_flag()` Probe Order & Persistence (`compiler/src/driver.rs`)
- **Problem:** `opaque_pointer_flag(clang)` (`driver.rs:590-677`) never probes `&[]`, wastes **22.47 ms** failing on `-opaque-pointers` (which Apple clang 21 misparses as `-o paque-pointers` and returns `rc=0` with no `probe.o`), then spends **21.71 ms** probing `-Xclang -opaque-pointers`, and repeats both probes on every CLI process.
- **Concrete Fix:**
  1. Probe order: `&[]` first (Clang 15+ default — succeeds immediately on Apple clang 21 and modern Linux/Windows LLVM in one call), then `&["-Xclang", "-opaque-pointers"]` (safe on drivers that drop `-opaque-pointers` because cc1 rejects unknown flags without `-o` misparsing), then `&["-opaque-pointers"]` last.
  2. Persist the result in `$SNC_CACHE_DIR/clang-opaque-<fnv(clang_id)>.probe` (`"none"`, `"driver"`, or `"xclang"`).
- **Expected Impact:** Saves **~44 ms** on every cold CLI link after the first toolchain probe.

### 3.6 Parallel `snc test` & Fast Dev Optimization Profile (`compiler/src/test.rs`, `compiler/src/main.rs`)
- **Problem:** `snc test` (`test.rs:135-234`) runs every test sequentially (`for (i, c) in selected.iter().enumerate()`) and defaults to `-O2` (`main.rs:79`). On LLVM, `-O2` costs **10.9×** more clang time than `-O0` on 10K-LOC IR (`1,552.48 ms` vs `142.37 ms`) and **5.4×** on `runtime.c` (`569.25 ms` vs `105.48 ms`).
- **Concrete Fix:**
  1. Add `--jobs / -j` (defaulting to `std::thread::available_parallelism()`) to `snc test`, using `std::thread::scope` to compile and execute independent `TestCase`s concurrently (note `ir::COV` / `LANE_INLINE` / `LANE_POISON` at `ir.rs:219,264` already use `thread_local!`, so worker threads are naturally isolated).
  2. Pre-warm the shared `.rto` runtime object **once** on the main thread before spawning workers so N workers do not race compiling `runtime.c`.
  3. Default `snc test` (and add a `--dev` / `-O0` recommendation for agent edit loops) to `-O0` (or `-O1` when lane-inlining parity is wanted without full `-O2` optimization). Keep `-O2` as default for `snc <file.sn>` release binaries unless `--dev` is passed.
  4. Optional `--check-only` mode on `snc test` for pure compile-check verification without linking binaries.

---

## 4. Tier 2 — Breaking the Whole-Program Wall (Module ABI Cutoff + Parallel Thin-CGU Compilation, M–L Effort)

Tier 1 makes single-file / small-edit rebuilds ~10–15× faster (~40–60 ms). To make **large multi-module projects (50K–500K+ LOC)** compile faster than C (`clang`) and Rust (`rustc`), `snc` must stop re-lowering and re-compiling unchanged `.sn` modules.

### 4.1 Deterministic, Order-Independent Symbol & String Naming (`ir.rs`, `llvm.rs`, `check.rs`)
Eliminate all five global ordering dependencies identified in §2.2:

| Global Coupling | Current (`HEAD c45a0ab`) | Incremental-Safe Replacement |
|---|---|---|
| Function symbols | `sn_fn_m{file}_{name}` (`ir.rs:362, 799-800`), keyed by DFS `file: u32` | Canonical module-path symbol: `sn_m_<escaped_modpath>__<fn>` (e.g., `sn_m_std_term__read_key`; root entry uses `sn_m_root__<fn>` except `@main` entry wrapper) |
| String constants | Sequential `@.str.0`, `@.str.1` (`llvm.rs:51-56`) | Content-addressed deduplicated globals: `@.str.<fnv1a_64_or_sha256_prefix>` with `linkonce_odr unnamed_addr constant` (linker deduplicates identical strings across `.o` files automatically) |
| Vtable layout | Global discovery-order `db.vtable_methods` (`check.rs:2068-2070, 2210-2212`, `ir.rs:514-536`) | Sort `vtable_methods` canonically OR emit `@vtab_*` into one tiny `glue.ll` unit whose ABI hash triggers re-emit only when class/method signatures change |
| Module init | Combined `sn_init_globals()` (`ir.rs:654-783`) | Emit per-module `sn_init_mod_<modpath>()` guarded by its own `i1` flag, and call all module init functions in topological `use` order from a 10-line `glue.ll` `@sn_init_globals()` |
| Monomorphized generics | Arbitrary `HashMap` order in `ir.rs:424-447` | Deterministic canonical mangling (`mono_name`) into a dedicated `mono_<key>.ll` (or per-canonical-owner `.ll`) cached by `(template_ast_hash, resolved_arg_abi_hashes)` |

### 4.2 Module ABI Digest (`ModAbiHash`) & Body-Only Cutoff
For each parsed+checked module `M`, compute two hashes:
1. **`ModAbiHash(M)`** — FNV-1a-64 (or SHA-256 for BEDROCK alignment) over:
   - Function signatures (`name`, `params`, `ret`, `is_verified`, `requires`/`ensures` canonical DBM edges, `FnBorrowSummary.scc_accum_params` + `pinned_lane_req`, `wave_pure_fns` bit)
   - `record`, `extern struct`, `enum`, `contract`, `blueprint` (fields, methods, parent/contracts, size/offsets)
   - `extern` declarations + `extern const` values + `global` types (`lcell_globals`, `global_pools` modes)
   - Transitive `ModAbiHash(D)` of direct `use` dependencies `D`
   - **Explicitly excluded from `ModAbiHash(M)`:** function **bodies** of non-generic functions, whitespace, comments, span line numbers.
2. **`ModBodyHash(M)`** — hash of `M`'s AST bodies + `ModAbiHash(M)` + `opt_key` + `triple`.

**Incrementality payoff (the Gradle/Cargo cutoff):**
- **Edit inside a function body (most agent edits):**
  - `ModAbiHash(M)` is **identical** → skip lowering and re-compiling all other modules `N ≠ M`.
  - Lower **only `M`** (`M.ll`, ~100–300 lines instead of 67,000 lines), run `clang -c M.ll -o M.o` (**~15–25 ms**), and link `[M.o, cached_other.o..., glue.o, rt.rto]` with `lld` (**~15–30 ms**).
  - Total incremental edit-to-binary latency on large multi-file projects stays bounded by the **changed module**, not total project LOC.
- **Edit to a signature / struct / contract:**
  - `ModAbiHash(M)` changes → only direct/transitive dependents whose `use` graph touches `M` re-lower and recompile in parallel via worker threads.

### 4.3 Linker Speed (`lld` / `ld64` / Dead Stripping)
- On Linux/ELF targets, probe and pass `-fuse-ld=lld` (or `mold` if present) instead of `GNU ld`.
- Add `-Wl,-dead_strip` (macOS) / `-Wl,--gc-sections` + `-ffunction-sections -fdata-sections` when compiling `.rto` and module `.o` files so unused parts of `runtime.c` (e.g., HTTP/JSON/crypto when only printing) are stripped at link time without recompiling `runtime.c`.

---

## 5. Tier 3 — Beating C & Rust Head-to-Head (`sncd` Daemon + Direct Dev Backend, L Effort)

Even modular `.ll -> clang -c` hits a floor around ~30–50 ms per edit because spawning `clang` parses textual LLVM IR on every changed module. To beat both `cargo check`/`cargo build` and `gcc`/`clang` rebuilds:

1. **Resident Compiler Daemon (`sncd` / `snc lsp` extension):**
   - Keep `SourceFile`s, parsed `Program`s, `ModAbiHash`es, `ZoneMemo` (already content-keyed at [`dbm.rs:211-236`](../compiler/src/dbm.rs#L211-L236)), and `Module.o` handles resident in RAM over a Unix domain socket / stdio RPC.
   - `snc check` / `snc llm-dump` on a 1-file edit re-lexes, re-parses, and re-checks **only the invalidated module(s)** in **<5 ms** (zero cold-start process spawn, zero re-reading unchanged files from disk).
   - Fixes the existing [`lsp.rs:163,173`](../compiler/src/lsp.rs#L163-L173) limitation where `lsp` only checks single files (`check_programs(&[program])`) without resolving `use` imports.
2. **Direct Machine-Code Dev Backend (`-O0` Fast Path):**
   - SNlang already proves in [`wasm_emit.rs`](../compiler/src/wasm_emit.rs) that bypassing textual LLVM IR + `clang` works cleanly for a bytecode target.
   - For native dev/test runs (`-O0`), emit machine code directly in-process via **Cranelift** (`cranelift-codegen` + `cranelift-object`) directly to ELF/Mach-O/COFF `.o` bytes in memory (bypassing LLVM IR string generation and `clang` subprocess spawning), while reserving LLVM IR + `clang -O2/-O3` for `--release` / production builds.
   - Gate backend parity via differential CI tests: every dev-backend test also passes under `--opt=2` LLVM.

---

## 6. Fixing Slow Rust `cargo build` Rebuilds on `snc` Itself

Users building or hacking on `snc` itself hit ~9–14 s per edit because of three fixable Rust configuration issues:

### 6.1 Measured Cargo Profile Bottleneck
Checked against [`compiler/Cargo.toml`](../compiler/Cargo.toml) (no `[profile.release]` section) and [`Makefile:10`](../Makefile#L10) (`cargo build --release`):
- Cargo disables incremental compilation in `--release` by default (`incremental = false`), so a **1-line comment edit** in `driver.rs` took **18.39 s** (clean release: **18.63 s**).
- Adding `[profile.release] incremental = true` in `compiler/Cargo.toml`:
  - First build (populates incremental cache): **15.61 s**
  - Subsequent 1-line edit in `driver.rs`: **0.80 s** (**23.0× speedup**)
  - Subsequent 1-line edit in `check.rs`: **0.69 s** (**26.7× speedup**)
- Cargo's default `dev` profile (`cargo build`) builds cleanly in **9.04 s** and rebuilds a 1-line edit in **1.17 s**, while giving full Rust backtraces and fast `cargo test` reuse.

### 6.2 Recommended `compiler/Cargo.toml` & `Makefile` Profiles
1. Add to [`compiler/Cargo.toml`](../compiler/Cargo.toml):
   ```toml
   [profile.release]
   incremental = true
   ```
   *(CI/release workflows in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) run `cargo test --release` + `cargo build --release` and can pass `CARGO_INCREMENTAL=0` if non-incremental release artifacts are desired, while local developer rebuilds drop from ~18.4 s to ~0.8 s.)*
2. Add a `dev` target in [`Makefile`](../Makefile) (`cd compiler && cargo build && cp target/debug/snc ../snc`) for compiler hacking, keeping `make snc` for release builds.

### 6.3 Breaking Up Monolithic CGUs (`check.rs` 12,109L and `ir.rs` 8,188L)
Together `check.rs` (**564,479 bytes**) and `ir.rs` (**379,761 bytes**) account for **63.0%** (`20,297 / 32,213` lines) of all `compiler/src/*.rs` code (**68.8%** by bytes: `944,240 / 1,371,571 B`) in two single-file modules:
- A single edit in `check.rs` forces `rustc` to re-typecheck and re-lower the entire 12K-line module as one unit, limiting LLVM's per-CGU parallelism (`codegen-units = 16`).
- **Recommended module split (behavior-preserving refactor):**
  - `compiler/src/check/`: `mod.rs` (`CheckDb`, `Checker`, `check_programs_opts`), `collect.rs`, `contracts.rs` (DBM/tiers/discharge), `regions.rs` (`scc_accum_fixpoint`, `lane_of`, `E-ESCAPE`, `E-GC-IN-LANE`), `waves.rs` (`E0812`, `E-R1`), `borrow.rs` (borrows/moves/`own<T>`), `expr.rs`, `stmt.rs`.
  - `compiler/src/ir/`: `mod.rs` (`IrModule`, `DbgInfo`, `Cx`, `lower`), `globals.rs`, `fn_lower.rs`, `stmt.rs`, `expr.rs`, `lanes.rs`, `contracts.rs`, `ffi.rs`.

---

## 7. Implementation Sequence & Verification Gates

| Phase | Deliverables | Verification Gate | Target Latency Improvement |
|---|---|---|---|
| **S0 (1 day)** | `Cargo.toml` `[profile.release] incremental = true` + `Makefile` `dev` target | 1-line edit `driver.rs` / `check.rs` rebuild `< 1.5 s`; `289/289` tests green | Rust compiler edit rebuild: **18.39 s → ~0.80 s** |
| **S1 (1–2 days)** | `Lexer` $O(N)$ line/col + `DbgInfo::diloc` $O(1)$ + `!dbg` gated (`-O0` / `snc debug` / `-g`) | Exact token `(line,col)` parity test vs `SourceFile::loc`; `debug_drives_lldb_with_sn_source_lines` green; `project/os` `llm-dump` `< 30 ms` | Front-end (`project/os`): **~640 ms → ~20–25 ms** |
| **S2 (1–2 days)** | `.rto` cache ([`v2_06_rto_cache.md`](../approch/rattle_lab/proposals/v2_06_rto_cache.md)) + `write_atomic` seq fix + `opaque_pointer_flag` `[]`-first & persistent probe | `runtime_fingerprint_covers_*` unit tests; `hello_world` cold `-O2` `< 80 ms`; `wasm` & `snc debug` green | Cold `.sn` edit-build `-O2`: **634 ms → ~45–60 ms** |
| **S3 (1–2 days)** | Two-tier pre-check `.deps` manifest in `cache.rs` + parallel `-O0`/`-O1` `snc test` | Warm `project/os` build `< 10 ms`; stale-mtime & warning-replay negative tests; parallel `snc test` race-free across workers | Warm unchanged rebuild (`project/os`): **~635 ms → < 10 ms** |
| **S4 (1–2 wks)** | Canonical symbol/string naming + `ModAbiHash` + per-module `.ll`/`.o` + `lld` dead-strip | Body-only edit in 1 of 18 `project/os` files recompiles only 1 `.o`; byte-identical behavior on `289/289` | Multi-module body edit: scales with **changed module**, not project LOC |
| **S5 (future)** | `sncd` resident daemon + optional Cranelift `-O0` dev backend | Resident check `< 5 ms`; differential test parity between Cranelift `-O0` and LLVM `-O2` | Edit-to-run on large codebases: **< 50 ms** without invoking `clang` |
