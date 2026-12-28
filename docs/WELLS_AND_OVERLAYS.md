# Wells & Traps (`E9001`–`E9002`) and Attempt / Patch Overlay Verifier (`E1301`–`E1303`)

Track #9 adds two complementary safety and evolution layers to the SNlang compiler (`snc`) and runtime (`runtime.c`):

1. **Wells & Traps (`E9001`–`E9002`):** Deterministic runtime trap exit (`exit(73)`) via `well_trap(well_id, reason)` and cryptographic `wells.lock` (`sn-wells-lock-v1`) verification for `@well(...)`-annotated functions.
2. **Attempt / Patch Overlay Verifier (`E1301`–`E1303`):** Compile-time verification for `@patch`, `@overlay`, and `@attempt` / `@fork` annotations, including exact Wagner–Fischer Levenshtein `did you mean` suggestions, overlay priority and directed-cycle detection, and kill-3 fork demotion.

All compile-time checks (`E9002`, `E1301`–`E1303`) are erased before LLVM IR generation and add **zero runtime overhead**.

---

## Diagnostic Codes

| Code | Kind | Trigger |
|---|---|---|
| `E9001` | Runtime (`exit(73)`) | Execution reaches `well_trap(well_id, reason)` -> `sn_well_trap`, which prints `runtime error: well trap '<id>': <reason> [E9001]` to `stderr`, flushes, and exits with status `73`. |
| `E9002` | Compile Error | Stale, missing, removed, malformed, or tampered `wells.lock` (`SN_WELLS_LOCK=<path>`), or mismatched/malformed inline `@well(id = "...", pin = "sha256:...")`. |
| `E1301` | Compile Error | `@patch(target = "...")` names a missing function (emits exact Levenshtein `did you mean: '...' (edit distance N)?` when a candidate is within `max(len/2, 2)`) or disagrees on parameter arity with the matched target. |
| `E1302` | Compile Error | `@overlay(name = "...", base = "...", priority = P)` declares a duplicate overlay name, targets itself, targets a missing base function, collides on `(base, priority)` with another overlay, or forms a directed overlay cycle. |
| `E1303` | Compile Error | `@attempt(fork = "...", failures = K)` / `@fork(...)` hits the kill-3 demotion threshold (`failures >= 3` or `>= 3` cumulative attempts on the same `fork` ID). |

---

## Surface Syntax & Builtins

### 1. `@well` and `well_trap`

```sn
@well(id = "auth_well")
fn check_auth(int token) -> int {
    if token == 0 {
        well_trap("auth_well", "zero token rejected")
    }
    return token
}
```

- **Inline SHA-256 Pin:** `@well(id = "auth_well", pin = "sha256:<64-hex>")` pins the function's canonical well signature directly in source.
- **`well_trap(str well_id, str reason)`:** Type-checked as a diverging builtin (`Type::Void`, arity 2, treated as diverging like `panic` and `os_exit` during return-path analysis). Lowered to `call void @sn_well_trap(ptr ..., ptr ...)` in `compiler/src/ir/call.rs` and `compiler/src/llvm.rs`, implemented in `compiler/runtime.c`:
  ```c
  void sn_well_trap(void *well_id, void *reason) {
      const char *id = well_id ? (const char *)well_id : "<unknown>";
      const char *msg = reason ? (const char *)reason : "well trap triggered";
      fprintf(stderr, "runtime error: well trap '%s': %s [E9001]\n", id, msg);
      fflush(stderr);
      exit(73);
  }
  ```

### 2. `wells.lock` Format (`sn-wells-lock-v1`)

Each `@well`-annotated function produces a canonical signature string:

```text
sn-well-v1|id=<well_id>|fn=<fn_name>|params=(<p1>:<ty1>,<p2>:<ty2>)|ret=<ret_ty>|stmts=<body_len>
```

where types use `canonical_schema_type` (e.g., `i64`, `f64`, `bool`, `str`, `void`). Its SHA-256 digest is stored in a tab-separated, `BTreeMap`-sorted lockfile:

```text
sn-wells-lock-v1
<well_id>	<fn_name>	<64-char lowercase sha256>	<canonical_sig>
```

When `SN_WELLS_LOCK=<path>` is set in the environment:
- `driver.rs` automatically bypasses the warm `.deps` cache so lockfile edits are always verified live.
- `WellsLock::parse` recomputes `sha256(canonical_sig)` for every entry and rejects tampered digests, bad headers, or malformed rows with `E9002`.
- `verify_programs` checks bidirectional coverage: every locked well must still exist with an identical live digest, and every live `@well` must be present in `wells.lock`.

### 3. `@patch`, `@overlay`, and `@attempt` / `@fork`

```sn
@patch(target = "compute_score")
fn compute_score_v2(int x) -> int {
    return x * 2
}

@overlay(name = "fast_path", base = "compute_score", priority = 10)
fn compute_score_fast(int x) -> int {
    return x + x
}

@attempt(fork = "exp_42", failures = 2)
fn experimental_kernel(int x) -> int {
    return x + 1
}
```

- **Patch matching (`E1301`):** Uses exact Wagner–Fischer Levenshtein edit distance over Unicode scalar values (`levenshtein` + `did_you_mean` in `compiler/src/wells_overlays.rs`), breaking ties lexicographically and suggesting the closest function within `max(target_chars / 2, 2)`. Matched targets are also checked for parameter arity equality.
- **Overlay validation (`E1302`):** Enforces unique overlay names, non-self base targets, existing base functions, unique `(base, priority)` pairs, and acyclicity of the directed `overlay_fn -> base_fn` graph via DFS cycle detection (`detect_overlay_cycles`).
- **Kill-3 fork demotion (`E1303`):** Enforces `KILL_DEMOTION_LIMIT = 3` on both explicit `failures >= 3` and cumulative attempt count `>= 3` per `fork` ID.

---

## Implementation Map

| File | Responsibility |
|---|---|
| `compiler/src/wells_overlays.rs` | `levenshtein`, `did_you_mean`, `compute_well_digest`, `WellsLock` (`mint`/`render`/`parse`), `detect_overlay_cycles`, `verify_programs`, `verify_programs_default`, unit tests |
| `compiler/runtime.c` | `sn_well_trap(void *well_id, void *reason)` (`stderr` `[E9001]` + `exit(73)`) |
| `compiler/src/ast.rs`, `compiler/src/parser.rs` | `WellSpec`, `PatchSpec`, `OverlaySpec`, `AttemptSpec` AST fields and `@well`/`@patch`/`@overlay`/`@attempt`/`@fork` attribute parsing |
| `compiler/src/check/expr.rs`, `compiler/src/check/mod.rs` | `well_trap` builtin typing, divergence registration, and `wells_overlays::verify_programs_default` pass invocation |
| `compiler/src/ir/call.rs`, `compiler/src/llvm.rs` | `well_trap` IR lowering and `@sn_well_trap(ptr, ptr)` declaration |
| `compiler/src/ecodes.rs` | Promoted `E9001` (`Runtime`), `E9002`, `E1301`, `E1302`, `E1303` (`Error`) to `emitted` |
| `compiler/src/driver.rs` | Bypass `.deps` warm cache whenever `SN_WELLS_LOCK` is non-empty |
| `compiler/tests/wells_overlays.rs` | End-to-end integration test suite (5 tests) |

---

## Verification & Benchmarks

### Tests
- **Unit tests (`compiler/src/wells_overlays.rs`, 2/2 pass):**
  - `levenshtein_and_did_you_mean_exactness`
  - `wells_lock_roundtrip_and_tamper_rejection`
- **Integration tests (`compiler/tests/wells_overlays.rs`, 5/5 pass):**
  - `e1301_patch_match_failure_did_you_mean_and_arity`
  - `e1302_overlay_conflicts_duplicate_and_cycle`
  - `e1303_fork_kill_3_demotion`
  - `e9002_wells_lock_stale_missing_and_removed`
  - `e9001_well_trap_runtime_exit_73_and_env_wells_lock_e2e`
- **Full regression suite:** `59/59` library unit tests + `51/51` Track #1–#9 integration tests passing, `0` warnings on `cargo build --release`.

### Benchmarks (`snc --emit-llvm`, release build, `SNC_CACHE=0`, 15 runs)

40-function module (`worker_00`..`worker_39`) comparing plain SNlang vs. 10 `@well` (with live `SN_WELLS_LOCK` SHA-256 verification) + 10 `@patch` + 10 `@overlay` + 10 `@attempt`:

| Configuration | Median (`--emit-llvm`) | Min / Max | LLVM IR Size | Runtime Overhead |
|---|---:|---:|---:|---:|
| Plain 40-function module | `16.492 ms` | `15.542` / `17.677 ms` | `26,667 B` | Baseline |
| Annotated 40-function module + `SN_WELLS_LOCK` | `16.635 ms` | `14.452` / `17.329 ms` | `26,667 B` (byte-identical) | **0%** (`+0.143 ms` compile-time) |

Runtime trap check (`snc trap.sn -o trap_bin && ./trap_bin`):
- Exit code: `73`
- `stderr`: `runtime error: well trap 'auth_well': invariant breached [E9001]`
