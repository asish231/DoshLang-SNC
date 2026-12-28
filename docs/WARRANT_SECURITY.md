# WARRANT — Static Origin, Taint, Exfiltration, Grant & Implicit-Flow Verifier (`E0901–E0904`)

WARRANT is SNlang's compile-time information-flow and capability-grant verifier (`compiler/src/warrant.rs`). It enforces origin integrity, confidentiality/non-exfiltration, capability sandboxing, and implicit-flow detection purely at compile time—emitting **zero runtime instrumentation** (byte-for-byte identical LLVM IR).

---

## 1. Security Lattice Model

WARRANT models every expression, variable, parameter, return value, and branch program counter (`pc`) over the finite-height Denning / Sabelfeld–Myers product lattice:

$$\mathcal{L} = \mathcal{O} \times \mathcal{C}$$

- **Origin / Integrity Lattice ($\mathcal{O}$, 4-bit bitset):**
  - `ORIGIN_TRUSTED = 0` ($\bot$, literals, sanitized values)
  - `ORIGIN_USER` (`input`, `read_line`, `@taint(p, "user")`)
  - `ORIGIN_NET` (`http_*`, `tcp_read`, `@taint(p, "net")`)
  - `ORIGIN_FILE` (`file_read`, `@taint(p, "file")`)
  - `ORIGIN_ENV` (`env_get`, `@taint(p, "env")`)
  - Join: bitwise OR ($\ell_1 \sqcup \ell_2 = \ell_1 \mid \ell_2$).
- **Confidentiality Lattice ($\mathcal{C}$, total order):**
  - `Public` (0) $<$ `Internal` (1) $<$ `Secret` (2).
  - Join: $\max(c_1, c_2)$.
- **Termination Guarantee:** Because $\mathcal{O} \times \mathcal{C}$ has finite height $4 + 2 = 6$, intraprocedural fixed-point iteration over `while`/`for` loops and interprocedural call-graph propagation are guaranteed to converge in bounded steps.

---

## 2. Attribute Syntax

WARRANT attributes attach to `fn` declarations and compose freely with `@export`, `@symbol`, `@noalloc`, `@budget(...)`, and `requires(...)`/`ensures(...)`:

| Attribute | Meaning |
| --- | --- |
| `@origin("user" \| "net" \| "file" \| "env" \| "secret" \| "trusted")` | Labels the function's return value with the specified origin/confidentiality tag. |
| `@origin("param", "tag")` / `@taint(param, "user")` | Labels parameter `param` with an untrusted origin (`"user"` default if omitted). |
| `@secret` / `@secret(p1, p2)` | Without arguments: marks return value `Secret`. With parameter names: marks those parameters `Secret`. |
| `@sink("sql" \| "exec" \| "fs" \| "net" \| "log" \| "trusted")` | Declares an integrity and/or exfiltration sink (`E0901` / `E0902`). |
| `@sanitize` (alias `@endorse`) | Clears untrusted origin bits on the return value (preserves `Secret` confidentiality!). |
| `@declassify` | Lowers confidentiality to `Public` on the return value (preserves untrusted origin bits!). |
| `@grant("net", "fs", "exec", "env", "ffi")` | Restricts the function and **all transitive callees** to the listed capability set (`E0903` on violation). |
| `@sandbox` | Shorthand for `@grant("none")` — forbids all privileged capabilities (`net`, `fs`, `exec`, `env`, `ffi`) directly and transitively. |

### Example

```sn
@sink("sql")
fn exec_query(str q) -> int { return q.length() }

@sanitize
fn clean_input(str s) -> str { return s }

@declassify
fn mask_secret(str s) -> str { return "ok" }

@sandbox
@taint(user_in, "user")
@secret(api_key)
fn handle(str user_in, str api_key) -> int {
    str safe_q = clean_input(user_in)   // endorsed: ORIGIN_TRUSTED
    int n = exec_query(safe_q)          // passes E0901
    str pub_s = mask_secret(api_key)    // declassified: Public
    print(pub_s)                        // passes E0902
    return n
}
```

---

## 3. Diagnostic Codes (`E0901–E0904`)

Registered as `emitted` in `compiler/src/ecodes.rs`:

| Code | Kind | Trigger | Remedy |
| --- | --- | --- | --- |
| **`E0901`** | Error | **Origin flow violation:** untrusted origin (`user`, `net`, `file`, `env`) flows directly, interprocedurally, or through a loop into `exec` or a `@sink("sql"\|"exec"\|"fs"\|"trusted")` without `@sanitize`. | Validate and pass the value through a `@sanitize` function. |
| **`E0902`** | Error | **Exfiltration violation:** a `Secret` value flows into `print`, `http_*`, `tcp_write`, `file_write`, `exec`, or `@sink("net"\|"log")` without `@declassify` (`@sanitize` does not declassify). | Redact, hash, or pass through a `@declassify` function. |
| **`E0903`** | Error | **Grant violation:** a function (directly or transitively via callees) uses a capability (`net`, `fs`, `exec`, `env`, `ffi`) not permitted by `@grant(...)` or `@sandbox`. | Remove the privileged call or add the capability to `@grant(...)`. |
| **`E0904`** | Warning | **Implicit-flow advisory:** branching on a `Secret` condition influences a `Public` variable assignment or external sink. | Use constant-time selection or explicitly `@declassify` the predicate. |

---

## 4. Implementation, Tests & Benchmarks

- **Implementation:** `compiler/src/warrant.rs`, `compiler/src/ast.rs` (`WarrantSpec`), `compiler/src/parser.rs`, `compiler/src/ecodes.rs`, `compiler/src/check/mod.rs`.
- **Tests:**
  - `compiler/src/warrant.rs` (`warrant::tests::sec_label_lattice_laws_hold`)
  - `compiler/tests/warrant_security.rs` (**7/7 pass**: direct/interprocedural/loop `E0901`, `@sanitize` endorsement, `E0902` exfiltration + `@sanitize` non-declassification, `@declassify` clearance, direct + transitive `E0903` `@grant`/`@sandbox`, `E0904` implicit-flow warnings, and end-to-end native compile + execute).
- **Benchmark (Linux x86_64, release `snc 0.3.1`, 50-function interprocedural module):**
  - Plain `--emit-llvm` median (15 runs): **1.70 ms** (min 1.56 ms)
  - WARRANT `--emit-llvm` median (15 runs): **1.71 ms** (min 1.63 ms) — **+0.01 ms** total compile-time delta across 50 functions
  - Runtime overhead: **0 cycles / 0 bytes** (LLVM IR is byte-for-byte identical).
