# P2 CONTEXT_MAP — proof-kernel Phase 1 (deep context map)

**Goal (verbatim from the task):** *build Track 2 P2 — the strict proof kernel core cut per approch/rattle_lab/proposals/v2_01_cert_kernel.md + FINAL_BRIEF_V2.md P2: (a) certificate EMITTERS recording how each contract obligation was discharged/refuted (predecessor-walk witnesses, negative-cycle counterexamples) at the DBM verdict sites; (b) a small closure-free strict KERNEL (cert.rs) that re-checks certificates offline, trusting nothing the generator lists (re-deriving the assumption set from the certificate's own tree); (c) 'snc verify' re-checking 100% of shipped discharges; (d) a content-keyed proof store rendering as sn.proof.toml with stable_since versioning; (e) the planted-bug corpus (the M3 join mutation, 0/9 caught today -> must be 9/9) + the fuzz CI gate (the existing dbm.rs oracle) IN THE SAME CUT.*

**Repo state mapped:** HEAD `d71ae55` (post-S0.3-split, post-S4), `snc 0.3.1`, rust-version 1.97.

## KEY RULINGS FROM THE SEED SPEC (v2_01_cert_kernel.md, read in full — 225 lines)

**Certificate format (TOML [proof] record):**
```toml
[proof]                        # kind = proof; status = proven
oid          = "sha256:9a41..."   # SHA-256(canonical NormForm || signature digests)
version      = 1
site         = "entry|exit|call"
verdict      = "discharged|refuted"
atom         = { i = 2, j = 1, c = -5, op = "le", formula = "x - y <= -5" }
assumptions  = [ {kind="seed", src="sha256:<oid>", i,j,c}, {kind="ctx",...}, {kind="fact",...}, {kind="axiom",...} ]
witnesses    = [ { zone = "sha256:<oid>", path = [0, 2, 2] } ]  # indices into assumptions
cycle        = [0, 1, 3]    # refuted only: closed walk over assumptions+atom edge, sum < 0
```

**Per-verdict coverage:** Fold -> constant witness (kernel re-folds); Le/Lt/Ge/Gt -> one path; Eq -> TWO paths (the two implies); Refuted -> cycle + assignment w[v]=d[v][0] self-checked; Ne/non-convex/3+-var -> Degraded, NO certificate. Exit case: one witness per operand zone (witness-cover completeness).

**The kernel algorithm (7 steps, in order):**
1. Parse + canonical-order check (sorted fields, bit-identical bytes — the finish() context projection iterates a HashMap so the emitter must sort)
2. Re-derive the OID — re-render the canonical formula from the tree's atom and SHA-256 it
3. **Re-derive the assumption set from the tree — the kernel does NOT trust the cert's assumptions list** — re-seed the edges the same way the generator collected them (contract_collect_fn requires/ensures, LocalFact walk, Tier-D mod axiom, result bindings, caller-context projection — the same SiteSolver.edges flow); the cert's assumption list must match the re-derived set exactly
4. Per witness: indices in bounds, every edge in the re-derived set, endpoints telescope i->...->j, saturating sum <= c
5. Per cycle: walk closes, membership in re-derived set + atom edge, saturating sum < 0
6. Witness-cover completeness for joined contexts — one passing witness per operand zone
7. **The count cross-check as hard invariant**: certificates emitted == verdicts computed; Discharged without a cert = generator silence = open goal (E1203); a cert with no verdict = **E1206**. Kernel cost O(|edges| + sum|paths|) — no closure, no memo, no verdict logic.

**OID scheme:** SHA-256(canonical NormForm || involved signature digests) — content-keyed, never a body digest, never a name, never a file. Context/assumption-set OIDs hash the SORTED FINITE CELLS of the seeded matrix (the ZoneMemo key made cryptographic). Two-hash-regimes: cache.rs FNV-1a-64 stays build-cache-only.

**The store:** ONE store, no second artifact store; pre-BEDROCK the identical bytes are a record body in the plain sn.proof.toml file; BEDROCK proof-kind gate validation = digest match + status monotone raw<watched<evidenced<proven — the kernel IS the validate hook.

**Gates:** `snc --certify` runs the kernel on every emitted certificate, refuses the build on any kernel event — exit-0-or-nothing; default builds unchanged (opt-in). `snc verify <file>` re-checks standalone and exits 1 with E1206 naming the edge and the failing sum; ships in the same cut.

**E-code working set:** E0712 (already allocated: verified-fn proof failure); **E1206 = cert check failure — FREE (verified: full registry read, ecodes.rs:272-305, no E1206/07/08)**; E1202 (refutation counterexample payload — allocated at :287); E1203 (open goal — :288); E1205 (dropped pinned backstop — :290). E1204 exists ("Unproven guard") — do NOT collide.

**The economics:** demoted from trusted: closure + implies + conjoined + join + memo (~96 ln) + the verdict reduction (~150 ln) = ~250 lines deposed vs ~700 kernel lines added — the trust base shrinks by auditable shape (no fixpoint, no in-place mutation, no memoization). Kernel O(|edges| + sum|paths|); bench numbers at bench/RESULTS_CONTRACT.md:26-33 (closure50 235us, closure100 1.68ms, memo_hit 4ns, atom_test 2ns).

**What merged in:** i1 CERT-KERNEL (format, kernel algorithm, E1206, --certify phasing, forge-test demo) + h1 ECONOMICS (trust accounting, snc verify + check_only precedent, HashMap-sort determinism, per-branch join witness design) + h3 TRUST RUNGS (ladder report as rendering, kernel-outside-cache.rs invariant, the corrected M1/M2/M3 mutation ledger) + i3 LADDER (de-scoped to check-record counting + site_ids + E1205).

**What it explicitly does NOT do:** zero new language syntax; ONE extractor path (proof_corpus.rs + Dbm::close_traced() hook — i1's pivot-trace-in-close() and h1's private extractor were deleted as duplicates); no second kernel; no new BEDROCK kinds; no artifact.rs/BEDROCK; no Phase-4 seal/CERTIFIED/telemetry; NO completeness gain (Tier-N stays E0701; Ne stays degraded; the kernel certifies atoms, never progress); Degraded atoms keep their exact current runtime path (nothing to certify).

## KEY CODE ANCHORS (all re-read at HEAD d71ae55, post-split)

### dbm.rs (445 lines, UNCHANGED from spec anchors)
- INF = i64::MAX/8 at :47; Dbm{n, d: Vec<i64>} :52-55; idx :68-70; top :60-66
- close() FW loop **:90-120** (improving triples at :107 discard k — THE PRED-WALK GAP); is_empty() :125-127 (0..n scan = deterministic refutation start vertex); implies :132-134; conjoined :140-145 (clone+seed+close); join **:174-186 (THE M3 TARGET — pointwise max; mutating .max to .min at :178 is the planted bug)**; ub/lb :191-200
- ZoneMemo :210-232 — key = pre-closure seeded matrix Vec<i64>; close() :222; the fuzz oracle **:246-309** (LCG :240-243, 40 iters, brute-force reference, 3 properties)
- Companion tests: dbm_emptiness_is_negative_diagonal ~:332-362; **dbm_intersect_exact_join_overapproximates :374-430 (the ONLY in-tree M3 catcher today)**; zone_memo_hits_the_closed_zone ~:432-445
- **close_traced() gap:** close() records nothing; the emitter needs pred[i][j]=k on improving triples (~40 LOC opt-in); SiteSolver.edges holds the seed set but is DRAINED in finish() (contracts.rs:1123)

### check/contracts.rs (1899 lines, all spec anchors re-mapped)
- SiteSolver struct :766-777 (context, facts, int_params, list_params, allow_result, vmap, names, **edges: Vec<(usize,usize,i64)> :777** — drained in finish() **:1123**); context projection iterates 2 HashMaps **:1112-1122** (the canonical-sort fix site); edges populated only in resolve() ~:917-1075
- SiteAtom enum :1235 (Cmp{l,r,op} / Fold(Option<bool>)); NormForm :719-723
- **contract_verdict :1243-1311** — THE CHOKE POINT: Fold arms :1247-1249; constant fold :1255-1272; Eq two-edge :1277-1298; Ne degraded :1299; implies/conjoined :1297/:1299; edge_index/form_edge :1313-1396
- contract_ensures_pass **:1436-1601**: entry zone + shared SiteSolver; sites resolved ~:1460-1490; base zone = sv.finish() ~:1493; per-site z.seed(ridx,vi,k) + z.seed(vi,ridx,-k) **:1495-1515**; z = memo.close(z) **:1516**; joined = j.join(&z) **:1518**; GoalRecord push :1530 (name :1531); Discharged arm silent **~:1571**
- contract_check_call_site **:1671-1899**: caller ctx :1683-1697; subst ~:1700-1721; sv :1734; zone=sv.finish() ~:1742; memo close **~:1746**; verdict ~:1770; gname :1777; dedupe :1784+; site_checks keyed by span ~:1888
- contract_build_ctx **:410-465**: facts walk, returns, entry zone build, memo close **:448**; callers collect.rs:944/946/947-957
- local_fact_of ~:657-706 (checked_* — **Z0.2 FIXED**, FINAL_BRIEF_V2 stale); axiom_mod_edges :851-911; seed_atom_edges ~:1065-1103

### check/mod.rs (1953 lines)
- GoalRecord :256-276; goal_report :454; contract_key :1170-1175; fn_contract_ctx :445; contract_zone_memo :466; modhash gate :1887-1890

### ecodes.rs (697 lines)
- REGISTRY_VERSION "1" :29; STABLE_SINCE "0.3.1" :32; E-code struct ~:52-70; allocated band :272-305 (E0712 :275, E1202 :287, E1203 :288, E1204 :289, E1205 :290 — **E1206 FREE**); self-tests ~:620-697

### main.rs (505 lines)
- Cmd enum :60; LlmDump :118-137; --gate=contracts exit ladder :359-378 (REFUTED -> ExitCode::from(2) :362-365); check_only precedent driver.rs:168-195

### The 9 goldens (grep "contract" in golden.rs — the M3 census)
1. contract_draw :154 — **TRAIT-ONLY, NO DBM atoms — the honest M3 gate is 8/8 + #1 documented out-of-scope** (grep artifact)
2. contract_discharge :2318 — all Discharged (loop-index-vs-len, call-chain, ensures, mod axiom)
3. contract_degrade_warn_verbatim :2338 — Tier-L + Tier-D degrades
4. contract_degrade_refuted_fail_verbatim :2372 — REFUTED via implies
5. contract_ensures_degrade_fail_verbatim :2401 — ensures degrade (coefficient-2, octagon rung)
6. contract_e0701_product_verbatim :2430 — Tier-N product
7. contract_e0701_quotient_verbatim :2455 — Tier-N quotient
8. contract_nonlinear_degrade_verbatim :2478 — Tier-N plain-fn degrade
9. contract_nonlinear_fail_verbatim ~:2500 — Tier-N + [E-0702]
- M1 (implies->true) still fails >=3 of the 9 (the corrected ledger); M3 (join min) = 0/9 today

### wasm32 gating
- lib.rs:1-15 UNGATED: ast, check, dbm, diag, ecodes, lexer, parser, span, token, types, wasm_emit
- lib.rs:17-34 GATED: cache, driver, fmt, ir, llvm, lsp, pkg, test, translate
- modhash precedent (mod.rs:1884-1890): one #[cfg(not(wasm32))] gate for a whole check-side module
- cert.rs = pure math + SHA-256 — can stay ungated; proof_corpus.rs (emitters + store) gate like modhash; snc verify is native-only (main.rs)

## RISKS / OPEN QUESTIONS (Phase 2 must rule)

1. **--certify x deps_fast_path**: post-S3/S4, driver.rs:~271-349 serves warm builds with NO check pass — --certify must bypass the fast path (the --coverage precedent) or re-verify the persisted store on hits
2. **Store contract underspecified between three texts**: truncate-then-write vs write_atomic; per-build vs accumulating; .sn/sn.proof.toml path — Phase 2 must rule
3. **M3 gate target**: 8/8 honest + contract_draw documented (it exercises no atoms, cannot produce certs) — re-brief says 9/9; the honest CI gate is 8/8 + the #1 exclusion documented in the test
4. **Eq-refuted cert shape**: the cycle over assumptions U atom edge where the Eq atom edge is TWO edges — under-specified in the format
5. **Kernel independence level**: re-derive from CheckDb tables (cheap, already computed) vs re-walk the AST (stronger independence, duplicates the trusted front half) — v2_01 says "the same walk the generator used" but reusing the generator's tables weakens "trusting nothing"
6. **sha2 already a dep** (Cargo.toml:14-17) — drop the vendoring plan; toml absent (hand-render per spec, or add dep — Phase 2)
7. **Emitter data destroyed before verdict**: sv.edges drained at contracts.rs:1123; provenance tags (seed/ctx/fact/axiom) don't exist — the emitter must snapshot + tag BEFORE finish()
8. **ZoneMemo key canonicalization**: the memo key is row-major Vec<i64> — the OID must sort finite cells before hashing
