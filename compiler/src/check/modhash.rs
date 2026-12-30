//! S4 (ARCH v4 §10-§12): the per-module hash machinery — ModAbiHash,
//! ModBodyHash, glue hash, the use-graph abi solver, and the MonoSet
//! derivation. One wasm32-gated module: this code references crate::ir
//! and crate::cache, which the in-browser build excludes.
use super::*;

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
pub(crate) fn canon<T: std::fmt::Debug>(t: &T) -> String {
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
    if let Some(w) = &f.warrant {
        out.push_str(&format!("war:{}|", canon(w)));
    }
    if let Some(c) = &f.chronicle {
        out.push_str(&format!("chr:{}|", canon(c)));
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
                if let Some(w) = &f.warrant {
                    out.push_str(&format!("war:{}|", canon(w)));
                }
                if let Some(c) = &f.chronicle {
                    out.push_str(&format!("chr:{}|", canon(c)));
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
