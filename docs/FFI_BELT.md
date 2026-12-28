# FFI Belt & Gate Manifest Verifier (`E1101`–`E1103`)

The **FFI Belt** is SNlang's static Foreign Function Interface boundary verifier (`compiler/src/ffi_belt.rs`). It enforces three compile-time guarantees across `extern` C-ABI boundaries with **zero runtime overhead**:

1. **C-ABI Type Safety & Cryptographic Signature Pinning (`E1103`)**: Belted `extern` declarations may only cross the boundary with raw C-ABI-safe types and can be cryptographically pinned to their canonical SHA-256 signature digest (`@belt("sha256:<64-hex>")`).
2. **Explicit Least-Privilege Call-Site Gating (`E1101`)**: Calling any `@belt`-annotated `extern` requires an explicit `@ffi_gate(...)` (or `@gate(...)`) grant on the calling function. Any function carrying `@ffi_gate(...)` is also restricted to only the FFI symbols it names.
3. **Deterministic Manifest Drift & Tamper Detection (`E1102` / `E1103`)**: A sorted, content-hashed manifest (`sn-ffi-belt-manifest-v1`) can be minted from a verified program and checked on every build via `SN_FFI_BELT_MANIFEST=<path>`. Even warm `.deps` incremental builds bypass the fast-path when a manifest is active so tampering or ABI drift can never slip through cached builds.

---

## 1. Canonical C-ABI Descriptor & SHA-256 Digest

Every `extern` function inside `extern "<lib>" { ... }` is normalized into a deterministic canonical string:

```text
sn-ffi-abi-v1|lib=<lib>|sym=<symbol>|params=(<t1>,<t2>,...)|ret=<ret_ty>
```

where `<symbol>` is the `@symbol("...")` override if present, or the SNlang function name otherwise, and `inout` parameters are prefixed with `inout:`. The digest is computed with SNlang's FIPS-verified SHA-256 implementation (`cert::sha256_hex`), stored as lowercase 64-character hex.

Example:

```text
sn-ffi-abi-v1|lib=c|sym=abs|params=(i64)|ret=i64
-> sha256:cee5990b5a4c2ce8b6431f35beec19d1f87a241306dc5d0b7f090cbe4b5ff2c6
```

### C-ABI Type Mapping (`canonical_c_abi_type`)

| SNlang `TypeAst` | Canonical C-ABI Descriptor | Belted FFI Status |
| :--- | :--- | :--- |
| `int` / `i64` | `i64` | Allowed |
| `i8`, `i16`, `i32` | `i8`, `i16`, `i32` | Allowed |
| `u8` / `byte`, `u16`, `u32`, `u64` | `u8`, `u16`, `u32`, `u64` | Allowed |
| `float` / `f64`, `f32` | `f64`, `f32` | Allowed |
| `bool` | `bool` | Allowed |
| `ptr`, `cstr`, `ptr<T>` | `ptr` | Allowed |
| `void` (or omitted return) | `void` | Allowed |
| `tape_delta(tier)` | `tape_delta(<tier>):ptr` | Allowed (carrier pointer ABI) |
| Fixed-size array `T[N]` (if `T` C-ABI safe) | `[<ct>;<N>]` | Allowed |
| `record Name` / `enum Name` / C struct | `struct:<Name>` / `enum:<Name>` | Allowed |
| `str`, `list<T>`, `map<K,V>`, `chan<T>`, `any`, `error`, `dec(n)` | — | **Rejected (`E1103`)** |
| `ref<T>`, `own<T>`, `mut<T>`, `T?`, tuples, closures `fn(...)` | — | **Rejected (`E1103`)** |
| `pool<T>`, `handle<T>`, `link<T>`, `morton`, `hilbert`, `tape<T>` | — | **Rejected (`E1103`)** |

Any single mutation to library name, symbol name, parameter count, parameter order, `inout` qualifier, parameter type, or return type changes the SHA-256 digest and immediately triggers `E1102` (manifest mismatch) or `E1103` (inline pin mismatch).

---

## 2. Language Surface

### `@belt` on `extern` Declarations

```sn
extern "c" {
    @belt
    fn abs(i32 x) -> i32

    @belt(auto)
    fn labs(int x) -> int

    @belt("sha256:cee5990b5a4c2ce8b6431f35beec19d1f87a241306dc5d0b7f090cbe4b5ff2c6")
    fn abs64(int x) -> int

    @belt(abi = "sha256:...", version = 1)
    fn custom_op(ptr buf, u64 len) -> i32
}
```

- `@belt` / `@belt(auto)`: Enforces C-ABI type safety (`E1103`) and requires `@ffi_gate(...)` at all call sites (`E1101`), without requiring a hardcoded inline hash.
- `@belt("sha256:<64-hex>")` or `@belt(abi = "sha256:<64-hex>")`: Additionally verifies that the computed canonical C-ABI digest matches the inline pin (`E1103` on mismatch or malformed digest).
- `@belt(version = N)`: Pins the FFI Belt ABI schema version (currently `1`; any other version emits `E1103`).

### `@ffi_gate(...)` / `@gate(...)` on Calling Functions

```sn
@ffi_gate("abs")
fn safe_abs(i32 x) -> i32 {
    return abs(x)
}

@gate("c::abs", "c::labs")
fn qualified_wrapper(i32 x, int y) -> int {
    return labs(y)
}

@ffi_gate("c::*")
fn libc_bridge(i32 x) -> i32 {
    return abs(x)
}
```

Supported grant forms inside `@ffi_gate(...)`:
- `"sym"` — matches either the SNlang `extern` binding name or its `@symbol` name.
- `"lib::sym"` — matches a specific library and symbol.
- `"lib::*"` — grants all symbols from library `lib`.
- `"*"` — wildcard grant for dedicated bridge functions.

If a function declares `@ffi_gate(...)`, every `extern` call inside its body (even to an unbelted `extern`) must be covered by its gate list; otherwise `E1101` is emitted.

---

## 3. FFI Belt Manifest (`sn-ffi-belt-manifest-v1`)

`FfiBeltManifest` provides deterministic minting, rendering, and parsing:

```text
sn-ffi-belt-manifest-v1
c	abs	<64-hex-sha256>	sn-ffi-abi-v1|lib=c|sym=abs|params=(i32)|ret=i32
c	labs	<64-hex-sha256>	sn-ffi-abi-v1|lib=c|sym=labs|params=(i64)|ret=i64
```

Format invariants enforced by `FfiBeltManifest::parse`:
- Line 1 must equal `sn-ffi-belt-manifest-v1` (otherwise `E1103`).
- Every non-empty, non-comment (`#`) line has exactly 4 tab-separated fields: `lib`, `symbol`, `abi_sha256` (64 hex chars), `canonical_sig`.
- Entries must be strictly sorted by `(lib, symbol)` with no duplicates (otherwise `E1103`).

### Build-Time Verification Hook

Set `SN_FFI_BELT_MANIFEST=/path/to/project.sn.belt` when invoking `snc`:

```bash
SN_FFI_BELT_MANIFEST=./project.sn.belt snc src/main.sn -o build/app
```

When `SN_FFI_BELT_MANIFEST` is non-empty:
- `driver.rs` disables the warm `.deps` incremental fast-path so the verifier always runs against the current manifest file.
- Every manifest entry must exist in the compiled program with an identical live SHA-256 digest (`E1102` if removed or drifted).
- Every `@belt`-annotated `extern` in the program must be present in the manifest (`E1103` if missing).

---

## 4. Diagnostics Reference

| Code | Meaning | Typical Causes | Remedy |
| :--- | :--- | :--- | :--- |
| **`E1101`** | Ungated FFI call site | Calling a `@belt` extern from an unannotated function, or calling an ungranted extern from a `@ffi_gate(...)` function | Add `@ffi_gate("<sym>")` (or `"<lib>::<sym>"`) to the calling function, or route through a gated wrapper |
| **`E1102`** | Stale manifest entry | A manifest-pinned extern was removed from the source, or its C-ABI signature digest drifted | Update the `extern` signature to match the C header, or re-mint the `.sn.belt` manifest |
| **`E1103`** | Belt / ABI invalid | Non-C-ABI managed/lane type on a belted `extern`; malformed or mismatched `@belt("sha256:...")` pin; unsupported `version`; corrupted/unsorted manifest; belted `extern` missing from manifest | Replace managed types with raw C-ABI types (`ptr`, `i32`/`i64`, `f64`, etc.), fix the pin/version, or re-mint the manifest |

---

## 5. Verification & Benchmarks

### Test Coverage
- **Unit test (`compiler/src/ffi_belt.rs`)**: `manifest_render_parse_roundtrip_and_tamper_rejection` (1/1 pass) + `ecodes` registry checks (3/3 pass).
- **Integration suite (`compiler/tests/ffi_belt.rs`, 6/6 pass)**:
  - `ffi_belt_e1101_ungated_call_and_gated_clearance`: verifies `E1101` on ungated and wrong-gate calls, and clearance for single, multi, and wildcard `@ffi_gate`.
  - `ffi_belt_e1101_gate_blocks_unbelted_extern_when_gated_fn_omits_it`: verifies strict least-privilege on `@ffi_gate` callers.
  - `ffi_belt_e1103_non_c_abi_types_and_bad_pins`: verifies `E1103` on `list<int>`, `str`, wrong SHA-256 pin, malformed pin, and unsupported belt version `2`.
  - `ffi_belt_exact_sha256_pin_passes_and_detects_single_type_mutation`: verifies exact FIPS SHA-256 pin clearance and immediate `E1103` on single-type mutation (`int` -> `float`).
  - `ffi_belt_e1102_manifest_mint_verify_drift_removal_and_missing`: verifies `FfiBeltManifest::mint` -> `render` -> `parse`, clean verify, `E1102` on signature drift, `E1102` on removed symbol, and `E1103` on newly added unmanifested belted extern.
  - `ffi_belt_end_to_end_env_manifest_compile_and_run`: compiles and executes a real native binary with `SN_FFI_BELT_MANIFEST` (`abs(-42) == 42`), then tampers with the manifest digest on an unchanged rebuild and confirms `snc` rejects compilation with `E1102`.

### Compile-Time & Runtime Overhead Benchmark
Measured on a 50-extern module (`snc --release --emit-llvm`, `SNC_CACHE=0`, 15 iterations):

| Configuration | Median (`--emit-llvm`) | Min / Max | LLVM IR Size |
| :--- | :---: | :---: | :---: |
| Plain 50-extern module | 20.38 ms | 19.83 / 24.06 ms | 35,496 bytes |
| Belted 50-extern + 50 SHA-256 pins + 50-entry manifest + `@ffi_gate("c::*")` | 19.90 ms | 19.16 / 21.66 ms | 35,496 bytes |

- **Compile-time overhead**: `< 1 ms` total (within OS scheduling noise).
- **Runtime overhead**: **0 bytes / 0 cycles** — emitted LLVM IR is **byte-for-byte identical** (`35,496` bytes).
