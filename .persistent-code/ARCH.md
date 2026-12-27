# ARCH — S4 per-module incremental compilation (v4 FINAL — F21-F30 folded)

Base: `9629d5a`. Anchors: `.persistent-code/CONTEXT_MAP.md`. History:
v2 design → critique round 1 (F1-F20, NO-GO) → v3 → critique round 2
(F21-F25 new, F1-F20 confirmed landed, NO-GO: "fold into v4 and the
design is implementable") → **this v4**. Deltas vs v3 are marked [F2x].

## Determinism layer

1. **Symbols**: module free fns `sn_f_{modpath}__{name}` (root = `root`;
   root `main` keeps `sn_fn_main`); mono free-fn instances
   `sn_f_mono_{mono_name}`; bp methods unchanged `sn_m_{bp}_{m}`. Shared
   `enum NameCtx<'a> { Module(&'a [String]), Mono }` at all THREE sites
   (`collect.rs:1198`, `fn_lower.rs:169`, `ir/mod.rs:293`); `main` in
   the Module arm; `@symbol` verbatim. Bare-name registration stays the
   single first-DFS site. Collect hard-errors duplicate `module_path`.
2. **Strings**: `@.str.{fnv1a64(bytes)}_{len}` `linkonce_odr
   unnamed_addr constant`, all push sites through `Cx::intern` (returns
   the symbol), emitted per module in sorted name order.
3. **Type ids** [F1]: `type_id = (fnv1a64(mono_or_decl_name) as i64) | 1`
   at `collect.rs:400`/`:696`; generic templates keep `type_id: 0`.
4. **Vtables**: post-collect normalization (sort `vtable_methods`,
   re-index `method_slots`, assert `slots[methods[i]] == i`) between
   `collect()` and the first Checker pass. Declared `@vtab_{cls}` in
   glue (sorted, external, width `g`); `@vtab_{mono}` linkonce_odr in
   each referring module. **[F25] Glue hash folds the module list in
   PROGRAM ORDER (`index: modpath: abi` per module)** + sorted declared-
   blueprint surface + global storage surface.
5. **Init — two-phase glue** [F23 — BLOCKER fix]: each module emits
   `@sn_init_mod_{mod}()` as ONE function with an internal two-phase
   structure? NO — precisely: glue's `@sn_init_globals()` calls, in
   order: (phase 1) every module's `@sn_init_pools_{mod}()` — the
   module's global_pools + lcell_globals construction (each module's
   own sorted names); (phase 2) every module's `@sn_init_mod_{mod}()`
   stmt execution — both phases in PROGRAM order, preserving today's
   pools-before-any-stmt semantics exactly (`fn_lower.rs:75-116`).
   Per-module done-flags on the stmt phase make `raw_init_globals()`
   re-entry idempotent per module; **[F27] pin with a test that calls
   `raw_init_globals()` twice and asserts no double-construction.**
   Global STORAGE stays in glue (bare `@sn_g_{name}`, external).
6. **Child-fn naming — one shared ordinal per owning function** [F22 —
   BLOCKER fix]: lambda/spawn/owndrop names =
   `sn_lambda_{owner_llvm}_{ordinal}` etc. where `ordinal` comes from a
   SINGLE `Cell<u64>` PER OWNING TOP-LEVEL FUNCTION, shared by
   reference through the ENTIRE child-Cx subtree (child Cxs clone the
   counter reference — never restart it). `sym_key` (owner llvm)
   propagates to nested Cxs; `fn_key` stays bare/empty for
   `lane_assignment`. **[F26] asclos wrappers are `private` — PERIOD**
   (intra-module refs, per-module copies never collide); they do NOT
   inherit linkonce_odr. Lambda/spawn/owndrop children of linkonce_odr
   instances DO inherit linkonce_odr.
7. **Monomorphization**: `MonoSet(A)` = transitive closure: seeds =
   instances referenced from A's items + `resolved_calls` (span.file ==
   A's file) resolving to mono keys; closure over instance-body call
   edges via template-file span lookups; sorted emission; instances +
   their lambda/spawn/owndrop children linkonce_odr. **[F29] INVARIANT:
   default-param instantiations register under the TEMPLATE's file
   spans — the template's module seeds and emits them; caller-file
   "fixes" would orphan them (F2-class link error). Do not change.**
8. **Per-module external block** [F24 — SHOULD-FIX]: the emitted-text
   scan (via `defined_fn_name`) only ENUMERATES referenced-but-undefined
   `@names`; the block's LINES come from the db: `db.funcs` (FuncSig →
   `declare {rty} @name({params})`, mirroring `fn_lower.rs:6-19`),
   `db.globals`/`db.records` (`@x = external global {exact-type}`),
   `g = db.vtable_methods.len()` for `@vtab_c = external constant [g x
   ptr]`. Glue declares `sn_fn_main` + every `sn_init_mod_*` +
   `sn_init_pools_*`; glue globals drop `internal`.
9. **DbgInfo** [F12]: `lower_module` file table = only files its
   emitted functions reference, first-use order.

## Cutoff layer

10. **Hashes**: `mod_abi_hash` = canonical over EVERY item's ABI
    surface (FnItem full attrs incl. requires/ensures/export_name/
    symbol_name/is_async/is_static/is_abstract/access/verified/defaults/
    type_params; Extension sigs; Extern funcs+structs+const VALUES+libs;
    Record/Enum/Contract/Blueprint; Decls) + per-fn scc_accum_params +
    pinned_lane_req + wave_pure bit + direct dep abi hashes. Bodies
    EXCLUDED. `mod_body_hash` = abi + all non-generic fn bodies + method
    bodies + extension bodies + module stmts + **`global_layout_hash`**
    (sorted vtable_methods + `g` + sorted devirt-no-override pairs) +
    `opt_key` + `triple` + `clang_id` + `compiler_id`.
11. **`.mo` store**: `<mod_body_hash>.mo` + `<glue_hash>.mo` + `.moll`
    text sidecars; prune aux `("mo", KEEP_MO=64)` counting sidecars;
    prune once per scope join. **[F28] module `clang -c` compiles add
    `-ffunction-sections -fdata-sections` (makes `--gc-sections`
    effective on ELF; harmless on macOS)**; the link keeps
    `-Wno-override-module` + dead_strip/gc-sections; verification
    matrix includes "dead_strip keeps vtab-referenced methods" (vtab
    entries are live references).
12. **Pipeline**: `.deps` fast path → load → check → **link_libraries +
    fingerprint + content-get ABOVE lower** (files+db+opt_key exist
    post-check; `can_link` = root file has a non-generic `main`;
    **[F30] the reordered content-HIT path returns empty `cov_slots`**
    — non-coverage cov is empty anyway) → on miss: per-module {abi,
    body} hashes + glue hash → dirty = `.mo` miss → pre-warm `.rto` →
    parallel `thread::scope` (each spawned thread FIRST sets cov/
    lane_inline/lane_poison/dbg/ALGEBRAIC_ENUMS from a LowerGates
    snapshot) → per dirty module: lower_module → emit .ll → `clang -c`
    → mo_put(+.moll) → link glue.mo + .mo's + (`.rto` unless
    `--no-runtime`) + libs → binary → **merged whole-program `.ll` for
    cache::put** (see 13) → `cache::put` + `put_deps`. Whole-program
    paths (`--emit-llvm`, coverage, wasm, `snc debug`) use `lower()`
    unchanged.
13. **`IrModule::merge` semantics** [F21 — BLOCKER fix, specified]:
    functions concatenated glue-first. Globals: exact-duplicate
    linkonce_odr lines (strings, `@vtab_{mono}`) dedup keep-first;
    module external declare/decl lines DROPPED when the name is defined
    anywhere in the merge (mirror the `llvm.rs:38-52` defined-scan);
    glue's `@sn_g_*` external. DWARF: cumulative id renumber — each
    source DbgInfo gets a base offset; `files/subs/tys/lines/cu` shift;
    every `, !dbg !N` attachment rewritten per function text; ONE
    unified DICompileUnit. `has_main/main_ret_void/wasm_*` from glue;
    the strings table is empty (content-addressed globals ride
    `globals`). **Documented consequence [F30]: the merged `.ll` and
    `lower()`'s `.ll` share one content fp and are NOT byte-equal —
    valid and equivalent; warm `--emit-llvm` after a native build serves
    the merged text.**
14. **ir API**: `lower()` unchanged; new `lower_module(program, db,
    files, mono: &MonoSet, gates: &LowerGates) -> IrModule`,
    `lower_glue(programs, db, files) -> IrModule`, `IrModule::merge`.

## Verification design (SPEC + EVIDENCE.md)

Dimension verifiers post-implementation; cutoff test fail-provable;
benchmarks record the cross-module-inlining loss at `-O2` [F19];
**[F27] the raw_init_globals double-call test; [F28] the dead_strip-vtab
check; [F25] a glue-order test (swap two use lines → glue.mo
recompiles)**. **[F30] `fingerprint` keeps folding `f.id` for now**
(spurious miss → one all-`.mo`-hit relink on use-additions; dropping ids
is a follow-up once a lower()-side file-table equivalent lands).
