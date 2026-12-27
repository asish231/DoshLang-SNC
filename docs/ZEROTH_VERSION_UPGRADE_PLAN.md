# SNlang Zeroth Version (`snc 0.3.x`) Upgrade Plan — Before Self-Hosting

**Baseline:** `snc 0.3.1` (`HEAD c45a0ab`) · **Scope:** Implementation roadmap only (no `.rs` or `.sn` files modified in this pass).  
**Companion docs:** [IMPLEMENTATION_HANDOFF.md](IMPLEMENTATION_HANDOFF.md) · [BOOST_COMPILE_SPEED_ARCHITECTURE.md](BOOST_COMPILE_SPEED_ARCHITECTURE.md) · [PRODUCTION_READY_UPGRADE.md](PRODUCTION_READY_UPGRADE.md) · [FINAL_BRIEF_V2.md](../approch/rattle_lab/FINAL_BRIEF_V2.md) · [h2_checker_loop.md](../approch/rattle_lab/proposals/h2_checker_loop.md) · [v2_06_rto_cache.md](../approch/rattle_lab/proposals/v2_06_rto_cache.md) · [GAPS.md](GAPS.md) · [THREAT_MODEL.md](THREAT_MODEL.md) · [C_DEPENDENCY.md](C_DEPENDENCY.md) · [SELF_HOSTING_GAP_ANALYSIS.md](../SELF_HOSTING_GAP_ANALYSIS.md)

---

## 1. Current Baseline & Architectural Answers (`HEAD c45a0ab`)

### 1.1 Why `compiler/runtime.c` Exists & How Rust / Go Compare
- [`compiler/runtime.c`](../compiler/runtime.c) (**10,759 lines**, 397,750 bytes) defines **383 global `sn_*` functions** (`344` unique `@sn_*` declarations in [`llvm.rs:239-645`](../compiler/src/llvm.rs#L239-L645)). Every native build compiles and links `runtime.c` directly into the output binary (`driver.rs:317-360`), giving every executable GC/ARC, strings, lists, maps, channels, green scheduler/reactor, JSON, HTTP, TCP, SHA-256/MD5/HMAC, `StringBuilder`, arenas/lanes, `lcell`, `wave`, `morton`/`hilbert`, `zset`, `zfix`, `tape`, `pool`, and `sn_sys_ioctl` — even if the user program only prints `"hi"`.
- [`compiler/runtime_freestanding.c`](../compiler/runtime_freestanding.c) (**379 lines**, **64 `sn_*` definitions**) swaps out pthreads/POSIX/GC for `--freestanding`, though it still links system libc symbols (`calloc`, `free`, `realloc`, `fprintf`, `exit`, `atof`, `atoll`) when compiled on host libc.
- **Rust / Go comparison:**
  - **Rust** keeps its C/OS boundary minimal (`std::sys` calling libc/syscalls) while implementing collections, formatting, JSON, HTTP, and stdlib policy **in Rust** (`core`, `alloc`, `std`), and invokes the system linker / `lld`.
  - **Go** implements its runtime, scheduler, and GC **in Go** + small assembly/OS syscall stubs, using its own compiler and linker (`cmd/link`).
  - **SNlang today** resembles CPython (logic inside `runtime.c`) + Nim (compiler emits IR and calls `clang`). As [`PRODUCTION_READY_UPGRADE.md`](PRODUCTION_READY_UPGRADE.md#L11-L21) states, the target architecture is **Rust's ratio**: shrink `runtime.c` to a thin ~1–1.5K-line audited syscall shim (`sn_sys.c`) while moving stdlib policy up into `.sn` modules verified by `snc`'s own type/borrow/contract checkers.

### 1.2 `doshvibe` (aka `doshcl`) Blockers — Shipped
The compiler and stdlib blockers that forced `doshvibe/native/term.c` (1,738 lines, 67 shims) were **closed** across commits `28a6371` (Phase A+B, `2026-12-21`) and `c45a0ab` (`2026-12-27`), and `doshvibe/native/term.c` was deleted ([`VERIFIED_USAGE_NOTES.md:473-495`](VERIFIED_USAGE_NOTES.md#L473-L495), [`PRODUCTION_READY_UPGRADE.md:126-162`](PRODUCTION_READY_UPGRADE.md#L126-L162)):
- **Language & FFI (Phase A, [`upgrade_a.rs`](../compiler/tests/upgrade_a.rs)):** `\xHH`/`\u{XXXX}` escapes, FFI sign extension (`-> i32/i16/i8`), `extern struct` + `extern const`, `own<T>` + `fn drop()` auto-release, fixed arrays (`int grid[16]`), `str.width()` / `char_count()` / `grapheme_count()`, `map.remove` + generic `Set<T>` (`std.set`), C closure callbacks (`sn_clos_fn`/`sn_clos_env`).
- **Stdlib & Runtime Fixes (Phase B + `c45a0ab`, [`upgrade_b.rs`](../compiler/tests/upgrade_b.rs)):** `std.sys` (macOS `Termios`/`Winsize`/`PollFd`, `watch_sig`/`took_sig`, `sn_sys_ioctl` variadic shim), `std.term` (raw mode, size, `read_key(timeout_ms)`, ANSI helpers), `std.process` (`Proc` pipes/wait/kill), `std.stream` (`LineStream`), record-typed globals full-size inline allocation, and `@symbol("...")` honored on `extern` declarations.

### 1.3 Why Upgrade `snc 0.3.x` Before Self-Hosting
Self-hosting a 35K-line Rust compiler into SNlang **before** fixing `0.3.x` soundness holes, build speed, supply-chain safety, and remaining language gaps would bake every bug and bottleneck into Stage 1. Therefore, `snc 0.3.x` must clear **Tracks 0–4** below before **Track 5 (Phase D self-hosting)**.

---

## 2. Track 0 — Verified Soundness & Correctness Bugs to Fix Immediately

Every item below was reproduced or directly verified against `HEAD c45a0ab`:

| # | Bug / Hole | Exact Source Evidence | Repro / Impact | Required Fix |
|---|---|---|---|---|
| **Z0.1** | **`REFUTED` contract prints `PASSED` & exits `0`** | [`main.rs:308-313`](../compiler/src/main.rs#L308-L313), [`check.rs:4052-4073`](../compiler/src/check.rs#L4052-L4073), [`check.rs:10319-10343`](../compiler/src/check.rs#L10319-L10343) | `snc llm-dump` reports `PASSED` and exits `0` on atoms the DBM proved false (guaranteed runtime `[E-0702]` abort) | Implement [`h2_checker_loop.md`](../approch/rattle_lab/proposals/h2_checker_loop.md) Deliverable 0 (`REFUTED` fails with exit `2` / hard error) + `--gate=contracts` + `GoalRecord` board + `LocalFact` rendering |
| **Z0.2** | **Wrapping-vs-ℤ overflow hole in `local_fact_of`** | [`check.rs:3232-3243`](../compiler/src/check.rs#L3232-L3243) vs [`dbm.rs:47,97`](../compiler/src/dbm.rs#L47) | `local_fact_of` folds constant arithmetic with `wrapping_add` / `wrapping_sub` / `wrapping_mul` / `wrapping_div`, whereas DBM models saturating ℤ ([`FINAL_BRIEF_V2.md`](../approch/rattle_lab/FINAL_BRIEF_V2.md) §1.4) | Replace wrapping folds with `checked_*` (drop fact on overflow) and attach no-overflow premises to product discharges (`FINAL_BRIEF_V2.md` P0) |
| **Z0.3** | **`Dec` literals passed to `extern fn(..., float)` corrupt values** | [`ir.rs:3763-3771`](../compiler/src/ir.rs#L3763-L3771) vs [`ir.rs:7089-7099`](../compiler/src/ir.rs#L7089-L7099) | Confirmed at `c45a0ab`: `sqrt(2.0)` (`2.0` is `Dec(1)` scaled int `20`) emits `sitofp i64 20 to double` and prints **`4.4721359549996`** (`sqrt(20)`!), whereas `sqrt(2.0f)` prints `1.4142135623731` | Call `self.coerce(v, t, &Type::Float)` in `ffi_call` (`ir.rs:3765`) so `Type::Dec(s)` divides by $10^s$ |
| **Z0.4** | **Ordered string comparison (`"a" < "b"`) crashes inside `clang`** | [`check.rs:8112-8119`](../compiler/src/check.rs#L8112-L8119), [`ir.rs:3426-3442`](../compiler/src/ir.rs#L3426-L3442) | Confirmed at `c45a0ab`: `"abc" < "abd"` passes `check.rs` and emits `icmp slt i64 %t1, %t2` on `ptr` values, failing in clang | Either reject `<, >, <=, >=` on `str` in `check.rs` or lower via new `sn_str_cmp(ptr, ptr) -> i64` in `runtime.c` (lexicographic UTF-8/byte order) |
| **Z0.5** | **Integer literal `0` accepted as C callback `ptr` → SIGSEGV** | [`ir.rs:3742-3750`](../compiler/src/ir.rs#L3742-L3750) | Confirmed at `c45a0ab`: `qsort(b, 2, 8, 0)` compiles cleanly and dies with `rc = -11` (SIGSEGV) | Reject raw integer literals (`0`) for `extern` `ptr` params except `none` (null) or explicit `cast(..., ptr)`, and add typed `fn(...)` C ABI marshaling |
| **Z0.6** | **In-browser WASM emitter runs global initializers *after* `main()` body** | [`wasm_emit.rs:949-955`](../compiler/src/wasm_emit.rs#L949-L955), [`wasm_emit.rs:1138-1143`](../compiler/src/wasm_emit.rs#L1138-L1143) | Confirmed via Node at `c45a0ab`: `int G = 42; fn main() { print(G) }` emits `global.get 0; call sn_print_i64; call init` and prints **`0`** | Emit `call init_fn_idx` at the **start** of `main` (before `ctx.emit_stmts(&f.body)`), not inside `finish()` |
| **Z0.7** | **Native `@main` discards non-zero exit code of `main() -> int`** | [`llvm.rs:125-142`](../compiler/src/llvm.rs#L125-L142) | Generated `@main` calls `@sn_fn_main()`, drops the `i64`, and hardcodes `ret i32 0` | Capture `%rc = call i64 @sn_fn_main()`, pass to `sn_rt_shutdown()`, and `trunc i64 %rc to i32` when `!module.main_ret_void` |

---

## 3. Track 1 — Compile & Iteration Speed (`BOOST_COMPILE_SPEED_ARCHITECTURE.md`)

Full technical breakdown, timings, and gates live in [`docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md`](BOOST_COMPILE_SPEED_ARCHITECTURE.md). Required zeroth-version items before self-hosting:
1. **Rust compiler rebuild speed:** `[profile.release] incremental = true` in [`Cargo.toml`](../compiler/Cargo.toml) (`18.39 s → 0.80 s`) + `make dev` + splitting monolithic [`check.rs`](../compiler/src/check.rs) (12,109L) and [`ir.rs`](../compiler/src/ir.rs) (8,188L) into submodules.
2. **Front-end & IR scaling:** Replace $O(N^2)$ [`Lexer::loc`](../compiler/src/lexer.rs#L458-L469) (`546 ms → <1 ms` on `project/os`, `check_programs_opts` ~`10.5–14.6 ms`), replace $O(L)$ [`DbgInfo::diloc`](../compiler/src/ir.rs#L117-L127) scan with `HashMap`, gate `!dbg` emission to `-O0` / `snc debug` / `--debug-info` (**-36.9% IR size**).
3. **Cache & Toolchain Overhead:** Ship [`.rto` runtime caching (`v2_06_rto_cache.md`)](../approch/rattle_lab/proposals/v2_06_rto_cache.md) (`634 ms → ~45–60 ms` cold `-O2`), two-tier `.deps` pre-check before lexing (`~635–640 ms → <5 ms` warm), `opaque_pointer_flag` `[]`-first + persistent cache (`-44 ms`), and parallel `-O0`/`-O1` `snc test`.
4. **Module ABI Cutoff (`ModAbiHash`):** Required before compiling a multi-file self-hosted `snc` cleanly (`sn_fn_m{file}_` → canonical module-path names, content-addressed strings, per-module `.ll`/`.o`).

---

## 4. Track 2 — Proof Kernel & Contract Layer ([`FINAL_BRIEF_V2.md`](../approch/rattle_lab/FINAL_BRIEF_V2.md))

Today [`dbm.rs`](../compiler/src/dbm.rs) computes only a three-valued boolean (`Discharged | Refuted | Degraded`) and throws away all evidence; `contract_key` ([`check.rs:1065-1071`](../compiler/src/check.rs#L1065-L1071)) keys by module+name rather than contract content. Per `FINAL_BRIEF_V2.md` P2–P6:

| Step | Scope | Deliverable | Gate |
|---|---|---|---|
| **P1 (`GOALBOARD`)** | [`h2_checker_loop.md`](../approch/rattle_lab/proposals/h2_checker_loop.md) | `GoalRecord`, `snc llm-dump --gate=contracts`, `LocalFact` rendering, `REFUTED` exit-2 | Cold agent closes named goals iteratively over `llm-dump` without source leaks |
| **P2 (Strict Kernel)** | [`v2_01_cert_kernel.md`](../approch/rattle_lab/proposals/v2_01_cert_kernel.md), `FINAL_BRIEF_V2.md` §2 | Vendored SHA-256 content OIDs; shared predecessor-walk extractor (`proof_corpus.rs`); closure-free certificate checker (`cert.rs`); planted-bug + fuzz CI gate (`dbm.rs:246` oracle); versioned `sn.proof.toml` (`stable_since`) | Kernel re-checks 100% of discharged/refuted obligations offline; M3 join mutation caught 100%; ≤5 µs/obligation recheck |
| **P3 (Frame Cache)** | `FINAL_BRIEF_V2.md` P3 | Obligation DAG + frame rule + content-addressed proof cache (`recheck-on-hit`, never trust cached verdicts blindly) | Unchanged-frame edits skip re-solving while re-checking cached certificates in µs |
| **P5–P6 (Coverage + Ratchet)** | [`v2_03_witness.md`](../approch/rattle_lab/proposals/v2_03_witness.md), [`v2_04_ratchet.md`](../approch/rattle_lab/proposals/v2_04_ratchet.md) | T1 Octagon + T2 Sign/corner redeemer (~350–550 LOC) + T3 Fold tier (~80–150 LOC) → 100% of measured 44-atom corpus; canonical DBM-edge Ratchet gate (`E0712`) | Zero silent degradations; contract weakening refused mechanically (`E0712`) |

---

## 5. Track 3 — Security, Supply Chain & Toolchain Hardening ([`THREAT_MODEL.md`](THREAT_MODEL.md))

1. **Pin Rust toolchain:** Add `rust-toolchain.toml` and `package.rust-version` in [`compiler/Cargo.toml`](../compiler/Cargo.toml) (`THREAT_MODEL.md` §3, §7.4).
2. **Harden `snc pkg` registry downloads ([`pkg.rs:522-555, 680-725`](../compiler/src/pkg.rs#L522-L555)):**
   - Require `sha256` digests in `index.json` and verify downloaded `.tar.gz` bytes before extraction (`THREAT_MODEL.md` §7.2).
   - Guard `tar -xzf` against path traversal (`..` / absolute paths / symlinks escaping `dest`).
   - Replace silent `SN_HTTP_INSECURE=1` (`curl -k`) with an explicit CLI `--insecure` flag that prints a warning.
3. **Cache collision hygiene ([`cache.rs:15, 49-63`](../compiler/src/cache.rs#L15)):**
   - Keep FNV-1a-64 strictly for local build caches (`cache.rs`), fold resolved absolute `clang` path + `clang --version` output into `clang_id`, and move all persisted proof/package identities to SHA-256.
4. **Secret hygiene ([`THREAT_MODEL.md` §7.1](THREAT_MODEL.md)):** Relocate `snlang.pem` out of the repo root working directory (e.g., `~/.config/snlang/`) even though it is gitignored.

---

## 6. Track 4 — Language, FFI, Runtime Diet & Tooling Gaps Before Self-Hosting

### 6.1 Runtime Diet (`PRODUCTION_READY_UPGRADE.md` Phase C)
Shrink `compiler/runtime.c` (**10,759 lines**, **383 `sn_*` symbols**) toward a thin ~1–1.5K-line syscall shim (`sn_sys.c`), bench-gated at each cut:
- **C1 (`std.json`):** Replace `sn_json_*` (`runtime.c:7097-7243`) with `.sn` parser/encoder over `StringBuilder` + algebraic enums. Gate: golden JSON tests byte-identical.
- **C2 (`std.http` / `std.net` / streaming + green yield):** Replace `sn_http_*` / `sn_tcp_*` (`runtime.c:7727-9238`) with `.sn` over `std.sys` + `poll`, integrating readiness yields with the green scheduler (`L8` in [`PRODUCTION_READY_UPGRADE.md:48`](PRODUCTION_READY_UPGRADE.md#L48)).
- **C3 (`std.crypto`):** Migrate `sha256` / `sha512` / `md5` / `hmac` (`runtime.c:9247-9530, 9686-9713`) to `.sn` only if `bench/` shows parity; keep C if `.sn` loses meaningfully.
- **C4 (USP collections & minimal link mode):** Keep C for `lanes`, `lcell`, `morton`, `hilbert`, `tape`, `pool`, `zset`, `zfix` unless `.sn` matches `bench/`; add `-Wl,-dead_strip` / `--gc-sections` + `--minimal-runtime` so small binaries don't carry 383 runtime symbols.
- **Freestanding parity (`--freestanding`):** Complete missing core helpers in [`runtime_freestanding.c`](../compiler/runtime_freestanding.c) (currently 64/383 `sn_*` functions) and eliminate residual libc expectations (`calloc`/`fprintf`/`exit`) for true Ring-0 targets.

### 6.2 Language & Stdlib Gaps Needed for Clean Self-Hosting (`GAPS.md` + `SELF_HOSTING_GAP_ANALYSIS.md`)
- **Compound map keys & hash/eq contract (`GAPS.md` §2.6, `SELF_HOSTING_GAP_ANALYSIS.md` §5):** `Set<T>` shipped (`stdlib/std/set.sn`), but `map<K, V>` still rejects tuples/records (`(str, ScopeId)`, AST node keys). Needed for compiler symbol tables, module caches, and type deduplication without manual string serialization.
- **`@variadic(n)` extern attribute (`GAPS.md` §3.12):** Needed so variadic C functions (`ioctl`, `open`, `fcntl`) marshal stack arguments correctly on Apple arm64 without one-off C wrappers like `sn_sys_ioctl` (`runtime.c:7609`).
- **Multi-platform `std.sys` (`stdlib/std/sys.sn:9-10`):** Add Linux x86_64/arm64 `Termios` (`tcflag_t = u32`), `TIOCGWINSZ = 0x5413`, and `SIGWINCH` layout selection (currently macOS-first).
- **Compiler-writing stdlib ergonomics (`GAPS.md` §2.1, §2.4, §2.9, §2.10):**
  - `std.os`: `cwd()`, `chdir()`, `setenv()`, `env_list()` (needed for a self-hosted `snc` driver).
  - `std.str`: document existing built-in methods in `docs/LANGUAGE.md` and ensure `trim`, `starts_with`, `ends_with`, `join`, `parse_int`, `parse_float`, and byte/codepoint indexing (`str.byte_at(i)` for fast UTF-8 lexing!).
  - `std.io`: `eprint` / `eprintln` (for compiler errors to `stderr`), `read_line()` without prompt, `read_all()`.
- **Structured errors (`GAPS.md` §4.1):** Error kinds, payloads, cause chaining, and automatic source file/line capture.
- **Tooling & Diagnostics (`ecodes.rs`, `lsp.rs`, `fmt.rs`):**
  - Re-code the ~240 uncoded `check.rs` diagnostic sites into allocated bands `E03xx–E06xx` ([`ecodes.rs:274`](../compiler/src/ecodes.rs#L274)).
  - Add `snc explain <CODE>` (reading [`ecodes::registry()`](../compiler/src/ecodes.rs#L112)), `snc fmt --check` for CI, and multi-file `use`-aware project checking in [`lsp.rs`](../compiler/src/lsp.rs#L163) (currently checks single buffer only via `check_programs(&[program])`).
  - Also clean up/triage the 105 failing files in the top-level `examples/*.sn` sweep (verified at `c45a0ab`: **331** files total, **226** compile, **105** fail — **75** of **83** `*_fail.sn` fail compile [8 compile, 7 trapping at runtime + `tier4_freestanding_new_fail`], **15** `fn_*` probes, **6** `decimals_invalid_*`, **3** legacy no-main files, and **6** broken `main` examples; `ffi_extern` and `tape_extern_delta` were resolved earlier per [`VERIFIED_USAGE_NOTES.md:278-291, 389, 462`](VERIFIED_USAGE_NOTES.md#L278-L291)).

---

## 7. Track 5 — Phase D: Path to Self-Hosting (`snc` Bootstrap Architecture)

Once Tracks 0–4 pass their gates, self-hosting follows a standard 3-stage bootstrap — **without** rebuilding LLVM from scratch:

1. **Stage 0 (`snc0`, Rust):** Existing Rust compiler (`snc 0.3.x` + `BOOST_COMPILE_SPEED_ARCHITECTURE.md` Tier 1/2 + Tracks 0–4).
2. **Stage 1 (`snc1`, pure SNlang):** Written in `.sn` modules using ADTs (`enum Token`, `enum Stmt`, `enum Expr`, `enum Type`), pattern matching, generic functions/collections (`Set<T>`, compound-key `map`), `StringBuilder` (`stdlib/std/string.sn`), `std.file`/`std.os.exec`, and `ModAbiHash` incremental `.ll` emission, compiled by `snc0` and linked with `sn_sys.c` + `clang`/`lld`.
   - Start with a **real** self-hosted lexer + parser (`examples/selfhost_lexer.sn` today is only a 10-line `0..9` stub!) benchmarked against Rust `Lexer` / `Parser` on `project/os/*.sn`.
3. **Stage 2 (`snc2`):** Compile `snc1`'s `.sn` sources using `snc1` itself and verify bit-identical (or IR-identical) fixpoint: `snc1(src) == snc2(src)`.

**Bootstrap boundary rule (settled per [`PRODUCTION_READY_UPGRADE.md`](PRODUCTION_READY_UPGRADE.md#L101-L107) and [`HANDOFF_RATTLE_SNC_UPGRADE.md`](../HANDOFF_RATTLE_SNC_UPGRADE.md#L102-L104)):** Keep LLVM IR + `clang`/`lld` (or optional Cranelift dev backend) as the multi-target codegen/linker layer and `sn_sys.c` (~1–1.5K LOC) as the audited syscall boundary. Do not block self-hosting on writing a custom x86/arm64/wasm backend.
