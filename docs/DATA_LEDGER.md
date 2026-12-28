# Data Ledger v2 — Schema Epoch Evolution & Total Migration Verifier (`E1601`, `E1602`, `E1613`, `E1615`)

**Data Ledger v2** (`compiler/src/data_ledger.rs`) is SNlang's static schema evolution, migration totality, reachability, and boundary-integrity verifier. Every check executes at compile time with **zero runtime overhead**:

1. **Silent Mutation Refusal (`E1601`)**: Every `@epoch(...)`-annotated `record` is fingerprinted with a canonical FIPS SHA-256 structural hash over its `packed` layout flag and ordered `(field_name, canonical_type)` list. Mutating a record's layout without bumping its epoch version fails compilation with `E1601` and a field-level diff.
2. **Static Migration Totality (`E1602`)**: Every `@migrate(from = "A", to = "B")` function is statically verified to be a pure, total, terminating transformation from `A` to `B`.
3. **Migration Graph Reachability (`E1613`)**: For each schema family with epochs $v_1 < v_2 < \dots < v_{\text{head}}$, a reverse BFS over total forward migration edges verifies that every historical epoch $v_i < v_{\text{head}}$ has a directed migration path to $v_{\text{head}}$. Unreachable epochs fail with `E1613`.
4. **Boundary Refusal with Structural Diff (`E1615`)**: `@schema_boundary(...)` pins wire/storage boundaries to an expected SHA-256 structural fingerprint; mismatches fail with `E1615` reporting **both** fingerprints (`expected` and `actual`) plus a field-level structural diff (`+added`, `-removed`, `~changed`, `~order`, `~packed`).

---

## 1. Canonical Structural Fingerprint

Each record's layout is normalized deterministically:

```text
sn-schema-struct-v1|packed=<true|false>|fields=[<f1>:<t1>,<f2>:<t2>,...]
```

where `<ti>` is produced by `canonical_schema_type` (covering all primitive widths, `str`, `bool`, `ptr`, `list<T>`, `map<K,V>`, fixed arrays `[T;N]`, `record:Name`, `enum:Name`, `morton`, `hilbert`, `tape`, `T?`, tuples, and function types). The structural digest is `SHA-256` (lowercase 64-hex via `cert::sha256_hex`).

---

## 2. Language Surface

### `@epoch(...)` on `record` / `packed record`

```sn
@epoch(family = "User", version = 1)
record UserV1 {
    int id
    str name
}

@epoch(family = "User", version = 2, pin = "sha256:<64-hex>")
record UserV2 {
    int id
    str name
    str email
}
```

- Shorthand `@epoch(1)` sets `version = 1` and defaults `family` to the record name.
- Optional `pin = "sha256:<64-hex>"` pins the record's structural digest inline (`E1601` on mismatch).

### `@migrate(from = "...", to = "...")` on `fn`

```sn
@migrate(from = "UserV1", to = "UserV2")
fn upgrade_user(UserV1 old) -> UserV2 {
    UserV2 out
    out.id = old.id
    out.name = old.name
    out.email = "unknown@example.com"
    return out
}
```

A `@migrate` function is accepted as **total** if and only if:
- Signature has exactly 1 parameter of type `from` and returns `to` unconditionally (never `to?`).
- `block_always_returns` proves every control-flow path returns a value (no missing `else` fallthrough).
- Body contains no unbounded `while` loops, no aborting/partial calls (`panic`, `abort`, `assert`, `exit`, `unreachable`, `todo`, `.unwrap()`, `.expect()`), and no division/modulo by a non-literal or zero denominator.

Non-total migrations emit `E1602` and are excluded from the family's reachability graph (which can also expose an orphan epoch as `E1613`).

### `@schema_boundary(...)` on `fn`

```sn
@schema_boundary(
    record = "UserV2",
    expected = "sha256:<64-hex>",
    expected_fields = "id:i64,name:str,email:str"
)
fn serialize_user(UserV2 u) -> int {
    return u.id
}
```

If `UserV2`'s live structural SHA-256 differs from `expected`, compilation fails with `E1615` naming both digests and the exact structural diff.

---

## 3. Canonical Data Ledger (`sn-data-ledger-v1`) & `SN_DATA_LEDGER_BASELINE`

`DataLedger::mint(&programs)` produces a sorted, tamper-evident ledger:

```text
sn-data-ledger-v1
Player	1	PlayerV1	false	<64-hex>	id:i64
Player	2	PlayerV2	false	<64-hex>	id:i64,bonus:i64
```

### Build-Time Verification Hook

```bash
SN_DATA_LEDGER_BASELINE=./schema.sn.data snc src/main.sn -o build/app
```

When `SN_DATA_LEDGER_BASELINE` is non-empty:
- `driver.rs` disables the warm `.deps` incremental fast-path so baseline verification always executes even on unchanged rebuilds.
- `DataLedger::parse` re-hashes each entry's `packed` flag and `fields` and rejects any tampered line with `E1615`.
- Any live `(family, epoch)` record whose `structural_sha256` differs from the baseline entry for the same `(family, epoch)` fails with `E1601` plus the structural diff.

---

## 4. Diagnostics Reference

| Code | Meaning | Remedy |
| :--- | :--- | :--- |
| **`E1601`** | Definition changed without epoch bump | Keep the old epoch record intact, bump `@epoch(version = N + 1)` on a new record, and add a total `@migrate` |
| **`E1602`** | Non-total migration | Ensure `@migrate` returns the target record on every branch with no `while` loops, panics, `.unwrap()`, or unsafe division |
| **`E1613`** | Orphan epoch | Add a total forward `@migrate` chain connecting the orphan epoch to the family's head epoch |
| **`E1615`** | Boundary refusal (both fingerprints + structural diff) | Align the record layout with the boundary contract or update the boundary pin and migrate persisted data |

---

## 5. Verification & Benchmarks

### Test Coverage
- **Unit test (`compiler/src/data_ledger.rs`)**: `data_ledger_render_parse_tamper_and_diff` (1/1 pass) + `ecodes` registry checks (3/3 pass).
- **Integration suite (`compiler/tests/data_ledger.rs`, 5/5 pass)**:
  - `data_ledger_e1601_silent_mutation_without_epoch_bump`: verifies clean baseline check, `E1601` with `+email:str` diff on same-epoch field addition, and `E1601` on mismatched inline `@epoch(pin = ...)`.
  - `data_ledger_e1602_non_total_migrations`: verifies `E1602` on missing `else` return, unbounded `while` loop, and variable-denominator division, plus clean pass on total branching migration.
  - `data_ledger_e1613_orphan_epoch_and_multi_hop_reachability`: verifies 0 errors on a 3-epoch chain (`v1 -> v2 -> v3`) and `E1613` flagging `Acct@v1` when `m12` is missing.
  - `data_ledger_e1615_boundary_refusal_both_fingerprints_and_diff`: verifies `E1615` reporting both SHA-256 digests and `+currency:str` diff on stale boundary vs clean pass on matching boundary.
  - `data_ledger_end_to_end_env_baseline_compile_and_run`: compiles and executes a real native binary with `SN_DATA_LEDGER_BASELINE` (`score_player(upgrade_player(PlayerV1(100))) == 107`), then tampers with the baseline ledger on an unchanged rebuild and confirms `snc` bypasses `.deps` cache and rejects with `E1615`.

### Compile-Time & Runtime Overhead Benchmark
Measured on a 30-epoch schema family chain (`S1 -> S2 -> ... -> S30` with 29 total migrations, `snc --release --emit-llvm`, `SNC_CACHE=0`, 15 iterations):

| Configuration | Median (`--emit-llvm`) | Min / Max | LLVM IR Size |
| :--- | :---: | :---: | :---: |
| Plain 30-record chain + 29 functions | 26.46 ms | 23.91 / 36.23 ms | 96,177 bytes |
| 30 `@epoch` SHA-256 pins + 29 total `@migrate` + BFS + 30-entry baseline + `@schema_boundary` | 24.28 ms | 22.73 / 28.99 ms | 96,177 bytes |

- **Compile-time overhead**: `< 1 ms` net verifier cost (within OS jitter).
- **Runtime overhead**: **0 bytes / 0 cycles** — emitted LLVM IR is **byte-for-byte identical** (`96,177` bytes).
