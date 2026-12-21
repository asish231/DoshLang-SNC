# Handoff: Rattle vs SNlang — decision, analysis, and next actions

**Written:** 2026-12-19 · **Session context:** user asked about Anthropic's Rattle, how it compares to SNlang (`snc`/doshlang), and what to take from it. This file is the complete handoff so a different agent can continue without re-reading the conversation.

---

## 1. The decision (settled — do not re-litigate)

**Do not copy Rattle. Do not write a new theory. Upgrade the existing compiler using the theory already in this repo, and change exactly one thing in that theory.**

The one thing to take from Rattle: a **small machine-checked proof kernel** that checks a certificate emitted by the solver, upgrading WARRANT's `proven` rung from "the DBM solver said so" to "a certificate was checked." Do **not** import dependent types, AnTT, cubical type theory, Mathlib, a verified O3 backend, an x86-only model, or Bazel.

---

## 2. Background: what Rattle is

- Released by Anthropic on GitHub (`anthropics/rattle`) 2026-12-17, Apache 2.0.
- **Research preview, unmaintained, no contributions, no security audit, known holes, explicitly not for production.**
- Rust-like, dependently-typed language. Three artifacts:
  - Rattle compiler + stdlib.
  - **AnTT** — a cubical dependent type theory + proof assistant (contracts and proofs written here).
  - **Formal x86 / Linux model** — boots Linux, runs GCC/Python/nginx/Doom.
- Goals: end-to-end verification down to executable bytes; 10x faster debug builds than Rust; <100 ms edit-to-binary; self-hosted verified O3 backend claimed competitive with LLVM O3.
- Demos: verified zlib (~1.5x faster than libdeflate), verified ray tracer, verified compiler, 230k+ Mathlib theorems translated.
- Ships **two Agent Skills** (`skills/rattle`, `skills/antt`) prescribing a checker-driven loop: write signature with hole → run checker after every edit → read goals/facts literally → close one goal at a time → no induction tactic, list recursive calls as facts → finish on exit 0. Explicitly forbids cheating (weakening contracts, `axioms`, `unproved`, `proved = False`).
- Its own open questions include: FFI (C calls are axioms), contract legibility for non-AnTT readers, liveness/constant-time, single target (x86-64 Linux, no glibc), no package registry, no LSP.

---

## 3. What SNlang already has (verified by reading source, not docs alone)

### Working compiler — `snc 0.3.1`
- Rust compiler, LLVM IR + clang. Targets macOS/Linux/Windows x64+arm64, wasm/wasm32/wasm64/wasi.
- Real features: thread-local bump arenas (~3 ns alloc, O(1) rewind), Morton/Hilbert collections, `lcell` semilattices + `wave` blocks, `spawn`/`nursery`/`chan`, DBM contract layer, `requires`/`ensures`, `verified fn` (`E0701`), `--freestanding`, `mmio<T>`, `irq fn`, null safety, error tuples, blueprints, generics.
- Tooling: `snc pkg` + lockfile, LSP, translator, VSCode extension, build cache (content-fingerprinted, FNV-1a-64), 325+ examples, golden suite, prebuilt binaries.
- CLI subcommands actually present: `Translate`, `Fmt`, `Pkg`, `Test`, `Lsp`, `Debug`. **No** `llm-dump`, `attempt`, `harden`, `debt`, `gate`, `replay`, `tape`.
- Source layout: `compiler/src/{check.rs (~550KB), ir.rs (~352KB), runtime.c (~376KB), dbm.rs, llvm.rs, driver.rs, parser.rs, cache.rs, lsp.rs, wasm_emit.rs, pkg.rs, ...}`.
- Working tree at time of writing has uncommitted bug fixes from a 2026-12-19 pass (see `docs/VERIFIED_USAGE_NOTES.md`): `super.m()` return parsing, contract key collisions, constructor model, dynamic `defer`, cache fingerprint of linked `.o` files. `compiler/tests/fixes.rs` added.

### DBM — the core of the contract engine
- Difference Bound Matrix: constraints `x - y ≤ c`; vertex 0 is the constant zero; `d[i][j]` is the tightest bound on `x_i - x_j`.
- Closure = Floyd–Warshall all-pairs (`O(V^3)`); emptiness = negative diagonal; `∩` exact, `∪` over-approximates (zones are convex).
- Why it fits contracts: after closure, discharging an atom is one edge lookup (~2 ns); memoized closure ~4 ns vs ~21,200 ns naive; degraded runtime assertion ~0.96 ns/call (`bench/RESULTS_CONTRACT.md`).
- Limits: only coefficient-±1 differences. `x+y≤5`, multiplication, parity, `or`, loop-carried values are outside the domain → Tier N atoms → `W-CONTRACT` runtime assertion in plain `fn`, hard `E0701` in `verified fn`.
- `SNLANG_SPEC.md` §29 (line ~1394) is the authoritative write-up; `compiler/src/dbm.rs` is the implementation.

### Reviewed theory — `approch/innovation_lab/`
- `FINAL_BRIEF.md`: 44 subagents, 61 refinement loops, 20 scored verdicts, 46 applied fixes. Thesis: **"SNlang is the language where wrong code cannot hide"** — compiler as adversary-and-teacher for a probabilistic author.
- Ten pillars: P1 Repair Protocol, P2 Deterministic Time, P3 WARRANT (graded verification), P4 TOLL, Wells, FFI Belt, LEDGER, wave, BEDROCK, BENCH.
- Key designs:
  - **WARRANT** (`proposals/23_warrant_v3.md`): obligations grade `raw → watched → evidenced → proven`, keyed by **content** (`SHA-256(normalized formula + signature digests)`, never body digest) so proof capital survives LLM rewrites. Transitive closure rule: a summary fact is absorbable only if `proven` OR its watched exit check is **pinned** (`E1205` if dropped). One budget for proof debt + trust holes.
  - **P2 Deterministic Time** (`proposals/22_p2_v3.md`): `unpure` tape + snapshot/rewind/replay; `observe`/`at`/`ask why`/`ask when`; grades PRISTINE/JOURNALED/OPAQUE; `CERTIFIED` only in sealed builds.
  - **P1 / ATTEMPT**: typed patches, counterfactual forks, semantic-delta verdicts, attempt trees.
  - **FFI Belt**: earned `extern "c"` belts + per-call-site provenance manifest.
  - **BEDROCK**: unified content-addressed store, per-kind merge joins, one CI gate.
  - **BENCH**: gates A–K, kill criteria, Gate K = "if the beachhead absorbs the agent value, stop."
- **Critical gap:** almost none of this is implemented. `FnBorrowSummary` struct exists in `check.rs:93` but is spec-only. The beachhead has not shipped.

### SNOS — `project/`
- Browser WASM microkernel OS in pure SNlang; master RFC says "documentation-only phase" but `.sn` files and compiled wasm exist under `os/`, `desktop/`, `apps/`, `boot/`.
- README/DESIGN are largely aspirational; treat as roadmap, not current state.

---

## 4. Why the comparison came out this way

- **Rattle wins on depth of guarantee** (real proofs, small trusted base) and on an agent workflow artifact (the two skills).
- **SNlang wins on breadth and shipping**: targets, systems surface (arenas, pools, links, MMIO, IRQ, freestanding), determinism by construction (waves + semilattices), differentiated collections (Morton/Hilbert, delta sets, zfix, tapes), tooling (LSP, pkg, cache), LLVM backend maturity.
- **Agentic coding**: Rattle is not "more type-safe" — it's a different guarantee. Type safety constrains program *shape*; Rattle's contracts constrain program *behavior*. The bugs found in `doshvibe` this morning (cursor visibility, UTF-8 alignment, SIGWINCH, defer semantics, constructor forwarding, cache fingerprints) were **not** type errors — exactly the behavioral gap Rattle targets. But for dosh specifically, Rattle's proof story stops at the FFI boundary (`native/term.c`, signals, TUI), which its own open questions admit is an axiom hole.
- **The real problem is not Rattle — it's the spec/implementation gap.**

---

## 5. Agreed plan (next agent: execute this)

### Phase 0 — keep
No rewrite, no self-hosting detour, no theory rework. Preserve `snc` core.

### Phase 1 — implement your own beachhead (per FINAL_BRIEF §4)
1. Stable E-codes + `snc llm-dump` (compiler-emitted LLM context primer).
2. FFI Belt per-call-site manifest (change-detection, cargo-vet shape).
3. P3 **watched** spine: compiler-emitted runtime checks + content-keyed counterexample corpus (`sn.proof.toml`).
4. In parallel: P2 tape substrate, TOLL Stage −1 watchdog, LEDGER CHECK.
- These are cheap, need no Strata/FnBorrowSummary, and deliver the agentic value.

### Phase 2 — the one theory upgrade (borrow from Rattle)
- Add a **checkable certificate format** for obligations the solver discharges, plus a tiny kernel in `snc` that verifies it.
- Keep `proven` content-keyed (SHA-256 of normalized formula + signature digests), keep pinned assumption edges, keep `E1205`.
- Converts "compiler claims proven" → "certificate checked" without dependent types.
- Fix the status matrix: "Contract-Driven Verification — Stable" contradicts §29's "sound but not complete."

### Phase 3 — only after Gate K passes
- `FnBorrowSummary` + lane coloring (the keystone item five pillars sit behind), then P2 queries, wave, LEDGER SLAB, TOLL certification.

### Explicitly rejected (do not revisit without new evidence)
- Dependent types / cubical type theory / AnTT / Mathlib translation.
- Self-hosted verified O3 backend (you already have LLVM across 4 platforms + wasm).
- x86-only formal model, Bazel monorepo, research-preview posture.

---

## 6. Suggested first concrete task

Pick **one** of these and finish it before starting another:

1. **Agent skill for SNlang contracts** — `skills/snlang-contracts/SKILL.md` teaching: write `requires`/`ensures` → run `snc` → read `W-CONTRACT`/`E0701` → fix code or strengthen contract, never weaken. Source material: `docs/VERIFIED_USAGE_NOTES.md` §8 and `SNLANG_SPEC.md` §29. Cheapest, highest-leverage.
2. **`docs/THREAT_MODEL.md`** — trusted base (Rust compiler, LLVM/clang, 376 KB `runtime.c`, DBM engine), assumptions, known holes (wave alias hole at spec §1350, contract degradation, frontend trust, FFI). Cheap, high value.
3. **`snc llm-dump`** — first piece of the beachhead. Needs stable E-code registry first.

Before any of them, run the baseline: `cargo test --manifest-path compiler/Cargo.toml` and the example sweep (218 compile / 107 fail per `VERIFIED_USAGE_NOTES.md`).

---

## 7. Hard truth to carry forward

This repo has **more theory than implementation**. `WORKFLOW_APPROCH.md` asks for 200 loops and 60 subagents; specs self-score 99/100. But `snc` cannot yet run `snc llm-dump`. The highest-value move is to **stop producing theory and ship the beachhead**, then let real usage decide which of the remaining eight pillars deserves building. That is what Rattle did: one small, sharp release instead of a 200-loop campaign.

---

## 8. File map for quick orientation

| Path | Role |
|---|---|
| `README.md` | Public feature overview, status matrix (needs honest relabel) |
| `SNLANG_SPEC.md` | Authoritative spec; §29 contracts, §27 waves, §30 tape, §31–32 bare metal |
| `docs/VERIFIED_USAGE_NOTES.md` | Ground truth from compiling/running probes; bug-fix record |
| `compiler/src/check.rs` | Type checker, contract engine, `FnBorrowSummary` |
| `compiler/src/dbm.rs` | DBM zone layer (read the header comments first) |
| `compiler/src/ir.rs`, `llvm.rs`, `driver.rs` | Backend |
| `approch/innovation_lab/FINAL_BRIEF.md` | **Start here** for the theory |
| `approch/innovation_lab/proposals/23_warrant_v3.md` | The pillar to upgrade with a proof kernel |
| `approch/innovation_lab/proposals/22_p2_v3.md` | Deterministic time pillar |
| `approch/SN_STRATA_ARCHITECTURE.md` | Memory/layout architecture (v3, 99/100 self-scored) |
| `bench/RESULTS_*.md` | Real measurements; citations must be honest about the `.sn` twin caveat |
| `project/` | SNOS roadmap; docs-first, partly implemented |
| `SELF_HOSTING_GAP_ANALYSIS.md` | Self-hosting checklist (later, not now) |
