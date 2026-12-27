use crate::ast::*;
use crate::dbm::{Dbm, ZoneMemo, INF};
use crate::diag::Diagnostics;
use crate::span::Span;
use crate::types::*;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct EnumVariantInfo {
    pub name: String,
    pub fields: Vec<(String, Type)>,
}

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), W2A §1.1 / DIFF-2: RegionArena id
/// (D0 gap #4, first slice). 0 is the function-outer region; ids grow
/// ⊑ₙₑₛₜ-downward with nesting (an inner region always has a strictly
/// larger id than its parent). Numbering restarts per function activation
/// — regions are function-lexical (ρ_s); cross-function facts travel in
/// FnBorrowSummary, not in RgnIds.
pub type RgnId = u32;

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1 (STRATA lane classes):
/// allocation-site lane class of a local. Wave 8 (Impl-I): the pinned
/// class is now reachable two ways — an explicit `lane_alloc` naming a
/// lane in L2..L6 (the user-declared pin, the "declare it 'pinned'
/// (allocate on L2..L6)" discharge of E0802), or the coloring pass's
/// pre-coloring of a lane-free growable local that flows `inout` into
/// an scc_accum param (recorded in CheckDb.lane_assignment, consumed by
/// the ir.rs lowering).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneClass {
    /// L0/L1 frame-local ping-pong scratch.
    ScratchPingPong,
    /// L2..L6 pinned accumulators (scc_accum_params pre-coloring).
    PinnedAccumulator,
    /// L7 caller-sret DPS-out.
    CallerSretOut,
}

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1: allocation-site lane
/// assignment, recorded at declaration of a lane-backed local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneAssignment {
    pub lane: u8,
    pub class: LaneClass,
}

/// SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the mutability class
/// of a global pool (kills G1 §1 A6c — the global-pool freelist race).
/// Before DIFF-4 nothing distinguished a global pool from a local one:
/// `Type::Handle` passed freely through `check_spawn_expr` (which
/// matched only Ref/Mut/Ptr/Blueprint), so a global-pool handle
/// crossed into an unscoped spawn → two threads mutating one freelist
/// → freelist corruption → memory unsafety. Three declared modes,
/// frozen by default:
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalPoolMode {
    /// DEFAULT (no annotation). Read-only from every thread:
    /// insert/set/remove rejected everywhere outside an
    /// `unfrozen (P) { ... }` block (E0803.3). Handles into a frozen
    /// pool are Sendable — zero-copy shared reads: a frozen pool has
    /// no legal write path, so no thread can corrupt or race the
    /// freelist (stable generations).
    Frozen,
    /// `pool<T> thread_local`. Mutations allowed, on the declaring
    /// thread only. Handles carry a home-thread tag; any spawn/chan
    /// capture or cross-thread use = E0803.1.
    ThreadConfined,
    /// `pool<T> synchronized`. Mutex-protected vault: every
    /// insert/set/remove funnels through a runtime call taking the
    /// pool's lock; handles Sendable everywhere. No two threads can
    /// ever interleave insert/remove on one pool — the
    /// data-race-freedom condition for the vault.
    Synchronized,
}

/// DIFF-4 (Impl-O): the lookup result of `pool_mode_of` — a global
/// pool's declared mode, a local pool (single-thread by construction),
/// or not a pool at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PoolModeCheck {
    Global(GlobalPoolMode),
    Local,
    NotAPool,
}

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), W2A §1.3 (v3) / DIFF-1: the
/// interprocedural inout summary. The three v2 fields (STRATA §2.2.3)
/// are carried for spec conformance but are not computed by the checker
/// yet; `scc_accum_params` is computed (by `scc_accum_fixpoint`) — it is
/// the growth axis the shrink-only summary missed (kills G1 A5a).
#[derive(Clone, Debug, Default)]
pub struct FnBorrowSummary {
    /// Params flowing into the return value (spec-carried; uncomputed).
    pub return_roots_from_params: Vec<usize>,
    /// (dst_param, src_param) store edges (spec-carried; uncomputed).
    pub param_store_edges: Vec<(usize, usize)>,
    /// Inout params shrunk by this function (spec-carried; uncomputed —
    /// the local case is already covered by list_epochs/
    /// check_borrow_epoch). W2A §1.3 requires shrinks_params ⊆
    /// scc_accum_params once this field is computed.
    pub shrinks_params: Vec<usize>,
    /// DIFF-1 Rule 1a / W2A §1.3 S6: inout params GROWN
    /// (push/push_ref/insert) by this function or by any deeper re-entry
    /// of this function's recursion SCC while an activation of this
    /// function is suspended at an SCC call edge. Orthogonal to
    /// shrinks_params — the push-only accumulator appears here and
    /// nowhere in shrinks_params; that is exactly the hole G1 A5a drove
    /// through.
    pub scc_accum_params: Vec<usize>,
    /// W2A §1.3 S6 (the v3 summary contract) / DIFF-1 Rule 1b: this
    /// function's pre-coloring assignment onto a pinned lane L2..L6 —
    /// the lowest lane the coloring pass (Impl-I, Wave 8) assigned to
    /// this function's scc_accum_params; None when the function hosts
    /// no colored accumulator or the L2..L6 budget was exhausted
    /// (Rule 1d → E0802c at the recorded call sites). The authoritative
    /// per-(function, param) coloring lives in the fixpoint's
    /// union-find/lane maps; this field is the summary-level projection.
    pub pinned_lane_req: Option<u8>,
}

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1 Rule 1a steps 2/3: one
/// inout-argument edge — the caller passes its own inout param
/// `caller_param` into `callee`'s param `callee_param` (indices in the
/// callee sig's inout_params space). Consumed by `scc_accum_fixpoint`.
#[derive(Clone, Debug)]
pub struct InoutEdge {
    pub caller: String,
    pub caller_param: Option<usize>,
    pub callee: String,
    pub callee_param: usize,
}

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1 Rule 1b: a deferred
/// allocation-site check — a local was passed `inout` into `callee`'s
/// param `callee_param`. If the fixpoint marks that param ∈
/// scc_accum_params(callee), the coloring pass (Impl-I, Wave 8) assigns
/// the accumulator a pinned lane L2..L6 (W2A §1.7 K1) and the site is
/// resolved: a lane-free local (heap-backed growable — the default) is
/// PRE-COLORED onto that lane (no error — the discharge that makes
/// E0802 conditional); an explicit `lane_alloc` scratch pin still fires
/// E0802; a lane-less accumulator (the L2..L6 budget exhausted) fires
/// E0802c (Rule 1d). `lane` is None for locals with no explicit lane
/// assignment — the pre-coloring target.
#[derive(Clone, Debug)]
pub struct SccAccumSite {
    pub callee: String,
    pub callee_param: usize,
    /// Wave 8 (Impl-I): the caller's summary key — the function whose
    /// frame holds the pre-colored local (CheckDb.lane_assignment is
    /// keyed by it).
    pub caller: String,
    pub local: String,
    pub lane: Option<LaneAssignment>,
    /// Wave 8 (Impl-I), DIFF-1 Rule 1b: the pinned lane the coloring
    /// pass assigned to this site's accumulator (filled after the
    /// fixpoint); None when the callee param is not an SCC accumulator
    /// or the L2..L6 budget was exhausted (Rule 1d → E0802c).
    pub pinned_lane: Option<u8>,
    pub span: Span,
}

/// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε — the
/// numeric contract layer (A4's Presburger decidable ladder + the
/// final report §7.3's boundary rule, executable). requires/ensures
/// clauses on fn declarations; the `contract` keyword stays the
/// trait/interface system's.
///
/// THE CLASSIFIER (A4 §4: "every atom gets one tier", stamped at
/// extraction into the obligation record — the stamp governs both
/// E0701 and the degrade's typed classification):
/// - Tier L (linear): ℤ-linear terms, mod/div by literals,
///   len()/capacity()-style opaque symbols — dischargeable by the
///   facts table + DBM zones (rungs (i)/(ii)); termination
///   guaranteed.
/// - Tier D (divisibility ledge): atoms with mod by a VARIABLE with a
///   known interval — dischargeable in slice 1 only via the remainder
///   range axiom (r = x % m, m > 0 ⟹ −(m−1) ≤ r ≤ m−1 against the
///   runtime's truncating % — two DBM edges given m's interval; a
///   RANGE FACT, never a divisibility solve). The EPAD/Bel'tyukov–
///   Lipshitz solver tier is a later rung — named, not claimed.
/// - Tier N (nonlinear): variable×variable products (MRDP) and
///   div-by-variable quotient binding (q = x / y needs the product
///   q·y = x — division, not mod, is the undecidability vector) —
///   never dischargeable: E0701 inside a verified fn (all-or-nothing
///   by design), a typed runtime assertion in a plain fn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContractTier {
    Linear,
    Divisibility,
    Nonlinear(NonlinearKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NonlinearKind {
    /// A variable×variable product (off the decidable ladder — MRDP).
    Product,
    /// q = x / y binds the product q·y = x.
    QuotientByVariable,
}

impl ContractTier {
    /// The typed classification the degrade warning and the runtime
    /// assertion carry (A4 §4 rule 2: the obligation carries its
    /// tier, so a fired assertion names WHY it was not discharged).
    pub fn label(&self) -> &'static str {
        match self {
            ContractTier::Linear => "tier L: linear",
            ContractTier::Divisibility => {
                "tier D: divisibility ledge — the remainder-range axiom \
                 is a range fact, never a divisibility solve; the EPAD \
                 solver tier is a later rung"
            }
            ContractTier::Nonlinear(NonlinearKind::Product) => {
                "tier N: nonlinear product — never dischargeable"
            }
            ContractTier::Nonlinear(NonlinearKind::QuotientByVariable) => {
                "tier N: quotient by a variable — never dischargeable"
            }
        }
    }
}

/// One conjunct of one clause, with its stamped tier (A4 §4: the
/// classification is part of the obligation record).
#[derive(Clone, Debug)]
pub struct ContractAtom {
    pub expr: Expr,
    pub span: Span,
    pub tier: ContractTier,
    /// The rendered atom text (diagnostics + runtime messages) —
    /// captured once so the compile-time warning and the runtime
    /// fail-fast name the identical atom.
    pub text: String,
}

/// A function's collected contract: the requires atoms (the caller's
/// obligation, checked at every call site) and the ensures atoms (the
/// function's own obligation, discharged at the fn exit).
#[derive(Clone, Debug, Default)]
pub struct FnContract {
    pub requires: Vec<ContractAtom>,
    pub ensures: Vec<ContractAtom>,
    /// Z0.1/GOALBOARD: the owner fn's `verified` flag — the goal board's
    /// honest-degrade gate semantics price a DEGRADED atom by its owner:
    /// inside `verified fn` it fails the gate, in a plain fn the degrade
    /// is the contract layer's designed behavior.
    pub verified: bool,
}

/// Z0.1/GOALBOARD: one contract atom's verdict, recorded for EVERY atom —
/// including the silent Discharged arm, which the old walks discarded — so
/// `snc llm-dump` can render the goal board, replay the facts the engine
/// had, and gate the exit code on the verdicts (REFUTED exits 2).
#[derive(Clone, Debug)]
pub struct GoalRecord {
    /// Stable name from code shape: `{fn}::{clause}#{1-based ordinal}` in
    /// source order (call-site rows dedupe per `(name, verdict)` — the
    /// first site that produced the verdict is the one recorded).
    pub name: String,
    /// The atom's source text (identical to the warning/runtime message).
    pub atom_text: String,
    /// Tier label (L / M / D / N…).
    pub tier: String,
    /// "DISCHARGED" | "REFUTED" | "DEGRADED".
    pub verdict: &'static str,
    /// Where it was judged: "exit" for ensures, "call in '{caller}'" for
    /// requires.
    pub site: String,
    pub span: Span,
    /// The contract owner's `verified` flag.
    pub verified: bool,
    /// "What the engine had" — the flow-insensitive facts table and the
    /// entry-zone bounds at the verdict site. Rendered with its caveat:
    /// this is what the engine KNEW, not a claim about what is true.
    pub facts: String,
}

/// One atom the engine could not prove (or refuted), with the
/// fail-fast message the lowered assertion prints — consumed by the
/// ir.rs lowering. The expr is over the CALLEE's parameter names at a
/// call site (the IR binds each param to the evaluated argument
/// value), and over the function's own params + `result` at the fn
/// entry/exit.
#[derive(Clone, Debug)]
pub struct ContractCheck {
    pub expr: Expr,
    pub message: String,
}

/// The per-function contract context, computed once at collect and
/// read by every call-site discharge inside the function — THE
/// MEMOIZED FAST PATH (§7.3: the entry zone's closure is paid once
/// per function, not per atom per call site; the repeated queries hit
/// the closed matrix).
#[derive(Clone, Debug)]
pub struct FnContractCtx {
    /// The fn's entry zone: its own requires atoms conjoined, over
    /// the fn's int params + len terms, closed (Floyd–Warshall — the
    /// O(V³) floor paid once). None when the fn has no requires
    /// atoms (the trivially-full zone — nothing to project).
    pub entry_zone: Option<Dbm>,
    /// vertex name → entry-zone index (params, len terms, mod terms).
    pub vertices: HashMap<String, usize>,
    /// The fn's int-typed parameter names (site-term resolution).
    pub int_params: HashSet<String>,
    /// The fn's list-typed parameter names (len vertices / literal
    /// length facts).
    pub list_params: HashSet<String>,
    /// The syntactic local-facts pre-walk: a local's declared value
    /// when the local is never re-assigned in the fn (the "declared
    /// bounds" facts-table row; loop-entry facts are a later rung —
    /// named, not claimed).
    pub facts: HashMap<String, LocalFact>,
    /// Every return expression in the fn (the ensures pass's
    /// per-return-site result bindings); empty for void fns.
    pub returns: Vec<Expr>,
    /// True when control can fall off the end (no return on some
    /// path) — the IR's default exit (result := 0 for non-void fns).
    pub has_fallthrough: bool,
}

/// One local's known fact (the facts table's per-function rows). A
/// fact is recorded only at a declaration whose binding is never
/// re-assigned in the function — flow-insensitive but conservative
/// (an assignment anywhere kills the fact).
#[derive(Clone, Debug)]
pub enum LocalFact {
    /// A literal-foldable constant value.
    Known(i64),
    /// A list literal's exact length (the len() symbol's value).
    Len(usize),
    /// r = a % m with the operand exprs (the remainder range axiom's
    /// subject; the modulus interval gates the axiom).
    Mod(Box<Expr>, Box<Expr>),
    /// A copy of another binding (`int j = i`) — resolved through
    /// the alias at query time.
    Alias(String),
}

pub struct CheckDb {
    pub funcs: HashMap<String, FuncSig>,
    pub module_funcs: HashMap<(u32, String), FuncSig>,
    pub fn_defs: HashMap<String, Vec<(u32, String, String)>>,
    pub module_files: Vec<(u32, Vec<String>)>,
    pub blueprints: HashMap<String, BlueprintInfo>,
    pub blueprint_templates: HashMap<String, BlueprintItem>,
    pub records: HashMap<String, RecordInfo>,
    pub enums: HashMap<String, Vec<String>>,
    pub enum_variants: HashMap<String, Vec<EnumVariantInfo>>,
    pub extensions: HashMap<String, Vec<String>>,
    pub contracts: HashMap<String, ContractInfo>,
    pub expr_ty: HashMap<(u32, u32, u32), Type>,
    pub globals: HashMap<String, Type>,
    pub global_consts: std::collections::HashSet<String>,
    /// SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the declared mode
    /// of every GLOBAL pool (kills G1 §1 A6c — the global-pool freelist
    /// race). Recorded at collect time from the declaration's parsed
    /// annotation: `pool<T>` bare = Frozen, `pool<T> thread_local` =
    /// ThreadConfined, `pool<T> synchronized` = Synchronized. Local
    /// pools are absent (single-thread by construction — they cannot
    /// even be named from another thread once capture is checked).
    pub global_pools: HashMap<String, GlobalPoolMode>,
    pub method_slots: HashMap<String, usize>,
    pub vtable_methods: Vec<String>,
    /// Libraries referenced by `extern` blocks, passed to the linker.
    pub extern_libs: Vec<String>,
    /// A11: functions that declare own<Blueprint-with-drop> bindings —
    /// their synthesized scope-exit releases need the defer machinery.
    pub fns_with_owndrop: std::collections::HashSet<String>,
    /// A3 (PRODUCTION_READY_UPGRADE.md): `const NAME = <int>` declared in
    /// an extern block — foldable C constants (TCSAFLUSH, ICANON, ...).
    pub extern_consts: HashMap<String, i64>,
    /// Per-type-parameter variance for each monomorphic blueprint instance,
    /// keyed by monomorphic name (e.g. "Box_Dog").
    pub mono_variance: HashMap<String, Vec<(String, crate::ast::Variance)>>,
    pub instantiated: HashMap<String, BlueprintItem>,
    pub fn_templates: HashMap<String, FnItem>,
    pub instantiated_funcs: HashMap<String, FnItem>,
    pub resolved_calls: HashMap<(u32, u32, u32), String>,
    /// SWARM RABBIT HOLE — Wave 6 (Impl-E, D0 gap #4 first slice /
    /// DIFF-1): module-wide interprocedural state for the region poset's
    /// scc_accum_params fixpoint (W2A §1.3). Recorded during checking;
    /// `scc_accum_fixpoint` runs once, after all functions are checked.
    /// Per-function borrow summaries keyed by the db.funcs key
    /// ("{blueprint}::{method}" for methods, bare name otherwise).
    pub fn_summaries: HashMap<String, FnBorrowSummary>,
    /// pushes(f, i) seeds (DIFF-1 Rule 1a step 1): inout params this
    /// function grows directly.
    pub fn_growth_seeds: HashMap<String, BTreeSet<usize>>,
    /// The module call graph (Tarjan input): caller key -> callee keys.
    pub call_edges: HashMap<String, BTreeSet<String>>,
    /// Rule 1a steps 2/3 propagation edges.
    pub inout_call_edges: Vec<InoutEdge>,
    /// Rule 1b deferred allocation-site checks (E0802 candidates).
    pub scc_accum_sites: Vec<SccAccumSite>,
    /// SWARM RABBIT HOLE — Wave 8 (Impl-I), DIFF-1 Rule 1b / W2A §1.3:
    /// the pre-coloring feed consumed by the IR (ir.rs) — function
    /// summary key → local/param name → pinned lane L2..L6. Populated
    /// by the coloring pass in `scc_accum_fixpoint` after all functions
    /// are checked: (a) each colored SCC accumulator inout param's
    /// provenance gets its pinned lane (the default scratch 0
    /// overridden), and (b) each caller local passed `inout` into a
    /// colored accumulator is pre-colored onto that lane — the ir.rs
    /// declaration lowering then constructs the growable ON the lane
    /// (runtime sn_list_new_lane → sn_lane_alloc(π_j)).
    pub lane_assignment: HashMap<String, HashMap<String, u8>>,
    /// SWARM RABBIT HOLE — Wave 13 (Impl-R, Cohort Delta): the wave
    /// region's module-wide tables (W2B §3/§4 — Thm WS made
    /// executable). Recorded at collect; consulted by the checker's
    /// E0812/E-R1 arms and the ir.rs wave lowering.
    /// (1) The seam cells: module-scope `ptr NAME = lcell_new(k)`
    /// declarations → carrier k (W2B §4.1: "seam cells = module-scope
    /// cells visible under the mode rules"). Constructed at main entry
    /// like DIFF-4's global pools (ir.rs), so the module initializer
    /// never runs as code.
    pub lcell_globals: HashMap<String, i64>,
    /// (2) Every wave block's claim on a seam cell, program-wide
    /// (cell → (fn_summary_key, wave span)), from the collect-time
    /// syntactic pre-walk — the order-independent table the R1
    /// quiescence rules consult (a merge or capture can be checked
    /// before the other side of its ordering claim is checked).
    pub wave_claims: HashMap<String, Vec<(String, Span)>>,
    /// (3) The checked capture set per wave block (wave span → the
    /// sorted seam-cell names), recorded during checking — the ir.rs
    /// lowering emits one sn_wave_capture per name at wave entry.
    pub wave_captures: HashMap<(u32, u32, u32), Vec<String>>,
    /// (4) The wave-purity fixpoint (fn_summary_key → pure-for-waves):
    /// a function is pure-for-waves iff its body (transitively — the
    /// call-graph fixpoint) touches none of the E0812 ban-list
    /// operations. The gate is interprocedural or it is not a gate:
    /// a wall-clock read one call away would inject the schedule
    /// into 𝒰_W undetected (Lemma WD's premise, E0812's purpose).
    pub wave_pure_fns: HashSet<String>,
    /// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε —
    /// the numeric contract layer's tables. (1) The fn table: every
    /// contracted function's atoms with their stamped tiers (the
    /// clause collection at collect-time; keyed by the bare fn name —
    /// slice 1 admits contracts on top-level non-generic fns only).
    pub fn_contracts: HashMap<String, FnContract>,
    /// (2) The per-fn discharge context — the memoized entry zone
    /// (closed once per function), the local-facts pre-walk, and the
    /// return-expression set the ensures pass binds. THE FAST PATH:
    /// call-site queries read this instead of re-closing.
    pub fn_contract_ctx: HashMap<String, FnContractCtx>,
    /// (3) The degraded requires atoms that lower AT THE CALL SITE
    /// (the atom's params are all bound there), keyed by the call
    /// span — the ir.rs lowering looks the site up exactly like
    /// `resolved_calls`.
    pub contract_site_checks: HashMap<(u32, u32, u32), Vec<ContractCheck>>,
    /// Z0.1/GOALBOARD: every contract atom's verdict (all three arms,
    /// including the silent Discharged one), rendered into the
    /// `snc llm-dump` goal board and priced by the exit code.
    pub goal_report: Vec<GoalRecord>,
    /// (4) The degraded requires atoms that lower AT THE FN ENTRY —
    /// the atom references a parameter the caller defaulted out (the
    /// call site cannot evaluate the default cheaply; the callee's
    /// prologue has every param bound, defaults resolved).
    pub contract_entry_checks: HashMap<String, Vec<ContractCheck>>,
    /// (5) The degraded ensures atoms that lower AT THE FN EXIT —
    /// the typed runtime assertion sits at every return.
    pub contract_exit_checks: HashMap<String, Vec<ContractCheck>>,
    /// (6) The zone-closure memo (the second memoization layer: two
    /// sites with identical fact signatures share one closure).
    pub contract_zone_memo: ZoneMemo,
    /// SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the
    /// tape's E1 table (W2C §38 — typed extern deltas). extern name
    /// → the declared result tier: 1 = G (the ℤ[X] carrier), 2 = L
    /// (the join-semilattice carriers). Recorded at the extern
    /// registration from the `-> tape_delta(G|L)` annotation (the
    /// parser validated the tier letters; the return type resolves
    /// to Type::Ptr for the ABI — the ANNOTATION is this table, the
    /// compile-time signature discipline); consulted by the delta
    /// record's tier classification. Unannotated externs stay out
    /// of the table — P2's default-unpure OPAQUE form (the §4
    /// kinship activates exactly when the annotation exists).
    pub extern_delta_tiers: HashMap<String, i64>,
}

impl CheckDb {
    pub fn is_algebraic_enum(&self, name: &str) -> bool {
        self.enum_variants.get(name).map_or(false, |vars| {
            vars.iter().any(|v| !v.fields.is_empty())
        })
    }

    /* SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the HasSelfLink
       predicate (kills G1 §1 A2 → S4) — does a BY-VALUE copy of a value
       of this type move bytes that encode a self-relative link delta?

       - link<T, u16>: TRUE — the 2-byte value IS the delta; any copy of
         it decodes against the copy's address.
       - record/blueprint/tuple: TRUE iff any field is by-value
         link-bearing — a nested record's bytes move with the outer
         copy, so the predicate recurses into nested RECORD fields;
         container-header fields (list/map/chan/pool/str) do NOT
         propagate: copying the header pointer does not move the
         elements, so their deltas stay put.
       - list<E>: propagates has_self_link(E) — the ELEMENT is what a
         push/pop/copy moves (the spec's "list<HasSelfLink> element
         types propagate it" clause); a whole-list alias copies only
         the header, so container copies of the list itself are the
         conservative-but-sound case the assignment site rejects.
       - everything else: FALSE. */
    pub fn has_self_link(&self, ty: &Type) -> bool {
        match ty {
            Type::Link(_) => true,
            Type::List(e) => self.has_self_link(e),
            Type::Record(n) => self
                .records
                .get(n)
                .map(|r| r.fields.iter().any(|f| self.field_moves_link_bytes(&f.ty)))
                .unwrap_or(false),
            Type::Blueprint(n) => self
                .blueprints
                .get(n)
                .map(|b| b.fields.iter().any(|f| self.field_moves_link_bytes(&f.ty)))
                .unwrap_or(false),
            Type::Tuple(ts) => ts.iter().any(|t| self.has_self_link(t)),
            _ => false,
        }
    }

    /// The record-field form of the predicate: a field's bytes move with
    /// a copy of the containing record iff the field is by-value
    /// link-bearing (a link field, or a nested record/tuple that is).
    /// Container-header fields (list/map/chan/pool/str) are
    /// pointer-semantic — their ELEMENTS do not move with the record.
    fn field_moves_link_bytes(&self, ty: &Type) -> bool {
        match ty {
            Type::Link(_) => true,
            Type::Record(_) | Type::Tuple(_) => self.has_self_link(ty),
            _ => false,
        }
    }

    /// DIFF-5 (Impl-P): the link-field layout of a record — (offset,
    /// name, target-type label) for every link<T, u16> field, in field
    /// order. Consumed by the checker's intrinsic arms and by the ir.rs
    /// lowering (the runtime re-encode/scan calls carry it).
    pub fn link_fields_of(&self, rec: &str) -> Vec<(i64, String, String)> {
        let Some(r) = self.records.get(rec) else {
            return Vec::new();
        };
        r.fields
            .iter()
            .filter(|f| matches!(f.ty, Type::Link(_)))
            .map(|f| {
                let target = match &f.ty {
                    Type::Link(t) => t.to_string(),
                    _ => String::new(),
                };
                (f.offset, f.name.clone(), target)
            })
            .collect()
    }
}

struct Checker<'a> {
    db: &'a mut CheckDb,
    diag: &'a mut Diagnostics,
    scopes: Vec<HashMap<String, (Type, bool)>>, // type, is_const
    moved: HashMap<String, Span>,
    channel_moved: HashSet<String>,
    freed: HashSet<String>,
    /// owner name -> (borrower name, exclusive)
    borrowed: HashMap<String, (String, bool)>,
    /// borrower name -> owner name
    borrow_owner: HashMap<String, String>,
    /// container name -> current shrink epoch
    list_epochs: HashMap<String, u32>,
    /// borrower name -> (container name, epoch at borrow creation)
    borrow_epoch: HashMap<String, (String, u32)>,
    /// locals of the function currently being checked, innermost last
    local_scopes: Vec<Vec<String>>,
    current_fn_ret: Type,
    in_loop: usize,
    current_bp: Option<String>,
    current_bp_hierarchy: Vec<String>,
    in_async: bool,
    in_static: bool,
    // --- SWARM RABBIT HOLE — Wave 6 (Impl-E): the region poset skeleton
    // (W2A §1.1; DIFF-1/DIFF-2; D0 gap #4 first slice). Bookkeeping only
    // — no checking semantics change in this slice. ---
    /// W2A §1.1: the region stack IS the ⊑ₙ order (the lexical nesting,
    /// innermost on top). Index 0 is the function-outer region
    /// (DIFF-2: RgnId 0); `rgn_exit` pops innermost-first — SR1's
    /// innermost-first is exactly this LIFO (verified: it runs in
    /// lockstep with the existing scope pop in push()/pop()).
    region_stack: Vec<RgnId>,
    /// Next fresh region id; ids grow ⊑ₙ-downward with nesting.
    rgn_next: RgnId,
    /// The poset's parent edges (D0 gap #4's node → parent map): recorded
    /// at region entry; read at exit to verify the ⊑ₙ chain (SR1).
    region_parent: HashMap<RgnId, RgnId>,
    /// DIFF-2 RootOrigin.region_instance, checker side: every borrow's
    /// provenance carries its region — parallel to `borrow_epoch`; the
    /// ir.rs side is a later slice.
    region_instance: HashMap<String, RgnId>,
    /// DIFF-1: allocation-site lane of a local — explicit `lane_alloc`
    /// declarations (class by the STRATA lane ranges, see LaneClass);
    /// lane-free growable locals get their lanes from the coloring pass's
    /// pre-coloring (CheckDb.lane_assignment), recorded after the
    /// fixpoint.
    lane_of: HashMap<String, LaneAssignment>,
    /// SWARM RABBIT HOLE — Wave 8 (Impl-L): the GC-heap half of the W2A
    /// §1.4 memory-category classification (D0 gap #6: lane bytes / pool
    /// slots / GC heap). A binding here is GC-managed: its declaration
    /// routed through the malloc'd GC-heap path — `new` → sn_obj_new,
    /// list/map literals → sn_list_new/sn_map_new, all gc_track'd
    /// (runtime.c). `lane_of` is the lane-backed half (explicit
    /// `lane_alloc`: untracked bytes, never gc_track'd). The collectors
    /// ignore each other's space — GC roots are globals+stacks+compiler-
    /// pushed values only, and lane rewinds never consult the GC heap —
    /// so a cross-category reference is a checked error (E-GC-IN-LANE).
    gc_managed: HashSet<String>,
    /// The checked function's summary key; None outside a function body
    /// (module-level statements, extension-method walks) so nothing is
    /// misattributed to a stale caller.
    current_fn_key: Option<String>,
    /// The checked function's contract-table key (see `contract_key`);
    /// None outside a function body. Kept separate from `current_fn_key`
    /// because the summary key does not qualify module functions by file.
    current_contract_key: Option<String>,
    /// This function's own inout params: (name, sig-space index).
    current_inout_params: Vec<(String, usize)>,
    // --- SWARM RABBIT HOLE — Wave 10 (Impl-O): DIFF-4, the global-pool
    // discipline's checker state (kills G1 §1 A6c). The mode table is
    // CheckDb.global_pools (module-wide, recorded at collect); the
    // three fields below are per-walk lexical state, parallel to
    // list_epochs/borrow_epoch. ---
    /// DIFF-4: handle binding -> the pool that minted it (the
    /// provenance side table the tree lacked: the pool method calls
    /// produce handles, so the home pool is recorded at the binding
    /// site — `int h = gp.insert(v)` and its transitive copies
    /// `h2 = h1`). Untracked handles (parameters, fabricated ints)
    /// carry no mode check — the runtime generation check remains
    /// the use-after-free guard.
    handle_home: HashMap<String, String>,
    /// DIFF-4: the lexically open `unfrozen (P)` windows, innermost
    /// last — the mutable-window depth per pool (the capture-site
    /// half of E0803.2: a handle into P is Sendable exactly when P
    /// is not on this stack).
    unfrozen_stack: Vec<String>,
    /// DIFF-4: the lexically open `frozen (...)` blocks' name lists
    /// (the mode-conflict check: an `unfrozen (P)` window refuses to
    /// nest inside a `frozen (P)` block).
    frozen_names_stack: Vec<Vec<String>>,
    // --- SWARM RABBIT HOLE — Wave 13 (Impl-R): the wave region's
    // per-walk lexical state (W2B §3/§4; Thm WS's checked side
    // conditions, E0812/E-R1). The module-wide tables are CheckDb's
    // (lcell_globals/wave_claims/wave_captures/wave_pure_fns). ---
    /// The lexically open wave bodies (0 = fallback code). read_W /
    /// contrib are legal only at depth ≥ 1; the wave body's E0812
    /// walk and the seam-mode rules fire at the block, not per-use.
    wave_depth: u32,
    /// The lexically open spawn-family bodies (spawn { } / go { } /
    /// nursery { }). A wave inside a spawned task would fold J(W)
    /// into module-scope seam cells from a non-joining thread —
    /// concurrent with fallback reads — the torn-read class S2
    /// exists to kill; waves are fallback-tier statements.
    spawn_depth: u32,
    /// The J(W) completion credits: one frame per scope (push/pop
    /// aligned), each holding the seam cells whose capturing wave
    /// block CLOSED inside that scope. A read_J is fold-valued
    /// exactly where a credit is live (an enclosing frame holds it):
    /// credits die with the conditional scope that earned them (an
    /// if-branch wave does not prove the join on the fall-through
    /// path; a loop body's credit dies at the loop exit — zero
    /// iterations possible). This is R1's "after J(W)" arm made
    /// lexical: provable, or refused.
    joined_stack: Vec<Vec<String>>,
    /// SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the
    /// lexically open counted-for loop variables (the T5b shape
    /// detector's enclosing context). A counted for pushes its
    /// variable; a nested counted for whose body indexes a morton
    /// list as get(m, outer, inner) is the PROVABLE lexicographic
    /// pair — W-SFC-T5B fires there (a warning: the program is legal,
    /// the layout is wasted — A2 §3/T5(b)).
    lex_loop_vars: Vec<String>,
    /// SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the
    /// tape's per-function DELTA-ORIGIN table (W2C §38 E1/E2's
    /// classification input): local name → the tier its INITIALIZER
    /// produced (1 = G via the zset_* constructors or a
    /// tape_delta(G) extern; 2 = L via the lcell_* constructors or a
    /// tape_delta(L) extern). The classification is the DECLARED
    /// ORIGIN (the initializer) — a reassignment does not update it
    /// (the runtime's kind guard is the backstop that catches a
    /// re-typed binding), and the tape_record arms consult it only
    /// for Ptr-typed bindings. Module-scope bindings have no
    /// recorded origin (they classify O) — slice-1 tapes and their
    /// carriers are function-local.
    tape_local_tiers: HashMap<String, i64>,
    alias_sets: HashMap<String, HashSet<String>>,
    closure_boundaries: Vec<usize>,
    freestanding: bool,
    cur_file: u32,
    imported_modules: HashMap<String, (u32, String)>,
}

pub fn template_param_names(tp: &[crate::ast::TypeParam]) -> Vec<String> {
    tp.iter().map(|p| p.name.clone()).collect()
}

/// Does `ty` satisfy a generic bound? The bound may name a contract or a
/// blueprint; `T` with no bound is satisfied by anything.
fn satisfies_bound(
    db: &CheckDb,
    ty: &Type,
    bound: &str,
) -> bool {
    match ty {
        Type::Contract(c) => c == bound || db.contracts.contains_key(bound) == false && c == bound,
        Type::Blueprint(b) => {
            if b == bound {
                return true;
            }
            if let Some(bp) = db.blueprints.get(b) {
                if bp.contracts.iter().any(|c| c == bound) {
                    return true;
                }
            }
            // inherits the contract through its parent chain
            let mut cur = db.blueprints.get(b).and_then(|i| i.parent.clone());
            while let Some(name) = cur {
                if let Some(bp) = db.blueprints.get(&name) {
                    if bp.contracts.iter().any(|c| c == bound) {
                        return true;
                    }
                    cur = bp.parent.clone();
                } else {
                    break;
                }
            }
            blueprint_extends(&db.blueprints, b, bound)
        }
        _ => false,
    }
}

/// Validate `blueprint Foo<T: Bound>` type arguments before monomorphization.
fn check_type_arg_bounds(
    db: &CheckDb,
    template: &BlueprintItem,
    args: &[TypeAst],
    span: Span,
    diag: &mut Diagnostics,
) {
    for (i, tp) in template.type_params.iter().enumerate() {
        let Some(bound) = &tp.bound else { continue };
        let Some(arg) = args.get(i) else {
            diag.error(
                span,
                format!("type argument for '{}' is required (bound: {bound})", tp.name),
            );
            continue;
        };
        let aty = resolve_type_ast(arg, db);
        if matches!(aty, Type::Any) {
            continue; // inference placeholder from `[]`
        }
        if !satisfies_bound(db, &aty, bound) {
            diag.error(
                span,
                format!("type argument '{}' does not satisfy bound '{bound}' on '{}'", type_ast_label(arg), tp.name),
            );
        }
    }
}

fn type_ast_contains_param(ast: &TypeAst, param: &str) -> bool {
    match ast {
        TypeAst::Named(n) => n == param,
        TypeAst::Ref(inner)
        | TypeAst::Mut(inner)
        | TypeAst::Optional(inner)
        | TypeAst::List(inner)
        | TypeAst::Handle(inner)
        | TypeAst::Link(inner)
        | TypeAst::Tape(inner) => type_ast_contains_param(inner, param),
        TypeAst::Morton { elem, .. } => type_ast_contains_param(elem, param),
        TypeAst::Map(k, v) | TypeAst::Hilbert(k, v) => {
            type_ast_contains_param(k, param) || type_ast_contains_param(v, param)
        }
        TypeAst::Tuple(ts) => ts.iter().any(|t| type_ast_contains_param(t, param)),
        TypeAst::Generic(base, args) => {
            base == param || args.iter().any(|a| type_ast_contains_param(a, param))
        }
        TypeAst::Fn { params, ret } => {
            params.iter().any(|p| type_ast_contains_param(p, param))
                || ret
                    .as_ref()
                    .map(|r| type_ast_contains_param(r, param))
                    .unwrap_or(false)
        }
        _ => false,
    }
}

fn builtin_arity(name: &str) -> Option<(usize, usize)> {
    match name {
        "print" | "printn" => Some((1, usize::MAX)),
        "free" => Some((1, 1)),
        "panic" => Some((1, 1)),
        "set" => Some((2, 2)),
        "input" => Some((0, 1)),
        "file_read" | "file_read_ex" | "file_exists" | "file_list" => Some((1, 1)),
        "file_write" => Some((2, 2)),
        "file_write_ex" | "file_append" | "file_copy" | "file_move" => Some((2, 2)),
        "file_delete" | "file_mkdir" | "file_rmdir" => Some((1, 1)),
        "path_join" => Some((2, 2)),
        "path_base" | "path_dir" | "path_ext" => Some((1, 1)),
        "os_getenv" => Some((1, 1)),
        "os_exit" => Some((0, 1)),
        "os_args" => Some((0, 0)),
        "os_exec" => Some((2, 2)),
        "os_system" => Some((1, 1)),
        "alloc" => Some((1, 1)),
        "address" | "value" => Some((1, 1)),
        "error" => Some((1, 1)),
        "json_parse" | "json_encode" => Some((1, 1)),
        "json_object_new" | "json_array_new" | "json_null_new" => Some((0, 0)),
        "json_string_new" | "json_int_new" | "json_bool_new" => Some((1, 1)),
        "json_set" => Some((3, 3)),
        "json_push" => Some((2, 2)),
        "http_get" => Some((1, 1)),
        "http_post" | "http_serve_once" => Some((2, 2)),
        "http_request" => Some((4, 4)),
        "time_now_ms" => Some((0, 0)),
        "time_sleep_ms" => Some((1, 1)),
        "time_format" => Some((1, 1)),
        "sleep_async" | "get_async" | "future_data" => Some((1, 1)),
        "tcp_listen" | "tcp_listen_any" => Some((0, 1)),
        "tcp_local_port" | "tcp_accept" | "tcp_close" => Some((1, 1)),
        "tcp_connect" => Some((2, 3)),
        "tcp_read" => Some((1, 2)),
        "tcp_write" => Some((2, 2)),
        "hton16" | "ntoh16" | "swap16"
        | "hton32" | "ntoh32" | "swap32"
        | "hton64" | "ntoh64" | "swap64" => Some((1, 1)),
        "any_box" => Some((1, 1)),
        "ptr_int" | "int_ptr" | "ptr_alloc" | "ptr_free" => Some((1, 1)),
        "ptr_load" | "ptr_load_byte" | "ptr_load_f64" | "ptr_load_str" => Some((2, 2)),
        "ptr_store" | "ptr_store_byte" | "ptr_store_f64" | "ptr_store_str" => Some((3, 3)),
        "raw_load_u8" | "raw_load_i32" | "raw_load_u32" | "raw_load_i64" | "raw_load_ptr" => Some((2, 2)),
        "raw_store_u8" | "raw_store_i32" | "raw_store_i64" | "raw_store_ptr" => Some((3, 3)),
        "raw_mem_copy" | "raw_mem_fill" => Some((3, 3)),
        "wasm_mem_size" | "wasm_heap_base" | "raw_init_globals" | "raw_tls_lanes" => Some((0, 0)),
        "wasm_mem_grow" | "str_data_ptr" => Some((1, 1)),
        "str_from_bytes" => Some((2, 2)),
        "lane_alloc" => Some((2, 2)),
        "lane_save" | "lane_used" => Some((0, 1)),
        "lane_restore" => Some((1, 2)),
        "lane_freeze" | "lane_unfreeze" => Some((1, 1)),
        _ => None,
    }
}

pub fn check_programs(programs: &[Program], diag: &mut Diagnostics) -> CheckDb {
    check_programs_opts(programs, diag, false)
}

pub fn check_programs_opts(programs: &[Program], diag: &mut Diagnostics, freestanding: bool) -> CheckDb {
    let mut db = CheckDb {
        funcs: HashMap::new(),
        module_funcs: HashMap::new(),
        fn_defs: HashMap::new(),
        module_files: Vec::new(),
        blueprints: HashMap::new(),
        blueprint_templates: HashMap::new(),
        records: HashMap::new(),
        enums: HashMap::new(),
        enum_variants: HashMap::new(),
        extensions: HashMap::new(),
        contracts: HashMap::new(),
        expr_ty: HashMap::new(),
        globals: HashMap::new(),
        global_consts: std::collections::HashSet::new(),
        global_pools: HashMap::new(),
        method_slots: HashMap::new(),
        vtable_methods: Vec::new(),
        extern_libs: Vec::new(),
        fns_with_owndrop: std::collections::HashSet::new(),
        extern_consts: HashMap::new(),
        mono_variance: HashMap::new(),
        instantiated: HashMap::new(),
        fn_templates: HashMap::new(),
        instantiated_funcs: HashMap::new(),
        resolved_calls: HashMap::new(),
        fn_summaries: HashMap::new(),
        fn_growth_seeds: HashMap::new(),
        call_edges: HashMap::new(),
        inout_call_edges: Vec::new(),
        scc_accum_sites: Vec::new(),
        lane_assignment: HashMap::new(),
        lcell_globals: HashMap::new(),
        wave_claims: HashMap::new(),
        wave_captures: HashMap::new(),
        wave_pure_fns: HashSet::new(),
        fn_contracts: HashMap::new(),
        fn_contract_ctx: HashMap::new(),
        contract_site_checks: HashMap::new(),
        contract_entry_checks: HashMap::new(),
        contract_exit_checks: HashMap::new(),
        contract_zone_memo: ZoneMemo::default(),
        goal_report: Vec::new(),
        extern_delta_tiers: HashMap::new(),
    };
    collect(&mut db, programs, diag);
    // S4 (ARCH v4 §4): canonical vtable slot layout — a pure function of
    // the method NAMES, not the first-seen discovery order (which
    // shifted every slot when a `use` moved). Placement: after collect(),
    // before any Checker pass (the only consumers — build_vtable and
    // vcall — read at LOWER time; nothing check-side touches slots,
    // verified by the S4 context map). The invariant assert pins
    // ir/mod.rs's documented "slot i in the emitted array MUST match
    // db.method_slots[db.vtable_methods[i]]".
    db.vtable_methods.sort();
    db.method_slots.clear();
    for (i, m) in db.vtable_methods.iter().enumerate() {
        let prev = db.method_slots.insert(m.clone(), i);
        debug_assert!(prev.is_none(), "duplicate vtable method name");
    }
    for (i, m) in db.vtable_methods.iter().enumerate() {
        debug_assert_eq!(db.method_slots.get(m), Some(&i), "slot invariant");
    }
    check_contracts(&mut db, diag);
    for p in programs {
        let mut imported_modules = HashMap::new();
        let mut leaf_counts: HashMap<String, usize> = HashMap::new();
        for item in &p.items {
            if let Item::Use(u) = item {
                if let Some((fid, _)) = db.module_files.iter().find(|(_, mp)| *mp == u.path) {
                    let full = u.path.join(".");
                    imported_modules.insert(full.clone(), (*fid, full.clone()));
                    if let Some(leaf) = u.path.last() {
                        *leaf_counts.entry(leaf.clone()).or_insert(0) += 1;
                    }
                }
            }
        }
        for item in &p.items {
            if let Item::Use(u) = item {
                if let Some((fid, _)) = db.module_files.iter().find(|(_, mp)| *mp == u.path) {
                    if let Some(leaf) = u.path.last() {
                        if leaf_counts.get(leaf).copied().unwrap_or(0) == 1 {
                            imported_modules
                                .entry(leaf.clone())
                                .or_insert((*fid, u.path.join(".")));
                        }
                    }
                }
            }
        }
        let mut c = Checker {
            db: &mut db,
            diag,
            scopes: vec![HashMap::new()],
            moved: HashMap::new(),
            channel_moved: HashSet::new(),
            freed: HashSet::new(),
            borrowed: HashMap::new(),
            borrow_owner: HashMap::new(),
            list_epochs: HashMap::new(),
            borrow_epoch: HashMap::new(),
            local_scopes: Vec::new(),
            current_fn_ret: Type::Void,
            in_loop: 0,
            current_bp: None,
            current_bp_hierarchy: vec![],
            in_async: false,
            in_static: false,
            region_stack: vec![0],
            rgn_next: 1,
            region_parent: HashMap::new(),
            region_instance: HashMap::new(),
            lane_of: HashMap::new(),
            gc_managed: HashSet::new(),
            current_fn_key: None,
            current_contract_key: None,
            current_inout_params: Vec::new(),
            handle_home: HashMap::new(),
            unfrozen_stack: Vec::new(),
            frozen_names_stack: Vec::new(),
            wave_depth: 0,
            spawn_depth: 0,
            joined_stack: vec![Vec::new()],
            lex_loop_vars: Vec::new(),
            tape_local_tiers: HashMap::new(),
            alias_sets: HashMap::new(),
            closure_boundaries: Vec::new(),
            freestanding,
            cur_file: p.file,
            imported_modules,
        };
        for item in &p.items {
            match item {
                Item::Extern(_) => {}
                Item::Fn(f) => {
                    if f.type_params.is_empty() {
                        c.check_fn(f);
                    }
                }
                Item::Blueprint(b) => {
                    if !b.type_params.is_empty() {
                        continue;
                    }
                    c.current_bp = Some(b.name.clone());
                    c.current_bp_hierarchy = hierarchy(&c.db.blueprints, &b.name);
                    for m in &b.methods {
                        c.in_async = m.is_async;
                        c.check_fn(m);
                        c.in_async = false;
                    }
                    c.current_bp = None;
                    c.current_bp_hierarchy.clear();
                }
                Item::Record(r) => {
                    for _ in &r.fields {}
                }
                Item::Extension(e) => {
                    let ext_key = extension_key(&e.ty);
                    let self_ty = ast_to_type(&e.ty);
                    for m in &e.methods {
                        c.push();
                        c.declare("self", self_ty.clone(), true, m.span);
                        c.in_async = m.is_async;
                        for p in &m.params {
                            c.declare(&p.name, resolve_type_ast(&p.ty, c.db), false, m.span);
                        }
                        c.current_fn_ret = m.ret.as_ref().map(|t| resolve_type_ast(t, c.db)).unwrap_or(Type::Void);
                        for s in &m.body {
                            c.check_stmt(s);
                        }
                        c.in_async = false;
                        c.pop();
                    }
                    let _ = ext_key;
                }
                Item::Stmt(s) => {
                    c.check_stmt(s);
                }
                _ => {}
            }
        }
    }
    let insts: Vec<BlueprintItem> = db.instantiated.values().cloned().collect();
    for inst in insts {
        let mut c = Checker {
            db: &mut db,
            diag,
            scopes: vec![HashMap::new()],
            moved: HashMap::new(),
            channel_moved: HashSet::new(),
            freed: HashSet::new(),
            borrowed: HashMap::new(),
            borrow_owner: HashMap::new(),
            list_epochs: HashMap::new(),
            borrow_epoch: HashMap::new(),
            local_scopes: Vec::new(),
            current_fn_ret: Type::Void,
            in_loop: 0,
            current_bp: None,
            current_bp_hierarchy: vec![],
            in_async: false,
            in_static: false,
            region_stack: vec![0],
            rgn_next: 1,
            region_parent: HashMap::new(),
            region_instance: HashMap::new(),
            lane_of: HashMap::new(),
            gc_managed: HashSet::new(),
            current_fn_key: None,
            current_contract_key: None,
            current_inout_params: Vec::new(),
            handle_home: HashMap::new(),
            unfrozen_stack: Vec::new(),
            frozen_names_stack: Vec::new(),
            wave_depth: 0,
            spawn_depth: 0,
            joined_stack: vec![Vec::new()],
            lex_loop_vars: Vec::new(),
            tape_local_tiers: HashMap::new(),
            alias_sets: HashMap::new(),
            closure_boundaries: Vec::new(),
            freestanding,
            cur_file: 0,
            imported_modules: HashMap::new(),
        };
        c.current_bp = Some(inst.name.clone());
        c.current_bp_hierarchy = hierarchy(&c.db.blueprints, &inst.name);
        for m in &inst.methods {
            c.in_async = m.is_async;
            c.check_fn(m);
            c.in_async = false;
        }
    }
    // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-1): run the scc_accum_params
    // fixpoint once, after every module function (including monomorphized
    // instances) has been checked, then evaluate the deferred Rule-1b
    // allocation-site checks (the E0802 wiring).
    scc_accum_fixpoint(&mut db, diag);
    db
}

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1: summary-table key — the
/// db.funcs key convention ("{blueprint}::{method}" for methods, bare
/// name otherwise), so producer (check_fn) and consumer (check_arity)
/// sides agree. Wave 8 (Impl-I): also consumed by the ir.rs lowering to
/// index CheckDb.lane_assignment (the pinned-lane pre-coloring feed).
pub fn fn_summary_key(bp: Option<&str>, name: &str) -> String {
    match bp {
        Some(b) => format!("{b}::{name}"),
        None => name.to_string(),
    }
}

/// The same key, derived from a callee's FuncSig.
fn summary_key_of(sig: &FuncSig) -> String {
    fn_summary_key(sig.blueprint.as_deref(), &sig.name)
}

/// Contract-table key: unique per function DEFINITION. Blueprint methods
/// use `{Blueprint}::{method}`; module functions (stdlib modules, sibling
/// modules, and the main file) use the same `__mod_{file}::{name}` key
/// that `db.funcs` / `resolved_calls` already use, so two modules that
/// define a function with the same name never share contract clauses.
/// S4 (ARCH v4 §1): the module-independent function-naming context. The
/// three historical mangling sites (check/collect.rs fn_sig,
/// ir/fn_lower.rs lower_fn, ir/mod.rs's wasm-export copy) share ONE
/// implementation so they cannot diverge.
pub enum NameCtx<'a> {
    /// A module's free function; the EMPTY path is the root entry file.
    Module(&'a [String]),
    /// A monomorphized generic free-fn instance, carrying its mono key —
    /// module-independent by construction (any referrer may emit the
    /// body; linkonce_odr dedups at link).
    Mono(&'a str),
}

/// The canonical LLVM symbol for `f`: `@symbol` verbatim wins; root
/// `main` keeps `sn_fn_main` (the @main wrapper and golden.rs:1065 pin
/// it); blueprint methods keep `sn_m_{bp}_{method}`; module free fns
/// are `sn_f_{modpath}__{name}` (root = `sn_f_root__{name}`); mono
/// instances are `sn_f_mono_{mono}`. Dots are escaped as today.
pub fn llvm_fn_name(f: &FnItem, bp: Option<&str>, ctx: &NameCtx) -> String {
    let raw = if let Some(sym) = &f.symbol_name {
        sym.clone()
    } else if let Some(b) = bp {
        format!("sn_m_{}_{}", b, f.name)
    } else {
        match ctx {
            NameCtx::Mono(mono) => format!("sn_f_mono_{}", mono),
            NameCtx::Module(path) => {
                if path.is_empty() {
                    if f.name == "main" {
                        "sn_fn_main".to_string()
                    } else {
                        format!("sn_f_root__{}", f.name)
                    }
                } else {
                    format!("sn_f_{}__{}", path.join("_"), f.name)
                }
            }
        }
    };
    raw.replace('.', "_")
}

pub fn contract_key(file: u32, bp: Option<&str>, name: &str) -> String {
    match bp {
        Some(b) => format!("{b}::{name}"),
        None => format!("__mod_{file}::{name}"),
    }
}


mod borrow;
mod collect;
mod contracts;
mod expr;
mod stmt;
mod waves;

pub use collect::{infer_type_param, mono_name, substitute_expr, substitute_stmt, substitute_stmts, substitute_type, type_ast_label};
pub use contracts::contract_classify;
use collect::*;
use contracts::*;
use waves::*;

pub fn resolve_type_ast(t: &TypeAst, db: &CheckDb) -> Type {
    match t {
        TypeAst::Named(n) => {
            if db.records.contains_key(n) {
                return Type::Record(n.clone());
            }
            if db.enums.contains_key(n) {
                return Type::Enum(n.clone());
            }
            if db.contracts.contains_key(n) {
                return Type::Contract(n.clone());
            }
            ast_to_type(t)
        }
        TypeAst::Generic(name, args) => {
            // `Producer<Dog>` names the monomorphic instance `Producer_Dog`.
            let labels: Vec<String> = args.iter().map(type_ast_label).collect();
            let mono = format!("{}_{}", name, labels.join("_"));
            if db.blueprints.contains_key(&mono) {
                return Type::Blueprint(mono);
            }
            // Not yet monomorphized: the reference will be created by the
            // monomorphization pass once the program mentions `new Producer<Dog>`.
            Type::Blueprint(mono)
        }
        TypeAst::List(inner) => Type::List(Box::new(resolve_type_ast(inner, db))),
        TypeAst::Map(k, v) => Type::Map(Box::new(resolve_type_ast(k, db)), Box::new(resolve_type_ast(v, db))),
        TypeAst::Chan(inner) => Type::Chan(Box::new(resolve_type_ast(inner, db))),
        TypeAst::Ref(inner) => Type::Ref(Box::new(resolve_type_ast(inner, db))),
        // A4: own<T> resolves to an owned-handle wrapper of T.
        TypeAst::Own(inner) => Type::Own(Box::new(resolve_type_ast(inner, db))),
        // A6: `int grid[16]` — a fixed-size stack array. The dimension
        // must be positive and sane (the IR allocates it inline).
        TypeAst::Array(inner, n) => {
            if *n <= 0 || *n > (1 << 26) {
                return Type::Any;
            }
            Type::Array(Box::new(resolve_type_ast(inner, db)), *n)
        }
        TypeAst::Pool(inner) => Type::Pool(Box::new(resolve_type_ast(inner, db))),
        TypeAst::Handle(inner) => Type::Handle(Box::new(resolve_type_ast(inner, db))),
        // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the link's inner
        // type is the TARGET type — resolve it through the record table so
        // `link<Node>` names the record (the runtime diagnostics and the
        // HasSelfLink predicate both read the resolved target).
        TypeAst::Link(inner) => Type::Link(Box::new(resolve_type_ast(inner, db))),
        // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the SFC
        // layouts' inner types resolve through the record table like
        // the link target; the elem/dims discipline (fixed-size int,
        // power-of-two dims) is validated at the declaration and
        // constructor sites, where a diagnostic can fire.
        TypeAst::Morton { elem, dims } => {
            Type::Morton(Box::new(resolve_type_ast(elem, db)), dims.clone())
        }
        TypeAst::Hilbert(k, v) => Type::Hilbert(
            Box::new(resolve_type_ast(k, db)),
            Box::new(resolve_type_ast(v, db)),
        ),
        TypeAst::Optional(inner) => Type::Optional(Box::new(resolve_type_ast(inner, db))),
        TypeAst::Tuple(ts) => Type::Tuple(ts.iter().map(|x| resolve_type_ast(x, db)).collect()),
        TypeAst::Fn { params, ret } => Type::Fn {
            params: params.iter().map(|x| resolve_type_ast(x, db)).collect(),
            ret: Box::new(ret.as_ref().map(|x| resolve_type_ast(x, db)).unwrap_or(Type::Void)),
        },
        _ => ast_to_type(t),
    }
}

/* SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the SFC layout
   types' discipline checks (A2 §2.4's decision table, executable —
   the slices' honest boundaries as named, verbatim refusals). Shared
   by the module-scope collect site and the function-body declaration
   site (both hold a Diagnostics); the constructor arms re-run the
   dims rule on their literal arguments. */
fn check_sfc_type(t: &Type, span: Span, diag: &mut Diagnostics) {
    match t {
        // The morton layout: fixed-size int elements (A2 §3: "no
        // directory for fixed-size T" — slice 1 is int only), both
        // dims powers of two (the grid maps onto the code space
        // exactly — no padding).
        Type::Morton(elem, dims) => {
            if !matches!(**elem, Type::Int) {
                diag.error(
                    span,
                    format!(
                        "E-SFC: slice 1 implements morton list<int, dims=[n1, n2]> — \
                         fixed-size int elements only (no directory for fixed-size \
                         T; the Morton-keyed directory lane is the slice-2 form), \
                         got element type {elem} [E-SFC]"
                    ),
                );
            }
            if dims.len() != 2 {
                diag.error(
                    span,
                    format!(
                        "E-SFC: morton lists take exactly two dims — \
                         'morton list<T, dims=[n1, n2]>' (d=2 first; d=3 as the \
                         0x9249…/0x2492…/0x4924… masks allow is the slice-2 \
                         boundary), got {} [E-SFC]",
                        morton_dims_label(dims)
                    ),
                );
            } else if !morton_dims_valid(dims) {
                diag.error(
                    span,
                    format!(
                        "E-SFC: morton dims must be equal powers of two (slice 1 \
                         maps the SQUARE grid onto the code space exactly — no \
                         padding; unequal dims want the padded reservation / the \
                         hybrid 2^t tile floor, the slice-2 form), got {} [E-SFC]",
                        morton_dims_label(dims)
                    ),
                );
            }
        }
        // The hilbert layout: the d=2 point key is the (x, y) int
        // pair, the value is int (the sorted lane carries
        // key/x/y/val); other element types are the slice-2 boundary.
        Type::Hilbert(k, v) => {
            if !matches!(**k, Type::Int) || !matches!(**v, Type::Int) {
                diag.error(
                    span,
                    format!(
                        "E-SFC: slice 1 implements hilbert map<int, int> — the \
                         d=2 point key is the (x, y) int pair, the value is int; \
                         other key/value types are the slice-2 boundary, got \
                         hilbert map<{k}, {v}> [E-SFC]"
                    ),
                );
            }
        }
        _ => {}
    }
}

/* SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the tape
   type's discipline — W2C §36–§38's δ₀-chronicle, executable. The
   record payloads are int64 PAIRS throughout (the ℤ[X] impulses of
   the Tier-G kind: (key, count); the ⊔ offers of the Tier-L kind:
   (a, b); the opaque payload: one int), so slice 1 implements
   tape<int> — other element types are the honest named boundary,
   refused by name. Shared by the module-scope collect site and the
   function-body declaration site (both hold a Diagnostics), the
   check_sfc_type precedent verbatim. */
fn check_tape_type(t: &Type, span: Span, diag: &mut Diagnostics) {
    if let Type::Tape(elem) = t {
        if !matches!(**elem, Type::Int) {
            diag.error(
                span,
                format!(
                    "E-TAPE: slice 1 implements tape<int> — the record payloads are \
                     int64 pairs (the ℤ[X] impulses and the ⊔ offers), got element \
                     type {elem} [E-TAPE]"
                ),
            );
        }
    }
}

pub fn is_hashable_primitive_map_key(k: &Type) -> bool {
    matches!(
        k,
        Type::Int
            | Type::Float
            | Type::Bool
            | Type::Str
            | Type::Byte
            | Type::Ptr
            | Type::Any
            | Type::Dec(_)
    ) || k.is_fixed_int()
}

pub fn validate_map_keys(t: &Type, span: Span, diag: &mut Diagnostics) {
    match t {
        Type::Map(k, v) => {
            if !is_hashable_primitive_map_key(k) {
                diag.error(
                    span,
                    format!("map key type '{k}' is not a valid hashable primitive"),
                );
            }
            validate_map_keys(k, span, diag);
            validate_map_keys(v, span, diag);
        }
        Type::List(inner)
        | Type::Chan(inner)
        | Type::Ref(inner)
        | Type::Mut(inner)
        | Type::Pool(inner)
        | Type::Handle(inner)
        | Type::Link(inner)
        | Type::Tape(inner)
        | Type::Optional(inner) => {
            validate_map_keys(inner, span, diag);
        }
        Type::Tuple(ts) => {
            for inner in ts {
                validate_map_keys(inner, span, diag);
            }
        }
        Type::Fn { params, ret } => {
            for p in params {
                validate_map_keys(p, span, diag);
            }
            validate_map_keys(ret, span, diag);
        }
        _ => {}
    }
}

/// SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the morton
/// constructors' literal dims — morton_new(d1, d2), morton_from_lex(src,
/// d1, d2), morton_from_bytes(bytes, d1, d2) — extracted for the
/// declaration-site dims-agreement rule (the dims are in the type; the
/// constructor must agree). None when the value is not a morton
/// constructor or a dim is not a literal (the constructor arm reports
/// the non-literal case separately).
fn sfc_ctor_dims_of(value: Option<&Expr>) -> Option<(String, Vec<i64>)> {
    let e = value?;
    let ExprKind::Call { callee, args, .. } = &e.kind else { return None };
    let ExprKind::Ident(f) = &callee.kind else { return None };
    let offs: &[usize] = match f.as_str() {
        "morton_new" => &[0, 1],
        "morton_from_lex" | "morton_from_bytes" => &[1, 2],
        _ => return None,
    };
    let mut dims = Vec::new();
    for i in offs {
        let d = args.get(*i).and_then(|a| match a {
            Arg::Pos(x) => match &x.kind {
                ExprKind::Int(v) => Some(*v),
                _ => None,
            },
            _ => None,
        })?;
        dims.push(d);
    }
    Some((f.clone(), dims))
}

/// The T5b detector's loop-variable reader: a counted for's variable
/// comes from its init — `for (int i = 0, ...)` declares it, `for (i =
/// 0, ...)` assigns it. None when the init is neither shape (the
/// detector stays silent — provable shapes only).
fn sfc_loop_var_of(s: &Stmt) -> Option<String> {
    match s {
        Stmt::Decl { names, .. } => names.first().cloned(),
        Stmt::Assign { target, .. } => match &target.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The T5b detector's positional-ident reader: arg i as an Ident name
/// (the loop variables are names in scope).
fn sfc_pos_ident(args: &[Arg], i: usize) -> Option<String> {
    match args.get(i)? {
        Arg::Pos(e) => match &e.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            _ => None,
        },
        _ => None,
    }
}


impl Checker<'_> {
    fn push(&mut self) {
        self.scopes.push(HashMap::new());
        self.local_scopes.push(Vec::new());
        // Wave 13 (Impl-R): the J(W) credit frame — aligned with the
        // scope machinery so conditional bodies' credits die with the
        // scope (read_J's temporal discipline is lexical, and the
        // lexical structure IS the scope tree).
        self.joined_stack.push(Vec::new());
    }
    fn pop(&mut self) {
        if let Some(frame) = self.local_scopes.pop() {
            self.end_local_scope(&frame);
        }
        self.scopes.pop();
        self.joined_stack.pop();
    }

    /// Wave 13 (Impl-R): is seam cell `c` J(W)-complete at this point?
    /// True iff some live frame carries its credit (the capturing
    /// wave block closed inside a scope that still encloses this
    /// point) — R1's "after J(W)" arm, proved lexically.
    fn joined_has(&self, c: &str) -> bool {
        self.joined_stack.iter().any(|f| f.iter().any(|n| n == c))
    }

    // --- SWARM RABBIT HOLE — Wave 6 (Impl-E): region poset primitives
    // (W2A §1.1; DIFF-2; D0 gap #4 first slice). ---

    /// W2A §1.1: the innermost open region — the ⊑ₙ-maximum of the stack.
    /// The stack is never empty in practice (index 0 is the function-outer
    /// region); 0 is the safe fallback (the outermost region).
    fn current_rgn(&self) -> RgnId {
        self.region_stack.last().copied().unwrap_or(0)
    }

    /// Enter a lexical region (DIFF-2): allocate a fresh RgnId (ids grow
    /// ⊑ₙ-downward with nesting), record the parent edge to the previous
    /// innermost region (the poset's order relation), push it on top of
    /// the stack. Provenance stamped afterwards with `current_rgn()` is
    /// attributed to this region.
    fn rgn_enter(&mut self) -> RgnId {
        let id = self.rgn_next;
        self.rgn_next += 1;
        let parent = self.current_rgn();
        self.region_parent.insert(id, parent);
        self.region_stack.push(id);
        id
    }

    /// Exit the innermost region: pop innermost-first. SR1 (W2A §1.6)
    /// requires multi-region exits to reset ⊑ₙ-descending — this pop IS
    /// that order (the LIFO of the block-structured walk); the parent-edge
    /// check below verifies the ⊑ₙ chain at every exit.
    fn rgn_exit(&mut self) {
        if let Some(out) = self.region_stack.pop() {
            if let (Some(&parent), Some(&top)) =
                (self.region_parent.get(&out), self.region_stack.last())
            {
                debug_assert_eq!(parent, top, "region stack discipline broken");
            }
        }
    }

    /// SWARM RABBIT HOLE — Wave 8 (Impl-J): W2A §1.5 T-PUSH/T-STORE —
    /// the ⊑ₗ test of the safety law. W2A §1.1 (Def 1.2 formulation):
    /// ∀ stored ref component with target ρ_t: ρ_t ⊑ₗ reg(holder), the
    /// RI invariant of §4.1 P-I (every live cell holding a ref to `a`
    /// has reg(a) ⊑ₗ reg(cell)). `target ⊑ₗ holder` — the target's region
    /// OUTLIVES the holder's region (⊑ₗ = phase superset, Rust's
    /// `'long:'short`). On the RgnId stack (ids grow ⊑ₙ-downward with
    /// nesting; Prop 0.2 duality: ⊑ₗ = (⊑ₙ)ᵒᵖ) this is exactly "target
    /// is holder or an ancestor of holder" on the region_parent chain —
    /// the target was entered before the holder, so the holder's
    /// region exits first and the holder can never dangle.
    fn rgn_outlives(&self, target: RgnId, holder: RgnId) -> bool {
        let mut cur = holder;
        loop {
            if cur == target {
                return true;
            }
            match self.region_parent.get(&cur) {
                Some(&parent) => cur = parent,
                None => return false,
            }
        }
    }
    fn declare(&mut self, name: &str, ty: Type, is_const: bool, span: Span) {
        if let Some(frame) = self.local_scopes.last_mut() {
            frame.push(name.to_string());
        }
        // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-2 / W2A §1.2): every
        // binding's provenance carries its region — the lexical home
        // region of the declaration (RootOrigin.region_instance). Borrow
        // creation copies the ROOT's region into the borrow's provenance,
        // parallel to how borrow_epoch copies the root's shrink epoch.
        self.region_instance.insert(name.to_string(), self.current_rgn());
        if let Some(scope) = self.scopes.last_mut() {
            if scope.contains_key(name) {
                self.diag
                    .error(span, format!("duplicate variable '{name}'"));
            }
            scope.insert(name.to_string(), (ty, is_const));
        }
    }
    fn lookup(&self, name: &str) -> Option<(Type, bool)> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Some(v.clone());
            }
        }
        if let Some(t) = self.db.globals.get(name) {
            let is_const = self.db.global_consts.contains(name);
            return Some((t.clone(), is_const));
        }
        None
    }

    fn scope_depth_of(&self, name: &str) -> Option<usize> {
        for (idx, scope) in self.scopes.iter().enumerate().rev() {
            if scope.contains_key(name) {
                return Some(idx);
            }
        }
        None
    }

    fn set_ty(&mut self, span: Span, ty: Type) -> Type {
        self.db
            .expr_ty
            .insert((span.file, span.start, span.end), ty.clone());
        ty
    }

    fn instantiate_fn(&mut self, template: &FnItem, args: &[TypeAst], _span: Span) -> String {
        let mono = mono_name(&template.name, args);
        if self.db.funcs.contains_key(&mono) {
            return mono;
        }
        let mut inst = template.clone();
        inst.name = mono.clone();
        inst.type_params.clear();
        let param_names = template_param_names(&template.type_params);
        for p in &mut inst.params {
            p.ty = substitute_type(&p.ty, &param_names, args);
        }
        if let Some(r) = &mut inst.ret {
            *r = substitute_type(r, &param_names, args);
        }
        substitute_stmts(&mut inst.body, &param_names, args);

        let sig = fn_sig(&inst, None, self.db, &NameCtx::Mono(&mono));
        self.db.funcs.insert(mono.clone(), sig);
        self.db.instantiated_funcs.insert(mono.clone(), inst.clone());

        let prev_bp = self.current_bp.take();
        let prev_bp_hierarchy = std::mem::take(&mut self.current_bp_hierarchy);
        let prev_ret = self.current_fn_ret.clone();
        let prev_in_async = self.in_async;
        let prev_in_static = self.in_static;

        self.check_fn(&inst);

        self.current_bp = prev_bp;
        self.current_bp_hierarchy = prev_bp_hierarchy;
        self.current_fn_ret = prev_ret;
        self.in_async = prev_in_async;
        self.in_static = prev_in_static;

        mono
    }

    fn check_fn(&mut self, f: &FnItem) {
        let prev_static = self.in_static;
        self.in_static = f.is_static;
        self.moved.clear();
        self.channel_moved.clear();
        self.freed.clear();
        self.alias_sets.clear();
        self.borrowed.clear();
        self.borrow_owner.clear();
        self.list_epochs.clear();
        self.borrow_epoch.clear();
        // SWARM RABBIT HOLE — Wave 6 (Impl-E, D0 gap #4 first slice): a
        // fresh region poset per activation — RgnId 0 is the
        // function-outer region (DIFF-2); ids restart at 1 and grow
        // ⊑ₙ-downward with nesting (W2A §1.1).
        self.region_stack.clear();
        self.region_stack.push(0);
        self.rgn_next = 1;
        self.region_parent.clear();
        self.region_instance.clear();
        self.lane_of.clear();
        self.gc_managed.clear();
        // DIFF-1: summaries are keyed module-wide; the fixpoint runs
        // after all functions are checked. Save/restore so a nested or
        // monomorphized check never leaks its key into the caller.
        let prev_fn_key = self.current_fn_key.take();
        let prev_contract_key = self.current_contract_key.take();
        let prev_inout_params = std::mem::take(&mut self.current_inout_params);
        self.current_fn_key = Some(fn_summary_key(self.current_bp.as_deref(), &f.name));
        self.current_contract_key = Some(contract_key(f.span.file, self.current_bp.as_deref(), &f.name));
        self.push();
        if let Some(bp) = &self.current_bp {
            if !f.is_static {
                self.declare("self", Type::Blueprint(bp.clone()), true, f.span);
            }
        }
        for (i, p) in f.params.iter().enumerate() {
            let pt = resolve_type_ast(&p.ty, self.db);
            validate_map_keys(&pt, f.span, self.diag);
            self.declare(&p.name, pt, false, f.span);
            // DIFF-1 Rule 1a seed space: this function's own inout params,
            // with their sig.inout_params indices — the same space
            // check_arity's param_offset logic maps call-site args into.
            if p.is_inout {
                self.current_inout_params.push((p.name.clone(), i));
            }
            if let Some(d) = &p.default {
                let dt = self.check_expr(d);
                let pt = resolve_type_ast(&p.ty, self.db);
                if !pt.assignable_from(&dt, &self.db.blueprints) {
                    self.diag.error(d.span, "default parameter type mismatch");
                }
            }
        }
        let was_async = self.in_async;
        self.in_async = f.is_async;
        self.current_fn_ret = f.ret.as_ref().map(|t| resolve_type_ast(t, self.db)).unwrap_or(Type::Void);
        validate_map_keys(&self.current_fn_ret, f.span, self.diag);
        if f.is_async {
            if self.current_fn_ret == Type::Void {
                self.current_fn_ret = Type::Named("future".into());
            }
        }
        for s in &f.body {
            self.check_stmt(s);
        }
        if self.current_fn_ret != Type::Void && !f.is_abstract {
            if !self.body_terminates(&f.body) {
                self.diag.error(
                    f.span,
                    format!(
                        "function '{}' must return a value of type '{}' on all paths",
                        f.name, self.current_fn_ret
                    ),
                );
            }
        }
        self.in_async = was_async;
        self.pop();
        self.in_static = prev_static;
        self.current_fn_key = prev_fn_key;
        self.current_contract_key = prev_contract_key;
        self.current_inout_params = prev_inout_params;
    }

    fn has_stop(stmts: &[Stmt]) -> bool {
        for s in stmts {
            match s {
                Stmt::Stop(_) => return true,
                Stmt::If { then_body, else_ifs, else_body, .. } => {
                    if Self::has_stop(then_body) { return true; }
                    for (_, elb) in else_ifs {
                        if Self::has_stop(elb) { return true; }
                    }
                    if let Some(elb) = else_body {
                        if Self::has_stop(elb) { return true; }
                    }
                }
                Stmt::Match { arms, default, .. } => {
                    for (_, body) in arms {
                        if Self::has_stop(body) { return true; }
                    }
                    if let Some(def) = default {
                        if Self::has_stop(def) { return true; }
                    }
                }
                Stmt::Region { body, .. }
                | Stmt::NurseryBlock { body, .. }
                | Stmt::Frozen { body, .. }
                | Stmt::Unfrozen { body, .. } => {
                    if Self::has_stop(body) { return true; }
                }
                _ => {}
            }
        }
        false
    }

    fn body_terminates(&self, stmts: &[Stmt]) -> bool {
        for s in stmts {
            if self.stmt_terminates(s) {
                return true;
            }
        }
        false
    }

    fn stmt_terminates(&self, s: &Stmt) -> bool {
        match s {
            Stmt::Return { .. } => true,
            Stmt::Expr(e) => {
                if let ExprKind::Call { callee, .. } = &e.kind {
                    if let ExprKind::Ident(f) = &callee.kind {
                        return f == "panic" || f == "os_exit";
                    }
                }
                false
            }
            Stmt::If { then_body, else_ifs, else_body, .. } => {
                if !self.body_terminates(then_body) {
                    return false;
                }
                for (_, elb) in else_ifs {
                    if !self.body_terminates(elb) {
                        return false;
                    }
                }
                match else_body {
                    Some(elb) => self.body_terminates(elb),
                    None => false,
                }
            }
            Stmt::Match { expr, arms, default, .. } => {
                if let Some(def) = default {
                    if !self.body_terminates(def) {
                        return false;
                    }
                    for (_, b) in arms {
                        if !self.body_terminates(b) {
                            return false;
                        }
                    }
                    true
                } else {
                    let enum_name = match &expr.kind {
                        ExprKind::Ident(n) => {
                            if let Some((Type::Enum(en), _)) = self.lookup(n) {
                                Some(en)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some(en) = enum_name {
                        if let Some(variants) = self.db.enum_variants.get(&en) {
                            let mut matched_variants = HashSet::new();
                            for (pat, _) in arms {
                                match &pat.kind {
                                    ExprKind::Member { base, name } => {
                                        if let ExprKind::Ident(pen) = &base.kind {
                                            if pen == &en {
                                                matched_variants.insert(name.clone());
                                            }
                                        }
                                    }
                                    ExprKind::Call { callee, .. } => {
                                        if let ExprKind::Member { base, name } = &callee.kind {
                                            if let ExprKind::Ident(pen) = &base.kind {
                                                if pen == &en {
                                                    matched_variants.insert(name.clone());
                                                }
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            let all_covered = variants.iter().all(|v| matched_variants.contains(&v.name));
                            if all_covered && !arms.is_empty() {
                                return arms.iter().all(|(_, b)| self.body_terminates(b));
                            }
                        }
                    }
                    false
                }
            }
            Stmt::While { cond, body, .. } => {
                let is_infinite = matches!(&cond.kind, ExprKind::Bool(true))
                    || matches!(&cond.kind, ExprKind::Int(n) if *n != 0);
                if is_infinite && !Self::has_stop(body) {
                    return true;
                }
                false
            }
            Stmt::Region { body, .. }
            | Stmt::NurseryBlock { body, .. }
            | Stmt::Frozen { body, .. }
            | Stmt::Unfrozen { body, .. } => self.body_terminates(body),
            _ => false,
        }
    }
}

fn none_narrow(cond: &Expr) -> Option<(String, bool)> {
    let ExprKind::Binary { op, lhs, rhs } = &cond.kind else {
        return None;
    };
    let is_ne = match op {
        BinOp::Ne => true,
        BinOp::Eq => false,
        _ => return None,
    };
    match (&lhs.kind, &rhs.kind) {
        (ExprKind::Ident(n), ExprKind::None) | (ExprKind::None, ExprKind::Ident(n)) => {
            Some((n.clone(), is_ne))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// S4 (ARCH v4 §10, §7/F8): the module ABI / body cutoff hashes, the glue
// hash, the use-graph ABI chain, and the MonoSet derivation.
//
// THE CUTOFF (the headline): a body-only edit in one module changes ONLY
// that module's `mod_body_hash` — every other module's `.mo` (and glue's)
// is served from the cache and only the link reruns. An ABI edit changes
// the module's ABI hash, which flows into every dependent's ABI hash via
// `dep_abis` (and into glue's module-list fold) — dependents recompile.
// ---------------------------------------------------------------------------

/// S4 (§10): canonical, SPAN-FREE Debug rendering. The hashes must not move
/// when a same-file edit shifts byte offsets — `Span` fields are stripped
/// so a length-changing body edit never ripples into another item's
/// canonical text (the upstream spec excludes "span line numbers" from
/// ModAbiHash; byte offsets are the same class).
fn strip_spans(s: &str) -> String {
    const PAT: &str = "Span {";
    if !s.contains(PAT) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find(PAT) {
        out.push_str(&rest[..pos]);
        out.push_str("Span");
        // Skip to the matching close brace (Span's Debug fields are plain
        // numbers, but walk the depth for safety).
        let mut depth = 1;
        let mut i = pos + PAT.len();
        let b = rest.as_bytes();
        while i < b.len() && depth > 0 {
            match b[i] {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        rest = &rest[i..];
    }
    out.push_str(rest);
    out
}

/// S4 (§10): the canonical form of an AST piece — its Debug rendering with
/// spans stripped. (A source string literal that happens to contain
/// `Span {` is mangled identically on every build, so the hash stays
/// stable; it cannot alias two different programs in practice.)
fn canon<T: std::fmt::Debug>(t: &T) -> String {
    strip_spans(&format!("{t:?}"))
}

/// One FnItem's canonical ABI surface (every attribute the callers' IR and
/// the checker's derived tables can see), optionally with its BODY —
/// bodies ride the BODY hash, never the ABI hash (the cutoff).
fn fn_item_abi(f: &FnItem, with_body: bool, out: &mut String) {
    out.push_str(&format!(
        "fn|a{}s{}t{}v{}|{}|{}|{}|",
        f.is_async as u8,
        f.is_static as u8,
        f.is_abstract as u8,
        f.is_verified as u8,
        canon(&f.access),
        f.name,
        canon(&f.type_params),
    ));
    for p in &f.params {
        out.push_str(&format!("p{}:{}:{}:", p.is_inout as u8, p.name, canon(&p.ty)));
        if let Some(d) = &p.default {
            out.push_str(&canon(d));
        }
        out.push(',');
    }
    out.push_str(&canon(&f.ret));
    out.push('|');
    for r in &f.requires {
        out.push_str(&canon(r));
        out.push(',');
    }
    out.push('|');
    for e in &f.ensures {
        out.push_str(&canon(e));
        out.push(',');
    }
    if let Some(x) = &f.export_name {
        out.push_str(&format!("exp:{x}|"));
    }
    if let Some(x) = &f.symbol_name {
        out.push_str(&format!("sym:{x}|"));
    }
    if with_body {
        out.push_str(&format!("body:{}", canon(&f.body)));
    }
}

/// One item's canonical surface. `with_body` folds the fn/method/extension
/// BODIES and the module statements' values (the BODY pass); the ABI pass
/// folds signatures, type surfaces, extern values and Decl shapes only.
/// `Item::Use` is skipped — dependencies enter through `dep_abis`.
fn item_abi(item: &Item, with_body: bool, out: &mut String) {
    match item {
        Item::Use(_) => {}
        Item::Fn(f) => fn_item_abi(f, with_body, out),
        Item::Blueprint(b) => {
            out.push_str(&format!(
                "bp|{}|{}|{}|{:?}|{:?}|",
                b.name,
                b.is_resource as u8,
                canon(&b.type_params),
                b.parent,
                b.contracts
            ));
            for f in &b.fields {
                out.push_str(&format!(
                    "f{}:{}:{}:",
                    canon(&f.access),
                    f.name,
                    canon(&f.ty)
                ));
                if let Some(i) = &f.init {
                    out.push_str(&canon(i));
                }
                out.push(',');
            }
            for m in &b.methods {
                fn_item_abi(m, with_body, out);
                out.push(';');
            }
        }
        Item::Record(r) => {
            out.push_str(&format!("rec|{}|{}|", r.name, r.packed as u8));
            for f in &r.fields {
                out.push_str(&format!("f{}:{}:{},", canon(&f.access), f.name, canon(&f.ty)));
            }
        }
        Item::Enum(e) => {
            out.push_str(&format!("enum|{}|", e.name));
            for v in &e.variants {
                out.push_str(&format!("v{}:", v.name));
                for f in &v.fields {
                    out.push_str(&format!("f{}:{}:{},", canon(&f.access), f.name, canon(&f.ty)));
                }
                out.push(';');
            }
        }
        Item::Extension(e) => {
            out.push_str(&format!("ext|{}|", canon(&e.ty)));
            for m in &e.methods {
                fn_item_abi(m, with_body, out);
                out.push(';');
            }
        }
        Item::Contract(c) => {
            out.push_str(&format!("ct|{}|", c.name));
            for m in &c.methods {
                out.push_str(&format!("cm{}:", m.name));
                for p in &m.params {
                    out.push_str(&format!("p{}:{},", p.name, canon(&p.ty)));
                }
                out.push_str(&canon(&m.ret));
                out.push(';');
            }
        }
        Item::Extern(x) => {
            out.push_str(&format!("extn|{}|", x.lib));
            for f in &x.funcs {
                out.push_str(&format!(
                    "efn|{}|{}|{}|",
                    f.name,
                    canon(&f.ret),
                    f.symbol_name.clone().unwrap_or_default()
                ));
                for p in &f.params {
                    out.push_str(&format!("p{}:{}:{},", p.is_inout as u8, p.name, canon(&p.ty)));
                }
                out.push(';');
            }
            for r in &x.structs {
                out.push_str(&format!("erec|{}|{}|", r.name, r.packed as u8));
                for f in &r.fields {
                    out.push_str(&format!("f{}:{}:{},", canon(&f.access), f.name, canon(&f.ty)));
                }
            }
            for c in &x.consts {
                // The const VALUES ride the ABI — they are foldable C
                // constants baked into dependents' code.
                out.push_str(&format!("ec|{}|{};", c.name, c.value));
            }
        }
        Item::Stmt(s) => {
            match s {
                Stmt::Decl { is_const, ty, names, mode, value, .. } => {
                    out.push_str(&format!(
                        "decl|{}|{}|{}|{}|",
                        is_const,
                        canon(&ty),
                        canon(&names),
                        canon(mode),
                    ));
                    // The INITIALIZER runs in the module's own init fn —
                    // body-only (a value edit recompiles just this module).
                    if with_body {
                        if let Some(v) = value {
                            out.push_str(&canon(v));
                        }
                    }
                }
                other => {
                    // Non-Decl module statements are init-fn code —
                    // invisible to other modules' codegen.
                    if with_body {
                        out.push_str(&canon(other));
                    }
                }
            }
        }
    }
}

/// §10's per-fn checker-derived facts: `FnBorrowSummary.scc_accum_params`
/// and `pinned_lane_req` (the lane pre-coloring a CALLER's IR consumes),
/// the `wave_pure_fns` bit, and the `fns_with_owndrop` membership — the
/// fn's defer machinery arming (F31c: an `own<Bp>` decl flips it when
/// another module's blueprint gains/loses its `drop()` — the referrer's
/// emitted code must follow) — all keyed by the summary key.
fn fold_fn_fact(db: &CheckDb, text: &mut String, bp: Option<&str>, name: &str) {
    let key = fn_summary_key(bp, name);
    if let Some(s) = db.fn_summaries.get(&key) {
        text.push_str(&format!(
            "{key}|scc:{:?}|pin:{:?}\n",
            s.scc_accum_params, s.pinned_lane_req
        ));
    }
    if db.wave_pure_fns.contains(&key) {
        text.push_str(&format!("{key}|pure\n"));
    }
    // F31(c): bare-name, no use edge — fold the membership bit itself so a
    // flip anywhere recompiles the module whose emitted code depends on it.
    text.push_str(&format!(
        "{key}|owndrop:{}\n",
        db.fns_with_owndrop.contains(&key) as u8
    ));
}

fn fold_fn_facts(p: &Program, db: &CheckDb, text: &mut String) {
    for item in &p.items {
        match item {
            Item::Fn(f) => fold_fn_fact(db, text, None, &f.name),
            Item::Blueprint(b) => {
                for m in &b.methods {
                    fold_fn_fact(db, text, Some(&b.name), &m.name);
                }
            }
            Item::Extension(e) => {
                for m in &e.methods {
                    fold_fn_fact(db, text, None, &m.name);
                }
            }
            _ => {}
        }
    }
}

/// S4 (§10): the whole-program TYPE surface — records, enums, contracts,
/// blueprints (resolved layouts), sorted. Bare-name type references are
/// program-wide (a module can name any record/blueprint without a `use`
/// edge), so every module's emitted code depends on every type's layout;
/// folding the surface into every ABI hash is the conservative sound
/// choice (a type edit recompiles all modules).
///
/// F31(a)+F31(b): the same bare-name argument covers `db.globals` (the
/// checker's `lookup` falls through to it with NO use edge, and the
/// referrer's IR bakes the global's EXACT slot type) and `db.extern_consts`
/// (folded as i64 literals into referrers' code). All three are folded
/// here, sorted, so an edit anywhere recompiles every module whose
/// lowered code consumed the old surface.
fn fold_global_type_surface(db: &CheckDb, text: &mut String) {
    let mut recs: Vec<(&String, &RecordInfo)> = db.records.iter().collect();
    recs.sort_by(|a, b| a.0.cmp(b.0));
    for (n, r) in recs {
        text.push_str(&format!("rec:{n}={}\n", canon(r)));
    }
    // F31(a): the global STORAGE surface — name + exact type.
    let mut globs: Vec<(&String, &Type)> = db.globals.iter().collect();
    globs.sort_by(|a, b| a.0.cmp(b.0));
    for (n, t) in globs {
        text.push_str(&format!("glob:{n}={}\n", canon(t)));
    }
    // F31(b): the foldable extern constants — name + VALUE (a changed C
    // constant must recompile every module that folded the old literal).
    let mut ecs: Vec<(&String, &i64)> = db.extern_consts.iter().collect();
    ecs.sort_by(|a, b| a.0.cmp(b.0));
    for (n, v) in ecs {
        text.push_str(&format!("ec:{n}={v}\n"));
    }
    let mut ens: Vec<(&String, &Vec<String>)> = db.enums.iter().collect();
    ens.sort_by(|a, b| a.0.cmp(b.0));
    for (n, vs) in ens {
        text.push_str(&format!("enm:{n}={}\n", canon(vs)));
    }
    let mut evs: Vec<(&String, &Vec<EnumVariantInfo>)> = db.enum_variants.iter().collect();
    evs.sort_by(|a, b| a.0.cmp(b.0));
    for (n, vs) in evs {
        text.push_str(&format!("ev:{n}={}\n", canon(vs)));
    }
    let mut cts: Vec<(&String, &ContractInfo)> = db.contracts.iter().collect();
    cts.sort_by(|a, b| a.0.cmp(b.0));
    for (n, c) in cts {
        text.push_str(&format!("ct:{n}={}\n", canon(c)));
    }
    let mut bps: Vec<(&String, &BlueprintInfo)> = db.blueprints.iter().collect();
    bps.sort_by(|a, b| a.0.cmp(b.0));
    for (n, b) in bps {
        text.push_str(&format!("bp:{n}={}\n", canon(b)));
    }
}

/// S4 (§10): the whole-program LAYOUT surface every module's emitted code
/// bakes in — the sorted vtable method list (+ `g`), and the sorted
/// devirt-no-override pairs: `(bp, method)` where the method exists on bp
/// non-abstract and no subclass overrides it — the exact direct calls
/// devirtualization lowers at every vcall site. A method whose slot moves,
/// or whose devirt verdict flips, recompiles every module.
pub fn global_layout_hash(db: &CheckDb) -> String {
    let mut text = String::new();
    text.push_str(&format!("g:{}|", db.vtable_methods.len()));
    text.push_str(&db.vtable_methods.join(","));
    text.push('|');
    let mut bps: Vec<&String> = db.blueprints.keys().collect();
    bps.sort();
    let mut pairs: Vec<String> = Vec::new();
    for bp in bps {
        let Some(info) = db.blueprints.get(bp) else {
            continue;
        };
        // The method names up the parent chain (a devirtualized call on bp
        // may target an inherited method). Over-inclusion is conservative:
        // a pair that never actually devirtualizes only ever recompiles.
        let mut chain: Vec<String> = Vec::new();
        let mut cur = Some(bp.clone());
        while let Some(name) = cur {
            if let Some(i) = db.blueprints.get(&name) {
                for m in &i.methods {
                    if !chain.contains(m) {
                        chain.push(m.clone());
                    }
                }
                cur = i.parent.clone();
            } else {
                break;
            }
        }
        for m in &chain {
            if info.abstract_methods.contains(m) {
                continue;
            }
            if crate::ir::has_overriding_subclasses(db, bp, m) {
                continue;
            }
            pairs.push(format!("{bp}::{m}"));
        }
    }
    pairs.sort();
    text.push_str(&pairs.join(","));
    text
}

/// S4 (§10): a module's ABI hash — canonical over its items' ABI surfaces
/// (bodies EXCLUDED — the cutoff), the per-fn derived facts, the global
/// type surface, and its direct dependencies' ABI hashes (sorted; the
/// chain makes the fold transitive). The module's identity is its
/// module_path — NEVER its DFS file id (AC1: a new `use` shifts ids but
/// must not invalidate a module's `.mo`).
pub fn mod_abi_hash(p: &Program, db: &CheckDb, dep_abis: &[String]) -> String {
    let mut text = String::new();
    text.push_str(&format!("mod:{}\n", p.module_path.join(".")));
    for item in &p.items {
        item_abi(item, false, &mut text);
        text.push('\n');
    }
    fold_fn_facts(p, db, &mut text);
    fold_global_type_surface(db, &mut text);
    let mut ds: Vec<&String> = dep_abis.iter().collect();
    ds.sort();
    for d in ds {
        text.push_str(d);
        text.push('\n');
    }
    crate::cache::canon_hash("modabi-v1", &text)
}

/// S4 (§10): a module's BODY hash — the ABI plus everything its emitted
/// `.mo` depends on: all fn/method/extension bodies + module statements,
/// the MonoSet instances it EMITS (linkonce_odr bodies derived from other
/// modules' templates — folding them keeps a template edit anywhere from
/// serving a stale instance here, independently of the use graph), the
/// global layout surface, and the gates/toolchain tail.
pub fn mod_body_hash(
    p: &Program,
    db: &CheckDb,
    abi: &str,
    mono: &crate::ir::MonoSet,
    opt_key: &str,
    triple: &str,
    clang: &str,
) -> String {
    let mut text = String::new();
    text.push_str(abi);
    text.push('\n');
    for item in &p.items {
        item_abi(item, true, &mut text);
        text.push('\n');
    }
    for m in &mono.bps {
        if let Some(inst) = db.instantiated.get(m) {
            text.push_str(&format!("monobp:{m}\n"));
            for meth in &inst.methods {
                fn_item_abi(meth, true, &mut text);
                text.push('\n');
            }
        }
    }
    for m in &mono.funcs {
        if let Some(inst) = db.instantiated_funcs.get(m) {
            text.push_str(&format!("monofn:{m}\n"));
            fn_item_abi(inst, true, &mut text);
            text.push('\n');
        }
    }
    text.push_str(&global_layout_hash(db));
    text.push('\n');
    text.push_str(&format!("{opt_key}|{triple}|{}|{}", crate::cache::clang_id(clang), crate::cache::compiler_id()));
    crate::cache::canon_hash("modbody-v1", &text)
}

/// S4 (§4/F25): the glue unit's hash — the module list in PROGRAM ORDER
/// (`index:modpath:abi` per module: the init call order and the init-fn
/// surface), the sorted declared-blueprint surface (the `@vtab_{cls}`
/// arrays' content), the global storage surface (the `@sn_g_*` lines),
/// root main's shape (the `@main` wrapper), and the gates/toolchain tail.
pub fn glue_hash(
    programs: &[Program],
    db: &CheckDb,
    abis: &[String],
    opt_key: &str,
    triple: &str,
    clang: &str,
) -> String {
    let mut text = String::new();
    for (i, p) in programs.iter().enumerate() {
        text.push_str(&format!(
            "{}:{}:{}\n",
            i,
            crate::ir::modpath_of(p),
            abis.get(i).map(|s| s.as_str()).unwrap_or("")
        ));
    }
    let mut bps: Vec<&String> = db
        .blueprints
        .iter()
        .filter(|(_, b)| !b.is_generic && b.size > 0)
        .map(|(n, _)| n)
        .collect();
    bps.sort();
    text.push_str(&format!("g:{}\n", db.vtable_methods.len()));
    for n in bps {
        let b = &db.blueprints[n];
        text.push_str(&format!(
            "vtab:{n}|parent:{:?}|methods:{}|size:{}\n",
            b.parent,
            b.methods.join(","),
            b.size
        ));
    }
    let mut names: Vec<&String> = db.globals.keys().collect();
    names.sort();
    for name in names {
        if db.global_pools.contains_key(name) || db.lcell_globals.contains_key(name) {
            text.push_str(&format!("slot:{name}:ptr\n"));
        } else if let Some(t) = db.globals.get(name) {
            let (lt, init) = crate::ir::global_slot(db, t);
            text.push_str(&format!("slot:{name}:{lt}:{init}\n"));
        }
    }
    let mut pmodes: Vec<(&String, &GlobalPoolMode)> = db.global_pools.iter().collect();
    pmodes.sort_by(|a, b| a.0.cmp(b.0));
    for (n, m) in pmodes {
        text.push_str(&format!("poolmode:{n}:{m:?}\n"));
    }
    let mut lcs: Vec<(&String, &i64)> = db.lcell_globals.iter().collect();
    lcs.sort_by(|a, b| a.0.cmp(b.0));
    for (n, k) in lcs {
        text.push_str(&format!("lcell:{n}:{k}\n"));
    }
    for p in programs {
        if p.file != 0 {
            continue;
        }
        for item in &p.items {
            if let Item::Fn(f) = item {
                if f.type_params.is_empty() && f.name == "main" {
                    text.push_str(&format!("main:{}\n", f.ret.is_none() as u8));
                }
            }
        }
    }
    text.push_str(&format!("{opt_key}|{triple}|{}|{}", crate::cache::clang_id(clang), crate::cache::compiler_id()));
    crate::cache::canon_hash("glue-v1", &text)
}

/// Direct `use` edges between programs (target index per Use item, in
/// order, deduped).
fn program_dep_indices(programs: &[Program]) -> Vec<Vec<usize>> {
    programs
        .iter()
        .map(|p| {
            let mut deps = Vec::new();
            for item in &p.items {
                if let Item::Use(u) = item {
                    if let Some(i) = programs.iter().position(|q| q.module_path == u.path) {
                        if !deps.contains(&i) {
                            deps.push(i);
                        }
                    }
                }
            }
            deps
        })
        .collect()
}

/// S4 (§10): every program's ABI hash, dependencies first (post-order over
/// the use graph). Cycles (A uses B, B uses A — the loader parses each
/// file once but the Use items remain) break by contributing the
/// back-edge dep's RAW item surface (its ABI hash with no deps) —
/// over-folding inside an SCC only ever recompiles more.
pub fn module_abis(programs: &[Program], db: &CheckDb) -> Vec<String> {
    let deps = program_dep_indices(programs);
    let mut memo: Vec<Option<String>> = vec![None; programs.len()];
    let mut in_progress = vec![false; programs.len()];
    for i in 0..programs.len() {
        abi_of(i, programs, db, &deps, &mut memo, &mut in_progress);
    }
    memo.into_iter()
        .map(|m| m.expect("abi computed for every program"))
        .collect()
}

fn abi_of(
    i: usize,
    programs: &[Program],
    db: &CheckDb,
    deps: &[Vec<usize>],
    memo: &mut Vec<Option<String>>,
    in_progress: &mut Vec<bool>,
) -> String {
    if let Some(a) = &memo[i] {
        return a.clone();
    }
    if in_progress[i] {
        // Back-edge: fold the raw item surface (no deps of its own).
        return mod_abi_hash(&programs[i], db, &[]);
    }
    in_progress[i] = true;
    let mut dep_abis = Vec::new();
    for &d in &deps[i] {
        dep_abis.push(abi_of(d, programs, db, deps, memo, in_progress));
    }
    in_progress[i] = false;
    let a = mod_abi_hash(&programs[i], db, &dep_abis);
    memo[i] = Some(a.clone());
    a
}

/// S4 (§7/F8): the MonoSet of ONE program — the monomorphized instances
/// its lowered unit must carry.
///
/// * seeds: the `New`/`Decl` type-argument sites in its items, plus every
///   `resolved_calls` value keyed by a span in its file that is a mono key
///   (`db.instantiated` / `db.instantiated_funcs` — method-shaped values
///   `{mono}::{m}` count via their prefix);
/// * closure: each instance's body's edges — the instance body carries the
///   TEMPLATE's file, so every mono fn called from ANY site in that file
///   joins the set (a documented superset of the instance's own calls;
///   instances are `linkonce_odr`, so over-inclusion is CORRECT — the
///   linker dedups — while under-inclusion would be a link error).
pub fn mono_set_for(p: &Program, db: &CheckDb) -> crate::ir::MonoSet {
    let mut set = crate::ir::MonoSet::default();
    let mut work: Vec<(bool, String)> = Vec::new();
    for item in &p.items {
        match item {
            Item::Fn(f) => {
                for s in &f.body {
                    collect_mono_sites_stmt(s, db, &mut set, &mut work);
                }
            }
            Item::Blueprint(b) => {
                for m in &b.methods {
                    for s in &m.body {
                        collect_mono_sites_stmt(s, db, &mut set, &mut work);
                    }
                }
            }
            Item::Stmt(s) => collect_mono_sites_stmt(s, db, &mut set, &mut work),
            _ => {}
        }
    }
    for ((file, _, _), key) in &db.resolved_calls {
        if *file != p.file {
            continue;
        }
        if db.instantiated_funcs.contains_key(key) {
            if set.funcs.insert(key.clone()) {
                work.push((false, key.clone()));
            }
        } else if let Some((bp, _)) = key.rsplit_once("::") {
            if db.instantiated.contains_key(bp) && set.bps.insert(bp.to_string()) {
                work.push((true, bp.to_string()));
            }
        }
    }
    // Precomputed per-file mono call tables (the closure's edge lookup).
    let mut fn_calls_by_file: HashMap<u32, Vec<&String>> = HashMap::new();
    let mut bp_calls_by_file: HashMap<u32, Vec<&str>> = HashMap::new();
    for ((file, _, _), key) in &db.resolved_calls {
        if db.instantiated_funcs.contains_key(key) {
            fn_calls_by_file.entry(*file).or_default().push(key);
        } else if let Some((bp, _)) = key.rsplit_once("::") {
            if db.instantiated.contains_key(bp) {
                bp_calls_by_file.entry(*file).or_default().push(bp);
            }
        }
    }
    while let Some((is_bp, key)) = work.pop() {
        let tfile: u32;
        if is_bp {
            let Some(inst) = db.instantiated.get(&key) else {
                continue;
            };
            tfile = inst.span.file;
            for m in &inst.methods {
                for s in &m.body {
                    collect_mono_sites_stmt(s, db, &mut set, &mut work);
                }
            }
        } else {
            let Some(inst) = db.instantiated_funcs.get(&key) else {
                continue;
            };
            tfile = inst.span.file;
            for s in &inst.body {
                collect_mono_sites_stmt(s, db, &mut set, &mut work);
            }
        }
        // Call edges out of the template's file (the instance body's call
        // sites live there) — a sound superset of this instance's own.
        if let Some(keys) = fn_calls_by_file.get(&tfile) {
            for k in keys {
                if set.funcs.insert(k.to_string()) {
                    work.push((false, k.to_string()));
                }
            }
        }
        if let Some(bps) = bp_calls_by_file.get(&tfile) {
            for b in bps {
                if set.bps.insert(b.to_string()) {
                    work.push((true, b.to_string()));
                }
            }
        }
    }
    set
}

/// The read-only mono-site walker — the same statement shapes as collect's
/// `walk_stmt_for_mono`, but it only NAMES instances (they were already
/// instantiated by the collect walk; the lowering must find them in the
/// db). Newly added instances are pushed to `work` for closure expansion.
fn collect_mono_sites_stmt(
    s: &Stmt,
    db: &CheckDb,
    set: &mut crate::ir::MonoSet,
    work: &mut Vec<(bool, String)>,
) {
    match s {
        Stmt::New { ty, type_args, .. } if !type_args.is_empty() => {
            let m = mono_name(ty, type_args);
            if db.instantiated.contains_key(&m) && set.bps.insert(m.clone()) {
                work.push((true, m));
            }
        }
        Stmt::Decl { ty: Some(TypeAst::Generic(name, args)), .. } => {
            let m = mono_name(name, args);
            if db.instantiated.contains_key(&m) && set.bps.insert(m.clone()) {
                work.push((true, m));
            }
        }
        Stmt::If { then_body, else_ifs, else_body, .. } => {
            for s in then_body {
                collect_mono_sites_stmt(s, db, set, work);
            }
            for (_, b) in else_ifs {
                for s in b {
                    collect_mono_sites_stmt(s, db, set, work);
                }
            }
            if let Some(b) = else_body {
                for s in b {
                    collect_mono_sites_stmt(s, db, set, work);
                }
            }
        }
        Stmt::While { body, .. }
        | Stmt::ForIn { body, .. }
        | Stmt::Defer { body, .. }
        | Stmt::ErrDefer { body, .. }
        | Stmt::Region { body, .. }
        | Stmt::NurseryBlock { body, .. }
        | Stmt::Frozen { body, .. }
        | Stmt::Unfrozen { body, .. }
        | Stmt::SpawnBlock { body, .. }
        | Stmt::GoroutineBlock { body, .. }
        | Stmt::LockBlock { body, .. } => {
            for s in body {
                collect_mono_sites_stmt(s, db, set, work);
            }
        }
        Stmt::Guard { else_body, .. } => {
            for s in else_body {
                collect_mono_sites_stmt(s, db, set, work);
            }
        }
        Stmt::ForCount { init, step, body, .. } => {
            collect_mono_sites_stmt(init, db, set, work);
            collect_mono_sites_stmt(step, db, set, work);
            for s in body {
                collect_mono_sites_stmt(s, db, set, work);
            }
        }
        Stmt::Match { arms, default, .. } => {
            for (_, b) in arms {
                for s in b {
                    collect_mono_sites_stmt(s, db, set, work);
                }
            }
            if let Some(b) = default {
                for s in b {
                    collect_mono_sites_stmt(s, db, set, work);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int_expr(c: i64) -> Expr {
        Expr {
            kind: ExprKind::Int(c),
            span: Span::dummy(),
        }
    }

    fn bin(op: BinOp, l: Expr, r: Expr) -> Expr {
        Expr {
            kind: ExprKind::Binary {
                op,
                lhs: Box::new(l),
                rhs: Box::new(r),
            },
            span: Span::dummy(),
        }
    }

    fn fact_of(e: &Expr) -> Option<LocalFact> {
        local_fact_of(e, &HashMap::new(), &HashSet::new())
    }

    /// Z0.2 (FINAL_BRIEF_V2.md P0, the wrapping-vs-ℤ hole): the fact folder
    /// must agree with the DBM's saturating-ℤ semantics — folds that overflow
    /// drop the fact (the no-overflow premise cannot be established), never
    /// produce a wrapped constant the solver would discharge or refute on
    /// false grounds.
    #[test]
    fn local_fact_folding_is_checked_not_wrapping() {
        // In-range folds still produce Known facts.
        assert!(matches!(
            fact_of(&bin(BinOp::Add, int_expr(2), int_expr(3))),
            Some(LocalFact::Known(5))
        ));
        assert!(matches!(
            fact_of(&bin(BinOp::Sub, int_expr(2), int_expr(5))),
            Some(LocalFact::Known(-3))
        ));
        assert!(matches!(
            fact_of(&bin(BinOp::Mul, int_expr(4), int_expr(5))),
            Some(LocalFact::Known(20))
        ));
        assert!(matches!(
            fact_of(&bin(BinOp::Div, int_expr(7), int_expr(2))),
            Some(LocalFact::Known(3))
        ));
        // Overflow drops the fact — the wrapping fold used to return
        // Known(-2) for i64::MAX * 2 and Known(i64::MIN) for MAX + 1.
        assert!(fact_of(&bin(BinOp::Add, int_expr(i64::MAX), int_expr(1))).is_none());
        assert!(fact_of(&bin(BinOp::Sub, int_expr(i64::MIN), int_expr(1))).is_none());
        assert!(fact_of(&bin(BinOp::Mul, int_expr(i64::MAX), int_expr(2))).is_none());
        // Division hazards: by zero, and i64::MIN / -1 (the division
        // overflow the wrapping fold silently produced).
        assert!(fact_of(&bin(BinOp::Div, int_expr(1), int_expr(0))).is_none());
        assert!(fact_of(&bin(BinOp::Div, int_expr(i64::MIN), int_expr(-1))).is_none());
    }
}
