# TOLL — Static Cost & Allocation Budget Verifier (`E1001–E1003`)

TOLL is SNlang's compile-time worst-case operation and heap-allocation budget verifier (`compiler/src/toll.rs`). It checks `@noalloc` and `@budget(...)` function attributes purely at compile time—emitting **zero runtime instrumentation** (byte-for-byte identical LLVM IR) while rejecting unbounded loops, hidden heap allocations, blocking I/O, unpriced FFI calls, recursion cycles, and budget overdrafts before code generation.

---

## 1. Attribute Syntax

Function attributes are attached directly above `fn` declarations and may be combined with `@export`, `@symbol`, and `requires(...)` / `ensures(...)` contracts:

| Attribute | Meaning |
| --- | --- |
| `@noalloc` | Enforces a strict **0-alloc region** (`max_allocs = 0`). Any direct or transitive heap allocation emits `E1001`. |
| `@budget(ops = N)` | Caps worst-case static operation count at `N` (`E1002` on overdraft). |
| `@budget(alloc = M)` | Caps worst-case static heap allocation count at `M` (`E1002` when `M > 0`; `E1001` when `M == 0`). |
| `@budget(ops = N, alloc = M)` | Enforces both operation and allocation limits simultaneously. |
| `@budget(N)` | Positional shorthand for `@budget(ops = N)`. |

### Example (T1 Octagon-Bounded `@noalloc` Kernel)

```sn
@noalloc
@budget(ops = 600)
fn oct_sum(int a, int b) -> int
requires(a + b <= 64)
requires(a >= 10)
requires(b >= 0)
{
    int acc = 0
    int i = 0
    while (i < b) {
        acc = acc + i
        i = i + 1
    }
    return acc
}
```

Here, a pure difference-bound matrix (DBM) cannot derive an upper bound on `b` from `a + b <= 64` and `a >= 10`. TOLL queries the function's **T1 Integer Octagon** entry closure (`compiler/src/octagon.rs`), which derives $2b \le 108 \implies b \le 54$, proving the loop executes at most 54 times with 0 heap allocations and staying within the 600-op budget.

---

## 2. Mathematical Model

### 2.1 Cost Lattice

Every expression, statement, and function is assigned a static worst-case pair:

$$\text{StaticCost} = (\text{ops} \in \mathbb{N},\; \text{allocs} \in \mathbb{N})$$

- **Sequential composition:** $(o_1, a_1) \oplus (o_2, a_2) = (o_1 + o_2,\; a_1 + a_2)$ (saturating `u64`).
- **Branch join (`if` / `else if` / `else`):** $\text{cond} \oplus \max_i (\text{branch}_i)$ component-wise.
- **Loop / `wave` scaling:** $\text{cond} \oplus T \cdot (\text{body} \oplus \text{cond})$, where $T$ is the proven upper bound on trip count (or $T = \max(0, \text{hi} - \text{lo})$ for `wave (tid in lo..hi)`).

### 2.2 Interval & Loop-Trip Bound Inference

For any integer expression $e$, `expr_interval(e, locals, ctx)` computes a sound interval $[\text{lo}, \text{hi}]$ by combining:

1. **Local constant propagation** (`int i = 0`, invalidated conservatively across assignments and branches).
2. **DBM entry zone** (`db.fn_contract_ctx[key].entry_zone`) for unary and difference bounds.
3. **T1 Integer Octagon tight closure** (`db.fn_contract_ctx[key].entry_octagon`) for relational sum/difference bounds ($x + y \le c$, $x - y \le c$) and integer parity tightening ($2x \le c \implies x \le \lfloor c/2 \rfloor$).

For a `while (v op limit)` or `for (init; v op limit; step)` loop where `find_loop_step` proves that induction variable `v` is updated monotonically by a non-zero constant step $s$ on every iteration (and not mutated inside branches or inner loops):

- Ascending (`<`, $s > 0$): $T = \lceil (\text{hi}(\text{limit}) - \text{lo}(v)) / s \rceil$ (0 if $\text{hi} \le \text{lo}$).
- Ascending (`<=`, $s > 0$): $T = \lfloor (\text{hi}(\text{limit}) - \text{lo}(v)) / s \rfloor + 1$ (0 if $\text{hi} < \text{lo}$).
- Descending (`>`, $s < 0$): $T = \lceil (\text{hi}(v) - \text{lo}(\text{limit})) / |s| \rceil$ (0 if $\text{hi} \le \text{lo}$).
- Descending (`>=`, $s < 0$): $T = \lfloor (\text{hi}(v) - \text{lo}(\text{limit})) / |s| \rfloor + 1$ (0 if $\text{hi} < \text{lo}$).

If no sound upper bound can be inferred, TOLL refuses the loop with `E1001`.

### 2.3 Call-Graph Closure & Allocation Accounting

- **Direct & transitive `@noalloc` enforcement:** Calling an unannotated helper that allocates (e.g., returns a list literal `[1, 2]`, uses string interpolation `"x={x}"`, calls `.push(...)` / `list_new()`, or constructs a heap `blueprint`) from inside a `@noalloc` function emits `E1001`.
- **Memoization:** Callee costs are memoized per function; when a cached callee with `allocs > 0` is called from a `@noalloc` context, `E1001` is still reported.
- **Stack vs. heap constructors:** `record` constructors and O(1) pure queries (`.length()`, `.is_empty()`, `.get()`, etc.) incur 0 heap allocations; `list`/`map` literals, string interpolation, heap `new`, `blueprint` constructors, and growing methods (`.push()`, `.concat()`, `.slice()`, etc.) incur 1 heap allocation each.

---

## 3. Diagnostic Codes (`E1001–E1003`)

All three TOLL codes are registered as `emitted` errors in `compiler/src/ecodes.rs`:

| Code | Name | Triggers | Remedy |
| --- | --- | --- | --- |
| **`E1001`** | Closure-breaker | Unproven loop or `wave` trip bound; heap allocation (direct or transitive) inside `@noalloc` / `alloc = 0`; unpriced `extern` FFI call; banned blocking op (`sleep_ms`, `input`, `http_*`, `file_*`, `tcp_*`, `exec`); direct or mutual recursion cycle; unknown indirect or method dispatch. | Add a linear/octagon `requires(...)` bound, remove heap allocations or blocking/FFI calls, or eliminate unbounded recursion. |
| **`E1002`** | Budget overdraft | Computed worst-case `ops > max_ops` or `allocs > max_allocs` (for `max_allocs > 0`). | Optimize the function body, tighten `requires(...)` loop bounds, or raise `@budget(...)`. |
| **`E1003`** | No-variant-fits | `select_variant_within_budget` finds no candidate `CostVariant` satisfying both `max_ops` and `max_allocs`. | Provide a lower-cost / zero-alloc variant or relax the budget constraint. |

---

## 4. Implementation & Test Files

- **AST & Parser:** `compiler/src/ast.rs` (`TollBudget`, `FnItem.budget`), `compiler/src/parser.rs` (`parse_fn_attrs`).
- **Verifier Pass:** `compiler/src/toll.rs` (invoked from `compiler/src/check/mod.rs` immediately after `scc_accum_fixpoint` once `db.fn_contract_ctx` is populated).
- **Error Registry:** `compiler/src/ecodes.rs` (`E1001`, `E1002`, `E1003` promoted to `emitted`).
- **Unit & Integration Tests:**
  - `compiler/src/toll.rs` (`toll::tests::variant_selection_picks_cheapest_fitting_or_e1003`)
  - `compiler/src/ecodes.rs` (`ecodes::tests::*`, 3/3)
  - `compiler/tests/toll_budget.rs` (11 integration tests covering DBM & T1 Octagon loop bounds, `wave` tile scaling, all `E1001` closure-breakers including direct/transitive `@noalloc` and direct/mutual recursion, `E1002` op & alloc overdrafts, `E1003` variant selection, and end-to-end native compile + run).

---

## 5. Benchmarks

Measured on Linux x86_64 (2 vCPU, `rustc 1.97.1`, `clang 19.1.7`, release `snc 0.3.1`) on a 50-function SNlang module where every function carries a 3-clause T1 Octagon contract (`requires(a + b <= 64)`, `requires(a >= 10)`, `requires(b >= 0)`) and a bounded `while (i < b)` loop:

| Mode | `--emit-llvm` Median (15 runs) | `--emit-llvm` Min | Runtime Overhead |
| --- | --- | --- | --- |
| Plain (no `@noalloc` / `@budget`) | 1.78 ms | 1.63 ms | — |
| TOLL (`@noalloc` + `@budget(ops = 1200)` on all 50 fns) | **1.75 ms** | **1.68 ms** | **0 cycles / 0 bytes** (LLVM IR byte-for-byte identical) |

TOLL's compile-time verification overhead across 50 octagon-bounded functions is sub-millisecond (within measurement noise of ±0.05 ms), and it imposes zero runtime cost.
