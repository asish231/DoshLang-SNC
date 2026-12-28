# T1 Integer Octagon Domain & Proof-Guided LLVM IR Check Elision

**Applies to:** `snc 0.3.1` (`compiler/src/octagon.rs`, `compiler/src/check/contracts.rs`, `compiler/src/ir/expr_stmt.rs`)

SNlang's T1 Octagon upgrade combines **integer octagonal abstract interpretation** (Miné, HOSC 2006; Bagnara–Hill–Zaffanella, SAS 2008) with **closure-free proof certification** and **proof-carrying LLVM IR optimization**—turning compile-time mathematical proofs into zero-overhead native machine code.

---

## 1. Mathematical Foundation: Split-Variable Integer Octagons

While Difference-Bound Matrices (DBMs) represent two-variable differences $x_i - x_j \le c$, the **Octagon domain** represents all two-variable unit-coefficient linear inequalities:

$$\pm x_i \pm x_j \le c \qquad (c \in \mathbb{Z})$$

### Split-Variable Encoding ($2n \times 2n$ Coherent DBM)

Each integer variable $x_v$ ($v \in \{0, \dots, n-1\}$) is split into two signed vertices:

- $\text{pos}(v) = 2v$ representing $+x_v$
- $\text{neg}(v) = 2v + 1$ representing $-x_v$
- Complement operator: $\bar{u} = u \oplus 1$

Every cell $m[u, v]$ encodes $u - v \le m[u, v]$ subject to the **coherence invariant** $m[u, v] = m[\bar{v}, \bar{u}]$:

| Constraint | Split-Variable Encoding |
| :--- | :--- |
| $x_i - x_j \le c$ | $m[2i, 2j] \le c \ \land\ m[2j+1, 2i+1] \le c$ |
| $x_i + x_j \le c$ | $m[2i, 2j+1] \le c \ \land\ m[2j, 2i+1] \le c$ |
| $-x_i - x_j \le c$ | $m[2i+1, 2j] \le c \ \land\ m[2j+1, 2i] \le c$ |
| $x_i \le c$ | $m[2i, 2i+1] \le 2c$ |
| $x_i \ge c$ | $m[2i+1, 2i] \le -2c$ |

### Integer Tightening Closure (`Octagon::tight_close` & `tight_close_traced`)

1. **Shortest-path closure:** Floyd–Warshall over all $2n$ signed vertices.
2. **Rational emptiness check:** If $\exists u.\ m[u, u] < 0$, the system is empty over $\mathbb{Q}$ (and $\mathbb{Z}$). In `tight_close_traced()`, an exact **Bellman–Ford** pass over `self.seeds` extracts a simple closed negative cycle of pure seed edges (immune to Floyd–Warshall in-place parent cycles).
3. **Integer parity tightening:** For every $u$, $m[u, \bar{u}] \leftarrow 2 \lfloor m[u, \bar{u}] / 2 \rfloor$ (sound over $\mathbb{Z}$ because $2 x_v \le 2k + 1 \implies 2 x_v \le 2k$).
4. **Integer-only emptiness check:** If $\exists v.\ m[2v, 2v+1] + m[2v+1, 2v] < 0$, the octagon has **no integer solution** even if a rational half-integer point exists (e.g., $x+y \le 1,\ x-y \le 0,\ -x+y \le 0,\ -x-y \le -1$ has rational solution $(0.5, 0.5)$ but $\emptyset$ over $\mathbb{Z}$).
5. **Strengthening:** For all $(u, v)$, $m[u, v] \leftarrow \min\left(m[u, v],\ \frac{m[u, \bar{u}] + m[\bar{v}, v]}{2}\right)$.

---

## 2. Closure-Free Certification (`OctProof`, `OctRefutation`, `verify_oct_proof`)

Every derived bound $u - v \le c$ and every emptiness refutation produces an explicit proof tree verified by `verify_oct_proof` / `verify_oct_refutation` using **only seed membership, parity floor, and saturating sums**—never calling `tight_close()`:

- `OctProof::Refl { u }` — reflexive $u - u \le 0$.
- `OctProof::Seed { u, v, c }` — direct membership in `seeds` (or coherent mirror $\bar{v} \to \bar{u}$).
- `OctProof::Trans { left, right }` — transitivity $(u \to k \le c_1) + (k \to v \le c_2) \implies (u \to v \le c_1 + c_2)$.
- `OctProof::Tighten { inner }` — integer parity tightening on complement pairs $(u, \bar{u})$.
- `OctProof::Strengthen { lhs, rhs }` — strengthening from two tightened even unary bounds.
- `OctRefutation::NegCycle` / `OctRefutation::IntContradiction` — closure-free emptiness proofs.
- **Concrete integer model extractor (`Octagon::extract_model`):** Incrementally instantiates an integer vector $\vec{x} \in \mathbb{Z}^n$ satisfying every seeded constraint (used for fuzz verification and counterexample generation).

---

## 3. Proof-Guided LLVM IR Check Elision

`contract_build_ctx` (`compiler/src/check/contracts.rs`) builds both the DBM `entry_zone` and the T1 `entry_octagon` for every contracted function and records immutable `int` parameters in `FnContractCtx::proven_safe_divisors` whenever **either** domain proves:

$$\text{lb}(p) \ge 1 \quad \lor \quad \text{ub}(p) \le -2$$

Example where DBM alone cannot prove `y >= 1`, but **T1 Octagon** proves $y \ge 5 \ge 1$:

```sn
fn hot_oct_loop(int x, int y, int n) -> int
    requires(x + y >= 10)
    requires(x <= 5)
{
    let acc = 0
    let i = 0
    while (i < n) {
        // Both `/` and `%` lower directly to native LLVM `sdiv` / `srem` (zero C calls!)
        acc = acc + (i % y) + (i / y)
        i = i + 1
    }
    return acc
}
```

### Lowering Rules (`compiler/src/ir/expr_stmt.rs`)

| Divisor `rhs` | Emitted LLVM IR | Soundness |
| :--- | :--- | :--- |
| Compile-time constant `k != 0 && k != -1` | Native `sdiv i64` / `srem i64` | Never divides by 0 or triggers `INT64_MIN / -1` |
| Compile-time constant `-1` on `%` | Constant `0` | Exact for all `i64` including `INT64_MIN` |
| Immutable param in `proven_safe_divisors` (DBM or T1 Octagon) | Native `sdiv i64` / `srem i64` | Guaranteed `rhs != 0 && rhs != -1` at every call |
| Mutated parameter or unproven dynamic divisor | Checked `call i64 @sn_div_i64` / `@sn_mod_i64` | Traps cleanly at runtime on divide-by-zero |

---

## 4. Test Suite & Head-to-Head Benchmarks

### Test Files

1. **`compiler/src/octagon.rs` (unit + 2,000-case fuzz oracle):**
   - `octagon_sum_bound_and_certifying_proof` — verifies $x + y \le 10 \land x \ge 3 \implies y \le 7$ with closure-free `OctProof`.
   - `octagon_integer_parity_emptiness_caught_with_proof` — catches rational-SAT / integer-UNSAT parity contradiction with verified `OctRefutation::IntContradiction`.
   - `octagon_tampered_proof_is_rejected` — rejects forged seeds and invalid tightening.
   - `octagon_fuzz_oracle_500_random_systems` (runs **2,000** random 4-variable octagons) — verifies `tight_close == tight_close_traced`, every finite derived bound's `OctProof` passes `verify_oct_proof`, every UNSAT system's `OctRefutation` passes `verify_oct_refutation`, and every SAT system's `extract_model()` satisfies 100% of seeds.
2. **`compiler/tests/octagon_elision.rs` (end-to-end compiler & runtime tests):**
   - `octagon_proves_safe_divisor_and_elides_ir_checks` — inspects `--emit-llvm` to confirm native `sdiv`/`srem` and zero `@sn_div_i64`/`@sn_mod_i64` calls, then compiles and runs the native binary.
   - `unproven_and_mutated_divisors_remain_runtime_checked` — confirms mutated parameters and unproven divisors still emit `@sn_div_i64` and trap cleanly at runtime.

### Benchmarks (Linux x86_64, 2 vCPU, `clang 19.1.7`, `rustc 1.97.1`)

| Benchmark | SNlang (`snc -O 2`) | C (`clang -O2`) | Rust (`rustc -O`) |
| :--- | :---: | :---: | :---: |
| **Parallel `wave (0..8)` × 200 rounds × 50k `% 13` ops (80M ops)** | **36–43 ms** *(was 90 ms)* | 84 ms (`pthread`) | 84 ms (`thread::scope`) |
| **T1 Octagon dynamic `i % y + i / y` (50M iterations, `requires(x+y>=10, x<=5)`)** | **34 ms** *(proven safe)* | 32 ms *(unchecked)* | 46 ms *(runtime check)* |
