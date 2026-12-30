//! Stable diagnostic-code registry — P1's `ecodes.rs` (the Repair Protocol's
//! intake stage), per the binding allocation ruling
//! `approch/innovation_lab/rulings/E_CODE_ALLOCATION.md`.
//!
//! Contract of this module:
//!   * every code the compiler/runtimes emit TODAY is listed here with a
//!     stable meaning and a remedy, stamped `stable_since = "0.3.1"`;
//!   * a code's meaning NEVER changes across compiler versions — a reworded
//!     diagnostic keeps its code, and a meaning change requires a registry
//!     version bump (`REGISTRY_VERSION`);
//!   * bands the ruling has ALLOCATED but this compiler does not emit yet
//!     are listed with status `Allocated` so agents cannot hallucinate
//!     meanings for them;
//!   * the catalog is exported by `snc llm-dump` (P1's primer) so agents see
//!     the same table the compiler was built from.
//!
//! Extraction rule: the canonical code of a diagnostic is the trailing
//! bracketed marker (`[E0701]`, `[W-CONTRACT]`, `[E-0702]`) — present on every
//! coded emission, even where the message prefix omits the code. Dotted
//! subcodes (`[E0803.1]` at runtime) normalize onto their parent entry.
//! Diagnostic severity is which vector the Diagnostic landed in
//! (`Diagnostics::errors` vs `warnings`), not the code.

use crate::diag::Diagnostics;
use crate::span::SourceFile;

/// Bumped whenever a code changes meaning or a band is re-allocated
/// (the ruling's registry-version rule).
pub const REGISTRY_VERSION: &str = "1";

/// The release that first froze the emitted codes' meanings.
pub const STABLE_SINCE: &str = "0.3.1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeKind {
    /// A compile-time error (gates the build).
    Error,
    /// A compile-time warning (never gates the build).
    Warning,
    /// Fired by the emitted program's runtime (fail-fast, `exit(1)`), not by
    /// the compiler itself.
    Runtime,
}

impl CodeKind {
    fn as_str(self) -> &'static str {
        match self {
            CodeKind::Error => "error",
            CodeKind::Warning => "warning",
            CodeKind::Runtime => "runtime",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeStatus {
    /// Emitted by this compiler (check.rs) or its runtimes (runtime.c).
    Emitted,
    /// Reserved by the allocation ruling; NOT emitted by this compiler.
    Allocated,
}

#[derive(Clone, Copy, Debug)]
pub struct ECode {
    /// Canonical code string as it appears in the bracket marker, e.g. "E0701".
    pub code: &'static str,
    pub kind: CodeKind,
    /// The owning band, per the allocation ruling (e.g. "E08xx — Strata
    /// memory/concurrency") or the named-code domain for non-banded codes.
    pub band: &'static str,
    pub status: CodeStatus,
    /// First stable release; "" for Allocated entries.
    pub stable_since: &'static str,
    /// One-line meaning.
    pub summary: &'static str,
    /// What to do about it.
    pub remedy: &'static str,
}

const fn emitted(
    code: &'static str,
    kind: CodeKind,
    band: &'static str,
    summary: &'static str,
    remedy: &'static str,
) -> ECode {
    ECode {
        code,
        kind,
        band,
        status: CodeStatus::Emitted,
        stable_since: STABLE_SINCE,
        summary,
        remedy,
    }
}

#[allow(dead_code)]
const fn allocated(code: &'static str, band: &'static str, summary: &'static str) -> ECode {
    ECode {
        code,
        kind: CodeKind::Error,
        band,
        status: CodeStatus::Allocated,
        stable_since: "",
        summary,
        remedy: "Reserved by the E-code allocation ruling; this compiler does not emit it yet.",
    }
}

/// The registry: emitted codes first, then the ruling's allocated bands.
pub fn registry() -> &'static [ECode] {
    REGISTRY
}

static REGISTRY: &[ECode] = &[
    // ---- emitted by check.rs (compile-time) ------------------------------
    emitted(
        "E0701",
        CodeKind::Error,
        "E07xx — verified fn + proof obligations",
        "A contract atom inside a `verified fn` that the solver can never discharge (Tier N: a variable-by-variable product or a quotient by a variable). `verified fn` is all-or-nothing, so the build stops.",
        "Restructure the atom into the decidable shape (bound the inputs separately), or move the function to a plain `fn` and accept the typed runtime assertion — never weaken the clause to silence the error.",
    ),
    emitted(
        "E-0702",
        CodeKind::Runtime,
        "E07xx — verified fn + proof obligations",
        "A contract atom that degraded to a typed runtime assertion failed at run time: the process prints `runtime error: ...` and exits 1 (fail-fast, by design). A REFUTED atom (the solver proved the negation) always fails here.",
        "Fix the call site or inputs so the atom holds; if the contract itself is wrong, correct it — do not delete the clause. A refuted atom is a guaranteed crash: fix it before shipping.",
    ),
    // P2 (CERT-KERNEL, v2_01_cert_kernel.md): E1206 taken from the free
    // E12xx WARRANT band (a new code in an EXISTING band — no new band,
    // no registry version bump, rulings/E_CODE_ALLOCATION.md rule 3).
    // The kernel-check failure event: a certificate exists and failed
    // the closure-free re-check. Flipped Allocated→Emitted here (the
    // registry self-test pattern extends per ecodes.rs's own tests).
    emitted(
        "E1206",
        CodeKind::Error,
        "E12xx — proof ledger (WARRANT)",
        "A discharge/refutation certificate was rejected by the proof kernel's re-check: a tampered weight or OID, an edge outside the tree's re-derived assumption set, a broken telescoping path or negative cycle, an incomplete witness/refutation cover, a missing witness, or a count mismatch on the unbacked side.",
        "The certificate does not match what the source actually entails — re-run the build (the store is regenerated per build); if it persists, the solver or the store was corrupted or hand-edited: trust the kernel, fix the toolchain or restore the source, never the certificate.",
    ),
    emitted(
        "E0712",
        CodeKind::Error,
        "E07xx — verified fn + proof obligations",
        "Proof obligation regressed or dropped under --ratchet (WARRANT): an obligation previously discharged in the baseline proof store (sn.proof.toml) is now missing, degraded, or refuted.",
        "Restore the proof obligation or re-establish the baseline proof store after reviewing the contract change.",
    ),
    emitted(
        "E0801",
        CodeKind::Error,
        "E08xx — Strata memory/concurrency",
        "A self-relative `link<T, u16>` was copied by value (assignment, match binding, call argument, push); the copied displacement would decode against the wrong address.",
        "Use the link API (`relocate_range` and friends) instead of copying; pass links by reference or relocate them explicitly.",
    ),
    emitted(
        "E0802",
        CodeKind::Error,
        "E08xx — Strata memory/concurrency",
        "SCC accumulator lane discipline: more than five simultaneously-live pinned accumulators (L2..L6 budget exhausted), or one growable pre-colored onto two different pinned lanes by conflicting `inout` calls.",
        "Make the accumulator pool-backed (std.pool) or fix the conflicting `inout` pre-coloring so one growable lives on exactly one pinned lane.",
    ),
    emitted(
        "E0803",
        CodeKind::Error,
        "E08xx — Strata memory/concurrency",
        "Pool-handle discipline (dotted subcodes: .1 capture of a thread-local pool handle into spawn; .2 capture during an unfrozen window; .3 mutating a frozen or synchronized pool, or aliasing a pool into a local).",
        "Respect the freeze/capture rules: open `unfrozen` windows only where the pool is not shared, do not capture pool handles across threads, and do not alias pools into locals.",
    ),
    emitted(
        "E0812",
        CodeKind::Error,
        "E08xx — Strata memory/concurrency",
        "Wave purity violation: an impure operation (IO, wall-clock read, channel receive, spawn/await, lock, nested wave, early exit, defer, asm, or a call that reaches any of these) inside `wave { }`.",
        "Move the impure operation outside the wave body; waves must stay pure so the join is deterministic.",
    ),
    emitted(
        "E-R1",
        CodeKind::Error,
        "Wave seam discipline (named code)",
        "Seam-cell discipline: `read_W`/`contrib`/`read_J` used outside a wave, `read_J` before the join, one seam cell shared by two waves, or a non-seam cell passed to a wave op. Also fail-fast at runtime for the runtime-side checks.",
        "Use wave ops only on module-scope `ptr` seam cells declared with an `lcell_new` initializer, inside the wave (read_W/contrib) or after the join (read_J).",
    ),
    emitted(
        "E-SFC",
        CodeKind::Error,
        "Space-filling-curve layout (named code)",
        "Space-filling-curve layout invariant violated: Morton list dims not equal powers of two, non-int Hilbert map keys, or constructor dims that differ from the declared type. Also fail-fast at runtime for the runtime-side checks.",
        "Fix the dimensions (square 2^k x 2^k), the key type, or the constructor so it matches the declared type exactly.",
    ),
    emitted(
        "E-TAPE",
        CodeKind::Error,
        "Tape chronicle discipline (named code)",
        "Tape discipline: module-scope tape (slice-1 tapes are function-local), wrong `tape_new` arity, non-literal record kind, tier-mixed delta endpoints, wrong payload type or arity, or `tape_replay` arity. Also fail-fast at runtime for the runtime-side checks.",
        "Match the tape API exactly: `tape_new(\"name\")`, literal kind (0 opaque / 1 delta / 2 checkpoint), same-tier carrier pairs, one tape one ledger.",
    ),
    emitted(
        "E-TAPE-WAVE",
        CodeKind::Error,
        "Tape chronicle discipline (named code)",
        "A tape operation (record/replay/read) crossed into a `wave { }` body — one tape, one ledger: the wave must not touch the chronicle.",
        "Move tape operations outside the wave body.",
    ),
    emitted(
        "E-ESCAPE",
        CodeKind::Error,
        "Affine escape analysis (named code)",
        "Affine escape: a pointer or reference would outlive its declaring region (e.g. returning a pointer into a region that rewinds on return, or storing a reference into a shorter-lived region).",
        "Return a copy instead of a reference, or restructure so the value's region outlives the use.",
    ),
    emitted(
        "E-GC-IN-LANE",
        CodeKind::Error,
        "Memory-tier isolation (named code)",
        "GC-managed memory and lane-backed memory may not reference each other (a lane-backed collection or tape stored into a GC `list`/object, or vice versa).",
        "Keep the tiers isolated: store lane-backed values in lanes, GC values in GC holders; copy across the boundary instead of referencing.",
    ),
    emitted(
        "E-NO-GC-IN-FREESTANDING",
        CodeKind::Error,
        "Freestanding mode (named code)",
        "`new T()` (dynamic GC heap allocation) is forbidden under `--freestanding`.",
        "Use stack allocation, `region { }` elastic arenas, pinned lanes, or `std.pool` instead.",
    ),
    emitted(
        "E-LRET",
        CodeKind::Error,
        "Lattice monotonicity (named code)",
        "An exact retraction was attempted on a Tier-L (idempotent) join-semilattice cell — lattices are grow-only.",
        "Do not retract; choose a carrier kind that supports the operation you need.",
    ),
    emitted(
        "E-ZADM",
        CodeKind::Error,
        "Fixpoint admission (named code)",
        "`zfix` admission refused the recursion: it counts through recursion (infinite height) or negates through recursion (non-monotone body; the Knaster-Tarski fixpoint would not exist).",
        "Restructure the fixpoint body to be monotone in the lattice, or bound the recursion.",
    ),
    emitted(
        "W-CONTRACT",
        CodeKind::Warning,
        "E07xx — verified fn + proof obligations",
        "A contract atom in a plain `fn` was not discharged (or was REFUTED) and degraded to a typed runtime assertion at every call site (requires) / every return (ensures). Never gates the build; priced per atom, never silently dropped.",
        "Strengthen the caller's facts or restructure the atom into the decidable shape. A REFUTED atom always fails at runtime — fix the call site before shipping.",
    ),
    emitted(
        "W-SFC-T5B",
        CodeKind::Warning,
        "Space-filling-curve layout (named code)",
        "Lexicographic (row-major) nested iteration over SFC storage — the program is legal but wastes the curve layout's cache locality.",
        "Traverse in curve order instead of row-major order.",
    ),
    // ---- runtime-only codes (runtime.c; printed `runtime error: ... [CODE]`) --
    emitted(
        "E-LKIND",
        CodeKind::Runtime,
        "Lattice carrier kinds (named code)",
        "Carrier-kind confusion on an lcell/zfix operation at runtime (the typed classification the compile-time checker cannot see).",
        "Use matching carrier kinds on both sides of the lattice operation.",
    ),
    emitted(
        "E-SFC-ORDER",
        CodeKind::Runtime,
        "Space-filling-curve layout (named code)",
        "Out-of-order insertion into a Hilbert map at runtime — inserts must follow Hilbert order.",
        "Insert keys in Hilbert curve order.",
    ),
    emitted(
        "E-SFC-PATH",
        CodeKind::Runtime,
        "Space-filling-curve layout (named code)",
        "An SFC path operation was refused at runtime (invalid curve path/transit).",
        "Fix the path so it stays on the curve.",
    ),
    emitted(
        "E-SFC-DUP",
        CodeKind::Runtime,
        "Space-filling-curve layout (named code)",
        "Duplicate key refused at runtime by the SFC collection.",
        "Insert each key once; update in place instead of re-inserting.",
    ),
    emitted(
        "E-SFC-KEYX",
        CodeKind::Runtime,
        "Space-filling-curve layout (named code)",
        "Key rejected at runtime by the SFC collection (type/range outside the declared layout).",
        "Fix the key to match the declared layout.",
    ),
    emitted(
        "E1001",
        CodeKind::Error,
        "E10xx — budgets & cost (TOLL)",
        "TOLL closure-breaker inside a @budget/@noalloc function: unproven loop trip bound, heap allocation in a zero-alloc region, unpriced extern FFI call, banned blocking op, unpriced recursion, or unknown indirect dispatch.",
        "Add a linear/octagon requires(...) bound for loop trips, remove heap allocations or blocking/FFI calls from @noalloc/@budget regions, or eliminate unbounded recursion.",
    ),
    emitted(
        "E1002",
        CodeKind::Error,
        "E10xx — budgets & cost (TOLL)",
        "TOLL static budget overdraft: worst-case static operation count or heap allocation count exceeds the declared @budget(ops = ..., alloc = ...) limit.",
        "Optimize the function body, tighten loop-trip requires(...) bounds, or raise the declared @budget limit.",
    ),
    emitted(
        "E1003",
        CodeKind::Error,
        "E10xx — budgets & cost (TOLL)",
        "TOLL no-variant-fits: none of the candidate implementation variants satisfy the declared static op and allocation budget.",
        "Add a lower-cost/zero-alloc variant or relax the @budget constraint at the dispatch site.",
    ),
    emitted(
        "E0901",
        CodeKind::Error,
        "E09xx — origins & security (WARRANT)",
        "WARRANT origin flow violation: untrusted/tainted data (user, net, file, env) reaches an integrity sink (exec or @sink) without passing through a @sanitize/@endorse boundary.",
        "Validate and pass the untrusted value through a @sanitize function before sending it to the sink.",
    ),
    emitted(
        "E0902",
        CodeKind::Error,
        "E09xx — origins & security (WARRANT)",
        "WARRANT exfiltration violation: a secret/confidential value flows to an external sink (print, http_*, tcp_write, file_write, exec, or @sink) without passing through @declassify.",
        "Redact, hash, or explicitly pass the value through a @declassify function before outputting or transmitting it.",
    ),
    emitted(
        "E0903",
        CodeKind::Error,
        "E09xx — origins & security (WARRANT)",
        "WARRANT grant violation: a function (directly or transitively through callees) invokes a privileged capability (net, fs, exec, env, ffi) not permitted by its @grant(...) or @sandbox policy.",
        "Remove the privileged call or add the required capability to the function's @grant(...) annotation.",
    ),
    emitted(
        "E0904",
        CodeKind::Warning,
        "E09xx — origins & security (WARRANT)",
        "WARRANT implicit-flow advisory: control flow conditioned on a secret value influences a public variable assignment or external sink.",
        "Use constant-time/secret-preserving selection or explicitly @declassify the branch predicate.",
    ),
    emitted(
        "E1101",
        CodeKind::Error,
        "E11xx — gates (FFI Belt)",
        "FFI Belt ungated call site: calling a @belt-protected extern function without declaring @ffi_gate(\"symbol\") on the caller.",
        "Add @ffi_gate(\"<symbol>\") to the calling function or route the call through a dedicated gated FFI wrapper.",
    ),
    emitted(
        "E1102",
        CodeKind::Error,
        "E11xx — gates (FFI Belt)",
        "FFI Belt stale manifest entry: an entry in the FFI belt manifest no longer exists or its pinned SHA-256 C-ABI digest drifted from the live extern declaration.",
        "Re-mint the FFI belt manifest after auditing the ABI change.",
    ),
    emitted(
        "E1103",
        CodeKind::Error,
        "E11xx — gates (FFI Belt)",
        "FFI Belt/ABI invalid: non-C-ABI type on a belted extern declaration, malformed or mismatched @belt(\"sha256:...\") digest, invalid belt version, or missing manifest entry.",
        "Use C-ABI-safe primitive/ptr/struct types and re-earn or re-mint the @belt SHA-256 digest and manifest.",
    ),
    emitted(
        "E1202",
        CodeKind::Error,
        "E12xx — proof ledger (WARRANT)",
        "Contract violation with captured concrete integer counterexample synthesized by the T1 Octagon domain and independently verified against all preconditions and the falsified obligation.",
        "Fix the function body or strengthen the requires clause so the counterexample input satisfies the postcondition.",
    ),
    emitted(
        "E1203",
        CodeKind::Error,
        "E12xx — proof ledger (WARRANT)",
        "Proof invalidated (demotion): an obligation previously discharged in the baseline proof ledger (SN_PROOF_LEDGER_BASELINE) is now degraded, refuted, or missing, or the ledger file was tampered with.",
        "Restore the discharged proof obligation or re-mint the baseline proof ledger after auditing the contract change.",
    ),
    emitted(
        "E1204",
        CodeKind::Warning,
        "E12xx — proof ledger (WARRANT)",
        "Unproven guard degraded to a counted proof hole (either a runtime-fallback contract obligation or an explicit @assume(...) escape).",
        "Strengthen preconditions or add assertions so the static solver discharges the guard and eliminates the proof hole.",
    ),
    emitted(
        "E1205",
        CodeKind::Error,
        "E12xx — proof ledger (WARRANT)",
        "Proof-gate failure: counted proof holes exceed @proof_gate(max_holes = N) budget, or a pinned backstop check (@proof_gate(pin = \"...\")) was dropped.",
        "Discharge the unproven guards to fit within the max_holes budget, or restore the dropped pinned backstop check.",
    ),
    emitted(
        "E1601",
        CodeKind::Error,
        "E16xx — data ledger (LEDGER v2)",
        "Definition changed without epoch bump: a record's structural SHA-256 fingerprint mutated while its @epoch version remained unchanged.",
        "Bump the @epoch(version = N+1) on a new record version and provide a total @migrate(from = ..., to = ...) function.",
    ),
    emitted(
        "E1602",
        CodeKind::Error,
        "E16xx — data ledger (LEDGER v2)",
        "Non-total migration: a @migrate(from = ..., to = ...) function fails static totality (missing return path, optional return, partial/aborting call, unbounded loop, or unsafe division).",
        "Make the migration a pure, terminating, total function that unconditionally returns the target record on every control-flow path.",
    ),
    emitted(
        "E1613",
        CodeKind::Error,
        "E16xx — data ledger (LEDGER v2)",
        "Orphan epoch: a declared schema epoch v < v_head has no directed path of total forward migrations reaching the family's head epoch (or a @migrate references an unknown record).",
        "Add a total @migrate function connecting the orphan epoch forward toward the head epoch.",
    ),
    emitted(
        "E1615",
        CodeKind::Error,
        "E16xx — data ledger (LEDGER v2)",
        "Boundary refusal: a @schema_boundary or data-ledger check detected a structural SHA-256 fingerprint mismatch, reporting both fingerprints and a field-level structural diff.",
        "Align the record schema with the boundary contract or update the boundary pin and migrate persisted data.",
    ),
    emitted(
        "E1501",
        CodeKind::Error,
        "E15xx — chronicle/history (P2)",
        "Ghost escape: a @ghost parameter or ghost-tainted value escaped into runtime control flow, runtime field storage, a non-ghost call argument, or a non-ghost return value.",
        "Keep @ghost values strictly inside @ghost helpers or specification clauses; never branch on or return them in runtime code.",
    ),
    emitted(
        "E1502",
        CodeKind::Error,
        "E15xx — chronicle/history (P2)",
        "Tick discipline violation: logical chronicle tick advanced inside a @tick_frozen/@pure function, inside an unbounded loop, or exceeding @tick_budget(max_ticks = N).",
        "Remove tick-advancing operations from frozen/pure code or bound ticks within @tick_budget(max_ticks = N).",
    ),
    emitted(
        "E1503",
        CodeKind::Error,
        "E15xx — chronicle/history (P2)",
        "Observe cost violation: interprocedural chronicle observation cost exceeds @observe_budget(max_cost = B) or occurs inside an unbounded loop.",
        "Reduce chronicle replay/query calls, hoist observations out of loops, or raise @observe_budget(max_cost = B).",
    ),
    emitted(
        "E1504",
        CodeKind::Error,
        "E15xx — chronicle/history (P2)",
        "OPAQUE extern refusal (with fixit): a @sealed or graded chronicle function invoked an unannotated OPAQUE extern.",
        "Annotate the extern with '-> tape_delta(G)' / '@pure', or mark the calling function '@unpure'.",
    ),
    emitted(
        "E1505",
        CodeKind::Error,
        "E15xx — chronicle/history (P2)",
        "Undeclared unpure in sealed build/function: unpure I/O or an @unpure callee was invoked inside a @sealed function (or SN_SEALED_BUILD=1) without declaring @unpure.",
        "Annotate the function with '@unpure' or isolate I/O behind an explicit unpure boundary.",
    ),
    emitted(
        "E1506",
        CodeKind::Error,
        "E15xx — chronicle/history (P2)",
        "Grade downgrade: a function declared at purity/replayability grade G transitively invoked a callee of strictly weaker grade G' > G in Pure ⊑ DeltaG ⊑ DeltaL ⊑ Unpure ⊑ Opaque.",
        "Remove the weaker-grade call or weaken the caller's @grade(...) annotation explicitly.",
    ),
    emitted(
        "E1301",
        CodeKind::Error,
        "E13xx — attempt/patch (SN-RP)",
        "Patch-match failure: @patch(target = \"...\") references a missing target function (with exact Levenshtein did-you-mean suggestion) or has a parameter arity mismatch.",
        "Fix the @patch target name (using the suggested candidate) and match the target function's parameter arity.",
    ),
    emitted(
        "E1302",
        CodeKind::Error,
        "E13xx — attempt/patch (SN-RP)",
        "Overlay invalid: @overlay declaration has a missing base, self-overlay, duplicate name, same-base priority conflict, or circular overlay dependency.",
        "Resolve the duplicate name, assign distinct priorities on the same base, and break any circular overlay chain.",
    ),
    emitted(
        "E1303",
        CodeKind::Error,
        "E13xx — attempt/patch (SN-RP)",
        "Fork rejected (kill-3 demotion): speculative @attempt/@fork reached >= 3 failures or >= 3 cumulative attempts on the same fork ID.",
        "Demote or abandon the failing fork and synthesize a fresh repair strategy under a new fork ID.",
    ),
    emitted(
        "E9001",
        CodeKind::Runtime,
        "E90xx — wells & traps",
        "Well trap fired at runtime via well_trap(well_id, reason): prints diagnostic to stderr and terminates immediately with exit code 73.",
        "Inspect the well_id and trap reason; restore the violated isolation invariant before re-running.",
    ),
    emitted(
        "E9002",
        CodeKind::Error,
        "E90xx — wells & traps",
        "Stale or tampered wells.lock: a @well(...) boundary drifted from SN_WELLS_LOCK, was added/removed without re-minting, or had a tampered digest.",
        "Audit the well boundary change and re-mint wells.lock.",
    ),
    emitted(
        "E0301",
        CodeKind::Error,
        "E03xx — name resolution, scope & declarations",
        "Unknown identifier, variable, function, type, blueprint, enum, contract, or module.",
        "Declare or import the referenced symbol, or fix the spelling of its name.",
    ),
    emitted(
        "E0302",
        CodeKind::Error,
        "E03xx — name resolution, scope & declarations",
        "Duplicate declaration or redefinition of a function, field, variable, enum, variant, extern, or module path.",
        "Remove or rename the colliding declaration so each symbol is uniquely defined in its scope.",
    ),
    emitted(
        "E0303",
        CodeKind::Error,
        "E03xx — name resolution, scope & declarations",
        "Invalid `self` usage, visibility/privacy violation, variance violation, or disallowed declaration modifier.",
        "Respect method receiver, visibility, variance, and extern/contract placement rules.",
    ),
    emitted(
        "E0401",
        CodeKind::Error,
        "E04xx — type checking, inference & conversions",
        "Type mismatch in assignment, initialization, return path, condition, literal element, or conversion.",
        "Align the expression type with the expected target, return, or condition type, or convert explicitly.",
    ),
    emitted(
        "E0402",
        CodeKind::Error,
        "E04xx — type checking, inference & conversions",
        "Invalid operator operand type, invalid index/key type, or non-hashable map key type.",
        "Use operands and index/key types supported by the operator or collection.",
    ),
    emitted(
        "E0403",
        CodeKind::Error,
        "E04xx — type checking, inference & conversions",
        "Generic type-argument count mismatch or unsatisfied trait/contract bound or method signature.",
        "Supply the exact required number of type arguments and implement every required contract method with matching types.",
    ),
    emitted(
        "E0501",
        CodeKind::Error,
        "E05xx — calls, arity, members & control flow",
        "Function, method, or constructor call arity mismatch or attempt to call a non-callable value.",
        "Pass the expected number of arguments to a callable target.",
    ),
    emitted(
        "E0502",
        CodeKind::Error,
        "E05xx — calls, arity, members & control flow",
        "Unknown field, method, or enum variant on the receiver type.",
        "Check the receiver's blueprint/enum definition and use an existing field, method, or variant name.",
    ),
    emitted(
        "E0503",
        CodeKind::Error,
        "E05xx — calls, arity, members & control flow",
        "Invalid assignment target, mutation of a `const` binding, invalid loop control flow, or invalid pattern/match arm.",
        "Assign only to mutable variables/fields/indices, keep `stop`/`skip` inside loops, and make match arms valid and exhaustive.",
    ),
    emitted(
        "E0601",
        CodeKind::Error,
        "E06xx — ownership, borrowing, captures & concurrency",
        "Ownership violation: use of a moved value/ref (`own<T>` or channel transfer) or use of a freed pointer.",
        "Re-assign or clone before moving, and never dereference a pointer after freeing it.",
    ),
    emitted(
        "E0602",
        CodeKind::Error,
        "E06xx — ownership, borrowing, captures & concurrency",
        "Borrow-checker conflict, container invalidation after borrow, or pointer/reference escaping its declaring scope.",
        "End conflicting borrows before mutating or shrinking the container, and avoid storing addresses of shorter-lived locals.",
    ),
    emitted(
        "E0603",
        CodeKind::Error,
        "E06xx — ownership, borrowing, captures & concurrency",
        "Mutation of an immutable closure capture or unsynchronized reference/blueprint passed into `spawn` (data-race hazard).",
        "Treat captured outer variables as immutable snapshots, and synchronize or lock shared state before crossing a `spawn` boundary.",
    ),
    emitted(
        "E0750",
        CodeKind::Error,
        "E07xx — verified fn + proof obligations",
        "Merge gate failed (green-tests-required): zero tests found, one or more tests failed, or `SN_TEST_RECEIPT` is missing, tampered, or stale against the live source.",
        "Run `snc test --merge-gate` (and re-mint the test receipt if using `SN_TEST_RECEIPT`) until all tests pass.",
    ),
    emitted(
        "E0001",
        CodeKind::Error,
        "E00xx — SN-RP lexical & source intake",
        "Unexpected or invalid character encountered during lexing (gap card: H-LEX-CHAR).",
        "Remove or replace the invalid source character.",
    ),
    emitted(
        "E0002",
        CodeKind::Error,
        "E00xx — SN-RP lexical & source intake",
        "Unterminated string literal or malformed string/Unicode escape sequence (gap card: H-LEX-STR).",
        "Close the string literal or repair the escape sequence (e.g. valid \\u{XXXX} hex digits).",
    ),
    emitted(
        "E0003",
        CodeKind::Error,
        "E00xx — SN-RP lexical & source intake",
        "Invalid numeric or hexadecimal literal during lexing (gap card: H-LEX-NUM).",
        "Provide valid digits for the integer or hexadecimal literal.",
    ),
    emitted(
        "E0101",
        CodeKind::Error,
        "E01xx — SN-RP syntactic parse & attribute intake",
        "Unexpected token or missing delimiter/keyword during parsing (gap card: H-PARSE-TOKEN).",
        "Insert or correct the expected token, delimiter, or keyword at the reported location.",
    ),
    emitted(
        "E0102",
        CodeKind::Error,
        "E01xx — SN-RP syntactic parse & attribute intake",
        "Unknown or malformed `@attribute`, attribute key, or attribute value (gap card: H-PARSE-ATTR).",
        "Use a valid SNlang attribute name, supported key, and expected literal type.",
    ),
    emitted(
        "E0103",
        CodeKind::Error,
        "E01xx — SN-RP syntactic parse & attribute intake",
        "Malformed declaration, reserved keyword in identifier position, or non-literal array dimension (gap card: H-PARSE-DECL).",
        "Choose a non-reserved identifier or supply a constant integer array dimension.",
    ),
    emitted(
        "E0201",
        CodeKind::Error,
        "E02xx — SN-RP module seam & gap cards",
        "Source file could not be read from disk during intake (gap card: S-MOD-READ).",
        "Verify that the source file exists and has read permissions.",
    ),
    emitted(
        "E0202",
        CodeKind::Error,
        "E02xx — SN-RP module seam & gap cards",
        "Unresolved `use` module import during intake (gap card: S-MOD-MISSING).",
        "Create the referenced module file or register the dependency in `sn.toml`.",
    ),
    emitted(
        "E0203",
        CodeKind::Error,
        "E02xx — SN-RP module seam & gap cards",
        "Unhealed blocking `@gap(id = \"S...\"|\"H...\", ...)` seam/gap card or invalid gap card ID (gap card: S-GAP-UNHEALED).",
        "Resolve the underlying seam/healing gap and remove `@gap(...)`, or use a valid `S*`/`H*` gap ID.",
    ),



    ECode {
        code: "E1701",
        band: "Derive & Synthesis",
        kind: CodeKind::Error,
        status: CodeStatus::Emitted,
        stable_since: "0.3.1",
        summary: "Unknown or malformed @derive(...) trait.",
        remedy: "Use supported traits: @derive(Eq, Debug, Json).",
    },
    ECode {
        code: "E1702",
        band: "Derive & Synthesis",
        kind: CodeKind::Error,
        status: CodeStatus::Emitted,
        stable_since: "0.3.1",
        summary: "Unsupported field type in @derive(...) synthesis (e.g. raw ptr in @derive(Json)).",
        remedy: "Use JSON-serializable field types (int, float, bool, str, json, or nested derived types) or implement to_json() manually.",
    },
    ECode {
        code: "E1703",
        band: "Derive & Synthesis",
        kind: CodeKind::Error,
        status: CodeStatus::Emitted,
        stable_since: "0.3.1",
        summary: "Invalid @derive(...) target or derived symbol collision.",
        remedy: "Apply @derive(...) to blueprint, resource, record, packed record, or enum declarations without conflicting method signatures.",
    },
];

/// Look up the registry entry for a diagnostic message.
///
/// The canonical marker is the trailing `[CODE]`; a leading `CODE:` prefix is
/// the fallback. Dotted subcodes (`[E0803.1]`) normalize onto the parent.
pub fn find_in_message(message: &str) -> Option<&'static ECode> {
    // Trailing bracket: the last `[...]` group in the message.
    if let Some(open) = message.rfind('[') {
        if let Some(close) = message[open..].find(']') {
            let code = &message[open + 1..open + close];
            if let Some(found) = find_code(code) {
                return Some(found);
            }
            // Dotted subcode: [E0803.1] -> E0803.
            if let Some(dot) = code.rfind('.') {
                if let Some(found) = find_code(&code[..dot]) {
                    return Some(found);
                }
            }
        }
    }
    // Prefix fallback: "E0701: ..." (no bracket).
    let trimmed = message.trim_start();
    if let Some(colon) = trimmed.find(|c| c == ':' || c == ' ') {
        let head = &trimmed[..colon];
        if head.chars().next().is_some_and(|c| c == 'E' || c == 'W') {
            if let Some(found) = find_code(head) {
                return Some(found);
            }
        }
    }
    None
}

fn find_code(code: &str) -> Option<&'static ECode> {
    REGISTRY.iter().find(|e| e.code == code)
}

/// One diagnostic, located and annotated.
pub struct Annotated<'a> {
    pub severity: &'static str,
    pub file: &'a str,
    pub line: u32,
    pub col: u32,
    pub message: &'a str,
    pub code: Option<&'static ECode>,
}

fn annotate<'a>(severity: &'static str, d: &'a crate::diag::Diagnostic, files: &'a [SourceFile]) -> Annotated<'a> {
    let file = files
        .iter()
        .find(|f| f.id == d.span.file)
        .or_else(|| files.first());
    let (line, col) = file
        .map(|f| f.loc(d.span.start as usize))
        .unwrap_or((0, 0));
    Annotated {
        severity,
        file: file.map(|f| f.path.as_str()).unwrap_or("<unknown>"),
        line,
        col,
        message: &d.message,
        code: find_in_message(&d.message),
    }
}

/// All diagnostics of a check report, annotated (errors first, then warnings).
pub fn annotate_all(report: &CheckDump) -> Vec<Annotated<'_>> {
    let mut out = Vec::new();
    for d in &report.diag.errors {
        out.push(annotate("error", d, &report.files));
    }
    for d in &report.diag.warnings {
        out.push(annotate("warning", d, &report.files));
    }
    out
}

/// The result of a check-only pass (no lowering, no codegen) — the payload
/// `snc llm-dump` renders.
pub struct CheckDump {
    pub files: Vec<SourceFile>,
    pub diag: Diagnostics,
    /// Z0.1/GOALBOARD: every contract atom's verdict (all three arms,
    /// including the silent Discharged one), for the `## Contract goals`
    /// section and the exit-code gate.
    pub goals: Vec<crate::check::GoalRecord>,
}

impl CheckDump {
    pub fn errors(&self) -> usize {
        self.diag.errors.len()
    }
    pub fn warnings(&self) -> usize {
        self.diag.warnings.len()
    }
    pub fn passed(&self) -> bool {
        self.diag.is_empty()
    }
    /// True when any goal was REFUTED — the engine proved the negation, so
    /// the runtime assertion is a guaranteed abort (Z0.1: this never
    /// blesses a build as PASSED again).
    pub fn refuted(&self) -> bool {
        self.goals.iter().any(|g| g.verdict == "REFUTED")
    }
    /// (total, discharged, degraded, refuted) — the header's board counts.
    pub fn board_summary(&self) -> (usize, usize, usize, usize) {
        (
            self.goals.len(),
            self.goals.iter().filter(|g| g.verdict == "DISCHARGED").count(),
            self.goals.iter().filter(|g| g.verdict == "DEGRADED").count(),
            self.goals.iter().filter(|g| g.verdict == "REFUTED").count(),
        )
    }
}

// ---------------------------------------------------------------------------
// Markdown + JSON renderers
// ---------------------------------------------------------------------------

fn code_line(e: &ECode) -> String {
    format!(
        "- code `{}` — {} — {} — stable since {}",
        e.code,
        e.kind.as_str(),
        e.band,
        if e.stable_since.is_empty() { "(not yet stable; allocated)" } else { e.stable_since }
    )
}

/// The catalog alone (`snc llm-dump` with no file).
pub fn render_catalog_markdown(version: &str) -> String {
    let mut out = String::new();
    out.push_str("# snc llm-dump — SNlang stable diagnostic-code catalog\n\n");
    out.push_str(&format!(
        "snc version: {version} · registry version: {REGISTRY_VERSION} · stability contract: a code's meaning never changes across compiler versions; meaning changes require a registry version bump.\n\n"
    ));
    out.push_str("## Emitted by this compiler\n\n");
    for e in REGISTRY.iter().filter(|e| e.status == CodeStatus::Emitted) {
        out.push_str(&format!(
            "### `{}` — {} — stable since {}\n\n- band: {}\n- meaning: {}\n- remedy: {}\n\n",
            e.code,
            e.kind.as_str(),
            e.stable_since,
            e.band,
            e.summary,
            e.remedy
        ));
    }
    out.push_str("## Allocated — reserved, NOT emitted by this compiler\n\n");
    out.push_str("Do not attach meanings to these codes in this version; they are planned bands from the E-code allocation ruling.\n\n");
    out.push_str("| code | band | planned meaning |\n|---|---|---|\n");
    for e in REGISTRY.iter().filter(|e| e.status == CodeStatus::Allocated) {
        out.push_str(&format!("| `{}` | {} | {} |\n", e.code, e.band, e.summary));
    }
    out.push_str("\nDiagnostic shape: `file:line:col: error|warning: <message> [CODE]` — the trailing bracket marker is canonical. Runtime failures print `runtime error: <message> [CODE]` and exit 1. Uncoded diagnostics have no `[...]` marker; the E03xx-E06xx re-coding band is allocated for them.\n");
    out
}

/// Case-insensitive lookup of a single diagnostic code in the registry.
pub fn lookup_code(code: &str) -> Option<&'static ECode> {
    let q = code.trim();
    REGISTRY.iter().find(|e| e.code.eq_ignore_ascii_case(q))
}

/// Render a single diagnostic code entry as Markdown (`snc llm-dump --code <CODE>`).
pub fn render_single_code_markdown(version: &str, e: &ECode) -> String {
    let mut out = String::new();
    out.push_str(&format!("# snc llm-dump — `{}`

", e.code));
    out.push_str(&format!(
        "snc version: {version} · registry version: {REGISTRY_VERSION}

"
    ));
    out.push_str(&code_line(e));
    out.push_str(&format!(
        "
- status: {}
- meaning: {}
- remedy: {}
",
        if e.status == CodeStatus::Emitted { "emitted" } else { "allocated" },
        e.summary,
        e.remedy
    ));
    out
}

/// Render a single diagnostic code entry as JSON (`snc llm-dump --code <CODE> --json`).
pub fn render_single_code_json(version: &str, e: &ECode) -> serde_json::Value {
    serde_json::json!({
        "snc_version": version,
        "registry_version": REGISTRY_VERSION,
        "code": ejson(e),
    })
}

/// One file's diagnostics, annotated, plus the catalog.
pub fn render_dump_markdown(version: &str, file: &str, report: &CheckDump) -> String {
    render_dump_markdown_opts(version, file, report, true)
}

/// One file's diagnostics, annotated, with optional catalog inclusion (`--no-catalog`).
pub fn render_dump_markdown_opts(
    version: &str,
    file: &str,
    report: &CheckDump,
    include_catalog: bool,
) -> String {
    let mut out = String::new();
    out.push_str("# snc llm-dump — SNlang agent primer\n\n");
    // Z0.1: a file whose contract was REFUTED is never "PASSED" — the
    // engine proved the negation from the program's own facts, so the
    // runtime assertion is a guaranteed abort (exit 2 in run_llm_dump).
    let status = if !report.passed() {
        "FAILED"
    } else if report.refuted() {
        "REFUTED"
    } else {
        "PASSED"
    };
    out.push_str(&format!(
        "snc version: {version} · registry version: {REGISTRY_VERSION} · file: {file} · check: {status} ({} error{}, {} warning{})",
        report.errors(),
        if report.errors() == 1 { "" } else { "s" },
        report.warnings(),
        if report.warnings() == 1 { "" } else { "s" },
    ));
    if !report.goals.is_empty() {
        let (total, d, o, r) = report.board_summary();
        out.push_str(&format!(
            " · goals: {total} atoms — {d} discharged, {o} degraded, {r} refuted"
        ));
    }
    out.push_str("\n\n");
    out.push_str("## Diagnostics\n\n");
    if report.errors() + report.warnings() == 0 {
        out.push_str("None — the file checks clean.\n\n");
    }
    for a in annotate_all(report) {
        out.push_str(&format!(
            "### {} — {}:{}:{}\n\n`{}`\n\n",
            a.severity, a.file, a.line, a.col, a.message
        ));
        match a.code {
            Some(e) => {
                out.push_str(&code_line(e));
                out.push_str(&format!("\n- meaning: {}\n- remedy: {}\n\n", e.summary, e.remedy));
            }
            None => out.push_str("- code: none (uncoded diagnostic; the E03xx-E06xx re-coding band is allocated but not yet emitted)\n\n"),
        }
    }
    // Z0.1/GOALBOARD: the contract goal board — every atom's verdict,
    // including the discharged ones the diagnostics never mention. Names
    // derive from code shape ({fn}::{clause}#{ordinal}); copy them, never
    // guess one. Non-discharged rows carry the facts the engine had.
    if !report.goals.is_empty() {
        let (total, d, o, r) = report.board_summary();
        out.push_str(&format!(
            "## Contract goals — {total} atoms · {d} DISCHARGED · {o} DEGRADED (open) · {r} REFUTED\n\n"
        ));
        out.push_str(
            "A REFUTED atom means the engine proved the negation from the program's own facts: the runtime assertion will always fail — fix the body or the caller, never the clause. A DEGRADED atom is a typed runtime assertion ([E-0702], W-CONTRACT above). `facts the engine had` is what the engine KNEW, not what is true everywhere.\n\n",
        );
        for g in &report.goals {
            let (line, col) = report
                .files
                .get(g.span.file as usize)
                .map(|f| f.loc(g.span.start as usize))
                .unwrap_or((0, 0));
            let path = report
                .files
                .get(g.span.file as usize)
                .map(|f| f.path.as_str())
                .unwrap_or("?");
            out.push_str(&format!(
                "- `{}` '{}' — {} — {} at {} ({}:{}:{})",
                g.name, g.atom_text, g.tier, g.verdict, g.site, path, line, col
            ));
            if g.verified {
                out.push_str(" · verified fn");
            }
            out.push('\n');
            if !g.facts.is_empty() {
                out.push_str(&format!("    {}\n", g.facts));
            }
        }
        out.push('\n');
    }
    if include_catalog {
        out.push_str(&render_catalog_markdown(version));
    }
    out
}

/// The catalog as JSON (`snc llm-dump --json`, no file).
pub fn render_catalog_json(version: &str) -> serde_json::Value {
    let emitted: Vec<serde_json::Value> = REGISTRY
        .iter()
        .filter(|e| e.status == CodeStatus::Emitted)
        .map(ejson)
        .collect();
    let allocated: Vec<serde_json::Value> = REGISTRY
        .iter()
        .filter(|e| e.status == CodeStatus::Allocated)
        .map(ejson)
        .collect();
    serde_json::json!({
        "snc_version": version,
        "registry_version": REGISTRY_VERSION,
        "stability_contract": "a code's meaning never changes across compiler versions; meaning changes require a registry version bump",
        "diagnostic_shape": "file:line:col: error|warning: <message> [CODE]",
        "catalog": { "emitted": emitted, "allocated": allocated }
    })
}

/// One file's annotated diagnostics plus the catalog, as JSON.
pub fn render_dump_json(version: &str, file: &str, report: &CheckDump) -> serde_json::Value {
    render_dump_json_opts(version, file, report, true)
}

/// One file's annotated diagnostics as JSON, with optional catalog inclusion (`--no-catalog`).
pub fn render_dump_json_opts(
    version: &str,
    file: &str,
    report: &CheckDump,
    include_catalog: bool,
) -> serde_json::Value {
    let diagnostics: Vec<serde_json::Value> = annotate_all(report)
        .into_iter()
        .map(|a| {
            serde_json::json!({
                "severity": a.severity,
                "file": a.file,
                "line": a.line,
                "col": a.col,
                "message": a.message,
                "code": a.code.map(ejson),
            })
        })
        .collect();
    // Z0.1/GOALBOARD: the goal board, machine-shaped.
    let goals: Vec<serde_json::Value> = report
        .goals
        .iter()
        .map(|g| {
            let (line, col) = report
                .files
                .get(g.span.file as usize)
                .map(|f| f.loc(g.span.start as usize))
                .unwrap_or((0, 0));
            serde_json::json!({
                "name": g.name,
                "atom": g.atom_text,
                "tier": g.tier,
                "verdict": g.verdict,
                "site": g.site,
                "line": line,
                "col": col,
                "verified": g.verified,
                "facts": g.facts,
            })
        })
        .collect();
    let (total, d, o, r) = report.board_summary();
    serde_json::json!({
        "snc_version": version,
        "registry_version": REGISTRY_VERSION,
        "file": file,
        "check": {
            "passed": report.passed(),
            "errors": report.errors(),
            "warnings": report.warnings(),
            "refuted": report.refuted(),
            "goals": { "total": total, "discharged": d, "degraded": o, "refuted": r },
        },
        "diagnostics": diagnostics,
        "contract_goals": goals,
        "catalog": if include_catalog {
            render_catalog_json(version)["catalog"].clone()
        } else {
            serde_json::Value::Null
        },
    })
}

fn ejson(e: &ECode) -> serde_json::Value {
    serde_json::json!({
        "code": e.code,
        "kind": e.kind.as_str(),
        "band": e.band,
        "status": if e.status == CodeStatus::Emitted { "emitted" } else { "allocated" },
        "stable_since": e.stable_since,
        "meaning": e.summary,
        "remedy": e.remedy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_covers_every_emitted_code_with_meaning_and_remedy() {
        let emitted: Vec<&ECode> = REGISTRY
            .iter()
            .filter(|e| e.status == CodeStatus::Emitted)
            .collect();
        assert!(emitted.len() >= 20, "expected the 2026-12-21 inventory of emitted codes, got {}", emitted.len());
        for e in &emitted {
            assert!(!e.summary.is_empty(), "{} needs a meaning", e.code);
            assert!(!e.remedy.is_empty(), "{} needs a remedy", e.code);
            assert_eq!(e.stable_since, STABLE_SINCE, "{} must be stamped stable_since", e.code);
        }
        // No duplicate codes.
        let n = emitted.len();
        let uniq = emitted.iter().map(|e| e.code).collect::<std::collections::HashSet<_>>();
        assert_eq!(uniq.len(), n, "duplicate codes in the registry");
    }

    #[test]
    fn find_in_message_matches_every_live_code_marker() {
        // Every emitted code must be findable via its canonical bracket form.
        for e in REGISTRY.iter().filter(|e| e.status == CodeStatus::Emitted) {
            let msg = format!("some diagnostic prose here [{}]", e.code);
            let found = find_in_message(&msg)
                .unwrap_or_else(|| panic!("bracket marker for {} not found", e.code));
            assert_eq!(found.code, e.code);
        }
        // Real message shapes.
        assert_eq!(
            find_in_message("E0701: the contract atom 'w * h > 0' in verified fn 'area' is never dischargeable (tier N: nonlinear product) [E0701]").unwrap().code,
            "E0701"
        );
        assert_eq!(
            find_in_message("W-CONTRACT: ensures atom 'result <= 100' of 'double' was not discharged; a typed runtime assertion now sits at every return of 'double'. [W-CONTRACT]").unwrap().code,
            "W-CONTRACT"
        );
        // Dotted subcode normalizes onto the parent.
        assert_eq!(find_in_message("runtime error: pool check failed [E0803.1]").unwrap().code, "E0803");
        // Prefix-only fallback.
        assert_eq!(find_in_message("E0701: prefix only, no bracket").unwrap().code, "E0701");
        // Uncoded diagnostic.
        assert!(find_in_message("unknown method 'foo' for type 'int'").is_none());
    }

    #[test]
    fn allocated_entries_are_never_stable() {
        for e in REGISTRY.iter().filter(|e| e.status == CodeStatus::Allocated) {
            assert!(e.stable_since.is_empty(), "{} is allocated and must not claim stability", e.code);
        }
        assert!(find_code("E1205").is_some(), "the ruling's pinned-backstop code must be listed");
        assert!(find_code("E0810").is_none(), "E0810 is referenced in prose only and must NOT be registered as live");
    }
}
