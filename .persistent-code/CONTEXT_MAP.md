# S4 CONTEXT MAP — Per-Module Incremental Compilation (Phase 1, deep context)

Repo: `/Users/asishsharma/programming/assembly` @ post-S0.3 split (compiler/src/check/{mod,stmt,expr,borrow,contracts,waves,collect}.rs,
compiler/src/ir/{mod,expr_stmt,call,ffi,fn_lower,lanes}.rs). Every line number below was re-read from the CURRENT split files.
All old single-file (check.rs / ir.rs) line numbers are dead; docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md's inline `ir.rs:NNN` references predate the split.

S4 goal (docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md §4.1–§4.2, `docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md:151-177`): (a) deterministic,
module-independent IR — canonical module-path function symbols replacing DFS-file-id mangling, content-addressed `@.str.<hash>` linkonce_odr constants, `@vtab_*` in
a small glue unit with SORTED slots, per-module `@sn_init_mod_<mod>()`, sorted monomorphization; (b) ModAbiHash/ModBodyHash cutoff →
per-module `clang -c` `.o` cache linked with glue + `.rto`.

---

## 1. SYMBOL MANGLING — every place an LLVM name is constructed

The name exists in TWO worlds that must stay in sync: `FuncSig.llvm` (call sites) and the `define` line (definitions). Today three
near-identical construction sites exist plus a dozen special-form sites.

- `compiler/src/types.rs:606-622` — `pub struct FuncSig` with `pub llvm: String` at `types.rs:608`. THE call-target field: every user-fn/extern/method call lowers as `@{sig.llvm}`. S4 must rewrite exactly this field (plus the definition side) or both.
- `compiler/src/check/collect.rs:1198-1209` — `fn_sig(f, bp, db)`, the CANONICAL mangling: `let llvm = if let Some(sym) = &f.symbol_name { sym.clone() } else if let Some(b) = &bp { format!("sn_m_{}_{}", b, f.name) } else if f.span.file > 0 { format!("sn_fn_m{}_{}", f.span.file, f.name) } else { format!("sn_fn_{}", f.name) };` then `FuncSig { name, llvm: llvm.replace('.', "_"), .. }` (1209). `f.span.file` is the DFS file id — the coupling S4 removes. Note `.replace('.', "_")` applies to the WHOLE string (prefix included).
- `compiler/src/ir/fn_lower.rs:159-177` — `lower_fn(f, db, bp, ...)`, the DEFINITION-side twin: same precedence (`symbol_name` > `sn_m_{bp}_{name}` > `sn_fn_m{f.span.file}_{name}` > `sn_fn_{name}`) at 169-177, then `define {rty} @{llvm_name}(...)` at `fn_lower.rs:330-335`. Must change in lockstep with fn_sig.
- `compiler/src/ir/mod.rs:293-299` — `lower()`'s THIRD copy: `let llvm_sym = ... else if p.file > 0 { format!("sn_fn_m{}_{}", p.file, ...) } else { format!("sn_fn_{}", ...) };` — used only for `wasm_exports.push((llvm_sym, exp_name))` (`ir/mod.rs:300-303`). Divergence hazard: computed from `p.file`, while `lower_fn` uses `f.span.file`; they agree only because spans carry the program's file id.
- `compiler/src/ir/mod.rs:289-292` — main's special case: `if p.file == 0 && f.name == "main" { has_main = true; main_ret_void = f.ret.is_none(); }`. Root-file `main` lowers as `sn_fn_main`.
- `compiler/src/llvm.rs:140` + `llvm.rs:144` — the `@main` wrapper hardcodes the callee: `call void @sn_fn_main()` / `%rc = call i64 @sn_fn_main()`. `compiler/tests/golden.rs:1065` asserts the literal string `sn_fn_main` in `snc debug` output.
- `compiler/src/ir/fn_lower.rs:6-19` — `lower_extern`: `let sym = f.symbol_name.clone().unwrap_or_else(|| f.name.clone());` (18) → `format!("declare {rty} @{}({})", sym, ...)` (19). Extern names are declaration-verbatim — NOT file-mangled.
- `compiler/src/check/collect.rs:818-821` — extern sig registration honors `@symbol`: `sig.llvm = f.symbol_name.clone().unwrap_or_else(|| f.name.clone());` (Extern arm `collect.rs:810-861`; `db.module_funcs.insert((p.file, ...))` 859, `db.funcs.insert(f.name.clone(), sig)` 860).
- `compiler/src/check/collect.rs:563` — contract-method llvm names: `llvm: format!("sn_ct_{}_{}", c.name, m.name)` (never defined; contract calls dispatch via vcall/vtable).
- `compiler/src/check/collect.rs:797` — extension sig: `sig.llvm = format!("sn_ext_{}_{}", key, m.name);`, key `{ext_key}::{m.name}` (802).
- `compiler/src/ir/fn_lower.rs:591-601` — `lower_ext_fn` definition side: `let llvm_name = format!("sn_ext_{}_{}", ext_key, f.name);` (601); dispatched from `ir/mod.rs:334-352`.
- `compiler/src/ir/fn_lower.rs:387-388` — `fn_as_closure`: `let tname = format!("sn_asclos_{}", sig.llvm);` — wrapper symbols DERIVED from `sig.llvm` (renames propagate automatically; they are `extra_fns` in the same module).
- `compiler/src/ir/fn_lower.rs:440-446` — lambda symbols: `static LAMBDA_SEQ: AtomicUsize` (440-441), id = `{fn_key}_{LAMBDA_SEQ.fetch_add}` (442-445), `sn_lambda_{id}` (446). Process-global counter — order-dependent; S4 must make these deterministic per module.
- `compiler/src/ir/expr_stmt.rs:1516-1522` — spawn bodies: `static SPAWN_SEQ` (1516-1517), `sn_spawn_{fn_key}_{seq}` (1518-1522). Same pattern.
- `compiler/src/ir/expr_stmt.rs:133-153` — own-drop closures: `static OWNDROP_SEQ` (133-134), `sn_owndrop_{seq}` (139); the body embeds `dsym` = the drop method's `sig.llvm`.
- `compiler/src/ir/expr_stmt.rs:1958-1969` — SuperCall: `funcs.get(&format!("{parent}::{method}"))` then `.unwrap_or_else(|| format!("sn_m_{parent}_{method}"))` (1969) — a FALLBACK hardcoding the method spelling with NO `.`-replacement; keep the sig path populated so it never fires.
- `compiler/src/ir/mod.rs:459-468` — vtable entries reference method symbols directly: `entries[i] = format!("ptr @sn_m_{}_{}", owner, m);` (464). Renaming methods without renaming this breaks every virtual call.
- `compiler/src/ir/call.rs:243` + `call.rs:249-251` — user-fn call sites: `call void @{}({})", sig.llvm` / `"{r} = call {} @{}({})", ..., sig.llvm` in `call_user_fn` (`call.rs:218`).
- `compiler/src/ir/call.rs:4-20` — main call dispatch: `db.resolved_calls.get(&(span.file, span.start, span.end))` → `db.funcs.get(&key)` → `sig` (is_extern → `ffi_call`, which uses `sig.llvm` at `ffi.rs:110-116`). Call targets NEVER re-derive names; they read `FuncSig.llvm`.
- `compiler/src/ir/call.rs:257-267` — `ident_call`: resolved_calls (incl. callee_span fallback) → `call_user_fn`; bare-name `funcs.get(n)` fallback 267-282.
- `compiler/src/ir/call.rs:301-303` — generic-call mono lookup: `let mono = mono_name(&template.name, &eff_args); if let Some(sig) = self.db.funcs.get(&mono)...call_user_fn`.
- `compiler/src/ir/call.rs:2476-2512` — `direct_method_call` (devirtualized): `call void @{sig.llvm}(...)` / `{r} = call {} @{sig.llvm}(...)` — purely `sig.llvm`.

### Keys vs names (the resolution plumbing S4's ModAbiHash must key off)

- `compiler/src/check/collect.rs:884-900` — module-fn registration: `let sig = fn_sig(f, None, db);` (884), `let mkey = format!("__mod_{}::{}", p.file, f.name);` (885), `db.module_funcs.insert((p.file, f.name...))` (894), `db.funcs.insert(mkey...)` (895), `db.funcs.entry(f.name).or_insert(sig)` (896), `db.fn_defs...push((p.file, mod_label, mkey))` (897-900). `mod_label` = `file#{n}` or `p.module_path.join(".")` (886-890).
- `compiler/src/check/expr.rs:1085-1098` — `resolve_fn_value`: same-module first (`format!("__mod_{}::{n}", self.cur_file)` at 1087), unique-def next (`defs[0].2`), bare name last.
- `compiler/src/check/expr.rs:1056-1083` — `resolve_module_path`: walks `a.b.c` member chains to a dotted key, looks up `self.imported_modules.get(&key)` (built in `check_programs_opts` from `db.module_files`).
- `compiler/src/check/expr.rs:1102-1115` — `check_call`'s qualified-module arm: `let mkey = format!("__mod_{target_file}::{name}");` (1114) + `resolved_calls.insert(...)` (1115).
- `compiler/src/check/expr.rs:1383-1401` — `ident_call`: same `__mod_{cur_file}::{n}` precedence (1387), ambiguity error (1391-1400), `resolved_calls.insert(..., key)`.
- `compiler/src/check/expr.rs:1259-1293` — generic fn call: `db.fn_templates.get(n)` (1259), inference, `instantiate_fn` + two `resolved_calls.insert` (mono key).
- `compiler/src/check/mod.rs:1095-1101` — `fn_summary_key(bp, name)`: `Some(b) => format!("{b}::{name}")`, else bare name. Feeds `FnBorrowSummary`, `lane_assignment`, `fns_with_owndrop`, lambda/spawn names.
- `compiler/src/check/mod.rs:1111-1117` — `contract_key(file, bp, name)`: `{b}::{name}` or `format!("__mod_{file}::{name}")` (1116) — same convention as `db.funcs` keys; consumed at `ir/fn_lower.rs:230-238` (`contract_entry`/`contract_exit` clones).

### Program.module_path

- `compiler/src/ast.rs:4-8` — `Program { file: u32, module_path: Vec<String>, items }`. `module_path` = dotted `use` path segments; EMPTY for the root entry file.
- `compiler/src/parser.rs:22-30` — `parse_program` constructs `Program { file, module_path: Vec::new(), items }`: the parser NEVER sets module_path.
- `compiler/src/driver.rs:1258-1305` — `load_recursive` assigns it: `let id = files.len() as u32;` (1280 — DFS file-id assignment: entry=0, then each `use` in source order, depth-first), `program.module_path = module_path;` (1283); initial call passes `Vec::new()`, recursion passes the `use` path.
- `compiler/src/check/collect.rs:550-555` — `collect()` records it: `if !p.module_path.is_empty() { db.module_files.push((p.file, p.module_path.clone())); }` (553) — CheckDb's only modpath table (`check/mod.rs:347`).
- `compiler/src/parser.rs:55-80` — `parse_fn_attrs` (`@export("...")`/`@symbol("...")`) → wired into FnItem at `parser.rs:35-42`. `@symbol` overrides the mangled name everywhere.
- `compiler/src/parser.rs:169-172` — dotted fn names: `fn a.b` → `name = format!("{name}.{vname}")`; every mangling site `replace('.', "_")`es it.

### Blueprint method symbols

- Built ONLY via `fn_sig(m, Some(bp), db)` → `sn_m_{bp}_{method}`: at declaration (`collect.rs:975-980`, sig under `{b.name}::{m.name}`), and for mono instances (`collect.rs:408-411`: `fn_sig(m, Some(mono.clone()), db); ... db.funcs.insert(format!("{}::{}", mono, m.name), sig);`). Static factory `create` key `format!("{resolved}::create")` (`ir/expr_stmt.rs:963`).
- Method call resolution: `lookup_blueprint_method` walks `format!("{c}::{m}")` up the parent chain (`ir/call.rs:2405-2415`).

---

## 2. STRING CONSTANTS — the IrModule strings table

- `compiler/src/ir/mod.rs:21-35` — `pub struct IrModule { strings, functions, has_main, main_ret_void, globals, wasm_exports, wasm_imports, cov, dbg }`. `strings` (22) is a single module-wide, push-order-indexed `Vec<String>` — the global sequential table S4 replaces with content-addressed linkonce_odr.
- `compiler/src/ir/mod.rs:242` — `let mut strings = Vec::new();` in `lower()`; threaded `&mut` through every lower_* call; `Cx.strings` at `ir/mod.rs:173`.
- `compiler/src/llvm.rs:58-63` — EMISSION: `for (i, lit) in module.strings.iter().enumerate() { ... "@.str.{i} = private unnamed_addr constant [{n} x i8] c\"{esc}\"" }`. The id is the Vec INDEX — inserting one literal in module A shifts every later `@.str.N`.
- `compiler/src/llvm.rs:229-246` — `llvm_escape`: byte escapes + trailing `\00` (NUL-terminated) — same content always yields same bytes; content-addressing can key on this.
- PUSH SITES (all do `id = strings.len(); strings.push(...)` then reference `@.str.{id}`):
- `compiler/src/ir/expr_stmt.rs:1662-1669` — `ExprKind::Str(s)` (in `expr()`, `expr_stmt.rs:1652`): push → `{t} = call ptr @sn_str_new(ptr @.str.{id}, i64 {s.len()})`.
- `compiler/src/ir/expr_stmt.rs:1848-1858` — `ExprKind::Interpolate` Lit parts: same push per literal; empty-interp fallback pushes `String::new()` at `expr_stmt.rs:1875-1877`.
- `compiler/src/ir/expr_stmt.rs:2412-2416` — `Cx::intern(s) -> (usize, usize)`: `let id = self.strings.len(); self.strings.push(s.to_string()); (id, s.len())` — the dedup-free interner every diagnostic/label goes through.
- `compiler/src/ir/expr_stmt.rs:2418-2424` — `panic_msg(msg)`: interns panic text → `@sn_str_new(ptr @.str.{id}, ...)` → `@sn_panic`. Used by bounds fail-fasts (e.g. `expr_stmt.rs:130-135`, `452-461`).
- `compiler/src/ir/expr_stmt.rs:2438-2442` — `contract_assert(cond_val, msg)`: `let (id, _n) = self.intern(msg);` → `call void @sn_contract_assert(i64 {cond_val}, ptr @.str.{id})` — degraded requires/ensures fail-fast messages.
- `compiler/src/ir/call.rs:3305-3308` — `to_str` on enums: per-variant switch pushes the variant NAME (direct push, no intern) → `@sn_str_new(ptr @.str.{id}, i64 name.len())`.
- `compiler/src/ir/call.rs:2151-2161` — link intrinsics intern the fixed 4-slot windows: field names (2151-2152) and target labels (2160-2161) → `names.push(format!("@.str.{id}"))`; src/dst/xs labels interned at ~2213-2231 and embedded in the sn_relocate_*/sn_link_to_bytes calls.
- `compiler/src/ir/expr_stmt.rs:2673-2681` — `http_req_ex` interns the HTTP method ("GET"/"POST").
- REFERENCE SHAPE at every use: the id is captured at push time and formatted into the SAME function's body — per-module renumbering is impossible today without re-lowering the whole program. S4's constants must dedupe across modules (linkonce_odr) AND keep the `i64 {len}` (byte length WITHOUT the NUL) semantics.
- Runtime declares the consumers: `compiler/src/llvm.rs:271` — `declare ptr @sn_str_new(ptr, i64)`; `sn_contract_assert(i64, ptr)` at `llvm.rs:276-279`.

---

## 3. VTABLES — slot assignment, emission, consumption

- `compiler/src/check/collect.rs:578-582` — CONTRACT method slots (first): `for m in &c.methods { if !db.vtable_methods.contains(&m.name) { db.method_slots.insert(m.name.clone(), db.vtable_methods.len()); db.vtable_methods.push(m.name.clone()); } }` — slot = push order.
- `compiler/src/check/collect.rs:723-728` — BLUEPRINT method slots: same pattern over `b.methods.iter().filter(|m| !m.is_static)` — first-seen order across `for p in programs` (DFS file order) — NOT sorted; ADDING A FILE shifts everything. S4's SORT happens here.
- `compiler/src/check/mod.rs:365-366` — `pub method_slots: HashMap<String, usize>`, `pub vtable_methods: Vec<String>`.
- `compiler/src/ir/mod.rs:393-397` — EMISSION loop: `for (name, info) in &db.blueprints { if info.is_generic || info.size == 0 { continue; } globals.push(build_vtable(db, name)); }` — HashMap iteration → `@vtab_*` global ORDER nondeterministic across runs.
- `compiler/src/ir/mod.rs:449-471` — `build_vtable(db, cls)`: `let g = db.vtable_methods.len();` (451) — array width = GLOBAL method count (every class's vtab is g wide); entries child-first up the parent chain; `entries[i] = format!("ptr @sn_m_{}_{}", owner, m);` (464); `format!("@vtab_{} = internal constant [{} x ptr] [{}]", cls, g, entries.join(", "))` (470). Doc comment (447-449): "Slot i in the emitted array MUST match db.method_slots[db.vtable_methods[i]]".
- `compiler/src/ir/expr_stmt.rs:928-941` — CONSTRUCTION: `Stmt::New` resolves the (mono) name (`mono_name(ty, type_args)`, 930-932) and bakes the vtable: `"{obj} = call ptr @sn_obj_new(i64 {size}, i64 {tid}, ptr @vtab_{})", info.size, resolved` (938-941) — `@vtab_{mono_name}` must stay derivable from the blueprint name.
- `compiler/src/ir/call.rs:2436-2473` — VIRTUAL CALL consumption (`vcall`): `let Some(&slot) = self.db.method_slots.get(m) else {...}` (2443-2448), `let g = self.db.vtable_methods.len();` (2449), vptr load at offset 16 (2452-2453; layout "24; // rc + type_id + vptr" at `collect.rs:1172`), `"{sp} = getelementptr [{g} x ptr], ptr {vt}, i32 0, i32 {slot}"` (2455-2457). BOTH `g` AND `slot` are baked into call sites.
- `compiler/src/ir/call.rs:2917-2950` — DEVIRTUALIZATION in `method()`'s `(Type::Blueprint(bp), m)` arm: static → direct (2921-2922); `known_concrete_bp` (2927-2932); `let devirtualize = ... !has_overriding_subclasses(self.db, bp, m)` (2934-2938); non-abstract → `direct_method_call(&b, &target_sig, &vs, false)` (2948); else `self.vcall(&b, m, &sig, &vs)` (2952).
- `compiler/src/ir/mod.rs:476-491` — `has_overriding_subclasses(db, bp, method)`: iterates ALL blueprints (HashMap) for subclass overrides — the devirt predicate.
- `compiler/src/ir/call.rs:2419-2434` — contract-typed receivers devirtualize via `lookup_contract_method` then `vcall` fallback.
- Glue implication: slot indices appear in BOTH `@vtab_*` and every vcall gep — SORTED slots are a whole-program property; a body-only edit never changes them, but an added method in ANY module changes every module's vcalls (hence §4.1's glue unit keyed by blueprint-ABI hash).

---

## 4. GLOBAL INIT — lower_init_globals today

- `compiler/src/ir/fn_lower.rs:22-29` — `pub(super) fn lower_init_globals(db, strings, extra, files, dbg, module_stmts) -> String`. Called ONCE for the whole program at `ir/mod.rs:383-394` with ALL modules' `module_stmts` (collected at `ir/mod.rs:265-272`, program order).
- `compiler/src/ir/fn_lower.rs:30` — DWARF subprogram `("__sn_init_globals", 0, 1, "sn_init_globals")`.
- `compiler/src/ir/fn_lower.rs:62-74` — the once-guard: `%t = load i1, ptr @sn_globals_inited` (68), `br i1 %t...` (71-72), `store i1 true, ptr @sn_globals_inited` (73). ONE flag for ALL modules — S4 splits into per-module `sn_init_mod_<mod>()` + flags.
- `compiler/src/ir/fn_lower.rs:75-103` — global POOLS: `db.global_pools` SORTED (`names.sort_by(|a,b| a.0.cmp(b.0))`, 77-78), each `sn_pool_new_mode(...)` + `sn_gc_register_global` + `store ptr {r}, ptr @sn_g_{name}`.
- `compiler/src/ir/fn_lower.rs:104-116` — LCELL globals (wave seam cells): `db.lcell_globals` sorted (106-107), each `sn_lcell_new(carrier)` + gc_register + store.
- `compiler/src/ir/fn_lower.rs:112-148` — module_stmts: Decl arm (114-135) evaluates initializers and `store {lt} {vr}, ptr @sn_g_{name}` (ptr-typed get `sn_gc_register_global`; chan/lock get `sn_chan_new`/`sn_lock_new`); every OTHER module-level statement lowers as ordinary code inside `@sn_init_globals` (DFS order).
- `compiler/src/ir/fn_lower.rs:149-158` — emitted as `define void @sn_init_globals(){dbg_att} {\nentry:\n ...` — THE combined initializer S4 splits.
- `compiler/src/ir/mod.rs:391` — `globals.push("@sn_globals_inited = internal global i1 false");`.
- `compiler/src/ir/mod.rs:400-432` — @sn_g_ slots: `db.globals.keys().collect(); names.sort();` (400-402 — SORTED, keep); pools/lcells `@sn_g_{name} = internal global ptr null` (403-405); records inline `[{size} x i8] zeroinitializer` (413-419); scalars `{lt} {init}` (421-429). Global NAMES are bare source names (see RISKS).
- `compiler/src/llvm.rs:123-149` — the `@main` wrapper: `define i32 @main(i32 %argc, ptr %argv) {` (124), `@sn_rt_init` (126-131), `if defined.contains("sn_init_globals") { s.push_str("  call void @sn_init_globals()\n"); }` (131-133), `@sn_fn_main` + `@sn_rt_shutdown` + exit-code plumbing (139-148). S4's glue must keep this calling SOME init entry.
- `compiler/src/ir/call.rs:1148-1151` — the `raw_init_globals()` INTRINSIC: `self.line("call void @sn_init_globals()");` — reactor/wasm programs (e.g. `compiler/tests/wasm.rs:50`, `project/os`) call the combined init directly; keep `@sn_init_globals` defined (as the glue wrapper).
- Ordering notes: `ir/fn_lower.rs:251-262` — init runs from `@main`/`raw_init_globals()` "so `sn_fn_main` begins directly on user source line 1"; pools constructed "before any body statement".

---

## 5. MONOMORPHIZATION — iteration, naming, nondeterminism

- `compiler/src/check/collect.rs:23-29` — `pub fn mono_name(base, args)`: `if args.is_empty() { base } else { format!("{}_{}", base, parts.join("_")) }`, parts = `type_ast_label` per arg (`collect.rs:31-60`); nested generics flatten with `_`.
- `compiler/src/check/mod.rs:1535-1573` — `instantiate_fn` (generic FUNCTIONS): `mono_name` (1536), early-out if already in `funcs` (1537-1539), substitute params/ret/body (1541-1550), `fn_sig(&inst, None, db); db.funcs.insert(mono...); db.instantiated_funcs.insert(mono...)` (1552-1554), then `check_fn(&inst)`. NOTE: the instance's `span.file` is the TEMPLATE's file — its `sn_fn_m{file}` name points at the template's module, not the instantiation site.
- `compiler/src/check/collect.rs:341-411` — `instantiate_blueprint`: `mono_name` (342), substitutes fields + method sigs + METHOD BODIES (`substitute_stmts(&mut m.body, ...)`, 366-369), `db.blueprints.insert` BlueprintInfo (373-404), `db.instantiated.insert(mono...)` (405), layout (406), per-method `fn_sig(m, Some(mono.clone()), db); ...; db.funcs.insert(format!("{}::{}", mono, m.name), sig)` (408-411) → `sn_m_{mono}_{method}`.
- TRIGGERS: `compiler/src/check/collect.rs:446-456` — `walk_item_for_mono` (Fn bodies, Blueprint method bodies, module Stmts); `collect.rs:470-545` — `walk_stmt_for_mono` fires on `Stmt::New` with type_args (497-511) and `Stmt::Decl` with `TypeAst::Generic` (512-527); dispatched per program at `collect.rs:732-736`. PLUS check-time `compiler/src/check/expr.rs:1259-1293` (generic fn call → `instantiate_fn` + resolved_calls inserts).
- `compiler/src/ir/mod.rs:356-372` — LOWERING mono blueprint methods: `for inst in db.instantiated.values() { for m in &inst.methods { functions.push(lower_fn(m, db, Some(inst.name.clone()), ...)); } }` — `HashMap::values()` → **nondeterministic definition order**.
- `compiler/src/ir/mod.rs:371-386` — LOWERING mono free fns: `for inst in db.instantiated_funcs.values() { functions.push(lower_fn(inst, db, None, ...)); }` — same nondeterminism.
- `compiler/src/ir/mod.rs:274-355` — the primary item loop lowers per program in program order; generic `Item::Fn` SKIPPED (286-288), generic blueprints SKIPPED (315-318) — their bodies only appear via the two loops above.
- Nondeterminism sources S4 must sort: `db.instantiated`/`db.instantiated_funcs` HashMap iteration (`ir/mod.rs:356, 371`); `db.blueprints` HashMap iteration for vtables (`ir/mod.rs:393`); `LAMBDA_SEQ`/`SPAWN_SEQ`/`OWNDROP_SEQ` process-global AtomicUsize counters (`fn_lower.rs:440-446`, `expr_stmt.rs:1516-1522`, `expr_stmt.rs:133-139`).
- Already sorted (keep): `@sn_g_` slots (`ir/mod.rs:401-402`), pools/lcells in init (`fn_lower.rs:77-78, 106-107`), gc_collect roots (`ir/call.rs:1219-1221`).
- Mono names are already file-id-free, so `sn_m_{mono}_{method}` symbols are ALREADY module-independent (good news); the `sn_fn_m{file}_{mono_fn}` free-fn form is NOT.

---

## 6. THE LOWER ENTRY — ir::lower + driver consumption

- `compiler/src/ir/mod.rs:234` — EXACT signature: `pub fn lower(programs: &[Program], db: &CheckDb, files: &[SourceFile]) -> IrModule`.
- FLOW (all `ir/mod.rs`): 235-241 algebraic-enum thread-local; 242-248 accumulators (strings/functions/extra/has_main/main_ret_void/wasm_*); 249-264 DbgInfo `!DIFile` per file; 265-272 `module_stmts` (all `Item::Stmt` cloned); 273-355 per-program items (Extern→lower_extern+wasm_imports 276-284; Fn→has_main+llvm_sym+wasm_exports+lower_fn 285-314; Blueprint→methods lower_fn(Some(b.name)) 315-333; Extension→lower_ext_fn 334-354); 356-372 db.instantiated; 371-386 db.instantiated_funcs; 383-394 lower_init_globals; 395 `functions.extend(extra)`; 391-432 globals (`@sn_globals_inited`, `@vtab_*`, `@sn_g_*`); 433-444 returns `IrModule { strings, functions, has_main, main_ret_void, globals, wasm_exports, wasm_imports, cov: cov_collect(false), dbg }`.
- LOWERING GATES (thread-locals set BEFORE lower): `driver.rs:488` cov_collect, `driver.rs:493` lane_inline(opt != "0"), `driver.rs:497` lane_poison(poison || opt=="0"), `driver.rs:498` emit_debug_info_enabled(opt=="0" || debug_info). Definitions: `ir/lanes.rs:76, 85, 92-99, 102`. These gates change emitted IR — per-module caching must key on them (existing `opt_key` already folds poison/dbg, `driver.rs:373-397`).
- `compiler/src/llvm.rs:15` — `pub fn emit_llvm(module: &IrModule, triple: &str) -> String`: triple line (29), DWARF flags (30-37), DECLS dedup'd against defined fns (38-52), wasm extras (53-57), `@.str.{i}` (58-63), globals (65-68), wasm attr patching (71-119), bodies verbatim (121-123), `@main` wrapper (123-149), `emit_debug_info` (155). The `defined` set REPARSES emitted `define` lines (17-26; `defined_fn_name` 4-13).
- DRIVER: `driver.rs:499` `let ir = lower(&programs, &db, &files);`; `driver.rs:500` `let llvm_ir = emit_llvm(&ir, &triple);`; then link_libs (502-506), lib stamps (508-517), `cache::fingerprint` (518-527), `can_link = ir.has_main || (is_wasm && !ir.wasm_exports.is_empty())` (528), content-cache get (529-530), `--emit-llvm` path (569-604), tmp .ll (608-610), wasm `compile_wasm` (611-613) or clang link (627-700).
- OTHER `lower` consumers: `driver.rs:1189` — `compile_debug` (`snc debug`; gates forced then `lower` + `emit_llvm(&ir, &default_triple())` at 1190); `driver.rs:150-173` — `check_only` (llm-dump) never lowers; `wasm_emit.rs` never lowers (§7).
- CompileOptions (S4 key inputs): `driver.rs:12-50` — input, output, emit_llvm, target, clang, opt, poison, libs, coverage, freestanding, no_runtime, wasm_initial_memory, debug_info.

---

## 7. WASM — independence of the in-browser path; IR-based wasm path

- `compiler/src/wasm_emit.rs:52-72` — `pub fn compile_sn_to_wasm(src)`: parses its OWN two-file program set (prelude file 0, user file 1), `check_programs_opts` (69), `emit_wasm_module(&programs[1], &db)` (72). NEVER calls `ir::lower`/`emit_llvm`, never sees an LLVM symbol — calls dispatch by wasm fn index from `m.fn_indices: HashMap<String, u32>` keyed by PLAIN fn name (`wasm_emit.rs:1130`), `db.funcs.get(&f.name)` only for param types (`wasm_emit.rs:1117`); strings are its own `string_pool` data section (`wasm_emit.rs:204-215`). S4's symbol scheme does not touch this file.
- `compiler/src/wasm_emit.rs:1078+` — `emit_wasm_module(prog, db)` builds the binary (type/import/function/global/export/code/data sections) — fully independent of `sn_fn_*`/`@.str`/`@vtab`/`@sn_init_globals`.
- `compiler/src/driver.rs:838-934` — `compile_wasm` (the `--target=wasm32` CLI path) DOES use the IR: `clang --target={triple} -ffreestanding -fno-builtin -O{opt} -c {ll_path} -o {sn_obj}` (850-860), wasm runtime object via `.rto` (`runtime_fingerprint` 864-873, `runtime_object` 874-881), wasm-ld `--entry=main --export=main`/`--no-entry` (866-870), `--gc-sections`, `--initial-memory`. Reads `ir.has_main` (866) and `ir.wasm_exports` (via emit_llvm attr patching).
- UNTOUCHED by S4: `wasm_emit.rs` entirely (in-browser `snc_web.wasm`); `compile_wasm`'s flag plumbing; wasm tests `compiler/tests/wasm.rs:35-50` (`@export("boot")` + `raw_init_globals()` — needs the `@sn_init_globals` glue symbol to survive) and `compiler/tests/wasm_web.rs:12-62` (byte-level, no IR).

---

## 8. TESTS — IR-text assertions + cache tests

IR-TEXT assertions (the ONLY tests reading emitted `.ll`/debug text — verified by full reads of golden.rs, fixes.rs, upgrade_a.rs, upgrade_b.rs, wasm.rs, wasm_web.rs, exit_code.rs, cache.rs, llm_dump.rs, lsp.rs):
- `compiler/tests/golden.rs:901` — `cross_compile_targets`: asserts `ir.contains(<triple>)` per preset + `"riscv64-unknown-linux-gnu"` — only the `target triple = "..."` line (`llvm.rs:29`); safe if emit_llvm keeps writing it.
- `compiler/tests/golden.rs:993` — `inline_asm_emits_and_runs`: asserts `ir.contains("asm sideeffect")` (host + 3 presets) — symbol-agnostic.
- `compiler/tests/golden.rs:1065` — `debug_drives_lldb_with_sn_source_lines`: asserts `snc debug` stdout contains `"sn_fn_main"` and `"hello_world.sn:2"` — HARDCODES the root-main symbol; S4 must keep root `main` as `sn_fn_main` (or update this test) and keep DWARF linkage names working.
- `compiler/tests/cache.rs:198` — `flag_toggles_invalidate_the_cache_key`: asserts `!a.llvm_ir.contains("!dbg")` (-O2 default) and `b.llvm_ir.contains("!dbg")` (--debug-info) — DWARF-text + opt_key pinning.
- NO test asserts `.str.` indices, `sn_fn_m`, `sn_m_`, `vtab`, `sn_init_globals`, or `@main` as IR text. S4 has unusually free rein on symbol text.
- Behavior-only but S4-load-bearing: `compiler/tests/golden.rs:3193` — `module_isolation_qualified_calls_and_ambiguity` (two modules each defining `helper`/`dup`, called `m1.dup()`/`m2.dup()`, ambiguous bare-name error — the `__mod_{file}::{name}` resolution S4 must preserve); `compiler/tests/fixes.rs:96` — `contracts_do_not_bleed_across_modules`; `compiler/tests/fixes.rs:273` — `cache_invalidates_when_linked_object_changes`; `compiler/tests/wasm.rs:50` — `raw_init_globals()`.
- CACHE TESTS (`compiler/tests/cache.rs`, 246 lines) + env-lock pattern:
  - `cache.rs:10` — `static ENV_LOCK: Mutex<()> = Mutex::new(());` ("The library reads SNC_CACHE_DIR from the process environment, so tests that set it must race each other" — must NOT race).
  - `cache.rs:13` — `incremental_cache_reuses_identical_builds`: `_env = ENV_LOCK.lock()`, per-pid tempdir `SNC_CACHE_DIR`, cold `compile()` (`!cached`), warm (`cached`, `first.llvm_ir == second.llvm_ir`), runs both binaries.
  - `cache.rs:56` — `deps_manifest_serves_warm_rebuilds_and_misses_on_edit`: cold/warm/edit/touch cycle; `.deps` count, stat refresh, manifest not rewritten on fast-path hit.
  - `cache.rs:151` — `deps_manifest_replays_warnings_on_warm_build`: uses `Command::env("SNC_CACHE_DIR", ...)` (no lock); W-CONTRACT replay.
  - `cache.rs:198` — `flag_toggles_invalidate_the_cache_key` (above; also the `--freestanding`-under-`--no-runtime` false-hit class).
  - src-level unit tests, same pattern: `compiler/src/cache.rs:528+` `#[cfg(test)] mod tests` with its own `CLANG_ENV_LOCK` (`cache.rs:649`); `cache.rs:536` fingerprint_covers_linked_object_contents; `546` fingerprint_is_stable; `553` fingerprint_covers_sources_options_and_runtime; `566` runtime_fingerprint_covers_each_input_independently; `589` runtime_fingerprint_excludes_compiler_identity; `601` rto_put_is_thread_safe_under_parallel_writers (8 threads × 2 writes under lock).
  - S4's per-module `.o` cache tests should copy this ENV_LOCK + per-pid-tempdir + remove_dir_all pattern and get their own `prune()` budget.

---

## 9. DEPS/.RTO INTERACTION — driver::compile() order today; where per-module .o slots in

EXACT ORDER in `pub fn compile(opts)` (`compiler/src/driver.rs:353`):
1. `driver.rs:355-361` — `resolve_target`/`default_triple`; `is_wasm`.
2. `driver.rs:363-371` — runtime path (`runtime_c_path()`/`runtime_freestanding_c_path()`) + `runtime_bytes`.
3. `driver.rs:373-397` — `opt_key` = opt + `+poison` + `+nort` + `+mem{n}` + `+fs` + `+dbg`.
4. `driver.rs:399-416` — `pre = cache::pre_fingerprint(...)` — `None` when `opts.coverage`.
5. `driver.rs:417-425` — `.deps` FAST PATH: `deps_fast_path(opts, pre, &triple)` (fn at `driver.rs:274-351`): manifest stat checks (len+mtime, strictly older than manifest) → `cache::get(&man.fp, !emit_llvm)` → serve `.ll`/`.bin` + replay `man.warn`. ZERO front-half work on a hit.
6. `driver.rs:425-433` — `load_recursive` (stat-before-read stamps; DFS file ids; module_path).
7. `driver.rs:435-443` — sn.toml/sn.lock.toml stamps up the directory walk.
8. `driver.rs:463-468` — `check_programs_opts(&programs, &mut diag, opts.freestanding)`; hard error on diagnostics.
9. `driver.rs:478-486` — `warn_text` rendered + printed (stored for `.deps` replay).
10. `driver.rs:488-498` — the four lowering gates (§6).
11. `driver.rs:499-500` — `lower` + `emit_llvm` (THE whole-program codegen S4 makes per-module).
12. `driver.rs:502-517` — `link_libraries(&db, &opts.libs)` (fn `driver.rs:938-952`) + linked-object stat-stamps.
13. `driver.rs:518-527` — `fp = cache::fingerprint(&files, &triple, &opt_key, &link_libs, coverage, clang, runtime_bytes)` (`cache.rs:253-297`; folds `f.id`, path, src bytes per file at 278-282 — file IDs are IN the key).
14. `driver.rs:528-577` — content-cache hit: `cache::get(&fp, !emit_llvm)` → `cache::put_deps` refresh → serve.
15. `driver.rs:569-604` — `--emit-llvm` cold path: write `.ll`, `cache::put(&fp, &llvm_ir, None)`, `put_deps`, return.
16. `driver.rs:605-610` — `can_link` gate, `output_binary`, `tempfile_ll`, `fs::write(&tmp, &llvm_ir)`.
17. `driver.rs:611-613` — wasm → `compile_wasm(...)` (§7).
18. `driver.rs:627-662` — `.rto`: `want_pthread`; `fp = cache::runtime_fingerprint(...)`; `runtime_object(clang, rt, &fp, ...)` (fn `driver.rs:784-835`: `rto_get` hit else `clang -c runtime.c` + `rto_put`).
19. `driver.rs:663-700` — LINK: `clang {tmp.ll} {rt_o} -O{opt} -o {out_bin} -Wno-override-module` + opaque-ptr flag + `-pthread`/`-lws2_32` + `push_link_args(&link_libs)` + `-g`@-O0 + `--target`.
20. `driver.rs:702-718` — success: `cache::put(&fp, &llvm_ir, Some(&bytes))` + `put_deps`.

CACHE PRIMITIVES (`compiler/src/cache.rs`): fingerprint 253-297; pre_fingerprint 388-412; deps_path 415-418; put_deps 421-428; get 322-333; put 335-345; rto_path ~347-350 / rto_get 354-360 / rto_put 363-370; write_atomic 431-446 (pid + AtomicU64 seq — thread-safe for `snc test -j`); prune 449-505 with SEPARATE budgets KEEP=256 (.bin/.ll), KEEP_RTO=16, KEEP_DEPS=128, KEEP_PROBE=32 — S4's per-module `.o` store needs its own budget here; cache_enabled 309-317 (`SNC_CACHE=0|off|no|false`).

WHERE PER-MODULE `.o` SLOTS IN:
- The `.deps` fast path (step 5) must stay FIRST and untouched — it short-circuits before lex/parse/check; per-module hashing only runs on a miss.
- Natural insertion point: BETWEEN step 8 (check) and step 11 (lower) — compute per-module ModAbiHash/ModBodyHash from the checked Programs + CheckDb, diff against a per-module manifest, lower ONLY changed modules, `clang -c` each changed module `.ll` → `<modbodyhash>.o` (cached via `write_atomic` + a `KEEP_MO` prune budget), and link `[changed.o..., cached.o..., glue.o, rt.rto]` at step 19, replacing the single `{tmp.ll}` argument at `driver.rs:663-666`.
- Constraints: `--emit-llvm` (step 15) must still produce ONE complete `.ll` (module `.ll`s + glue concatenation; the `defined.contains(...)` scans at `llvm.rs:17-26, 38-52, 131-133` must keep seeing all `define`s). `can_link` (step 16) reads `ir.has_main` — keep computing it. The content cache (13-14, 20) remains the whole-program fallback (cold + coverage builds, where `pre` is `None` at `driver.rs:399-403`); a per-module hit should ALSO refresh `.deps` so the next no-op build stays <10ms.
- PARALLEL PRECEDENT: `compiler/src/test.rs:141-186` — `snc test`'s S3b worker model (`std::thread::scope` + chunks; `prewarm_runtime` at `test.rs:149` builds the shared `.rto` once on the main thread; comment at `test.rs:137-140`: "every compiler gate (`COV`, `LANE_INLINE`, `LANE_POISON`, `DBG_INFO`) is thread-local, so workers are naturally isolated") — the same argument licenses parallel per-module lower/`clang -c`. CLI already has `-j/--jobs` (`main.rs:88-92`, default all cores; `-O` default 0 for the test loop).

---

## 10. Program structure / CheckDb — what ModAbiHash must cover

Per `docs/BOOST_COMPILE_SPEED_ARCHITECTURE.md:162-177` (§4.2): ModAbiHash covers fn signatures (incl. requires/ensures canonical text), `FnBorrowSummary.scc_accum_params` + `pinned_lane_req`, `wave_pure_fns`, records, enums, contracts, blueprints, externs+extern_consts, globals/global_pools/lcell_globals; EXCLUDES non-generic fn bodies, whitespace, comments, span line numbers.

- `compiler/src/ast.rs:4-8` — `Program { file, module_path, items }`.
- `compiler/src/ast.rs:11-21` — `Item`: Use, Fn, Blueprint, Record, Enum, Extension, Contract, Extern, Stmt.
- `compiler/src/ast.rs:24-36` — `ExternItem { lib, funcs: Vec<FnItem>, structs: Vec<RecordItem>, consts: Vec<ExternConst>, span }` (extern blocks carry their own records + consts).
- `compiler/src/ast.rs:39-44` — `ExternConst { name, value: i64, span }` — foldable C constants (values MUST ride the hash).
- `compiler/src/ast.rs:46-50` — `UseItem { path: Vec<String>, span }` — the dependency edges for transitive ModAbiHash.
- `compiler/src/ast.rs:52-83` — `FnItem`: is_async 53, is_static 54, is_abstract 55, is_verified 56, access 57, name 58, type_params 59, params 60, ret 61, **requires 73**, **ensures 78**, body 79, export_name 80, symbol_name 81, span 82. (`Param { is_inout, ty, name, default }` at `ast.rs:86-91` — defaults are part of the ABI).
- `compiler/src/ast.rs:94-129` — RecordItem 94-100; EnumItem 102-107; EnumVariant 109-114; ExtensionItem 116-121; TypeParam { name, bound, variance } 123-129.
- `compiler/src/ast.rs:175-214` — BlueprintItem { name, is_resource, type_params, parent, contracts, fields, methods, span } 175-184; Field { access, ty, name, init } 186-191; Access { Open, Closed, Guarded } 195-200; ContractItem 202-207; ContractMethod 208-214.
- `compiler/src/ast.rs:301-314` — `Stmt` enum; `Decl { is_const, ty, names, value, mode: PoolMode, span }` at 303-314 (module Decls = globals; `PoolMode` at `ast.rs:128-165`).
- CHECKDB (`compiler/src/check/mod.rs:343-471`): funcs 344 (keys `__mod_{file}::{name}`, `{bp}::{m}`, mono, bare); module_funcs 345; fn_defs 346; module_files 347; blueprints 348; blueprint_templates 349; records 350; enums 351; enum_variants 352; extensions 353; contracts 354; **expr_ty 355 (SPAN-KEYED)**; globals 356; global_consts 357; **global_pools 364** (mode enum `check/mod.rs:52-67`); method_slots 365; vtable_methods 366; extern_libs 368; fns_with_owndrop 370; **extern_consts 373**; mono_variance 376; instantiated 377; fn_templates 378; instantiated_funcs 379; **resolved_calls 380 (span-keyed — body-local, NOT AbiHash)**; fn_summaries 387; fn_growth_seeds 389; call_edges 391; inout_call_edges 393; scc_accum_sites 395; lane_assignment 407; **lcell_globals 416**; wave_claims 421; wave_captures 426; **wave_pure_fns 434**; fn_contracts 440; fn_contract_ctx 445; contract_site_checks 451 (span-keyed); goal_report 454; contract_entry_checks 459 (contract_key-keyed); contract_exit_checks 463; contract_zone_memo 466; extern_delta_tiers ~470.
- `compiler/src/check/mod.rs:93-118` — `FnBorrowSummary { return_roots_from_params, param_store_edges, shrinks_params, scc_accum_params (107), pinned_lane_req (117) }` — the two computed fields §4.2 names.
- Layout inputs: `layout_blueprint` (`collect.rs:1163-1226`; offsets start at 24 "rc + type_id + vptr", 1172) and `layout_record` (`collect.rs:1029-1080`, #[repr(C)] alignment); `BlueprintInfo` (size/type_id/field offsets) `types.rs:648-670`; `RecordInfo` `types.rs:638-645`; `FuncSig` `types.rs:606-622`.

---

## RISKS / UNKNOWN

- **Three mangling sites must move in lockstep** (`collect.rs:1198`, `fn_lower.rs:169`, `ir/mod.rs:293`): today they agree only by construction (`f.span.file == p.file`). A rename touching one and not the others = calls to undefined symbols. `sn_asclos_{sig.llvm}` (`fn_lower.rs:388`) derives from `sig.llvm`.
- **`sn_m_` prefix collision**: a blueprint named like an escaped modpath can collide; separator/escaping needs a spec decision (RESOLVED in ARCH.md: module free fns use `sn_f_` prefix, methods keep `sn_m_`).
- **NOT VERIFIED (unread files)**: `check/stmt.rs` (1840L), `check/borrow.rs` (1249L), `check/contracts.rs` (1899L), `check/waves.rs` (924L), `check/expr.rs:1500-3359` (targeted reads only), `parser.rs:421-2645`, `pkg.rs` (1316L; `resolve_use_path` called at `driver.rs:1300`). They are checker-logic only — no LLVM-name construction lives outside `collect.rs::fn_sig` + `ir/*` per the fully-read files — but S4 changes to `contract_key`/`fn_summary_key` conventions (`check/mod.rs:1095, 1111`) should re-check those files' consumers.
- **Global-name collisions across modules**: `@sn_g_{name}` uses the bare source name; whether the checker rejects two same-named module globals was NOT verified (collect registers `db.globals` by name only — a duplicate silently overwrites). RESOLVED in ARCH.md: global STORAGE stays in the glue unit (bare names unchanged).
- **Span-keyed tables** (`expr_ty`/`resolved_calls`/`contract_site_checks`/`wave_captures`) — body-local per-build facts; fine as ModBodyHash inputs, NOT ModAbiHash.
- **`@main` wrapper's `defined` scan**: with per-module `.ll`s the glue must be in the concatenation or the `sn_init_globals`/`sn_rt_init` guards mis-fire.
- **`raw_init_globals()` intrinsic** hardcodes the combined-init symbol; the glue must keep `@sn_init_globals` defined.
- **LAMBDA_SEQ/SPAWN_SEQ/OWNDROP_SEQ** are process-global counters — parallel per-module lowering changes these ids run-to-run unless keyed per (module, fn, ordinal); closure bodies live in `extra_fns` and must stay with their owning module.
- **vcall width `g`**: vtable array length = global method count; glue width must match every call-site gep. Sorted-slot migration is atomic across glue + all modules.
- **`.deps` reuse under S4**: per-module manifests must NOT be consulted before the existing stat checks or the sub-10ms warm path regresses.
- **prune budget**: a per-module `.o` store without its own `KEEP_*` line will thrash; reuse `write_atomic`'s pid+seq temp naming.
- **Determinism precedent**: `tests/llm_dump.rs:246-250` asserts byte-identical boards across runs — copy this pattern for `.ll` byte-identity tests.
- **stdlib as modules**: stdlib files load via the same `load_recursive`/`resolve_use_path`; their file ids participate in `sn_fn_m{file}` today. S4's modpath canonicalization handles std modules (`mod_label` already prints dotted paths).
