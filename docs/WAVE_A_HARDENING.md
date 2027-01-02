# Wave A Hardening — P0 Safety, Cache, Receipt & Stale-Binary Fixes

**Branch:** `agent-work` (base: `a859cb8`; `origin/main` untouched at `a144cd5`)  
**Scope:** Low-risk, high-impact P0 correctness and safety fixes identified during the 7-track adversarial audit of `snc 0.3.1` and `compiler/runtime.c`.

---

## 1. Summary of Changes

| # | Area | File | Bug / Root Cause | Fix |
|---|------|------|------------------|-----|
| 1 | GC root safety (`defer`) | `compiler/runtime.c` | `sn_dstack` (thread-local defer stack) stores `Clos*` pointers allocated via `sn_clos_new` (which calls `gc_track`), but neither `sn_gc_collect` nor `sn_gc_collect_roots` marked `sn_dstack->items[0..len-1].clos`, risking use-after-free if GC fires while a `defer`/`errdefer` closure is pending. | Forward-declared `static void gc_mark_dstack(void);`, called it inside both `sn_gc_collect` and `sn_gc_collect_roots`, and defined it immediately after `sn_dstack` to mark every active `sn_dstack->items[i].clos`. |
| 2 | GC memory leak (`str` concat) | `compiler/runtime.c` | `sn_str_concat` allocated `Str` buffers via `xmalloc(...)` without registering them with `gc_alloc(...)` (unlike `sn_str_new`), causing concatenated strings to leak indefinitely in hosted GC mode. | Added `gc_alloc(st, (int64_t)(sizeof(Str) + (size_t)(la + lb) + 1));` before returning `st`. |
| 3 | Incremental build cache staleness | `compiler/src/driver.rs` | `deps_fast_path` checked `if mt > deps_mtime`, contradicting its own invariant ("strictly older than the manifest") and risking false cache hits on coarse-granularity filesystems where edits land on the same timestamp tick as the manifest. | Changed `if mt > deps_mtime` to `if mt >= deps_mtime`. |
| 4 | Cache key determinism | `compiler/src/cache.rs` | `fingerprint()` mixed the volatile DFS file index `f.id` (`h = mix(h, &f.id.to_string());`) into the cache key, causing needless cache misses whenever file discovery order shifted. | Removed `h = mix(h, &f.id.to_string());`, keeping `f.path`, `f.src`, and linked `libs`. |
| 5 | Test prewarm coverage parity | `compiler/src/test.rs` | `prewarm_runtime` hard-coded `coverage: false` even when `opts.coverage` was `true` (while already setting `opt: "0"` for coverage mode). | Changed `coverage: false` to `coverage: opts.coverage`. |
| 6 | Merge-gate receipt accounting | `compiler/src/main.rs` | `Cmd::Test --emit-receipt` computed `passed = total.saturating_sub(failed)`, which counted skipped tests as `passed` in `TestReceipt::mint`. | Changed to `run.results.iter().filter(|c| c.passed && !c.skipped).count()`. |
| 7 | Merge-gate digest & skipped gate | `compiler/src/check/modhash.rs`, `compiler/src/merge_gate.rs` | `compute_programs_digest` only hashed `body.len()`, `fields.len()`, `methods.len()`, and `variants.len()` (skipping `Record`, `Contract`, `Extern`, `Extension`), allowing silent AST mutations that preserve counts. `evaluate_test_run_gate` also accepted runs where all tests were skipped. | Exposed `pub(crate) fn canon` from `modhash.rs` (already re-exported as `crate::check::canon`), updated `compute_programs_digest` to hash `canon(...)` for `Fn`, `Blueprint`, `Record`, `Enum`, `Contract`, `Extern`, and `Extension`, and rejected all-skipped runs (`executed == 0`) with `[E0750]`. |
| 8 | Stale root binary | `./snc` | Prebuilt root `./snc` was stale (`24` emitted + `32` allocated E-codes) compared to `compiler/src/ecodes.rs` (`75` emitted + `0` allocated). | Rebuilt release binary (`cargo build --release`, 0 warnings) and copied `compiler/target/release/snc` to `./snc`. |

---

## 2. Detailed Notes by Component

### 2.1 `compiler/runtime.c` — `sn_dstack` GC Root & `sn_str_concat` Accounting

**Why `sn_dstack` needed explicit marking:**
- `sn_clos_new(fn, env)` registers every `Clos` object with `gc_track(c, (int64_t)sizeof(Clos))`.
- When a `defer` or `errdefer` executes, `sn_defer_push(clos, is_err)` stores `clos` in the thread-local `sn_dstack` heap array (`calloc`/`realloc`).
- During `sn_gc_collect_roots()` (precise collection, no stack scan) or `sn_gc_collect()` (when a caller frame drops its local reference), `sn_dstack->items[i].clos` was invisible to the collector.
- Marking happens strictly under `gc_lock()` right after `g_gc_roots[]` is marked, in both `sn_gc_collect()` and `sn_gc_collect_roots()`:

```c
static void gc_mark_dstack(void) {
    if (!sn_dstack) return;
    for (int64_t i = 0; i < sn_dstack->len; i++) {
        gc_mark(sn_dstack->items[i].clos);
    }
}
```

**Why `sn_str_concat` needed `gc_alloc`:**
- `sn_str_new` already called `gc_alloc(st, (int64_t)(sizeof(Str) + (size_t)len + 1));`.
- `sn_str_concat` performed the identical `xmalloc` + `Str` initialization without `gc_alloc`, leaking every concatenated string until process exit. Adding `gc_alloc` brings it into exact parity with `sn_str_new` and bounds memory across concatenation loops.

---

### 2.2 `compiler/src/merge_gate.rs` & `compiler/src/main.rs` — Receipt Integrity

**Canonical AST digest (`compute_programs_digest`):**
- Previously hashed only counts (`f.body.len()`, `b.fields.len()`, `b.methods.len()`, `e.variants.len()`) and ignored `_ => {}`.
- Now hashes span-stripped canonical AST strings via `crate::check::canon(...)` across:
  - `Item::Fn` (`fn|<name>|<canon>`)
  - `Item::Blueprint` (`bp|<name>|<canon>`)
  - `Item::Record` (`rec|<name>|<canon>`)
  - `Item::Enum` (`enum|<name>|<canon>`)
  - `Item::Contract` (`contract|<name>|<canon>`)
  - `Item::Extern` (`extern|<lib>|<canon>`)
  - `Item::Extension` (`ext|<canon>`)
- `Item::Use` and `Item::Stmt` remain excluded from the sorted item hash.

**All-skipped refusal (`evaluate_test_run_gate`):**
- After checking `total == 0` and `!failed.is_empty()`, computes:
  ```rust
  let executed = run.results.iter().filter(|c| !c.skipped).count();
  if executed == 0 {
      return Err(format!(
          "E0750: merge gate failed — green-tests-required: all {total} test(s) were skipped (0 executed) [E0750]"
      ));
  }
  ```

**Skipped-as-passed fix (`compiler/src/main.rs`):**
- Replaced `total.saturating_sub(failed)` with `run.results.iter().filter(|c| c.passed && !c.skipped).count()`.
- **Backwards compatibility preserved:** `TestReceipt::mint("*", ...)` remains the suite-scoped default when emitting a receipt from `snc test`, preserving compatibility with the existing integration test in `compiler/tests/check_codes_and_merge_gate.rs` that validates a suite receipt emitted from `pass_dir/math_test.sn` against `dir/app.sn`.

---

### 2.3 Cache & Test Prewarm Fixes

- `compiler/src/driver.rs`: `if mt >= deps_mtime { return Ok(None); }` enforces strict ordering against coarse filesystem timestamps.
- `compiler/src/cache.rs`: removed `h = mix(h, &f.id.to_string());` so `fingerprint()` depends only on toolchain/runtime/flags, `f.path`, `f.src`, and linked `libs`.
- `compiler/src/test.rs`: `prewarm_runtime` now forwards `coverage: opts.coverage` instead of hard-coding `false`.

---

## 3. Verification Results

1. **Unit tests (`cargo test --lib`):**
   - `67 passed; 0 failed; 0 ignored` (includes 4 new Wave A unit tests):
     - `merge_gate::tests::digest_changes_on_body_edit_with_same_len`
     - `merge_gate::tests::digest_changes_on_field_type_edit_with_same_len`
     - `merge_gate::tests::merge_gate_rejects_all_skipped_run`
     - `cache::tests::fingerprint_ignores_volatile_file_id`
2. **Integration tests (`cargo test --test '*'`):**
   - All existing integration test suites passed with `0` failures.
3. **Release build (`cargo build --release`):**
   - Completed cleanly in `20.78s` with `0` warnings.
4. **Root binary parity (`cp compiler/target/release/snc ./snc`):**
   - `./snc --version` → `snc 0.3.1`
   - `./snc llm-dump --json` → `emitted: 75, allocated: 0` (matches `compiler/src/ecodes.rs`).
5. **C runtime smoke test (direct `clang` link against `compiler/runtime.c`):**
   - `PASS: sn_dstack closure survived sn_gc_collect_roots + sn_gc_collect`
   - `PASS: sn_str_concat loop GC-tracked and collected cleanly` (10,000 iterations).
