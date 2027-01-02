# Checker Diagnostic Re-Coding (`E03xx`–`E06xx`) & Green-Tests Merge Gate (`E0750`)

Track #10 completes two remaining pieces of the SNlang diagnostic and release-gate surface:

1. **Checker Diagnostic Re-Coding (`E0301`–`E0603`):** Every compile-time error emitted by `compiler/src/check/` that does not already carry a specialized code marker (`[E0701]`, `[E0803]`, `[E-ESCAPE]`, `[E1501]`, `[E9002]`, etc.) is deterministically tagged with a stable `[E03xx]`–`[E06xx]` code registered in `ecodes.rs` and exported by `snc llm-dump` and LSP diagnostics.
2. **Green-Tests Merge Gate (`E0750`):** Enforces that no build or merge proceeds without a green test suite — both live via `snc test --merge-gate` (with optional `--emit-receipt <path>`) and cryptographically during compilation via `SN_TEST_RECEIPT=<path>` (`sn-test-receipt-v1`).

Both passes execute strictly at compile/test time, preserve original diagnostic prose verbatim, and add **zero runtime overhead**.

---

## Stable Checker Error Bands (`E03xx`–`E06xx`)

| Code | Band | Meaning |
|---|---|---|
| `E0301` | `E03xx` — Name Resolution, Scope & Declarations | Unknown identifier, variable, function, type, blueprint, enum, contract, or module. |
| `E0302` | `E03xx` — Name Resolution, Scope & Declarations | Duplicate declaration or redefinition (function, field, variable, enum, variant, extern, module path). |
| `E0303` | `E03xx` — Name Resolution, Scope & Declarations | Invalid `self` usage, visibility/privacy violation, variance violation, or disallowed declaration modifier. |
| `E0401` | `E04xx` — Type Checking, Inference & Conversions | Type mismatch in assignment, initialization, return path, condition, literal element, or conversion. |
| `E0402` | `E04xx` — Type Checking, Inference & Conversions | Invalid operator operand type, invalid index/key type, or non-hashable map key type. |
| `E0403` | `E04xx` — Type Checking, Inference & Conversions | Generic type-argument count mismatch or unsatisfied trait/contract bound or method signature. |
| `E0501` | `E05xx` — Calls, Arity, Members & Control Flow | Function, method, or constructor call arity mismatch or non-callable target. |
| `E0502` | `E05xx` — Calls, Arity, Members & Control Flow | Unknown field, method, or enum variant on the receiver type. |
| `E0503` | `E05xx` — Calls, Arity, Members & Control Flow | Invalid assignment target, `const` mutation, invalid loop control flow, or invalid pattern/match arm. |
| `E0601` | `E06xx` — Ownership, Borrowing, Captures & Concurrency | Use of a moved value/ref (`own<T>` or channel transfer) or use of a freed pointer. |
| `E0602` | `E06xx` — Ownership, Borrowing, Captures & Concurrency | Borrow-checker conflict, `inout` mutability conflict, container invalidation after borrow, or lifetime/scope escape. |
| `E0603` | `E06xx` — Ownership, Borrowing, Captures & Concurrency | Mutation of an immutable closure capture or unsynchronized reference/blueprint crossing a `spawn` boundary. |

### Tagging Contract (`compiler/src/check_codes.rs`)
- `tag_uncoded_diagnostics(&mut diag)` runs once at the end of `check::check_programs`.
- On a clean compile (`diag.errors.is_empty()`), it returns immediately (zero allocations).
- Diagnostics that already match `ecodes::find_in_message(&d.message)` are never modified or double-tagged.
- Original error prose is preserved verbatim; only the trailing ` [E0xxx]` marker is appended, keeping existing tooling, golden tests, and LSP messages compatible while enabling `snc llm-dump --json` to attach each code's stable `meaning` and `remedy`.

---

## Green-Tests Merge Gate (`E0750`)

### 1. Live CLI Gate (`snc test`)

```bash
# Enforce E0750: fails non-zero with [E0750] if 0 tests are found or any test fails
snc test --merge-gate

# Enforce E0750 and emit a signed sn-test-receipt-v1 artifact
snc test --merge-gate --emit-receipt build/test.receipt
```

### 2. Cryptographic Receipt Format (`sn-test-receipt-v1`)

```text
sn-test-receipt-v1
status=GREEN
total=12
passed=12
failed=0
source_sha256=<64-hex program digest or *>
failed_tests=none
receipt_sha256=<64-hex sha256 over header + all fields above>
```

When `SN_TEST_RECEIPT=<path>` is set during `snc` compilation or `snc llm-dump`:
- `driver.rs` automatically bypasses the warm `.deps` cache so receipt checks always execute live.
- `TestReceipt::parse` verifies the `sn-test-receipt-v1` header, required fields, and recomputes `sha256` over the canonical payload; any tampering fails with `E0750`.
- `verify_merge_gate` refuses with `E0750` if:
  - `total == 0` (`0 tests executed`),
  - `failed > 0`, `status != GREEN`, or `passed != total`, or
  - `source_sha256 != "*"` and `source_sha256 != compute_programs_digest(programs)` (stale receipt after source edit).

---

## Implementation Map

| File | Responsibility |
|---|---|
| `compiler/src/check_codes.rs` | `classify_check_error`, `tag_uncoded_diagnostics`, unit tests |
| `compiler/src/merge_gate.rs` | `TestReceipt` (`mint`/`render`/`parse`), `compute_programs_digest`, `verify_merge_gate`, `verify_merge_gate_default`, `evaluate_test_run_gate`, unit tests |
| `compiler/src/ecodes.rs` | Promoted `E0301`–`E0603` and `E0750` to `emitted` (`66` emitted codes, `1` remaining allocated band: `E00xx-E02xx`) |
| `compiler/src/check/mod.rs` | Invokes `merge_gate::verify_merge_gate_default` and `check_codes::tag_uncoded_diagnostics` |
| `compiler/src/driver.rs` | Bypasses `.deps` warm cache whenever `SN_TEST_RECEIPT` is non-empty |
| `compiler/src/main.rs` | Adds `--merge-gate` and `--emit-receipt <path>` flags to `snc test` |
| `compiler/tests/check_codes_and_merge_gate.rs` | End-to-end integration test suite (5 tests) |

---

## Verification & Benchmarks

### Tests
- **Unit tests:** `2/2` in `check_codes` + `1/1` in `merge_gate` + `3/3` in `ecodes` (`62/62` library unit tests passing).
- **Integration tests (`compiler/tests/check_codes_and_merge_gate.rs`, 5/5 pass):**
  - `e03xx_name_scope_and_declaration_codes` (`E0301`, `E0302`, `E0303`, plus `snc llm-dump --json`)
  - `e04xx_type_operator_and_generic_codes` (`E0401`, `E0402`, `E0403`)
  - `e05xx_call_member_and_control_flow_codes` (`E0501`, `E0502`, `E0503`)
  - `e06xx_ownership_borrow_and_capture_codes` (`E0601`, `E0602`, `E0603`)
  - `e0750_merge_gate_receipt_and_cli_e2e` (0-test refusal, failing-test refusal, passing `--merge-gate --emit-receipt`, live `SN_TEST_RECEIPT` build, tampered receipt refusal, source-pinned drift refusal)
- **Full regression suite:** `62/62` unit tests + `91/91` integration tests across Tracks #1–#10, `llm_dump`, `fixes`, `exit_code`, and `lsp`; `cargo build --release` finished with **0 warnings**.

### Benchmarks (`snc --emit-llvm`, release build, `SNC_CACHE=0`, 15 runs)

40-function module (`worker_00`..`worker_39`) comparing baseline compile vs. source-pinned `SN_TEST_RECEIPT` verification:

| Configuration | Median (`--emit-llvm`) | Min / Max | LLVM IR Size | Runtime Overhead |
|---|---:|---:|---:|---:|
| Baseline 40-function module | `18.915 ms` | `17.810` / `20.125 ms` | `26,667 B` | Baseline |
| With source-pinned `SN_TEST_RECEIPT` | `17.804 ms` | `16.224` / `20.444 ms` | `26,667 B` (byte-identical) | **0%** |

`snc llm-dump --json` catalog totals: **`66` emitted codes**, **`1` remaining allocated band** (`E00xx-E02xx`).
