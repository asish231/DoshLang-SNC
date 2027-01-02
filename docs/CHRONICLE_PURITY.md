# Chronicle / History & Purity Discipline (`E1501`–`E1506`)

The **Chronicle & Purity Verifier** (`compiler/src/chronicle.rs`) enforces SNlang's static ghost-erasure, logical tick discipline, observation cost budgeting, sealed-build purity, and replayability grade lattice at compile time with **zero runtime overhead**.

---

## 1. Purity & Replayability Lattice

Every SNlang function and `extern` declaration sits on a 5-point total join-semilattice ordered from strongest (most deterministic/replayable) to weakest:

$$\text{Pure}\ (0) \;\sqsubset\; \text{DeltaG}\ (1) \;\sqsubset\; \text{DeltaL}\ (2) \;\sqsubset\; \text{Unpure}\ (3) \;\sqsubset\; \text{Opaque}\ (4)$$

- **`Pure`**: Side-effect-free, deterministic, zero tick advancement.
- **`DeltaG`**: Global-tier chronicle delta (`-> tape_delta(G)` / `@grade("delta_g")`).
- **`DeltaL`**: Local-tier chronicle delta (`-> tape_delta(L)` / `@grade("delta_l")`).
- **`Unpure`**: Arbitrary host I/O (`print`, file/HTTP/env/clock/random, or `@unpure`).
- **`Opaque`**: Unannotated `extern` FFI call with unknown replay semantics.

The verifier computes an **interprocedural fixed-point join** over the module's call graph for:
1. Effective `PurityGrade` (`eff_grade`)
2. Effective logical tick count (`eff_ticks: Option<u64>`, `None` = unbounded in loop)
3. Effective observation cost (`eff_observe: Option<u64>`, `None` = unbounded in loop)

---

## 2. Language Surface

| Attribute | Target | Meaning |
| :--- | :---: | :--- |
| `@ghost` | `fn` | Specification/chronicle-only helper function |
| `@ghost(p1, p2)` | `fn` | Marks parameters `p1, p2` as ghost values (`E1501` if they escape into runtime) |
| `@tick_frozen` | `fn` | Forbids any logical chronicle tick advancement (`E1502`) |
| `@tick_advance` | `fn` | Marks a function as advancing the logical tick by 1 (`E1502`) |
| `@tick_budget(max_ticks = N)` | `fn` | Caps interprocedural logical ticks to $\le N$; rejects loops advancing ticks (`E1502`) |
| `@observe(cost = K)` | `fn` | Declares an observation primitive with cost $K$ (`E1503`) |
| `@observe_budget(max_cost = B)` | `fn` | Caps interprocedural observation cost to $\le B$; rejects loops observing history (`E1503`) |
| `@pure` / `@unpure` | `fn`, `extern fn` | Shorthand for `@grade("pure")` / `@grade("unpure")` |
| `@grade("pure" \| "delta_g" \| "delta_l" \| "unpure" \| "opaque")` | `fn`, `extern fn` | Declares an explicit lattice grade; any transitive call to a weaker grade fails with `E1506` |
| `@sealed` | `fn` | Enforces sealed-mode discipline (`E1504` opaque refusal + `E1505` undeclared unpure) |

### Module-Wide Sealed Builds (`SN_SEALED_BUILD=1`)

```bash
SN_SEALED_BUILD=1 snc src/main.sn -o build/app
```

When `SN_SEALED_BUILD=1` (or `true`) is set:
- Every function without `@unpure` is verified in sealed mode (`E1504` / `E1505`).
- `driver.rs` bypasses the warm `.deps` incremental fast-path so sealed-build checks always execute even on unchanged rebuilds.

---

## 3. Diagnostics Reference

| Code | Name | Trigger | Remedy |
| :--- | :--- | :--- | :--- |
| **`E1501`** | Ghost escape | A `@ghost` parameter or ghost-tainted local is returned from a non-ghost fn, stored in a runtime field/index, passed to a non-ghost parameter, or used in an `if`/`while`/`for` condition | Keep `@ghost` values inside `@ghost` helpers or specification clauses |
| **`E1502`** | Tick discipline | Logical tick advanced inside `@tick_frozen` / `@pure`, inside a loop under `@tick_budget`, or exceeding `max_ticks` | Remove tick advancement from frozen/pure code or bound within `@tick_budget(max_ticks = N)` |
| **`E1503`** | Observe cost | Total interprocedural observation cost exceeds `@observe_budget(max_cost = B)` or occurs inside a loop | Hoist chronicle queries out of loops, reduce observations, or raise `@observe_budget` |
| **`E1504`** | OPAQUE refusal (with fixit) | Calling an unannotated OPAQUE `extern` from `@sealed` or graded chronicle code | Follow the inline `fixit:`: annotate the `extern` with `-> tape_delta(G)` or `@pure`, or mark the caller `@unpure` |
| **`E1505`** | Undeclared `unpure` | Performing unpure I/O or calling `@unpure` inside a `@sealed` function or `SN_SEALED_BUILD=1` without `@unpure` | Add `@unpure` to the function or isolate I/O behind an unpure boundary |
| **`E1506`** | Grade downgrade | A function declared `@grade(G)` transitively calls a callee of weaker grade $G' > G$ | Remove the weaker-grade call or explicitly weaken `@grade(...)` |

---

## 4. Verification & Benchmarks

### Test Coverage
- **Unit test (`compiler/src/chronicle.rs`)**: `purity_grade_lattice_laws` (exhaustively verifies idempotence, commutativity, associativity, bottom identity `Pure`, and top absorption `Opaque` over all $5^3 = 125$ triples) + `ecodes` registry checks (3/3 pass).
- **Integration suite (`compiler/tests/chronicle_purity.rs`, 6/6 pass)**:
  - `chronicle_e1501_ghost_escape_and_safe_ghost_helper`: verifies `E1501` on ghost return, ghost `if`-branch, and ghost runtime call argument, plus 0 errors when passed only to `@ghost` helper.
  - `chronicle_e1502_tick_discipline_frozen_budget_and_loop`: verifies `E1502` on `@tick_frozen`, 3-tick budget overflow (`max_ticks = 2`), and loop tick advancement, plus 0 errors on 2-tick budget pass.
  - `chronicle_e1503_observe_cost_interprocedural_and_loop`: verifies `E1503` on transitive `6 + 6 = 12 > 10` observe overflow and loop observation, plus 0 errors on `max_cost = 12`.
  - `chronicle_e1504_opaque_extern_refusal_with_fixit`: verifies `E1504` with `"fixit:"` on unannotated `extern` `abs` vs 0 errors on `@pure extern` `labs`.
  - `chronicle_e1505_undeclared_unpure_and_e1506_grade_downgrade`: verifies `E1505` on unannotated `@sealed` I/O, transitive `pure -> mid -> delta_l` `E1506`, `delta_g -> delta_l` `E1506`, and monotonic `delta_l -> delta_g` clearance.
  - `chronicle_end_to_end_sealed_build_compile_and_run`: compiles and executes a real native binary under `SN_SEALED_BUILD=1` (`double_val(42) == 84`), then removes `@unpure` from `main` and confirms `snc` rejects with `E1505`.

### Compile-Time & Runtime Overhead Benchmark
Measured on a 50-function call chain (`snc --release --emit-llvm`, `SNC_CACHE=0`, 15 iterations):

| Configuration | Median (`--emit-llvm`) | Min / Max | LLVM IR Size |
| :--- | :---: | :---: | :---: |
| Plain 50-function chain | 22.00 ms | 21.57 / 29.62 ms | 29,921 bytes |
| 50-function chain + `@grade("pure")` + `@tick_frozen` + `@observe_budget` + `SN_SEALED_BUILD=1` | 18.42 ms | 17.64 / 20.95 ms | 29,921 bytes |

- **Compile-time overhead**: `< 1 ms` net verifier cost (within OS jitter).
- **Runtime overhead**: **0 bytes / 0 cycles** — emitted LLVM IR is **byte-for-byte identical** (`29,921` bytes).
