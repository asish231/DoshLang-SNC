---
name: snlang-contracts
description: Load when writing, reviewing, or debugging SNlang (.sn) contract clauses — `requires`/`ensures`, `verified fn` — when a build or run shows `W-CONTRACT`, `E0701`, or `[E-0702]` diagnostics, or when deciding how to make SNlang code provably safe. Teaches the checker-driven loop: write the clause, run `snc`, read the verdict, fix the code or strengthen the contract — never weaken it.
---

# SNlang Contracts — the checker-driven loop

SNlang's contract engine (`snc` 0.3.x) discharges what it can prove at compile time and turns the
rest into typed runtime assertions. Your job is to drive the checker, not to trust it blindly and
not to fight it.

**The one rule: when the checker rejects or degrades a contract, fix the code or strengthen the
contract. Never weaken or delete a clause to silence a diagnostic.** A deleted `requires` is a
silent bug you moved into production; a deleted `ensures` is a lie you told the caller.

## The loop

1. **Write the contract** as `requires(...)` / `ensures(...)` clause heads on a top-level,
   non-generic `fn`. Run `snc file.sn -o app`.
2. **Read the verdict.** Every contract atom gets exactly one:
   - **Discharged** — silent. The DBM zone solver proved it; zero runtime cost.
   - **`W-CONTRACT` warning** (plain `fn`) — not provable (or refuted). The atom becomes a typed
     runtime assertion at every call site (`requires`) or every return (`ensures`), failing fast
     with `[E-0702]`. The warning names the atom, its tier, and where the assertion sits.
   - **`E0701` hard error** (`verified fn`) — the same atom that would degrade in a plain `fn`.
     `verified fn` is all-or-nothing: every atom must discharge or the build stops.
3. **Fix the code or strengthen the contract**, then re-run. Stop when the diagnostics you care
   about are gone — discharged atoms are silent, so "no output" is success.

Diagnostics render as `file:line:col: error|warning: <message> [CODE]`. The trailing bracket code is
canonical — `snc llm-dump file.sn` prints this file's diagnostics with the stable code meanings
inline (see `snc llm-dump` below).

## Working syntax (verified against `snc` 0.3.1)

```sn
fn get(list<int> xs, int i) -> int requires(0 <= i and i < xs.length()) {
    return xs[i]
}

fn my_clamp(int x) -> int
    requires(0 <= x and x <= 100)
    ensures(0 <= result and result <= 100) {
    return x
}
```

- Clause heads attach to the signature: `fn name(params) -> T requires(...) ensures(...) { body }`.
  Multiple clauses are allowed and conjoin.
- `result` names the return value and is allowed **in `ensures` only**.
- `param.length()` works on list parameters (an opaque length symbol to the solver).
- Comparison chains (`0 <= i < xs.length()`) desugar to conjunctions inside clauses, but **write
  `and` explicitly** — it is unambiguous for both you and the reader (verified-usage guidance).
- **Where clauses are refused today** (explicit errors, never silent): blueprint methods, generic
  functions, nested functions, abstract functions. Put the contract on a top-level plain `fn`.
- `contract` the **keyword** is the unrelated interface/trait system (spec §15). The numeric layer
  is exactly the two clause heads.

## What the engine can prove — write atoms in the decidable shape

The solver is a difference-bound-matrix zone engine (spec §29, `compiler/src/dbm.rs`):

- Interval bounds: `0 <= x`, `x <= 100`, `i < xs.length()`.
- Differences: `x - y <= c` shapes (e.g. `i < xs.length()` is `i - len <= -1`).
- Literal-scaled arithmetic: `+ -`, `*` and `/` and `%` **by literals**, with `m > 0` known.
- The remainder-range axiom: `x % m` with known positive `m` injects `-(m-1) <= r <= m-1`.
  (Honest, C-truncating semantics — the engine will *not* prove `0 <= x % m`; that would be
  unsound against the runtime's `%`.)
- Constant-folded atoms discharge in every tier.

## What it cannot prove — expect a tier label, don't fight it

- **Tier N (never dischargeable):** variable × variable products (`x * y`), quotient bindings by a
  variable (`x / y`). These are `E0701` inside `verified fn`, `W-CONTRACT` + runtime assertion
  elsewhere. Restructure the atom (bound the inputs separately) or accept the priced assertion.
- **Non-convex atoms:** `!=` and `or` are outside the zone domain — they degrade.
- Same-sign sums, `|coeff| != 1` bindings, 3+-variable atoms: outside the DBM domain → degrade.
- Loop-carried values: no loop invariant yet → degrade.

A degraded assertion is **fail-fast**: on violation the runtime prints
`runtime error: <atom text> ... [E-0702]` and exits 1. A **REFUTED** atom (the solver proved the
*negation* from the caller's facts) always fails at runtime — fix the call site or the contract is
wrong. Never ship code with a refuted atom: the test *will* die there.

## `verified fn` — when you want proof, not assertions

```sn
verified fn quot(int x, int y) -> int requires(x / y >= 0) {
    return x / y
}
```

`verified fn` refuses every atom that would degrade. Use it for code that must carry compile-time
guarantees (indexing, bounds, range clamps). Use plain `fn` + `W-CONTRACT` when a runtime check is
acceptable — the assertion costs ~1 ns/call against ~0.74 ns for the discharged twin
(`bench/RESULTS_CONTRACT.md`), and it is priced per atom, never silently dropped.

## Anti-patterns

- Deleting or widening a clause to make a warning disappear (`requires(0 <= x)` → `requires(x >= -1000)`).
  Widening is weakening: if the body needs `0 <= x`, the caller must still prove it.
- Weakening `verified fn` to plain `fn` to convert an `E0701` into a warning, without deciding that
  a runtime assertion is genuinely acceptable there.
- Leaving a REFUTED atom in place because "it compiles" — it is a guaranteed runtime crash.
- Writing `or` / `!=` atoms and expecting discharge — split them into what the zone engine can read.
- Putting clauses on blueprint methods or generic fns "to be safe" — they are refused; the safety
  you wanted belongs in the body or a top-level helper.
- Trusting chains like `0 <= i < n` to mean what they say outside a clause — outside clauses the
  parser is left-associative. Inside clauses they desugar correctly, but `and` is the robust form.

## `snc llm-dump` — the machine-readable primer

`snc llm-dump [file.sn]` emits the agent context primer: the stable diagnostic-code registry
(meanings + remedies, `stable_since`), and — when given a file — that file's errors and warnings
annotated with the registry entry for each code. `--json` emits the same payload as JSON; exit code
is 1 when the checked file has errors. Use it to interpret codes without reading the compiler.

## Where the truth lives

- `SNLANG_SPEC.md` §29 — the authoritative contract model (tiers, DBM, degradation, E0701/W-CONTRACT).
- `docs/VERIFIED_USAGE_NOTES.md` §8 — ground truth from compiling real programs.
- `examples/contract_*.sn` — runnable, pinned by the golden suite (`contract_discharge`,
  `contract_degrade`, `contract_e0701_fail`, `contract_ensures_degrade_fail`, ...).
- `bench/RESULTS_CONTRACT.md` — the measured price of discharge vs degrade.
- `docs/SYSTEMS_GUIDE.md` "Compiler Diagnostic Code Reference" — code table (beware: it lists a
  few doc-only codes the compiler does not emit).

To install this skill for your agent CLI, copy or symlink `skills/snlang-contracts/` into
`.vibe/skills/` or `.agents/skills/` (project) or `~/.agents/skills/` (global).
