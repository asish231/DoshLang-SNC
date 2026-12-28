# Proof Ledger, Counterexample Synthesis & Hole-Budget Gate (`E1202`–`E1205`)

The **Proof Ledger** (`compiler/src/proof_ledger.rs`) extends SNlang's T1 Integer Octagon domain (`compiler/src/octagon.rs`) and certificate kernel (`compiler/src/cert.rs`) with four compile-time verification capabilities at **zero runtime overhead**:

1. **Concrete Integer Counterexample Synthesis (`E1202`)**: When an `ensures` postcondition is falsifiable along any reachable straight-line or branching return path, the verifier negates the obligation over $\mathbb{Z}$, solves the negated octagon via Miné (2006) §4.3 `Octagon::extract_model()`, independently evaluates the concrete integer witness against all `requires` clauses and the violated `ensures` atom, and reports the exact failing input (`x = 0, result = -1`).
2. **Tamper-Evident Proof Ledger & Demotion Detection (`E1203`)**: A deterministic, SHA-256-hashed proof ledger (`sn-proof-ledger-v1`) snapshots every discharged proof obligation. Passing `SN_PROOF_LEDGER_BASELINE=<path>` on subsequent builds detects any demotion (a previously `discharged` obligation becoming `fallback`, `refuted`, or missing) as well as ledger tampering — bypassing the warm `.deps` incremental cache so regressions can never slip through cached rebuilds.
3. **Counted Proof Holes (`E1204`)**: Unproven guards that degrade to runtime assertions (recorded in `db.goal_report` and not discharged by the T1 Octagon) and explicit `@assume("reason")` escapes are emitted as counted proof-hole warnings (`E1204`).
4. **Proof-Gate Budgets & Pinned Backstop Enforcement (`E1205`)**: Functions annotated with `@proof_gate(...)` enforce hard upper bounds on counted holes (`max_holes = N` / `strict`) and reject builds where a pinned contract backstop (`pin = "..."`) was deleted.

---

## 1. Mathematical Basis for `E1202` Counterexample Synthesis

Given a function $f$ with preconditions $R = \bigwedge_i r_i$, body statements, and postcondition atoms $E = \bigwedge_j e_j$:

1. **Entry Octagon**: Construct an `Octagon` over parameters, local integer bindings, and `result`, seeding every octagonal predicate $r_i \in R$ and running integer tightening closure (`tight_close()`). If the entry octagon is empty, $R$ is vacuous and $E$ holds vacuously.
2. **Path-Sensitive Transfer**: Walk `Stmt::Decl`, `Stmt::If` (branching on `cond` and exact integer negation `¬cond`), and `Stmt::Return` (binding `result := expr`) to collect every reachable exit octagon $(O_p, \text{span}_p, \text{ret}_p)$.
3. **Exact Integer Negation**: For each `ensures` atom $e$, construct $O_p \land \neg e$ over $\mathbb{Z}$:
   - $\neg(a \le b) \iff b - a \le -1$
   - $\neg(a < b) \iff b - a \le 0$
   - $\neg(a \ge b) \iff a - b \le -1$
   - $\neg(a > b) \iff a - b \le 0$
   - $\neg(a = b) \iff (a - b \le -1) \lor (b - a \le -1)$ (disjunctive split)
   - $\neg(a \ne b) \iff (a - b \le 0) \land (b - a \le 0)$
4. **Discharge vs. Verified Witness**:
   - If $O_p \land \neg e$ is **empty** for every reachable exit path $p$, then $e$ is **mathematically discharged** by the T1 Octagon (upgrading even multi-step local-variable flows like `int y = x + 1; return y` out of `DEGRADED` status).
   - Otherwise, `extract_model()` synthesizes a concrete vector $\vec{v} \in \mathbb{Z}^n$. Before emitting `E1202`, `eval_bool_expr` independently verifies that $\forall r_i \in R.\ r_i(\vec{v}) = \text{true}$ and $e(\vec{v}) = \text{false}$, guaranteeing zero false counterexamples.

---

## 2. Language Surface

### `@proof_gate(...)`

```sn
@proof_gate(strict, pin = "x >= 1", pin = "result >= 2")
fn safe_inc(int x) -> int
    requires(x >= 1)
    ensures(result >= 2)
{
    int y = x + 1
    return y
}

@proof_gate(counterexample = true)
fn buggy(int x) -> int
    requires(x >= 0)
    ensures(result >= 1)
{
    return x   // E1202: counterexample (x = 0, result = 0)
}

@assume("verified by hardware datasheet")
@proof_gate(max_holes = 1)
fn hw_bounded(int x) -> int {
    return x + 1   // E1204 warning (1 hole), passes max_holes = 1
}
```

Supported `@proof_gate` options:
- `strict`: Shorthand for `max_holes = 0, counterexample = true`.
- `max_holes = N` (alias `holes = N`): Maximum allowed counted proof holes (`E1204`) before failing with `E1205`.
- `counterexample = true | false` (alias `ce`): Enables `E1202` Octagon counterexample synthesis.
- `pin = "<predicate>"` (alias `backstop = "<predicate>"`): Repeatable; requires `<predicate>` (whitespace-normalized) to remain present in the function's `requires` or `ensures` clauses, otherwise fails with `E1205`.

### `@assume("reason")`

Marks an explicit unverified assumption on a function. Always emits an `E1204` counted-hole warning and increments the function's hole count against `@proof_gate(max_holes = N)`.

---

## 3. Canonical Proof Ledger (`sn-proof-ledger-v1`) & `SN_PROOF_LEDGER_BASELINE`

`ProofLedger::from_certs(&db.certificates)` renders a sorted, tamper-evident text ledger:

```text
sn-proof-ledger-v1
__mod_0::safe_inc	exit	1	discharged	result >= 2	5d72692f67ed901d54caeba6403b7e35d8a7d9c4b6dff6467f1061a0c2e43aae
```

Each line's 64-character hex digest is `SHA-256("sn-proof-entry-v1|fn=<fn>|site=<site>|ord=<ord>|verdict=<verdict>|formula=<formula>")`.

### Build-Time Demotion Gate

```bash
SN_PROOF_LEDGER_BASELINE=./project.sn.ledger snc src/main.sn -o build/app
```

When `SN_PROOF_LEDGER_BASELINE` is non-empty:
- `driver.rs` disables the warm `.deps` incremental fast-path so the ledger check always executes even when `.sn` timestamps are unchanged.
- Any line with a mismatched SHA-256 digest or bad header fails immediately with `E1203`.
- Any obligation that was `discharged` in the baseline and is now degraded, refuted, or missing fails with `E1203`.

---

## 4. Diagnostics Reference

| Code | Severity | Meaning | Remedy |
| :--- | :---: | :--- | :--- |
| **`E1202`** | Error | Contract violation with captured concrete integer counterexample | Fix the function body or strengthen `requires(...)` so the reported counterexample satisfies `ensures(...)` |
| **`E1203`** | Error | Proof invalidated (demotion) or tampered baseline ledger | Restore the discharged proof obligation or re-mint `SN_PROOF_LEDGER_BASELINE` after auditing the change |
| **`E1204`** | Warning | Unproven guard degraded to a counted proof hole (`DEGRADED` contract atom or `@assume`) | Strengthen preconditions or assertions so the static solver discharges the guard |
| **`E1205`** | Error | Proof-gate failure: hole count exceeds `max_holes` budget, or a `pin = "..."` backstop check was dropped | Eliminate proof holes to fit within `max_holes`, or restore the dropped pinned backstop check |

---

## 5. Verification & Benchmarks

### Test Coverage
- **Unit test (`compiler/src/proof_ledger.rs`)**: `proof_ledger_render_parse_tamper_and_demotion` (1/1 pass) + `ecodes` registry checks (3/3 pass).
- **Integration suite (`compiler/tests/proof_ledger.rs`, 5/5 pass)**:
  - `proof_ledger_e1202_counterexample_straight_line_and_branching`: verifies concrete counterexamples `(x = 0, result = 0)` on straight-line off-by-one and `(x = 0, result = -1)` on an `else`-branch violation, plus 0-error T1 Octagon discharge on `clean_discharged` (`int y = x + 1; return y`).
  - `proof_ledger_e1204_and_e1205_hole_budgets_and_assume`: verifies `E1204` counted-hole warnings on `@assume` and degraded `ensures`, clean pass for `max_holes = 1`, and `E1205` errors for `max_holes = 0`.
  - `proof_ledger_e1205_pinned_backstop_checks`: verifies intact backstops pass cleanly and dropping `requires(x >= 1)` triggers `E1205`.
  - `proof_ledger_e1203_demotion_in_memory`: verifies weakening `requires(x >= 1)` to `requires(x >= 0)` demotes `safe_inc` and triggers `E1203`.
  - `proof_ledger_end_to_end_env_baseline_compile_and_run`: compiles and executes a real native binary with `SN_PROOF_LEDGER_BASELINE` (`safe_inc(42) == 43`), then tampers with the baseline ledger on an unchanged rebuild and confirms `snc` bypasses `.deps` cache and rejects with `E1203`.

### Compile-Time & Runtime Overhead Benchmark
Measured on 40 contracted functions (`snc --release --emit-llvm`, `SNC_CACHE=0`, 15 iterations):

| Configuration | Median (`--emit-llvm`) | Min / Max | LLVM IR Size |
| :--- | :---: | :---: | :---: |
| Plain 40 contracted functions | 21.24 ms | 18.69 / 29.72 ms | 31,604 bytes |
| 40 `@proof_gate(strict)` + 80 pins + 40-entry `SN_PROOF_LEDGER_BASELINE` | 21.59 ms | 17.34 / 24.07 ms | 31,604 bytes |

- **Compile-time overhead**: `+0.35 ms` total (`8.8 µs/fn`).
- **Runtime overhead**: **0 bytes / 0 cycles** — emitted LLVM IR is **byte-for-byte identical** (`31,604` bytes).
