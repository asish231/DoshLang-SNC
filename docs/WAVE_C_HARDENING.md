# Wave C Implementation — `@derive(Eq, Debug)`, `snc map`, & Purity-Gated `--fuzz-contracts`

**Branch:** `agent-work` (on top of Wave B + JSON GC root fix `fb51ad7`; `origin/main` untouched at `a144cd5`)  
**Scope:**
- **Track 6:** Real AST-level `@derive(Eq, Debug)` code synthesis for `blueprint`/`resource`.
- **Track 7:** Strict `parse_only` structural symbol mapping via `snc map <FILE> [--json]`.
- **Track 3:** Purity-gated `--fuzz-contracts` with **Miné 2006 §4.3** incremental octagon instantiation and **POSIX `fork()`** crash isolation.

---

## 1. Track 6 — `@derive(Eq, Debug)` on `blueprint`

### Design
- **`compiler/src/ast.rs`:** Added `pub derives: Vec<String>` to `BlueprintItem`.
- **`compiler/src/parser.rs`:**
  - Extended `parse_fn_attrs` to parse `@derive(Eq, Debug)` (rejecting unknown traits at parse time with `unknown @derive trait '<name>' (supported: Eq, Debug)`).
  - Updated `parse_item()` under `TokenKind::At` to accept `TokenKind::Blueprint | TokenKind::Resource`, attach `b.derives`, and invoke `synthesize_blueprint_derives(&mut b)`.
  - `synthesize_blueprint_derives` synthesizes genuine AST `FnItem` methods appended to `b.methods` without overwriting any user-defined method:
    - **`Eq`:** synthesizes `open fn equals(<Name> other) -> bool` comparing every field `self.<f> == other.<f>` via `BinOp::And` (or returning `true` for zero-field blueprints).
    - **`Debug`:** synthesizes `open fn debug_str() -> str` (and `open fn to_str() -> str` if not user-defined) using `ExprKind::Interpolate` to format `<Name>(f0={self.f0}, f1={self.f1})`.
  - Because the synthesized methods are real AST `FnItem` nodes, typechecking, vtables, LLVM lowering, `modhash.rs` incremental caching, and `merge_gate.rs` digests all work automatically.

---

## 2. Track 7 — Strict `parse_only` `snc map <FILE> [--json]`

### Design
- **`compiler/src/map.rs`, `compiler/src/lib.rs`, `compiler/src/main.rs`:**
  - Added `snc map <FILE> [--json]` backed solely by `Parser::parse_file(0, &src)` — never runs typechecking, IR lowering, or `clang`, so it succeeds instantly even on files with unfinished types or unresolved imports.
  - Emits top-level `uses`, `blueprints` (including `@derive(...)` and synthesized/declared methods), `records`, `enums`, `contracts`, `externs`, and `functions` with 1-based line numbers in either compact text or structured JSON (`"mode": "parse_only"`).

---

## 3. Track 3 — Purity-Gated `--fuzz-contracts` (Miné §4.3 Octagon Sampling + POSIX `fork()` Isolation)

### Architecture & Files
- **`compiler/src/octagon.rs` (`Octagon::sample_models`):**
  - Implements **Miné 2006 §4.3 incremental integer instantiation** over the tightly closed octagonal difference-bound matrix (`tight_close()`).
  - First verifies satisfiability (`is_empty()` returns `vec![]` so unsatisfiable `requires(...)` clauses are detected immediately as `unsat`).
  - Generates deterministic, diverse concrete models without rejection sampling by clamping each variable $x_i$ to its exact tight interval $[\text{lo}_i, \text{hi}_i]$ derived from the current closed DBM (`[-m[2i+1][2i]/2, m[2i][2i+1]/2]`), assigning $x_i = v$ via `add_le(i, v)` + `add_ge(i, v)`, and re-running `work.tight_close()` after every single assignment so all coupled constraints ($x_i \pm x_j \le c$) immediately propagate to remaining unassigned variables.
  - Combines **boundary/vertex strategies** (zero-anchored, all-`lo`, all-`hi`, alternating `lo`/`hi`, `lo+1`, `hi-1`) with **deterministic SplitMix64 interior and wide-range sampling** across rotated variable orders, deduplicating every emitted point.
- **`compiler/src/fuzz_contracts.rs`:**
  - **Discovery:** Parses `.sn` source (`Parser::parse_file`), discovers all top-level functions with `requires`/`ensures` contracts, skips generic functions and non-integer-like parameter signatures with explicit reasons.
  - **Chronicle Purity Gate (`purity_rejection_reason`):** Rejects any function annotated `@unpure` / `@grade(unpure|opaque)` or transitively calling side-effecting builtins (`print`, `println`, `input`, `file_*`, `os_*`, `http_*`, `tcp_*`, `udp_*`, `env_*`, `time_sleep_ms`, `sn_panic`, `panic`, `exit`) or non-`@pure` `extern` declarations. Skipped functions are reported with `"purity gate: ..."` and never executed.
  - **Octagon Extraction (`build_requires_octagon`):** Seeds an `Octagon` from integer/bool parameter bit-width bounds (`bool` $\in [0, 1]$, `i8`/`i16`/`i32`/`u8`/`u16`/`u32`, `int`) and every linear octagonal atom in `requires(...)` (`x op c`, `c op x`, `x op y`, `x - y op c`, `x + y op c`, and `&&` conjunctions).
  - **POSIX `fork()` Isolation Harness (`run_forked_harness`):**
    1. Renames `fn main(` to `fn __sn_fuzz_orig_main(` so the target file's `main` never collides, and appends typed wrapper shims `__sn_fuzz_entry_k` (handling `int`, `bool`, and fixed-width integer casts).
    2. Compiles the harnessed module to LLVM IR via `driver::compile(emit_llvm: true)` and discovers each emitted LLVM symbol directly from the IR (`define i64 @<sym>(`).
    3. Emits a C runner (`fuzz_runner.c`) linked against `compiler/runtime.c` with `clang -O1 -lm -lpthread`.
    4. Runs every concrete sample in its own **POSIX `fork()` child process** guarded by `alarm(2)` and reaped via `waitpid()`. A contract assertion failure (`[E-0702]` exit code 1), timeout (`SIGALRM`), or hardware crash (`SIGFPE`, `SIGSEGV`, `SIGABRT`) kills only the child — the parent records the exact `FAIL` counterexample (`args` + `exit=N` or `signal=N`) and continues fuzzing all remaining functions in the file.
  - **Directory & File APIs:** `fuzz_file(path, opts)` and `fuzz_dir(root, opts)` returning structured `FuzzReport` with both human-readable text (`render_text()`) and JSON (`to_json()`).
- **`compiler/src/driver.rs`, `compiler/src/lib.rs`, `compiler/src/main.rs`:**
  - Exposed `pub(crate) fn runtime_c_path()` in `driver.rs`.
  - Registered `pub mod fuzz_contracts;` (non-wasm32) in `lib.rs`.
  - Wired `snc fuzz-contracts <FILE|DIR> [--samples N] [--seed N] [--json]` and `snc test --fuzz-contracts [--fuzz-samples N]` in `main.rs`.

---

## 4. Verification Results

- **Library unit tests (`cargo test --lib`):** `71 passed; 0 failed` (including `octagon::tests::octagon_mine_43_sample_models_all_satisfy_coupled_constraints`).
- **Wave B integration tests (`cargo test --test wave_b`):** `5 passed; 0 failed`.
- **Wave C integration tests (`cargo test --test wave_c`):** `8 passed; 0 failed`:
  1. `derive_eq_and_debug_end_to_end`
  2. `derive_unknown_trait_is_rejected`
  3. `snc_map_is_strict_parse_only_and_emits_json_and_text`
  4. `fuzz_contracts_passes_coupled_octagon_requires`
  5. `fuzz_contracts_finds_boundary_counterexample`
  6. `fuzz_contracts_isolates_crash_via_posix_fork` (verifies `div_zero_crash` at `x=0` fails in child while `safe_after_crash` in the same file still runs and passes)
  7. `fuzz_contracts_enforces_purity_gate_and_unsat_detection` (`@unpure`, `print(...)`, and unsat `x >= 10 && x <= 5`)
  8. `snc_test_fuzz_contracts_flag_end_to_end` (both green and failing contract runs via `snc test --root <dir> --fuzz-contracts`)
- **Release build (`cargo build --release`):** `0` warnings; root `./snc` rebuilt and synced.
