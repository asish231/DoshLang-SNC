use super::*;

/// `extern` signatures become LLVM `declare`s resolved at link time.
/// `str` parameters and results are marshalled to/from NUL-terminated C
/// strings so ordinary C APIs work unchanged.
pub(super) fn lower_extern(f: &FnItem, db: &CheckDb) -> String {
    let ret_ty = f
        .ret
        .as_ref()
        .map(|t| resolve_type_ast(t, db))
        .unwrap_or(Type::Void);
    let mut params = Vec::new();
    for p in &f.params {
        let t = resolve_type_ast(&p.ty, db);
        params.push(ffi_param_ty(&t));
    }
    let rty = ffi_ret_ty(&ret_ty);
    let sym = f.symbol_name.clone().unwrap_or_else(|| f.name.clone());
    format!("declare {rty} @{}({})", sym, params.join(", "))
}

pub(super) fn lower_init_globals(
    db: &CheckDb,
    strings: &mut Vec<String>,
    extra: &mut Vec<String>,
    files: &[SourceFile],
    dbg: &mut DbgInfo,
    module_stmts: &[Stmt],
) -> String {
    let (sub_id, dbg_att) = dbg.sub_gated("__sn_init_globals", 0, 1, "sn_init_globals");
    let mut cx = Cx {
        db,
        buf: String::new(),
        allocas: Vec::new(),
        tmp: 0,
        lbl: 0,
        locals: HashMap::new(),
        concrete_types: HashMap::new(),
        loops: Vec::new(),
        loop_locals: std::collections::HashSet::new(),
        strings,
        extra_fns: extra,
        current_bp: None,
        fn_key: "__sn_init_globals".into(),
        contract_key: String::new(),
        sym_key: "__sn_init_globals".into(),
        child_seq: std::rc::Rc::new(std::cell::Cell::new(0)),
        files,
        cur_loc: None,
        cur_sub: sub_id,
        dbg,
        terminated: false,
        cur_block: "entry".into(),
        current_fn_ret: Type::Void,
        defer_mark: None,
        has_gc_collect: false,
        current_nursery: None,
        spawn_parent_nursery: None,
        active_locks: Vec::new(),
        active_nurseries: Vec::new(),
        active_regions: Vec::new(),
        frozen_depth: 0,
        wave_stack: Vec::new(),
        contract_entry: Vec::new(),
        contract_exit: Vec::new(),
    };
    let done_flag = cx.t();
    // S1b: a `!dbg`-annotated function needs every instruction to carry a
    // location, including this prologue — otherwise clang warns about
    // inlinable calls without a !dbg location.
    if dbg_info_on() {
        cx.cur_loc = Some((0, 1, 1));
    }
    cx.line(&format!("{done_flag} = load i1, ptr @sn_globals_inited"));
    let lbl_do = cx.l("ginit_do");
    let lbl_done = cx.l("ginit_done");
    cx.line(&format!("br i1 {done_flag}, label %{lbl_done}, label %{lbl_do}"));
    cx.raw(&format!("{lbl_do}:"));
    cx.line("store i1 true, ptr @sn_globals_inited");

    let mut names: Vec<(&String, &crate::check::GlobalPoolMode)> =
        db.global_pools.iter().map(|(n, m)| (n, m)).collect();
    names.sort_by(|a, b| a.0.cmp(b.0));
    for (name, mode) in names {
        let t = db.globals.get(name).cloned().unwrap_or(Type::Pool(Box::new(Type::Int)));
        let elem = match &t {
            Type::Pool(e) => e.clone(),
            _ => Box::new(Type::Int),
        };
        let kind = if elem.is_ptr() || matches!(*elem, Type::Optional(_)) { 1i64 } else { 0i64 };
        let size = elem.abi_size();
        let mode_int = match mode {
            crate::check::GlobalPoolMode::Frozen => 0,
            crate::check::GlobalPoolMode::ThreadConfined => 1,
            crate::check::GlobalPoolMode::Synchronized => 2,
        };
        let r = cx.t();
        cx.line(&format!(
            "{r} = call ptr @sn_pool_new_mode(i64 {kind}, i64 {size}, i64 {mode_int})"
        ));
        cx.line(&format!("call void @sn_gc_register_global(ptr {r})"));
        cx.line(&format!("store ptr {r}, ptr @sn_g_{name}"));
    }
    {
        let mut lnames: Vec<(&String, &i64)> =
            db.lcell_globals.iter().map(|(n, k)| (n, k)).collect();
        lnames.sort_by(|a, b| a.0.cmp(b.0));
        for (name, carrier) in lnames {
            let r = cx.t();
            cx.line(&format!(
                "{r} = call ptr @sn_lcell_new(i64 {carrier})"
            ));
            cx.line(&format!("call void @sn_gc_register_global(ptr {r})"));
            cx.line(&format!("store ptr {r}, ptr @sn_g_{name}"));
        }
    }
    for s in module_stmts {
        match s {
            Stmt::Decl { names, value, .. } => {
                if let Some(name) = names.first() {
                    if !db.global_pools.contains_key(name) && !db.lcell_globals.contains_key(name) {
                        let gt = db.globals.get(name).cloned().unwrap_or(Type::Int);
                        let lt = llty(&gt);
                        if let Some(v) = value {
                            let (vr, vt) = cx.expr(v);
                            let (vr, _) = cx.coerce(vr, &vt, &gt);
                            if lt == "ptr" {
                                cx.line(&format!("call void @sn_gc_register_global(ptr {vr})"));
                            }
                            cx.line(&format!("store {lt} {vr}, ptr @sn_g_{name}"));
                        } else if matches!(gt, Type::Chan(_)) {
                            let c = cx.t();
                            cx.line(&format!("{c} = call ptr @sn_chan_new()"));
                            cx.line(&format!("call void @sn_gc_register_global(ptr {c})"));
                            cx.line(&format!("store ptr {c}, ptr @sn_g_{name}"));
                        } else if gt == Type::Lock {
                            let c = cx.t();
                            cx.line(&format!("{c} = call ptr @sn_lock_new()"));
                            cx.line(&format!("store ptr {c}, ptr @sn_g_{name}"));
                        }
                    }
                }
            }
            other => {
                cx.stmt(other);
            }
        }
    }
    if !cx.terminated {
        cx.line(&format!("br label %{lbl_done}"));
    }
    cx.raw(&format!("{lbl_done}:"));
    cx.line("ret void");
    let mut out = format!("define void @sn_init_globals(){dbg_att} {{\nentry:\n");
    for a in &cx.allocas {
        out.push_str(a);
        out.push('\n');
    }
    out.push_str(&cx.buf);
    out.push_str("}\n\n");
    out
}

pub(super) fn lower_fn(
    f: &FnItem,
    db: &CheckDb,
    bp: Option<String>,
    strings: &mut Vec<String>,
    extra: &mut Vec<String>,
    files: &[SourceFile],
    dbg: &mut DbgInfo,
    _module_stmts: &[Stmt],
    ctx: &NameCtx,
) -> String {
    // S4: the ONE canonical naming site (ARCH v4 §1) — in lockstep with
    // check::fn_sig by construction.
    let llvm_name = llvm_fn_name(f, bp.as_deref(), ctx);
    let ret_ty = f.ret.as_ref().map(|t| resolve_type_ast(t, db)).unwrap_or(Type::Void);
    // Register a DISubprogram so `!dbg` locations resolve to this function.
    let decl_line = files
        .get(f.span.file as usize)
        .map(|sf| sf.loc(f.span.start as usize).0)
        .unwrap_or(1);
    let scope_name = match &bp {
        Some(b) => format!("{b}.{}", f.name),
        None => f.name.clone(),
    };
    let (sub_id, dbg_att) = dbg.sub_gated(&scope_name, f.span.file, decl_line, &llvm_name);
    // SWARM RABBIT HOLE — Wave 15 (Impl-T): the summary key the
    // contract tables index (the pinned-lane feed's precedent).
    let fn_key = crate::check::fn_summary_key(bp.as_deref(), &f.name);
    let mut cx = Cx {
        db,
        buf: String::new(),
        allocas: Vec::new(),
        tmp: 0,
        lbl: 0,
        locals: HashMap::new(),
        concrete_types: HashMap::new(),
        loops: Vec::new(),
        loop_locals: std::collections::HashSet::new(),
        strings,
        extra_fns: extra,
        current_bp: bp.clone(),
        // Wave 8 (Impl-I): the pinned-lane feed indexes
        // db.lane_assignment by the checker's summary key.
        fn_key: fn_key.clone(),
        contract_key: crate::check::contract_key(f.span.file, bp.as_deref(), &f.name),
        sym_key: llvm_name.clone(),
        child_seq: std::rc::Rc::new(std::cell::Cell::new(0)),
        files,
        cur_loc: None,
        cur_sub: sub_id,
        dbg,
        terminated: false,
        cur_block: "entry".into(),
        current_fn_ret: ret_ty.clone(),
        defer_mark: None,
        has_gc_collect: false,
        current_nursery: None,
        spawn_parent_nursery: None,
        active_locks: Vec::new(),
        active_nurseries: Vec::new(),
        active_regions: Vec::new(),
        frozen_depth: 0,
        wave_stack: Vec::new(),
        // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt
        // ε — this function's degraded contract atoms, cloned from
        // the checker's tables (keyed by the summary key — the
        // lane_assignment precedent). The entry checks are the
        // degraded requires atoms over defaulted-out params; the
        // exit checks are the degraded ensures atoms. The DBM engine
        // is compile-time only — the runtime sees just these.
        contract_entry: db
            .contract_entry_checks
            .get(&crate::check::contract_key(f.span.file, bp.as_deref(), &f.name))
            .cloned()
            .unwrap_or_default(),
        contract_exit: db
            .contract_exit_checks
            .get(&crate::check::contract_key(f.span.file, bp.as_deref(), &f.name))
            .cloned()
            .unwrap_or_default(),
    };
    let mut params_ll = Vec::new();
    if bp.is_some() && !f.is_static {
        params_ll.push("ptr %p_self".to_string());
    }
    // S1b: the prologue (self/param setup, contract assertions) runs before
    // the first body statement; give it the declaration line so a
    // `!dbg`-annotated function never has location-less inlinable calls.
    if dbg_info_on() {
        cx.cur_loc = Some((f.span.file, decl_line, 1));
    }
    for p in &f.params {
        let t = resolve_type_ast(&p.ty, db);
        let ll_t = if p.is_inout { "ptr".to_string() } else { llty(&t) };
        params_ll.push(format!("{ll_t} %p_{}", p.name));
    }
    let rty = llty_ret(&ret_ty);
    if bp.is_some() && !f.is_static {
        cx.emit_alloca("%v_self = alloca ptr");
        cx.line("store ptr %p_self, ptr %v_self");
        cx.locals
            .insert("self".into(), ("%v_self".into(), Type::Blueprint(bp.clone().unwrap())));
    }
    for p in &f.params {
        let t = resolve_type_ast(&p.ty, db);
        if p.is_inout {
            cx.locals.insert(p.name.clone(), (format!("%p_{}", p.name), t));
            continue;
        }
        let an = format!("%v_{}", p.name);
        if let Type::Record(rn) = &t {
            let sz = db.records.get(rn).map(|r| r.size).unwrap_or(8);
            cx.emit_alloca(&format!("{an} = alloca i8, i64 {sz}"));
            cx.line(&format!("call void @sn_record_copy(ptr {an}, ptr %p_{}, i64 {sz})", p.name));
        } else {
            cx.emit_alloca(&format!("{an} = alloca {}", llty(&t)));
            cx.line(&format!("store {} %p_{}, ptr {an}", llty(&t), p.name));
        }
        cx.locals.insert(p.name.clone(), (an, t));
    }
    // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε —
    // the FN-ENTRY degraded requires assertions (the boundary rule's
    // other site: atoms over defaulted-out params, whose values exist
    // only in the callee's prologue). The params are all bound here,
    // defaults resolved by the call. And the result binding slot for
    // the exit checks, when a degraded ensures atom references
    // 'result' (the validator guarantees the fn returns an int
    // there).
    if !cx.contract_entry.is_empty() {
        for ck in cx.contract_entry.clone() {
            let (v, _) = cx.expr(&ck.expr);
            cx.contract_assert(&v, &ck.message);
        }
    }
    if !cx.contract_exit.is_empty() && cx.contract_exit.iter().any(|ck| expr_refs_result(&ck.expr)) {
        let rt = cx.current_fn_ret.clone();
        cx.emit_alloca(&format!("%v_contract_result = alloca {}", llty(&rt)));
    }
    // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): main's entry is
    // where module-level GLOBAL POOLS are constructed. Module-level
    // statements were check-only before this wave (no initializer ever
    // ran); the global-pool discipline makes the pool a real runtime
    // object: each `@sn_g_{name}` slot (emitted into IrModule.globals
    // by the module loop) is filled here with sn_pool_new_mode — the
    // mode the declaration carried (frozen/thread_local/synchronized).
    // Ordering: before any body statement so a top-of-main `unfrozen`
    // window sees a constructed pool.
    // Module-scope initializers run in `sn_init_globals()`, called from
    // the C entry wrapper `@main` (or via `raw_init_globals()` in reactor
    // modules) so `sn_fn_main` begins directly on user source line 1.
    cx.setup_defer_mark(&f.body);
    for s in &f.body {
        cx.stmt(s);
    }
    cx.exit_active_scopes();
    // SWARM RABBIT HOLE — Wave 15 (Impl-T): the FALL-THROUGH exit's
    // degraded-ensures assertions — result bound to the default
    // value the implicit exit returns (0 for int fns; a void fn's
    // degraded atoms reference params only). Dead when the body
    // always returns (line() drops after a terminator); live exactly
    // where the IR's default ret is.
    if !cx.contract_exit.is_empty() && !cx.terminated {
        cx.contract_exit_check(None);
    }
    if matches!(ret_ty, Type::Void) {
        cx.line("ret void");
    } else if ret_ty.is_ptr() || matches!(ret_ty, Type::Optional(_)) {
        cx.line("ret ptr null");
    } else if let Type::Tuple(ts) = &ret_ty {
        let st = tuple_ll(ts);
        cx.line(&format!("ret {st} zeroinitializer"));
    } else {
        cx.line("ret i64 0");
    }
    let mut out = format!(
        "define {rty} @{llvm_name}({}){dbg_att} {{\nentry:\n",
        params_ll.join(", ")
    );
    for a in &cx.allocas {
        out.push_str(a);
        out.push('\n');
    }
    out.push_str(&cx.buf);
    out.push_str("}\n\n");
    out
}

impl Cx<'_> {
    pub(super) fn call_closure_val(
        &mut self,
        clos: String,
        params: &[Type],
        ret: &Type,
        args: &[Arg],
    ) -> (String, Type) {
        let mut vs = Vec::new();
        for a in args {
            match a {
                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => vs.push(self.expr(e)),
            }
        }
        let fnp = self.t();
        let env = self.t();
        self.line(&format!("{fnp} = call ptr @sn_clos_fn(ptr {clos})"));
        self.line(&format!("{env} = call ptr @sn_clos_env(ptr {clos})"));
        let mut argv = vec![format!("ptr {env}")];
        for (i, p) in params.iter().enumerate() {
            if i < vs.len() {
                argv.push(format!("{} {}", llty(p), vs[i].0));
            }
        }
        if matches!(ret, Type::Void) {
            self.line(&format!(
                "call void {fnp}({})",
                argv.join(", ")
            ));
            ("0".into(), Type::Void)
        } else {
            let r = self.t();
            self.line(&format!(
                "{r} = call {} {fnp}({})",
                llty_ret(ret),
                argv.join(", ")
            ));
            (r, ret.clone())
        }
    }

    pub(super) fn fn_as_closure(&mut self, sig: &FuncSig) -> String {
        let tname = format!("sn_asclos_{}", sig.llvm);
        let already = self
            .extra_fns
            .iter()
            .any(|s| s.contains(&format!("@{tname}(")));
        if !already {
            let mut params_ll = vec!["ptr %env".to_string()];
            let mut args_ll = Vec::new();
            for (i, p) in sig.params.iter().enumerate() {
                params_ll.push(format!("{} %a{i}", llty(&p.1)));
                args_ll.push(format!("{} %a{i}", llty(&p.1)));
            }
            let rty = llty_ret(&sig.ret);
            let mut buf = format!(
                // S4 (F26): asclos wrappers are `private` — PERIOD. They
                // only ever back a closure created in the SAME module, and
                // two modules wrapping the same imported fn each emit a
                // copy; private linkage keeps the per-module copies from
                // colliding at link (they do NOT inherit linkonce_odr).
                "define private {rty} @{tname}({}) {{\nentry:\n",
                params_ll.join(", ")
            );
            if sig.ret == Type::Void {
                buf.push_str(&format!(
                    "  call void @{}({})\n  ret void\n}}\n",
                    sig.llvm,
                    args_ll.join(", ")
                ));
            } else {
                buf.push_str(&format!(
                    "  %r = call {rty} @{}({})\n  ret {rty} %r\n}}\n",
                    sig.llvm,
                    args_ll.join(", ")
                ));
            }
            self.extra_fns.push(buf);
        }
        let c = self.t();
        self.line(&format!(
            "{c} = call ptr @sn_clos_new(ptr @{tname}, ptr null)"
        ));
        c
    }

    pub(super) fn lower_closure(
        &mut self,
        params: &[Param],
        ret: &Type,
        body: &[Stmt],
        self_name: Option<&str>,
    ) -> String {
        let mut caps: Vec<String> = Vec::new();
        collect_idents(body, &mut caps);
        let pnames: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
        caps.retain(|n| self.locals.contains_key(n) && !pnames.contains(n) && self_name != Some(n.as_str()));
        caps.sort();
        caps.dedup();
        // Function-level label counters restart per function, so lambda
        // S4 (ARCH v4 §6): names derive from the owner's llvm symbol +
        // the subtree-shared ordinal — deterministic per function, no
        // process-global counter (the old cross-run/order-dependent ids).
        let seq = self.next_child();
        let id = format!("{}_{}", self.sym_key, seq);
        let fname = format!("sn_lambda_{id}");
        let env = self.t();
        let ncaps = caps.len() as i64;
        let nbytes = ncaps * 8;
        self.line(&format!("{env} = call ptr @sn_alloc(i64 {nbytes})"));
        for (i, n) in caps.iter().enumerate() {
            let (an, t) = self.locals.get(n).cloned().unwrap();
            let v = self.t();
            self.line(&format!("{v} = load {}, ptr {an}", llty(&t)));
            let slot = self.t();
            self.line(&format!(
                "{slot} = getelementptr i8, ptr {env}, i64 {}",
                i * 8
            ));
            if t.is_ptr() || matches!(t, Type::Optional(_) | Type::Fn { .. } | Type::Json) {
                self.line(&format!("store ptr {v}, ptr {slot}"));
            } else {
                self.line(&format!("store i64 {v}, ptr {slot}"));
            }
        }
        let cap_tys: Vec<(String, Type)> = caps
            .iter()
            .map(|n| (n.clone(), self.locals.get(n).unwrap().1.clone()))
            .collect();
        let mut nested = Vec::new();
        let buf = {
            let (cf, cl, _) = self.cur_loc.unwrap_or((0, 1, 1));
            let (child_sub, dbg_att) = self.dbg.sub_gated(&format!("<lambda {id}>"), cf, cl, &fname);
            let mut child = Cx {
                db: self.db,
                buf: String::new(),
                allocas: Vec::new(),
                tmp: 0,
                lbl: 0,
                locals: HashMap::new(),
                concrete_types: HashMap::new(),
                loops: Vec::new(),
                loop_locals: std::collections::HashSet::new(),
                strings: self.strings,
                extra_fns: &mut nested,
                current_bp: self.current_bp.clone(),
                fn_key: String::new(),
        contract_key: String::new(),
                sym_key: self.sym_key.clone(),
                child_seq: self.child_seq.clone(),
                files: self.files,
                cur_loc: None,
                cur_sub: child_sub,
                dbg: self.dbg,
                terminated: false,
                cur_block: "entry".into(),
                current_fn_ret: ret.clone(),
                defer_mark: None,
        has_gc_collect: false,
                current_nursery: None,
                spawn_parent_nursery: None,
                active_locks: Vec::new(),
                active_nurseries: Vec::new(),
                active_regions: Vec::new(),
                frozen_depth: 0,
                wave_stack: Vec::new(),
                // Wave 15 (Impl-T): synthetic child context — no
                // fn-level contract lowering (a closure/spawn body is
                // not the contracted function).
                contract_entry: Vec::new(),
                contract_exit: Vec::new(),
            };
            // S1b: as with the closure child — the prologue inherits the
            // parent's location for valid !dbg coverage.
            if dbg_info_on() {
                child.cur_loc = Some((cf, cl, 1));
            }
            let mut pll = vec!["ptr %env".to_string()];
            for p in params {
                let t = resolve_type_ast(&p.ty, self.db);
                pll.push(format!("{} %p_{}", llty(&t), p.name));
            }
            for (i, (n, t)) in cap_tys.iter().enumerate() {
                let slot = child.t();
                child.line(&format!(
                    "{slot} = getelementptr i8, ptr %env, i64 {}",
                    i * 8
                ));
                let an = format!("%v_{n}");
                child.emit_alloca(&format!("{an} = alloca {}", llty(t)));
                let v = child.t();
                child.line(&format!("{v} = load {}, ptr {slot}", llty(t)));
                child.line(&format!("store {} {v}, ptr {an}", llty(t)));
                child.locals.insert(n.clone(), (an, t.clone()));
            }
            for p in params {
                let t = resolve_type_ast(&p.ty, self.db);
                let an = format!("%v_{}", p.name);
                child.emit_alloca(&format!("{an} = alloca {}", llty(&t)));
                child.line(&format!("store {} %p_{}, ptr {an}", llty(&t), p.name));
                child.locals.insert(p.name.clone(), (an, t));
            }
            if let Some(sn) = self_name {
                let c = child.t();
                child.line(&format!("{c} = call ptr @sn_clos_new_env(ptr @{fname}, ptr %env, i64 {ncaps})"));
                let an = format!("%v_{sn}");
                child.emit_alloca(&format!("{an} = alloca ptr"));
                child.line(&format!("store ptr {c}, ptr {an}"));
                let ty = Type::Fn {
                    params: params.iter().map(|p| resolve_type_ast(&p.ty, child.db)).collect(),
                    ret: Box::new(ret.clone()),
                };
                child.locals.insert(sn.to_string(), (an, ty));
            }
            child.setup_defer_mark(body);
            for s in body {
                child.stmt(s);
            }
            child.unwind_defers(None);
            child.release_active_locks();
            if matches!(ret, Type::Void) {
                child.line("ret void");
            } else if ret.is_ptr() || matches!(ret, Type::Optional(_) | Type::Fn { .. } | Type::Json)
            {
                child.line("ret ptr null");
            } else if let Type::Tuple(ts) = ret {
                child.line(&format!("ret {} zeroinitializer", tuple_ll(ts)));
            } else {
                child.line("ret i64 0");
            }
            let mut out = format!(
                "define {} @{fname}({}){dbg_att} {{\nentry:\n",
                llty_ret(ret),
                pll.join(", ")
            );
            for a in &child.allocas {
                out.push_str(a);
                out.push('\n');
            }
            out.push_str(&child.buf);
            out.push_str("}\n\n");
            out
        };
        self.extra_fns.push(buf);
        self.extra_fns.extend(nested);
        let c = self.t();
        self.line(&format!(
            "{c} = call ptr @sn_clos_new_env(ptr @{fname}, ptr {env}, i64 {ncaps})"
        ));
        c
    }
}

pub(super) fn lower_ext_fn(
    f: &FnItem,
    db: &CheckDb,
    ext_key: &str,
    self_ty: &Type,
    strings: &mut Vec<String>,
    extra: &mut Vec<String>,
    files: &[SourceFile],
    dbg: &mut DbgInfo,
) -> String {
    let llvm_name = format!("sn_ext_{}_{}", ext_key, f.name);
    let ret_ty = f.ret.as_ref().map(|t| resolve_type_ast(t, db)).unwrap_or(Type::Void);
    let decl_line = files
        .get(f.span.file as usize)
        .map(|sf| sf.loc(f.span.start as usize).0)
        .unwrap_or(1);
    let (sub_id, dbg_att) = dbg.sub_gated(
        &format!("{ext_key}.{}", f.name),
        f.span.file,
        decl_line,
        &llvm_name,
    );
    let mut cx = Cx {
        db,
        buf: String::new(),
        allocas: Vec::new(),
        tmp: 0,
        lbl: 0,
        locals: HashMap::new(),
        concrete_types: HashMap::new(),
        loops: Vec::new(),
        loop_locals: std::collections::HashSet::new(),
        strings,
        extra_fns: extra,
        current_bp: None,
        fn_key: String::new(),
        contract_key: String::new(),
        sym_key: llvm_name.clone(),
        child_seq: std::rc::Rc::new(std::cell::Cell::new(0)),
        files,
        cur_loc: None,
        cur_sub: sub_id,
        dbg,
        terminated: false,
        cur_block: "entry".into(),
        current_fn_ret: ret_ty.clone(),
        defer_mark: None,
        has_gc_collect: false,
        current_nursery: None,
        spawn_parent_nursery: None,
        active_locks: Vec::new(),
        active_nurseries: Vec::new(),
        active_regions: Vec::new(),
        frozen_depth: 0,
        wave_stack: Vec::new(),
        // Wave 15 (Impl-T): the contract lowering tables — filled
        // per function in lower_fn (and empty for the synthetic
        // child contexts; the call-site checks ride ident_call via
        // db.contract_site_checks on whichever context lowers them).
        contract_entry: Vec::new(),
        contract_exit: Vec::new(),
    };
    let self_is_non_ptr = match self_ty {
        Type::Enum(en) => !db.is_algebraic_enum(en),
        _ => llty(self_ty) != "ptr",
    };
    let self_ll = if self_is_non_ptr { llty(self_ty) } else { "ptr".to_string() };
    let mut params_ll = vec![format!("{self_ll} %p_self")];
    for p in &f.params {
        let t = resolve_type_ast(&p.ty, db);
        let pll = match &t {
            Type::Enum(en) if db.is_algebraic_enum(en) => "ptr".to_string(),
            _ => llty(&t),
        };
        params_ll.push(format!("{pll} %p_{}", p.name));
    }
    let rty = llty_ret(&ret_ty);
    if self_is_non_ptr {
        cx.emit_alloca(&format!("%v_self = alloca {self_ll}"));
        cx.line(&format!("store {self_ll} %p_self, ptr %v_self"));
        cx.locals
            .insert("self".into(), ("%v_self".into(), self_ty.clone()));
    } else {
        cx.locals
            .insert("self".into(), ("%p_self".into(), self_ty.clone()));
    }
    // S1b: the param-copy prologue carries the declaration line.
    if dbg_info_on() {
        cx.cur_loc = Some((f.span.file, decl_line, 1));
    }
    for p in &f.params {
        let t = resolve_type_ast(&p.ty, db);
        let an = format!("%v_{}", p.name);
        if let Type::Record(rn) = &t {
            let sz = db.records.get(rn).map(|r| r.size).unwrap_or(8);
            cx.emit_alloca(&format!("{an} = alloca i8, i64 {sz}"));
            cx.line(&format!("call void @sn_record_copy(ptr {an}, ptr %p_{}, i64 {sz})", p.name));
        } else {
            cx.emit_alloca(&format!("{an} = alloca {}", llty(&t)));
            cx.line(&format!("store {} %p_{}, ptr {an}", llty(&t), p.name));
        }
        cx.locals.insert(p.name.clone(), (an, t));
    }
    cx.setup_defer_mark(&f.body);
    for s in &f.body {
        cx.stmt(s);
    }
    cx.exit_active_scopes();
    if matches!(ret_ty, Type::Void) {
        if !cx.terminated {
            cx.line("ret void");
        }
    } else if ret_ty.is_ptr() || matches!(ret_ty, Type::Optional(_)) {
        if !cx.terminated {
            cx.line("ret ptr null");
        }
    } else if !cx.terminated {
        cx.line("ret i64 0");
    }
    let mut out = format!(
        "define {rty} @{llvm_name}({}){dbg_att} {{\nentry:\n",
        params_ll.join(", ")
    );
    for a in &cx.allocas {
        out.push_str(a);
        out.push('\n');
    }
    out.push_str(&cx.buf);
    out.push_str("}\n\n");
    out
}

// ---------------------------------------------------------------------------
// S4 (ARCH v4 §5/F23): the per-module halves of global initialization.
// The whole-program pass ran every pool construction and every module-level
// statement inside ONE `@sn_init_globals`; the split keeps the execution
// order identical — glue's `@sn_init_globals` calls, in program order,
// every module's `@sn_init_pools_{mod}()` (phase 1) and then every module's
// `@sn_init_mod_{mod}()` (phase 2), so all pools are constructed before any
// module statement runs, exactly as before.
// ---------------------------------------------------------------------------

/// The Cx skeleton shared by the S4 init-function lowers (module pools,
/// module stmts, glue chain).
fn init_cx<'a>(
    db: &'a CheckDb,
    strings: &'a mut Vec<String>,
    extra: &'a mut Vec<String>,
    files: &'a [SourceFile],
    dbg: &'a mut DbgInfo,
    sub_id: u32,
    key: &str,
) -> Cx<'a> {
    Cx {
        db,
        buf: String::new(),
        allocas: Vec::new(),
        tmp: 0,
        lbl: 0,
        locals: HashMap::new(),
        concrete_types: HashMap::new(),
        loops: Vec::new(),
        loop_locals: std::collections::HashSet::new(),
        strings,
        extra_fns: extra,
        current_bp: None,
        fn_key: key.into(),
        contract_key: String::new(),
        sym_key: key.into(),
        child_seq: std::rc::Rc::new(std::cell::Cell::new(0)),
        files,
        cur_loc: None,
        cur_sub: sub_id,
        dbg,
        terminated: false,
        cur_block: "entry".into(),
        current_fn_ret: Type::Void,
        defer_mark: None,
        has_gc_collect: false,
        current_nursery: None,
        spawn_parent_nursery: None,
        active_locks: Vec::new(),
        active_nurseries: Vec::new(),
        active_regions: Vec::new(),
        frozen_depth: 0,
        wave_stack: Vec::new(),
        contract_entry: Vec::new(),
        contract_exit: Vec::new(),
    }
}

/// S1b: an init function's prologue carries line 1 so a `!dbg`-annotated
/// body never has location-less inlinable calls.
fn init_dbg_loc(cx: &mut Cx, file: u32) {
    if dbg_info_on() {
        cx.cur_loc = Some((file, 1, 1));
    }
}

/// S4 (ARCH v4 §5/F23): `@sn_init_pools_{mod}()` — the global pools and
/// lcell seam cells DECLARED in this module (filtered from the program-wide
/// tables by the names appearing in its Decls, sorted), constructed with
/// the same `sn_pool_new_mode` / `sn_lcell_new` + `sn_gc_register_global`
/// sequence the whole-program pass emitted.
pub(super) fn lower_init_pools_mod(
    db: &CheckDb,
    program: &Program,
    modpath: &str,
    strings: &mut Vec<String>,
    extra: &mut Vec<String>,
    files: &[SourceFile],
    dbg: &mut DbgInfo,
) -> String {
    let fn_name = format!("sn_init_pools_{modpath}");
    let (sub_id, dbg_att) = dbg.sub_gated(
        &format!("__{fn_name}"),
        program.file,
        1,
        &fn_name,
    );
    let mut cx = init_cx(db, strings, extra, files, dbg, sub_id, &format!("__{fn_name}"));
    init_dbg_loc(&mut cx, program.file);
    let mut decl_names = std::collections::HashSet::new();
    for item in &program.items {
        if let Item::Stmt(Stmt::Decl { names, .. }) = item {
            for n in names {
                decl_names.insert(n.as_str());
            }
        }
    }
    let mut names: Vec<(&String, &crate::check::GlobalPoolMode)> = db
        .global_pools
        .iter()
        .filter(|(n, _)| decl_names.contains(n.as_str()))
        .map(|(n, m)| (n, m))
        .collect();
    names.sort_by(|a, b| a.0.cmp(b.0));
    for (name, mode) in names {
        let t = db.globals.get(name).cloned().unwrap_or(Type::Pool(Box::new(Type::Int)));
        let elem = match &t {
            Type::Pool(e) => e.clone(),
            _ => Box::new(Type::Int),
        };
        let kind = if elem.is_ptr() || matches!(*elem, Type::Optional(_)) { 1i64 } else { 0i64 };
        let size = elem.abi_size();
        let mode_int = match mode {
            crate::check::GlobalPoolMode::Frozen => 0,
            crate::check::GlobalPoolMode::ThreadConfined => 1,
            crate::check::GlobalPoolMode::Synchronized => 2,
        };
        let r = cx.t();
        cx.line(&format!(
            "{r} = call ptr @sn_pool_new_mode(i64 {kind}, i64 {size}, i64 {mode_int})"
        ));
        cx.line(&format!("call void @sn_gc_register_global(ptr {r})"));
        cx.line(&format!("store ptr {r}, ptr @sn_g_{name}"));
    }
    {
        let mut lnames: Vec<(&String, &i64)> = db
            .lcell_globals
            .iter()
            .filter(|(n, _)| decl_names.contains(n.as_str()))
            .map(|(n, k)| (n, k))
            .collect();
        lnames.sort_by(|a, b| a.0.cmp(b.0));
        for (name, carrier) in lnames {
            let r = cx.t();
            cx.line(&format!("{r} = call ptr @sn_lcell_new(i64 {carrier})"));
            cx.line(&format!("call void @sn_gc_register_global(ptr {r})"));
            cx.line(&format!("store ptr {r}, ptr @sn_g_{name}"));
        }
    }
    cx.line("ret void");
    let mut out = format!("define void @{fn_name}(){dbg_att} {{\nentry:\n");
    for a in &cx.allocas {
        out.push_str(a);
        out.push('\n');
    }
    out.push_str(&cx.buf);
    out.push_str("}\n\n");
    out
}

/// S4 (ARCH v4 §5/F23): `@sn_init_mod_{mod}()` — this module's module-level
/// statements as ordinary code, guarded by the module's OWN done flag
/// `@sn_ginit_done_{modpath}` (F27: re-entry is idempotent per module).
pub(super) fn lower_init_mod(
    db: &CheckDb,
    program: &Program,
    modpath: &str,
    module_stmts: &[Stmt],
    strings: &mut Vec<String>,
    extra: &mut Vec<String>,
    files: &[SourceFile],
    dbg: &mut DbgInfo,
) -> String {
    let fn_name = format!("sn_init_mod_{modpath}");
    let (sub_id, dbg_att) = dbg.sub_gated(
        &format!("__{fn_name}"),
        program.file,
        1,
        &fn_name,
    );
    let mut cx = init_cx(db, strings, extra, files, dbg, sub_id, &format!("__{fn_name}"));
    let done_flag = cx.t();
    init_dbg_loc(&mut cx, program.file);
    cx.line(&format!(
        "{done_flag} = load i1, ptr @sn_ginit_done_{modpath}"
    ));
    let lbl_do = cx.l("ginit_do");
    let lbl_done = cx.l("ginit_done");
    cx.line(&format!(
        "br i1 {done_flag}, label %{lbl_done}, label %{lbl_do}"
    ));
    cx.raw(&format!("{lbl_do}:"));
    cx.line(&format!("store i1 true, ptr @sn_ginit_done_{modpath}"));
    for s in module_stmts {
        match s {
            Stmt::Decl { names, value, .. } => {
                if let Some(name) = names.first() {
                    if !db.global_pools.contains_key(name) && !db.lcell_globals.contains_key(name) {
                        let gt = db.globals.get(name).cloned().unwrap_or(Type::Int);
                        let lt = llty(&gt);
                        if let Some(v) = value {
                            let (vr, vt) = cx.expr(v);
                            let (vr, _) = cx.coerce(vr, &vt, &gt);
                            if lt == "ptr" {
                                cx.line(&format!("call void @sn_gc_register_global(ptr {vr})"));
                            }
                            cx.line(&format!("store {lt} {vr}, ptr @sn_g_{name}"));
                        } else if matches!(gt, Type::Chan(_)) {
                            let c = cx.t();
                            cx.line(&format!("{c} = call ptr @sn_chan_new()"));
                            cx.line(&format!("call void @sn_gc_register_global(ptr {c})"));
                            cx.line(&format!("store ptr {c}, ptr @sn_g_{name}"));
                        } else if gt == Type::Lock {
                            let c = cx.t();
                            cx.line(&format!("{c} = call ptr @sn_lock_new()"));
                            cx.line(&format!("store ptr {c}, ptr @sn_g_{name}"));
                        }
                    }
                }
            }
            other => {
                cx.stmt(other);
            }
        }
    }
    if !cx.terminated {
        cx.line(&format!("br label %{lbl_done}"));
    }
    cx.raw(&format!("{lbl_done}:"));
    cx.line("ret void");
    let mut out = format!("define void @{fn_name}(){dbg_att} {{\nentry:\n");
    for a in &cx.allocas {
        out.push_str(a);
        out.push('\n');
    }
    out.push_str(&cx.buf);
    out.push_str("}\n\n");
    out
}

/// S4 (ARCH v4 §5/F23): the glue half of `@sn_init_globals` — the N1 guard
/// on the glue-level `@sn_globals_inited`, then phase 1 (every module's
/// pools/lcell construction) and phase 2 (every module's statements), both
/// in PROGRAM order. The per-module done flags make the stmt phase
/// idempotent per module; the glue flag makes `raw_init_globals()` re-entry
/// a no-op overall (F27).
pub(super) fn lower_init_globals_glue(
    programs: &[Program],
    db: &CheckDb,
    strings: &mut Vec<String>,
    extra: &mut Vec<String>,
    files: &[SourceFile],
    dbg: &mut DbgInfo,
) -> String {
    let _ = db;
    let (sub_id, dbg_att) = dbg.sub_gated("__sn_init_globals", 0, 1, "sn_init_globals");
    let mut cx = init_cx(db, strings, extra, files, dbg, sub_id, "__sn_init_globals");
    let done_flag = cx.t();
    init_dbg_loc(&mut cx, 0);
    cx.line(&format!("{done_flag} = load i1, ptr @sn_globals_inited"));
    let lbl_do = cx.l("ginit_do");
    let lbl_done = cx.l("ginit_done");
    cx.line(&format!(
        "br i1 {done_flag}, label %{lbl_done}, label %{lbl_do}"
    ));
    cx.raw(&format!("{lbl_do}:"));
    cx.line("store i1 true, ptr @sn_globals_inited");
    // Phase 1: pools before ANY module statement (the whole-program
    // pass's ordering, preserved exactly).
    for p in programs {
        let modpath = crate::ir::modpath_of(p);
        cx.line(&format!("call void @sn_init_pools_{modpath}()"));
    }
    // Phase 2: the module statements, in program order.
    for p in programs {
        let modpath = crate::ir::modpath_of(p);
        cx.line(&format!("call void @sn_init_mod_{modpath}()"));
    }
    cx.line(&format!("br label %{lbl_done}"));
    cx.raw(&format!("{lbl_done}:"));
    cx.line("ret void");
    let mut out = format!("define void @sn_init_globals(){dbg_att} {{\nentry:\n");
    for a in &cx.allocas {
        out.push_str(a);
        out.push('\n');
    }
    out.push_str(&cx.buf);
    out.push_str("}\n\n");
    out
}
