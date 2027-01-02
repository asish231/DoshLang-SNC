# Wave C & Roadmap Closure — Complete Hardening, `@derive`, `caps.rs`, & `--fuzz-contracts`

**Branch:** `agent-work` (`origin/main` untouched at `a144cd5`)  
**Scope:** Completes every remaining item from the 7-track Blood vs. SNlang Final-Boss Roadmap across Waves A, B, and C:
- **Wave A Closure:** Real canonical SHA-256 source digest in `TestReceipt::mint` (`snc test --emit-receipt`), replacing the `"*"` wildcard; atomic `__atomic_fetch_add` in `sn_cov_hit` (`compiler/runtime.c`).
- **Wave B Closure (Track 1, Track 5 P1, Track 7 Phase 1):**
  - `compiler/src/caps.rs` canonical capability & effect table shared by `warrant.rs`, `chronicle.rs`, and `fuzz_contracts.rs`.
  - Exhaustive AST & `Blueprint`/`Extension` method walks in `chronicle.rs` (`else_ifs`, `ForCount`, `Match`, `Guard`, `Region`, `NurseryBlock`, `Frozen`, `Unfrozen`, `SpawnBlock`, `SpawnExpr`, `LockBlock`, `GoroutineBlock`, `Defer`, `ErrDefer`, `Wave`, `ExprKind::Lambda`).
  - Reconciled `file_write`/`file_append` path-taint & secret-exfiltration policy `(true, true)` in `caps.rs`/`warrant.rs`.
  - Folded `f.warrant` and `f.chronicle` into `check/modhash.rs` (`fn_item_abi` and `Item::Extern`).
  - Rejected `errdefer` in non-error functions (`compiler/src/check/stmt.rs`).
  - Implemented null- and self-assignment-guarded `own<Bp>` overwrite-drop (`compiler/src/ir/expr_stmt.rs`).
  - Added `--json` output parity to `snc verify <FILE> [--json]` and `snc test ... [--json]`.
- **Wave C (Track 6, Track 7, Track 3):**
  - `E1701`, `E1702`, `E1703` registered in `compiler/src/ecodes.rs`.
  - `@derive(Eq, Debug, Json)` AST synthesis on `blueprint`, `resource`, `record`, `packed record`, and `@derive(Eq, Debug)` on `enum` (with `resolve_type_ast` and non-`ptr` `self` support in `Extension` lowering).
  - Strict `parse_only` `snc map <FILE> [--json]`.
  - Purity-gated `snc fuzz-contracts` & `snc test --fuzz-contracts` with Miné 2006 §4.3 incremental octagon sampling (`Octagon::sample_models`), `Octagon::contains_point`, POSIX `fork()` + `waitpid()` + `alarm(2)` isolation, `@prop(cases=N)` support, deterministic `sha256(source_sha256 || fn_name)` seeding, coordinate shrinking toward `0`, and `sn-replay-v1:<fn>:<seed>:<args>` tokens with `--replay <TOKEN>`.

---

## 1. Track 1 — `caps.rs`, Exhaustive Chronicle Walks, & `ModAbiHash`

- **`compiler/src/caps.rs`:** Single source of truth for `builtin_required_grant`, `builtin_sink_policy`, `builtin_source_origin`, and `builtin_is_unpure_io`. Unifies `file_read`/`read_file`, `file_write`/`write_file`, `file_append`/`append_file`, `file_delete`/`delete_file`, `exec`/`shell`/`os_exec`, `http_*`, `tcp_*`, `udp_*`, and `env_*`.
- **`compiler/src/chronicle.rs`:** Walks `else_ifs`, `ForCount`, `Match`, `Guard`, `Region`, `NurseryBlock`, `Frozen`, `Unfrozen`, `Spawn*`, `LockBlock`, `GoroutineBlock`, `Defer`, `ErrDefer`, `Wave`, and `ExprKind::Lambda`, and collects `Item::Blueprint` and `Item::Extension` methods.
- **`compiler/src/check/modhash.rs`:** Folds `f.warrant` and `f.chronicle` into `fn_item_abi` and `Item::Extern` so `@grant`/`@pure` edits always invalidate `.mo` caches.

---

## 2. Track 5 P1 — `errdefer` Enforcement, `own<Bp>` Overwrite-Drop, & Atomic Coverage

- **`compiler/src/check/stmt.rs`:** Emits a compile error if `errdefer` appears inside a function whose return type is neither `Type::Error` nor a `Type::Tuple` containing `Type::Error`.
- **`compiler/src/ir/expr_stmt.rs`:** On `AssignOp::Eq` to an `own<Bp>` local, loads the previous pointer, skips if null or self-assigned, and invokes `{Bp}::drop` before storing the new value.
- **`compiler/runtime.c`:** `sn_cov_hit` increments via `__atomic_fetch_add(&g_cov[slot], 1, __ATOMIC_RELAXED)`.

---

## 3. Track 6 — `@derive(Eq, Debug, Json)` & `E1701`–`E1703`

- **`compiler/src/ecodes.rs`:** Registered `E1701` (unknown/malformed derive trait), `E1702` (unsupported field type in `@derive(Json)`), and `E1703` (invalid derive target / collision).
- **`compiler/src/parser.rs`, `check/collect.rs`, `check/mod.rs`, `check/expr.rs`, `ir/mod.rs`, `ir/fn_lower.rs`, `ir/call.rs`, `ir/expr_stmt.rs`:**
  - Fixed attribute handling under `TokenKind::At` so `record`, `packed record`, `enum`, and `packed enum` retain `@epoch` and `@derive(...)`.
  - Synthesizes `equals`, `debug_str`, `to_str`, and `to_json` (using `json_object_new`, `json_int_new`, `json_float_new`, `json_bool_new`, `json_string_new`, `json_set`).
  - Fixed `Item::Extension` self-type resolution (`resolve_type_ast`) and non-`ptr` `self` lowering/dispatch so derived extension methods work natively on `record`, `packed record`, and non-algebraic `enum`.

---

## 4. Track 3 — `@prop(cases=N)`, Miné §4.3 Sampling, Shrinking, & `sn-replay-v1`

- **`compiler/src/octagon.rs`:** `Octagon::sample_models` (Miné 2006 §4.3 incremental instantiation) and `Octagon::contains_point` (exact DBM membership check for octagon-preserving shrinking).
- **`compiler/src/fuzz_contracts.rs` & `compiler/src/main.rs`:**
  - Discovers functions with `requires`/`ensures` or `@prop(cases=N)`.
  - Deterministic seeding via `deterministic_seed(source_sha256, fn_name)` when `seed == 0` (default in `snc fuzz-contracts` and `snc test --fuzz-contracts`).
  - POSIX `fork()` + `waitpid()` + `alarm(2)` isolation runner with `--single <idx> <args...>` mode used by `shrink_counterexample` to minimize failing inputs toward `0` while staying inside the `requires` octagon.
  - Emits `sn-replay-v1:<fn>:<seed_hex>:<args_csv>` tokens and supports `snc fuzz-contracts <FILE> --replay <TOKEN> [--json]`.

---

## 5. Verification Results

- **Release build (`cargo build --release`):** `0` warnings; root `./snc` rebuilt and synced.
- **Compiler unit tests (`cargo test --lib`):** `72 passed; 0 failed` (including `caps::tests::canonical_caps_unify_fs_and_exec_aliases`, `octagon::tests::octagon_mine_43_sample_models_all_satisfy_coupled_constraints`, and `ecodes::tests::registry_covers_every_emitted_code_with_meaning_and_remedy`).
- **Wave B integration tests (`cargo test --test wave_b`):** `5 passed; 0 failed`.
- **Wave C & Closure integration tests (`cargo test --test wave_c`):** `13 passed; 0 failed`:
  1. `derive_eq_and_debug_end_to_end`
  2. `derive_unknown_trait_is_rejected`
  3. `derive_json_and_record_enum_derives_end_to_end` (tests `blueprint`, `record`, `enum`, `@derive(Json)`, and `E1702`)
  4. `snc_map_is_strict_parse_only_and_emits_json_and_text`
  5. `fuzz_contracts_passes_coupled_octagon_requires`
  6. `fuzz_contracts_finds_boundary_counterexample`
  7. `fuzz_contracts_isolates_crash_via_posix_fork`
  8. `fuzz_contracts_enforces_purity_gate_and_unsat_detection`
  9. `snc_test_fuzz_contracts_flag_end_to_end`
  10. `prop_annotation_shrink_and_replay_token_e2e` (verifies `@prop(cases=32)`, shrinking to exact threshold `x=7`, `sn-replay-v1` replay, and malformed token rejection)
  11. `errdefer_rejected_in_non_error_fn_and_own_overwrite_drops`
  12. `chronicle_else_ifs_and_caps_unification_caught` (`E1506` on `file_read` inside `else if`)
  13. `test_and_verify_json_parity_and_real_receipt_sha256`
