use super::*;

impl Cx<'_> {
    pub(super) fn stmt(&mut self, s: &Stmt) {
        self.cur_loc = self.stmt_loc(s);
        self.cov_stmt(s);
        match s {
            Stmt::Expr(e) => {
                self.expr(e);
            }
            Stmt::Decl {
                names, value, ty, mode, ..
            } => {
                if names.len() == 1 {
                    let name = &names[0];
                    let t = if let Some(ta) = ty {
                        resolve_type_ast(ta, self.db)
                    } else if let Some(v) = value {
                        self.lookup_ty(v)
                    } else {
                        Type::Int
                    };
                    let t = match t {
                        Type::None => Type::Optional(Box::new(Type::Int)),
                        Type::Named(_) => value.as_ref().map(|v| self.lookup_ty(v)).unwrap_or(Type::Int),
                        other => other,
                    };
                    let an = format!("%v_{}_{}", name, self.l("lv"));
                    if !self.locals.contains_key(name) {
                        match &t {
                            Type::Record(rn) => {
                                let sz = self.db.records.get(rn).map(|r| r.size).unwrap_or(8);
                                self.emit_alloca(&format!("{an} = alloca i8, i64 {sz}"));
                            }
                            _ => self.emit_alloca(&format!("{an} = alloca {}", llty(&t))),
                        }
                        // A6 (PRODUCTION_READY_UPGRADE.md): a fixed array
                        // is zero-initialized at declaration — no
                        // uninitialized reads, ever.
                        if let Type::Array(el, n) = &t {
                            self.line(&format!(
                                "store [{} x {}] zeroinitializer, ptr {an}",
                                n,
                                llty_packed(el)
                            ));
                        }
                        self.locals.insert(name.clone(), (an.clone(), t.clone()));
                        if !self.loops.is_empty() {
                            self.loop_locals.insert(name.clone());
                        }
                    }
                    let an = self.locals.get(name).unwrap().0.clone();
                    if let Some(v) = value {
                        if let ExprKind::Ident(rhs_name) = &v.kind {
                            if let Some(concrete) = self.concrete_types.get(rhs_name).cloned() {
                                self.concrete_types.insert(name.clone(), concrete);
                            }
                        }
                        // SWARM RABBIT HOLE — Wave 10 / DIFF-4
                        // (Impl-O): a LOCAL pool carrying a mode
                        // annotation (`pool<T> thread_local` /
                        // `synchronized`; the checker guarantees the
                        // initializer is `pool_new`) constructs with
                        // sn_pool_new_mode so the runtime object
                        // carries the mode (home-thread tag / vault
                        // lock). Bare pool_new keeps the frozen
                        // default (sn_pool_new).
                        // A6: the array's list-literal initializer —
                        // element stores straight into the inline
                        // storage (never a heap list).
                        let mut array_lit_init = false;
                        if let (Type::Array(el, n), ExprKind::List(els)) = (&t, &v.kind) {
                            for (ai, e) in els.iter().enumerate() {
                                let (ev, et) = self.expr(e);
                                let (ev2, _) = self.coerce_narrow(ev, &et, el);
                                // B2: packed element cells — narrow stores trunc.
                                let pty = llty_packed(el);
                                let p = self.t();
                                self.line(&format!(
                                    "{p} = getelementptr inbounds [{} x {}], ptr {an}, i64 0, i64 {ai}",
                                    n, pty
                                ));
                                if pty == "i64" {
                                    self.line(&format!("store i64 {ev2}, ptr {p}"));
                                } else {
                                    let tr = self.t();
                                    self.line(&format!("{tr} = trunc i64 {ev2} to {pty}"));
                                    self.line(&format!("store {pty} {tr}, ptr {p}"));
                                }
                            }
                            array_lit_init = true;
                        }
                        // A6: value-copy from another array — the whole
                        // inline storage moves as one aggregate.
                        if array_lit_init == false {
                            if let (Type::Array(el, n), ExprKind::Ident(srcn)) = (&t, &v.kind) {
                                let src_slot = if let Some((an2, t2)) = self.locals.get(srcn).cloned() {
                                    if matches!(t2, Type::Array(_, _)) { Some(an2) } else { None }
                                } else if let Some(gt2) = self.db.globals.get(srcn) {
                                    if matches!(gt2, Type::Array(_, _)) { Some(format!("@sn_g_{srcn}")) } else { None }
                                } else { None };
                                if let Some(slot) = src_slot {
                                    let pty = llty_packed(el);
                                    let val = self.t();
                                    self.line(&format!(
                                        "{val} = load [{} x {}], ptr {slot}",
                                        n, pty
                                    ));
                                    self.line(&format!(
                                        "store [{} x {}] {val}, ptr {an}",
                                        n, pty
                                    ));
                                    array_lit_init = true;
                                }
                            }
                        }
                        // A11 (PRODUCTION_READY_UPGRADE.md): own<T>
                        // AUTO-RELEASE — the `fn drop()` blueprint
                        // convention. The new own binding gets a defer
                        // whose closure captures the binding's ALLOCA
                        // ADDRESS; at exit: load, null-check, call the
                        // blueprint's drop method, re-null. Moves null
                        // the source (see the general init store), so a
                        // moved-from binding's defer is a no-op — the
                        // destination pushed its own. Idempotent by
                        // construction. No new syntax: `fn drop()` is a
                        // naming convention, exactly like `create`.
                        if let Type::Own(inner) = &t {
                            if let Type::Blueprint(bp) = inner.as_ref() {
                                let drop_key = format!("{bp}::drop");
                                if let Some(ds) = self.db.funcs.get(&drop_key).cloned() {
                                    let dsym = ds.llvm.clone();
                                    let seq = self.next_child();
                                    let fname =
                                        format!("sn_owndrop_{}_{}", self.sym_key, seq);
                                    let env = self.t();
                                    self.line(&format!("{env} = call ptr @sn_alloc(i64 8)"));
                                    self.line(&format!("store ptr {an}, ptr {env}"));
                                    let buf = format!(
                                        "define private void @{}(ptr %env) {{\nentry:\n  %addrp = getelementptr i8, ptr %env, i64 0\n  %addr = load ptr, ptr %addrp\n  %val = load ptr, ptr %addr\n  %isnull = icmp eq ptr %val, null\n  br i1 %isnull, label %odone, label %odrop\nodrop:\n  call void @{}(ptr %val)\n  store ptr null, ptr %addr\n  ret void\nodone:\n  ret void\n}}\n",
                                        fname, dsym
                                    );
                                    self.extra_fns.push(buf);
                                    let clos = self.t();
                                    self.line(&format!(
                                        "{clos} = call ptr @sn_clos_new(ptr @{fname}, ptr {env})"
                                    ));
                                    self.line(&format!("call void @sn_defer_push(ptr {clos}, i64 0)"));
                                }
                            }
                        }
                        let annotated_pool_init = matches!(t, Type::Pool(_))
                            && *mode != crate::ast::PoolMode::Frozen
                            && matches!(&v.kind, ExprKind::Call { callee, .. }
                                if matches!(&callee.kind, ExprKind::Ident(f) if f == "pool_new"));
                        if annotated_pool_init {
                            let elem = match &t {
                                Type::Pool(e) => e.clone(),
                                _ => Box::new(Type::Int),
                            };
                            let kind = if elem.is_ptr() || matches!(*elem, Type::Optional(_)) { 1i64 } else { 0i64 };
                            let size = elem.abi_size();
                            let mode_int = match mode {
                                crate::ast::PoolMode::ThreadConfined => 1,
                                crate::ast::PoolMode::Synchronized => 2,
                                crate::ast::PoolMode::Frozen => 0,
                            };
                            let r = self.t();
                            self.line(&format!(
                                "{r} = call ptr @sn_pool_new_mode(i64 {kind}, i64 {size}, i64 {mode_int})"
                            ));
                            self.line(&format!("store ptr {r}, ptr {an}"));
                        } else if array_lit_init {
                            // A6: elements were stored above — the general
                            // initializer path must not run (it would
                            // build a heap list and mis-store it).
                        } else {
                        // SWARM RABBIT HOLE — Wave 8 (Impl-I), DIFF-1
                        // Rule 1b / W2A §1.3: the pinned-lane feed. When
                        // the checker pre-colored this local onto a
                        // pinned lane L2..L6 (an scc_accum accumulator's
                        // allocation site — CheckDb.lane_assignment),
                        // the list-literal construction routes onto the
                        // pinned lane; every other value keeps the
                        // existing lowering.
                        let (vr, vt) = match (self.pinned_lane_of(name), &v.kind) {
                            (Some(lane), ExprKind::List(els)) => {
                                self.expr_list_on_pinned_lane(els, &t, lane)
                            }
                            _ => self.expr(v),
                        };
                        if matches!(t, Type::Record(_)) {
                            let (vr, _) = self.coerce(vr, &vt, &t);
                            let sz = if let Type::Record(rn) = &t {
                                self.db.records.get(rn).map(|r| r.size).unwrap_or(8)
                            } else {
                                8
                            };
                            self.line(&format!("call void @sn_record_copy(ptr {an}, ptr {vr}, i64 {sz})"));
                        } else {
                            let (vr, _) = self.coerce(vr, &vt, &t);
                            self.line(&format!("store {} {vr}, ptr {an}", llty(&t)));
                            // A11: MOVE-NULLING at the DECL general init —
                            // `own<Handle> b = a` copies the ownership;
                            // the source `a` is nulled so its scope-exit
                            // defer is a no-op (the destination pushed
                            // its own). Mirrors the Assign-arm nulling.
                            if matches!(t, Type::Own(_)) {
                                if let ExprKind::Ident(srcn) = &v.kind {
                                    if let Some((src_an, src_t)) = self.locals.get(srcn).cloned() {
                                        if matches!(src_t, Type::Own(_)) {
                                            if llty(&src_t) == "ptr" {
                                                self.line(&format!("store ptr null, ptr {src_an}"));
                                            } else {
                                                self.line(&format!("store {} 0, ptr {src_an}", llty(&src_t)));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        } // (the DIFF-4 annotated-pool init's else arm)
                    } else if matches!(t, Type::Record(_)) {
                        // stack record default-init to zero
                    } else if t == Type::Lock {
                        let c = self.t();
                        self.line(&format!("{c} = call ptr @sn_lock_new()"));
                        self.line(&format!("store ptr {c}, ptr {an}"));
                    } else if matches!(t, Type::Chan(_)) {
                        let c = self.t();
                        self.line(&format!("{c} = call ptr @sn_chan_new()"));
                        self.line(&format!("store ptr {c}, ptr {an}"));
                    } else if t.is_ptr() || matches!(t, Type::Optional(_)) {
                        self.line(&format!("store ptr null, ptr {an}"));
                    } else if t == Type::Float {
                        self.line(&format!("store double 0.0, ptr {an}"));
                    } else if matches!(t, Type::Tuple(_)) {
                        self.line(&format!("store {} zeroinitializer, ptr {an}", llty(&t)));
                    } else if let Type::Array(_, _) = t {
                        // A6: already zero-initialized inline above —
                        // an i64 store here would clobber the first
                        // element's slot bytes.
                    } else {
                        self.line(&format!("store i64 0, ptr {an}"));
                    }
                } else if let Some(v) = value {
                    let (vr, vt) = self.expr(v);
                    let target_types: Option<Vec<Type>> = ty.as_ref().map(|ta| {
                        let resolved = resolve_type_ast(ta, self.db);
                        match resolved {
                            Type::Tuple(ts) if ts.len() == names.len() => ts,
                            other => vec![other; names.len()],
                        }
                    });
                    if let Type::Tuple(ts) = vt {
                        for (i, n) in names.iter().enumerate() {
                            let el = self.t();
                            self.line(&format!(
                                "{el} = extractvalue {} {vr}, {i}",
                                tuple_ll(&ts)
                            ));
                            let an = format!("%v_{}_{}", n, self.l("lv"));
                            let dst_t = target_types
                                .as_ref()
                                .map(|tts| tts[i].clone())
                                .unwrap_or_else(|| ts[i].clone());
                            let (el_c, _) = self.coerce(el, &ts[i], &dst_t);
                            self.emit_alloca(&format!("{an} = alloca {}", llty(&dst_t)));
                            self.line(&format!("store {} {el_c}, ptr {an}", llty(&dst_t)));
                            self.locals.insert(n.clone(), (an, dst_t));
                        }
                    }
                }
            }
            Stmt::Assign { target, op, value, .. } => {
                let (vr, vt) = self.expr(value);
                if let ExprKind::Tuple(els) = &target.kind {
                    if let Type::Tuple(ts) = &vt {
                        for (i, el) in els.iter().enumerate() {
                            if let ExprKind::Ident(n) = &el.kind {
                                let (an, lt) = match self.locals.get(n).cloned() {
                                    Some(pair) => pair,
                                    None => {
                                        if let Some(gt) = self.db.globals.get(n).cloned() {
                                            (format!("@sn_g_{n}"), gt)
                                        } else {
                                            let an = format!("%v_{}_{}", n, self.l("lv"));
                                            let et = ts[i].clone();
                                            self.emit_alloca(&format!("{an} = alloca {}", llty(&et)));
                                            self.locals.insert(n.clone(), (an.clone(), et.clone()));
                                            (an, et)
                                        }
                                    }
                                };
                                let ev = self.t();
                                self.line(&format!(
                                    "{ev} = extractvalue {} {vr}, {i}",
                                    tuple_ll(ts)
                                ));
                                self.line(&format!("store {} {ev}, ptr {an}", llty(&lt)));
                                if an.starts_with("@sn_g_") && llty(&lt) == "ptr" {
                                    self.line(&format!("call void @sn_gc_register_global(ptr {ev})"));
                                }
                            }
                        }
                    }
                    return;
                }
                match &target.kind {
                    ExprKind::Ident(n) => {
                        if *op == AssignOp::Eq {
                            if let ExprKind::Ident(rhs_n) = &value.kind {
                                if let Some(concrete) = self.concrete_types.get(rhs_n).cloned() {
                                    self.concrete_types.insert(n.clone(), concrete);
                                } else {
                                    self.concrete_types.remove(n);
                                }
                            } else {
                                self.concrete_types.remove(n);
                            }
                        }
                        let (an, lt) = if let Some(loc) = self.locals.get(n).cloned() {
                            loc
                        } else if let Some(gt) = self.db.globals.get(n).cloned() {
                            (format!("@sn_g_{n}"), gt)
                        } else {
                            panic!("assign ident: {n}");
                        };
                        if *op == AssignOp::Eq && matches!(lt, Type::Record(_)) {
                            let (vr, _) = self.coerce(vr, &vt, &lt);
                            let sz = if let Type::Record(rn) = &lt {
                                self.db.records.get(rn).map(|r| r.size).unwrap_or(8)
                            } else {
                                8
                            };
                            self.line(&format!("call void @sn_record_copy(ptr {an}, ptr {vr}, i64 {sz})"));
                            return;
                        }
                        let src = if *op == AssignOp::Eq {
                            let (vr, _) = self.coerce(vr, &vt, &lt);
                            vr
                        } else {
                            let cur = self.t();
                            self.line(&format!("{cur} = load {}, ptr {an}", llty(&lt)));
                            self.arith_op(assign_bin(*op), cur, vr, &lt)
                        };
                        // Track 5 P1: own<Bp> overwrite-drop — when overwriting an existing
                        // owned blueprint binding, invoke its drop() if non-null and not self-assign.
                        if *op == AssignOp::Eq {
                            if let Type::Own(inner) = &lt {
                                if let Type::Blueprint(bp) = inner.as_ref() {
                                    let drop_key = format!("{bp}::drop");
                                    if let Some(ds) = self.db.funcs.get(&drop_key).cloned() {
                                        let oldv = self.t();
                                        let is_null = self.t();
                                        let is_same = self.t();
                                        let skip = self.t();
                                        let l_drop = self.l("owndrop_ov");
                                        let l_done = self.l("owndrop_ov_done");
                                        self.line(&format!("{oldv} = load ptr, ptr {an}"));
                                        self.line(&format!("{is_null} = icmp eq ptr {oldv}, null"));
                                        self.line(&format!("{is_same} = icmp eq ptr {oldv}, {src}"));
                                        self.line(&format!("{skip} = or i1 {is_null}, {is_same}"));
                                        self.line(&format!("br i1 {skip}, label %{l_done}, label %{l_drop}"));
                                        self.raw(&format!("{l_drop}:"));
                                        self.line(&format!("call void @{}(ptr {oldv})", ds.llvm));
                                        self.line(&format!("br label %{l_done}"));
                                        self.raw(&format!("{l_done}:"));
                                    }
                                }
                            }
                        }
                        self.line(&format!("store {} {src}, ptr {an}", llty(&lt)));
                        // A11: MOVE-NULLING — when the value came from
                        // an own-typed binding, the copy that just
                        // landed is THE ownership; the source's alloca
                        // is nulled so its scope-exit defer skips (the
                        // classic move-out nulls the moved-from slot).
                        if matches!(lt, Type::Own(_)) {
                            if let ExprKind::Ident(srcn) = &value.kind {
                                if let Some((src_an, src_t)) = self.locals.get(srcn).cloned() {
                                    if matches!(src_t, Type::Own(_)) {
                                        if llty(&src_t) == "ptr" {
                                            self.line(&format!("store ptr null, ptr {src_an}"));
                                        } else {
                                            self.line(&format!("store {} 0, ptr {src_an}", llty(&src_t)));
                                        }
                                    }
                                }
                            }
                        }
                        if an.starts_with("@sn_g_") && llty(&lt) == "ptr" {
                            self.line(&format!("call void @sn_gc_register_global(ptr {src})"));
                        }
                    }
                    ExprKind::Index { base, index } => {
                        let (b, bt) = self.expr(base);
                        let (i, _) = self.expr(index);
                        match bt {
                            Type::List(el) if el.is_ptr() || matches!(*el, Type::Optional(_)) => {
                                self.line(&format!("call void @sn_list_set_ptr(ptr {b}, i64 {i}, ptr {vr})"));
                            }
                            Type::List(el) => {
                                let vb = self.as_bits(vr, &el);
                                self.line(&format!("call void @sn_list_set_i64(ptr {b}, i64 {i}, i64 {vb})"));
                            }
                            Type::Map(k, v) => {
                                let kb = self.as_bits(i, &k);
                                let vb = self.as_bits(vr, &v);
                                self.line(&format!("call void @sn_map_set(ptr {b}, i64 {kb}, i64 {vb})"));
                            }
                            // A6/B2: bounds-checked element store into
                            // the PACKED inline cell — the i64-resident
                            // value truncates down for narrow elements.
                            Type::Array(el, n) => {
                                let ok = self.t();
                                let l_ok = self.l("abok");
                                let l_bad = self.l("aboob");
                                self.line(&format!("{ok} = icmp ult i64 {i}, {n}"));
                                self.line(&format!("br i1 {ok}, label %{l_ok}, label %{l_bad}"));
                                self.raw(&format!("{l_bad}:"));
                                self.panic_msg("index out of bounds (fixed array)");
                                self.raw(&format!("br label %{l_ok}"));
                                self.raw(&format!("{l_ok}:"));
                                let pty = llty_packed(&el);
                                let p = self.t();
                                self.line(&format!(
                                    "{p} = getelementptr inbounds [{} x {}], ptr {b}, i64 0, i64 {i}",
                                    n, pty
                                ));
                                if el.is_ptr() {
                                    self.line(&format!("store ptr {vr}, ptr {p}"));
                                } else {
                                    let (src2, _) = self.coerce_narrow(vr, &vt, &el);
                                    if pty == "i64" {
                                        self.line(&format!("store i64 {src2}, ptr {p}"));
                                    } else {
                                        let tr = self.t();
                                        self.line(&format!("{tr} = trunc i64 {src2} to {pty}"));
                                        self.line(&format!("store {pty} {tr}, ptr {p}"));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    ExprKind::Member { base, name } => {
                        let (b, mut bt) = self.expr(base);
                        while let Type::Optional(inner) = bt {
                            bt = *inner;
                        }
                        if let Type::Record(rn) = bt {
                            if let Some(info) = self.db.records.get(&rn) {
                                if let Some(f) = info.fields.iter().find(|f| f.name == *name) {
                                    let fp = self.t();
                                    self.line(&format!("{fp} = getelementptr i8, ptr {b}, i64 {}", f.offset));
                                    if matches!(f.ty, Type::Record(_)) {
                                        let sz = if let Type::Record(inner_rn) = &f.ty {
                                            self.db.records.get(inner_rn).map(|r| r.size).unwrap_or(8)
                                        } else { 8 };
                                        self.line(&format!("call void @sn_record_copy(ptr {fp}, ptr {vr}, i64 {sz})"));
                                    } else {
                                        let (ft, signed) = ll_field_ty(&f.ty);
                                        let src = if *op == AssignOp::Eq {
                                            let (vr, _) = self.coerce(vr, &vt, &f.ty);
                                            vr
                                        } else {
                                            let cur = if ft == "i64" {
                                                let v = self.t();
                                                self.line(&format!("{v} = load i64, ptr {fp}"));
                                                v
                                            } else if ft == "double" {
                                                let v = self.t();
                                                self.line(&format!("{v} = load double, ptr {fp}"));
                                                v
                                            } else if ft == "ptr" {
                                                let v = self.t();
                                                self.line(&format!("{v} = load ptr, ptr {fp}"));
                                                v
                                            } else {
                                                let raw = self.t();
                                                self.line(&format!("{raw} = load {ft}, ptr {fp}"));
                                                let v = self.t();
                                                if signed {
                                                    self.line(&format!("{v} = sext {ft} {raw} to i64"));
                                                } else {
                                                    self.line(&format!("{v} = zext {ft} {raw} to i64"));
                                                }
                                                v
                                            };
                                            if f.ty == Type::Str && assign_bin(*op) == BinOp::Add {
                                                let cat = self.t();
                                                self.line(&format!("{cat} = call ptr @sn_str_concat(ptr {cur}, ptr {vr})"));
                                                cat
                                            } else {
                                                self.arith_op(assign_bin(*op), cur, vr, &f.ty)
                                            }
                                        };
                                        if ft == "i64" {
                                            self.line(&format!("store i64 {src}, ptr {fp}"));
                                        } else if ft == "double" {
                                            self.line(&format!("store double {src}, ptr {fp}"));
                                        } else if ft == "ptr" {
                                            self.line(&format!("store ptr {src}, ptr {fp}"));
                                        } else {
                                            let tr = self.t();
                                            self.line(&format!("{tr} = trunc i64 {src} to {ft}"));
                                            self.line(&format!("store {ft} {tr}, ptr {fp}"));
                                        }
                                    }
                                }
                            }
                        } else if let Type::Blueprint(bp) = bt {
                            if let Some(info) = self.db.blueprints.get(&bp) {
                                if let Some(f) = info.fields.iter().find(|f| f.name == *name) {
                                    let fp = self.t();
                                    self.line(&format!("{fp} = getelementptr i8, ptr {b}, i64 {}", f.offset));
                                    let src = if *op == AssignOp::Eq {
                                        let (vr, _) = self.coerce(vr, &vt, &f.ty);
                                        vr
                                    } else {
                                        let cur = self.t();
                                        self.line(&format!("{cur} = load {}, ptr {fp}", llty(&f.ty)));
                                        self.arith_op(assign_bin(*op), cur, vr, &f.ty)
                                    };
                                    self.line(&format!("store {} {src}, ptr {fp}", llty(&f.ty)));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                let end = self.l("ifend");
                self.if_chain(cond, then_body, else_ifs, else_body, 0, &end);
                self.raw(&format!("{end}:"));
            }
            Stmt::While { cond, body, .. } => {
                let h = self.l("wh");
                let b = self.l("wb");
                let e = self.l("we");
                self.line(&format!("br label %{h}"));
                self.raw(&format!("{h}:"));
                let (c, _) = self.expr(cond);
                let c1 = self.as_i1(c);
                self.line(&format!("br i1 {c1}, label %{b}, label %{e}"));
                self.raw(&format!("{b}:"));
                self.loops.push((h.clone(), e.clone(), self.active_locks.len()));
                for s in body {
                    self.stmt(s);
                }
                self.loops.pop();
                self.line(&format!("br label %{h}"));
                self.raw(&format!("{e}:"));
            }
            Stmt::ForCount {
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.stmt(init);
                let h = self.l("fh");
                let b = self.l("fb");
                let st = self.l("fs");
                let e = self.l("fe");
                self.line(&format!("br label %{h}"));
                self.raw(&format!("{h}:"));
                let (c, _) = self.expr(cond);
                let c1 = self.as_i1(c);
                self.line(&format!("br i1 {c1}, label %{b}, label %{e}"));
                self.raw(&format!("{b}:"));
                self.loops.push((st.clone(), e.clone(), self.active_locks.len()));
                for s in body {
                    self.stmt(s);
                }
                self.loops.pop();
                self.line(&format!("br label %{st}"));
                self.raw(&format!("{st}:"));
                self.stmt(step);
                self.line(&format!("br label %{h}"));
                self.raw(&format!("{e}:"));
            }
            Stmt::ForIn { name, iter, body, .. } => {
                let (it, ity) = self.expr(iter);
                let it = if let Type::Optional(_) = ity {
                    it
                } else {
                    it
                };
                let n = self.t();
                self.line(&format!("{n} = call i64 @sn_list_len(ptr {it})"));
                let ixn = format!("%v__i_{}", self.l("fi"));
                self.emit_alloca(&format!("{ixn} = alloca i64"));
                self.line(&format!("store i64 0, ptr {ixn}"));
                let elem_ty = match &ity {
                    Type::List(e) => *e.clone(),
                    Type::Optional(inner) => match inner.as_ref() {
                        Type::List(e) => *e.clone(),
                        _ => Type::Int,
                    },
                    Type::Map(_, v) => *v.clone(),
                    _ => Type::Int,
                };
                let an = format!("%v_{}_{}", name, self.l("lv"));
                self.emit_alloca(&format!("{an} = alloca {}", llty(&elem_ty)));
                self.locals.insert(name.clone(), (an.clone(), elem_ty.clone()));
                self.loop_locals.insert(name.clone());
                let h = self.l("ih");
                let b = self.l("ib");
                let st = self.l("is");
                let e = self.l("ie");
                self.line(&format!("br label %{h}"));
                self.raw(&format!("{h}:"));
                let i = self.t();
                self.line(&format!("{i} = load i64, ptr {ixn}"));
                let cmp = self.t();
                self.line(&format!("{cmp} = icmp slt i64 {i}, {n}"));
                self.line(&format!("br i1 {cmp}, label %{b}, label %{e}"));
                self.raw(&format!("{b}:"));
                let ev = self.t();
                if elem_ty.is_ptr() || matches!(elem_ty, Type::Optional(_)) {
                    self.line(&format!("{ev} = call ptr @sn_list_get_ptr(ptr {it}, i64 {i})"));
                    self.line(&format!("store ptr {ev}, ptr {an}"));
                } else {
                    self.line(&format!("{ev} = call i64 @sn_list_get_i64(ptr {it}, i64 {i})"));
                    let val = self.from_bits(ev, &elem_ty);
                    self.line(&format!("store {} {val}, ptr {an}", llty(&elem_ty)));
                }
                self.loops.push((st.clone(), e.clone(), self.active_locks.len()));
                for s in body {
                    self.stmt(s);
                }
                self.loops.pop();
                self.line(&format!("br label %{st}"));
                self.raw(&format!("{st}:"));
                let i2 = self.t();
                self.line(&format!("{i2} = load i64, ptr {ixn}"));
                let i3 = self.t();
                self.line(&format!("{i3} = add i64 {i2}, 1"));
                self.line(&format!("store i64 {i3}, ptr {ixn}"));
                self.line(&format!("br label %{h}"));
                self.raw(&format!("{e}:"));
            }
            Stmt::Match {
                expr,
                arms,
                default,
                ..
            } => {
                let (v, vt) = self.expr(expr);
                if let Type::Enum(en) = &vt {
                    if self.db.is_algebraic_enum(en) {
                        let tag_ptr = self.t();
                        let tag_val = self.t();
                        self.line(&format!("{tag_ptr} = getelementptr inbounds i8, ptr {v}, i64 16"));
                        self.line(&format!("{tag_val} = load i64, ptr {tag_ptr}"));
                        let end = self.l("mend");
                        for (pat, body) in arms {
                            let yes = self.l("my");
                            let no = self.l("mn");
                            let mut matched_idx = None;
                            let mut bindings: Vec<(String, Type, i64)> = Vec::new();
                            match &pat.kind {
                                ExprKind::Call { callee, args, .. } => {
                                    if let ExprKind::Member { base, name } = &callee.kind {
                                        if let ExprKind::Ident(pen) = &base.kind {
                                            if pen == en {
                                                if let Some(vars) = self.db.enum_variants.get(en) {
                                                    if let Some((idx, var)) = vars.iter().enumerate().find(|(_, v)| &v.name == name) {
                                                        matched_idx = Some(idx);
                                                        for (i, a) in args.iter().enumerate() {
                                                            let arg_e = match a {
                                                                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                                                            };
                                                            if let ExprKind::Ident(var_name) = &arg_e.kind {
                                                                if var_name != "_" {
                                                                    bindings.push((var_name.clone(), var.fields[i].1.clone(), 24 + 8 * i as i64));
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                ExprKind::Member { base, name } => {
                                    if let ExprKind::Ident(pen) = &base.kind {
                                        if pen == en {
                                            if let Some(vars) = self.db.enums.get(en) {
                                                if let Some(idx) = vars.iter().position(|v| v == name) {
                                                    matched_idx = Some(idx);
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }

                            if let Some(target_idx) = matched_idx {
                                let c = self.t();
                                self.line(&format!("{c} = icmp eq i64 {tag_val}, {target_idx}"));
                                self.line(&format!("br i1 {c}, label %{yes}, label %{no}"));
                                self.raw(&format!("{yes}:"));
                                let saved_locals = self.locals.clone();
                                for (b_name, b_ty, b_offset) in bindings {
                                    let fp = self.t();
                                    let fval = self.t();
                                    self.line(&format!("{fp} = getelementptr inbounds i8, ptr {v}, i64 {b_offset}"));
                                    self.line(&format!("{fval} = load {}, ptr {fp}", llty(&b_ty)));
                                    let an = format!("%v_{}_{}", b_name, self.l("lv"));
                                    self.emit_alloca(&format!("{an} = alloca {}", llty(&b_ty)));
                                    self.line(&format!("store {} {fval}, ptr {an}", llty(&b_ty)));
                                    self.locals.insert(b_name, (an, b_ty));
                                }
                                for s in body {
                                    self.stmt(s);
                                }
                                self.locals = saved_locals;
                                self.line(&format!("br label %{end}"));
                                self.raw(&format!("{no}:"));
                            }
                        }
                        if let Some(b) = default {
                            for s in b {
                                self.stmt(s);
                            }
                        }
                        self.line(&format!("br label %{end}"));
                        self.raw(&format!("{end}:"));
                        return;
                    }
                }
                let end = self.l("mend");
                for (i, (pat, body)) in arms.iter().enumerate() {
                    let yes = self.l("my");
                    let no = self.l("mn");
                    let (p, _) = self.expr(pat);
                    let c1 = if let Type::Optional(inner) = &vt {
                        if matches!(pat.kind, ExprKind::None) {
                            let is_null = self.t();
                            self.line(&format!("{is_null} = icmp eq ptr {v}, null"));
                            is_null
                        } else {
                            let not_null = self.t();
                            self.line(&format!("{not_null} = icmp ne ptr {v}, null"));
                            let unbox_lbl = self.l("unbx");
                            let skip_lbl = self.l("skp");
                            let cmp_join = self.l("cj");
                            self.line(&format!("br i1 {not_null}, label %{unbox_lbl}, label %{skip_lbl}"));
                            self.raw(&format!("{unbox_lbl}:"));
                            let unboxed = if inner.is_ptr() || matches!(inner.as_ref(), Type::Optional(_) | Type::Json) {
                                v.clone()
                            } else if inner.as_ref() == &Type::Float {
                                let u = self.t();
                                self.line(&format!("{u} = call double @sn_unbox_f64(ptr {v})"));
                                u
                            } else {
                                let u = self.t();
                                self.line(&format!("{u} = call i64 @sn_unbox_i64(ptr {v})"));
                                u
                            };
                            let eq = self.eq_vals(unboxed, p, inner.as_ref());
                            let eq_i1 = self.as_i1(eq);
                            self.line(&format!("br label %{cmp_join}"));
                            self.raw(&format!("{skip_lbl}:"));
                            self.line(&format!("br label %{cmp_join}"));
                            self.raw(&format!("{cmp_join}:"));
                            let phi_res = self.t();
                            self.line(&format!("{phi_res} = phi i1 [ {eq_i1}, %{unbox_lbl} ], [ false, %{skip_lbl} ]"));
                            phi_res
                        }
                    } else {
                        let eq = self.eq_vals(v.clone(), p, &vt);
                        self.as_i1(eq)
                    };
                    self.line(&format!("br i1 {c1}, label %{yes}, label %{no}"));
                    self.raw(&format!("{yes}:"));
                    for s in body {
                        self.stmt(s);
                    }
                    self.line(&format!("br label %{end}"));
                    self.raw(&format!("{no}:"));
                    let _ = i;
                }
                if let Some(b) = default {
                    for s in b {
                        self.stmt(s);
                    }
                }
                self.line(&format!("br label %{end}"));
                self.raw(&format!("{end}:"));
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    let (r, t) = self.expr(v);
                    // A void function may `return <void expr>` (e.g.
                    // `return super.m()` where the parent method is void):
                    // evaluate the expression, then leave like a bare return.
                    if self.current_fn_ret == Type::Void {
                        let _ = (r, t);
                        if !self.contract_exit.is_empty() {
                            self.contract_exit_check(None);
                        }
                        self.exit_active_scopes_with_err(None);
                        self.line("ret void");
                        return;
                    }
                    // SWARM RABBIT HOLE — Wave 15 (Impl-T): the fn-exit
                    // degraded-ensures assertions — evaluated at the
                    // return point, result bound to the (coerced)
                    // return value, BEFORE the deferred statements
                    // run (the ensures holds of the returned state).
                    if !self.contract_exit.is_empty() {
                        let rt = self.current_fn_ret.clone();
                        let (rc, _) = self.coerce(r.clone(), &t, &rt);
                        self.contract_exit_check(Some((rc, rt)));
                    }
                    let err_cond = if self.defer_mark.is_some() {
                        match &t {
                            Type::Error => {
                                let is_err = self.t();
                                self.line(&format!("{is_err} = icmp ne ptr {r}, null"));
                                Some(is_err)
                            }
                            Type::Tuple(ts) => {
                                if let Some(idx) = ts.iter().rposition(|elem| *elem == Type::Error) {
                                    let st = tuple_ll(ts);
                                    let err_val = self.t();
                                    self.line(&format!("{err_val} = extractvalue {st} {r}, {idx}"));
                                    let is_err = self.t();
                                    self.line(&format!("{is_err} = icmp ne ptr {err_val}, null"));
                                    Some(is_err)
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    self.exit_active_scopes_with_err(err_cond.as_deref());
                    if let Type::Tuple(ts) = t {
                        let ret_ty = self.current_fn_ret.clone();
                        let (mut final_r, cur_ts) = if matches!(ret_ty, Type::Tuple(_)) && Type::Tuple(ts.clone()) != ret_ty {
                            let (cr, ct) = self.coerce(r, &Type::Tuple(ts), &ret_ty);
                            let cts = match ct {
                                Type::Tuple(v) => v,
                                _ => unreachable!(),
                            };
                            (cr, cts)
                        } else {
                            (r, ts)
                        };
                        for (i, elem_t) in cur_ts.iter().enumerate() {
                            if let Type::Record(rn) = elem_t {
                                let sz = self.db.records.get(rn).map(|r| r.size).unwrap_or(8);
                                let st = tuple_ll(&cur_ts);
                                let orig_ptr = self.t();
                                self.line(&format!("{orig_ptr} = extractvalue {st} {final_r}, {i}"));
                                let mem = self.t();
                                self.line(&format!("{mem} = call ptr @sn_alloc(i64 {sz})"));
                                self.line(&format!("call void @sn_record_copy(ptr {mem}, ptr {orig_ptr}, i64 {sz})"));
                                let next_r = self.t();
                                self.line(&format!("{next_r} = insertvalue {st} {final_r}, ptr {mem}, {i}"));
                                final_r = next_r;
                            }
                        }
                        self.line(&format!("ret {} {final_r}", tuple_ll(&cur_ts)));
                    } else if let Type::Record(rn) = &t {
                        let sz = self.db.records.get(rn).map(|r| r.size).unwrap_or(8);
                        let mem = self.t();
                        self.line(&format!("{mem} = call ptr @sn_alloc(i64 {sz})"));
                        self.line(&format!("call void @sn_record_copy(ptr {mem}, ptr {r}, i64 {sz})"));
                        self.line(&format!("ret ptr {mem}"));
                    } else {
                        let ret_ty = self.current_fn_ret.clone();
                        let (r, _) = self.coerce(r, &t, &ret_ty);
                        self.line(&format!("ret {} {r}", llty(&ret_ty)));
                    }
                } else {
                    // SWARM RABBIT HOLE — Wave 15 (Impl-T): a bare
                    // return in a void fn — the degraded ensures
                    // atoms reference params only (the validator
                    // rejects 'result' without an int return).
                    if !self.contract_exit.is_empty() {
                        self.contract_exit_check(None);
                    }
                    self.exit_active_scopes_with_err(None);
                    self.line("ret void");
                }
            }
            Stmt::Stop(_) => {
                if let Some((_, brk, lock_depth)) = self.loops.last().cloned() {
                    self.release_locks_from(lock_depth);
                    self.line(&format!("br label %{brk}"));
                    let dead = self.l("dead");
                    self.raw(&format!("{dead}:"));
                }
            }
            Stmt::Skip(_) => {
                if let Some((cont, _, lock_depth)) = self.loops.last().cloned() {
                    self.release_locks_from(lock_depth);
                    self.line(&format!("br label %{cont}"));
                    let dead = self.l("dead");
                    self.raw(&format!("{dead}:"));
                }
            }
            Stmt::SpawnBlock { body, .. } => self.spawn_block(body, false),
            Stmt::GoroutineBlock { body, .. } => self.spawn_block(body, true),
            Stmt::NurseryBlock { body, .. } => {
                let nursery = self.t();
                self.line(&format!("{nursery} = call ptr @sn_nursery_new()"));
                self.active_nurseries.push(nursery.clone());
                let prev_nursery = self.current_nursery.replace(nursery.clone());
                for s in body {
                    self.stmt(s);
                }
                if !self.terminated {
                    self.line(&format!("call void @sn_nursery_wait(ptr {nursery})"));
                }
                self.active_nurseries.pop();
                self.current_nursery = prev_nursery;
            }
            Stmt::SpawnExpr { expr, .. } => {
                if let ExprKind::Call { .. } = &expr.kind {
                    self.spawn_block(&[Stmt::Expr(expr.clone())], false);
                } else {
                    self.expr(expr);
                }
            }
            Stmt::LockBlock { name, body, .. } => {
                let an = if let Some((loc, _)) = self.locals.get(name).cloned() {
                    loc
                } else if self.db.globals.contains_key(name) {
                    format!("@sn_g_{name}")
                } else {
                    panic!("lock {name}");
                };
                let lk = self.t();
                self.line(&format!("{lk} = load ptr, ptr {an}"));
                self.line(&format!("call void @sn_lock_acq(ptr {lk})"));
                self.active_locks.push(lk.clone());
                for s in body {
                    self.stmt(s);
                }
                self.active_locks.pop();
                if !self.terminated {
                    self.line(&format!("call void @sn_lock_rel(ptr {lk})"));
                }
            }
            Stmt::New { ty, type_args, name, args, .. } => {
                let resolved = if !type_args.is_empty() {
                    crate::check::mono_name(ty, type_args)
                } else {
                    ty.clone()
                };
                let info = self.db.blueprints.get(&resolved).cloned().unwrap_or_else(|| {
                    panic!("unknown blueprint '{resolved}'");
                });
                let tid = info.type_id;
                let obj = self.t();
                self.line(&format!(
                    "{obj} = call ptr @sn_obj_new(i64 {}, i64 {tid}, ptr @vtab_{})",
                    info.size, resolved
                ));
                for f in &info.fields {
                    if let Some(init) = &f.init {
                        let (vr, vt) = self.expr(init);
                        let (vr, _) = self.coerce(vr, &vt, &f.ty);
                        let fp = self.t();
                        self.line(&format!(
                            "{fp} = getelementptr i8, ptr {obj}, i64 {}",
                            f.offset
                        ));
                        self.line(&format!("store {} {vr}, ptr {fp}", llty(&f.ty)));
                    }
                }
                // Evaluate every argument exactly once, in source order. An
                // argument that binds an `inout` `create` parameter is
                // evaluated as an lvalue address, not a value.
                enum CtorArg {
                    Named(String, String, Type, bool),
                    Pos(String, Type, bool),
                }
                let create_sig = self.db.funcs.get(&format!("{resolved}::create")).cloned();
                let has_create = create_sig.is_some();
                let mut evald: Vec<CtorArg> = Vec::new();
                let mut epos = 0usize;
                for a in args {
                    match a {
                        Arg::Named { name: fnm, value } => {
                            let is_inout = create_sig
                                .as_ref()
                                .and_then(|s| s.params.iter().position(|p| p.0 == *fnm))
                                .and_then(|i| {
                                    create_sig.as_ref().and_then(|s| s.inout_params.get(i).copied())
                                })
                                .unwrap_or(false);
                            let (v, t) = if is_inout {
                                self.lvalue_addr(value)
                            } else {
                                self.expr(value)
                            };
                            evald.push(CtorArg::Named(fnm.clone(), v, t, is_inout));
                        }
                        Arg::Pos(value) => {
                            let is_inout = create_sig
                                .as_ref()
                                .and_then(|s| s.inout_params.get(epos).copied())
                                .unwrap_or(false);
                            let (v, t) = if is_inout {
                                self.lvalue_addr(value)
                            } else {
                                self.expr(value)
                            };
                            evald.push(CtorArg::Pos(v, t, is_inout));
                            epos += 1;
                        }
                        Arg::Inout(value) => {
                            let (v, t) = self.lvalue_addr(value);
                            evald.push(CtorArg::Pos(v, t, true));
                            epos += 1;
                        }
                    }
                }
                // Field initialisation: named args match fields by name;
                // positional args match fields in declaration order only
                // when there is no create (with a create they are its args).
                let mut pos_idx = 0usize;
                for a in &evald {
                    match a {
                        CtorArg::Named(fnm, v, vt, is_addr) => {
                            if let Some(f) = info.fields.iter().find(|f| f.name == *fnm) {
                                let src = if *is_addr {
                                    let r = self.t();
                                    self.line(&format!("{r} = load {}, ptr {v}", llty(vt)));
                                    r
                                } else {
                                    v.clone()
                                };
                                let (vr, _) = self.coerce(src, vt, &f.ty);
                                let fp = self.t();
                                self.line(&format!(
                                    "{fp} = getelementptr i8, ptr {obj}, i64 {}",
                                    f.offset
                                ));
                                self.line(&format!("store {} {vr}, ptr {fp}", llty(&f.ty)));
                            }
                        }
                        CtorArg::Pos(v, vt, is_addr) => {
                            if !has_create {
                                if let Some(f) = info.fields.get(pos_idx) {
                                    let src = if *is_addr {
                                        let r = self.t();
                                        self.line(&format!("{r} = load {}, ptr {v}", llty(vt)));
                                        r
                                    } else {
                                        v.clone()
                                    };
                                    let (vr, _) = self.coerce(src, vt, &f.ty);
                                    let fp = self.t();
                                    self.line(&format!(
                                        "{fp} = getelementptr i8, ptr {obj}, i64 {}",
                                        f.offset
                                    ));
                                    self.line(&format!("store {} {vr}, ptr {fp}", llty(&f.ty)));
                                }
                            }
                            pos_idx += 1;
                        }
                    }
                }
                // Constructor: an instance `create` runs on the new object
                // with the supplied arguments; a static `create` is a
                // factory whose returned object becomes the binding (only
                // invoked when arguments were supplied, so a no-arg `new T
                // t()` never recurses into the factory).
                let mut obj_final = obj.clone();
                if let Some(sig) = create_sig.as_ref() {
                    let mut bound: Vec<Option<(String, Type)>> = vec![None; sig.params.len()];
                    let mut ppos = 0usize;
                    for a in &evald {
                        match a {
                            CtorArg::Pos(v, t, _) => {
                                if ppos < sig.params.len() {
                                    bound[ppos] = Some((v.clone(), t.clone()));
                                }
                                ppos += 1;
                            }
                            CtorArg::Named(fnm, v, t, _) => {
                                if let Some(i) = sig.params.iter().position(|p| p.0 == *fnm) {
                                    bound[i] = Some((v.clone(), t.clone()));
                                }
                            }
                        }
                    }
                    let supplied = bound.iter().any(|b| b.is_some());
                    let mut argv: Vec<String> = Vec::new();
                    for (i, p) in sig.params.iter().enumerate() {
                        let is_inout = sig.inout_params.get(i).copied().unwrap_or(false);
                        if let Some((v, t)) = bound[i].take() {
                            if is_inout {
                                // Already an lvalue address from evaluation.
                                argv.push(format!("ptr {v}"));
                            } else {
                                let (v2, _) = self.coerce(v, &t, &p.1);
                                argv.push(format!("{} {v2}", llty(&p.1)));
                            }
                        } else if let Some(Some(dflt)) = sig.defaults.get(i) {
                            let (dv, dt) = self.expr(dflt);
                            let (dv2, _) = self.coerce(dv, &dt, &p.1);
                            argv.push(format!("{} {dv2}", llty(&p.1)));
                        } else if is_inout || p.1.is_ptr() || matches!(p.1, Type::Optional(_)) {
                            argv.push("ptr null".into());
                        } else if p.1 == Type::Float {
                            argv.push("double 0.0".into());
                        } else if matches!(p.1, Type::Tuple(_)) {
                            argv.push(format!("{} zeroinitializer", llty(&p.1)));
                        } else {
                            argv.push(format!("{} 0", llty(&p.1)));
                        }
                    }
                    if !sig.is_static {
                        let mut full = vec![format!("ptr {obj}")];
                        full.extend(argv);
                        self.line(&format!("call void @{}({})", sig.llvm, full.join(", ")));
                    } else if supplied {
                        let r = self.t();
                        self.line(&format!("{r} = call ptr @{}({})", sig.llvm, argv.join(", ")));
                        obj_final = r;
                    }
                }
                let an = format!("%v_{name}");
                self.emit_alloca(&format!("{an} = alloca ptr"));
                self.line(&format!("store ptr {obj_final}, ptr {an}"));
                self.locals
                    .insert(name.clone(), (an, Type::Blueprint(resolved.clone())));
                self.concrete_types.insert(name.clone(), resolved.clone());
                if !self.loops.is_empty() {
                    // Its alloca lives in the loop body and does not dominate
                    // anything after the loop.
                    self.loop_locals.insert(name.clone());
                }
            }
            Stmt::Defer { body, .. } => {
                // Function-scoped, dynamic defer: capture the referenced
                // locals by value into a closure and register it on the
                // runtime defer stack at the point control reaches this
                // statement. It runs at function exit only if it was
                // actually reached (once per iteration inside a loop).
                let clos = self.lower_closure(&[], &Type::Void, body, None);
                self.line(&format!("call void @sn_defer_push(ptr {clos}, i64 0)"));
            }
            Stmt::ErrDefer { body, .. } => {
                let clos = self.lower_closure(&[], &Type::Void, body, None);
                self.line(&format!("call void @sn_defer_push(ptr {clos}, i64 1)"));
            }
            Stmt::Region { body, .. } => {
                // SWARM RABBIT HOLE — D0 gap #2/#3 (Impl-B, Wave 5): the
                // region pair becomes two memory ops on the fast path
                // (W2F §2: load `top` at entry, one store at exit) instead
                // of two checked runtime calls. Lane 0 is the only lane the
                // region lowering uses (D0: ir.rs region arm). The 1-store
                // restore skips @sn_lane_restore's frozen/bounds checks —
                // licensed by Theorem A / W2A §4.3(iii): the watermark is
                // this region's own entry save and no frozen block is
                // lexically open at the exit. Debug builds (-O0) keep the
                // runtime calls.
                let wm = if lane_inline_on() {
                    let top_addr = self.lane_field_addr("0", 1);
                    // The old @sn_lane_save call lazily initialized the
                    // lane; the inline load needs that too — one predicted
                    // branch at region entry, with the initialization left
                    // to the old call on the cold path.
                    let init_addr = self.lane_field_addr("0", 4);
                    let init = self.t();
                    self.line(&format!("{init} = load i32, ptr {init_addr}"));
                    let uninit = self.t();
                    self.line(&format!("{uninit} = icmp eq i32 {init}, 0"));
                    let l_init = self.l("laneinit");
                    let l_go = self.l("lanego");
                    self.line(&format!("br i1 {uninit}, label %{l_init}, label %{l_go}"));
                    self.raw(&format!("{l_init}:"));
                    let cold = self.t();
                    self.line(&format!("{cold} = call ptr @sn_lane_save(i64 0)"));
                    self.line(&format!("br label %{l_go}"));
                    self.raw(&format!("{l_go}:"));
                    let wm = self.t();
                    self.line(&format!("{wm} = load ptr, ptr {top_addr}"));
                    wm
                } else {
                    let wm = self.t();
                    self.line(&format!("{wm} = call ptr @sn_lane_save(i64 0)"));
                    wm
                };
                self.active_regions.push(wm.clone());
                for s in body {
                    self.stmt(s);
                }
                if !self.terminated {
                    // Wave 6 (Impl-D, T-FIBR "rewind re-poisons"): in poison
                    // emission mode the freed range [watermark, old_top) is
                    // re-filled with 0xAA at the rewind, on BOTH lowerings —
                    // the inline 1-store restore used to skip it entirely
                    // (Impl-B's documented residual), and the runtime call
                    // path only re-poisons under SN_POISON.
                    if lane_inline_on() && self.frozen_depth == 0 {
                        // 1-store reset (W2F §2: "1 store per lane").
                        let top_addr = self.lane_field_addr("0", 1);
                        if lane_poison_on() {
                            let old_top = self.t();
                            self.line(&format!("{old_top} = load ptr, ptr {top_addr}"));
                            self.emit_poison_range(&wm, &old_top);
                        }
                        self.line(&format!("store ptr {wm}, ptr {top_addr}"));
                    } else {
                        if lane_poison_on() {
                            let top_addr = self.lane_field_addr("0", 1);
                            let old_top = self.t();
                            self.line(&format!("{old_top} = load ptr, ptr {top_addr}"));
                            self.line(&format!("call void @sn_lane_restore(i64 0, ptr {wm})"));
                            self.emit_poison_range(&wm, &old_top);
                        } else {
                            self.line(&format!("call void @sn_lane_restore(i64 0, ptr {wm})"));
                        }
                    }
                }
                self.active_regions.pop();
            }
            Stmt::Frozen { body, .. } => {
                self.line("call void @sn_lane_freeze(i64 0)");
                // SWARM RABBIT HOLE — D0 gap #2 (Impl-B, Wave 5): track the
                // lexically open frozen depth so the inline bump/reset
                // lowering keeps the checked runtime calls wherever a
                // frozen block is open, preserving the loud runtime errors
                // for alloc/rewind on a frozen lane.
                self.frozen_depth += 1;
                for s in body {
                    self.stmt(s);
                }
                self.frozen_depth -= 1;
                if !self.terminated {
                    self.line("call void @sn_lane_unfreeze(i64 0)");
                }
            }
            // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
            // `unfrozen (P) { ... }` window's lowering — Stmt::Frozen's
            // shape (ir.rs:1618) with the POOL's runtime freeze
            // discipline instead of the lane's: enter =
            // sn_pool_unfreeze(P) (the additive frozen_depth++ on
            // SnPool; debug-mode enforcement of the window), body,
            // exit = sn_pool_freeze(P). `self.terminated` handles the
            // early-return unwind (the Frozen lowering's guarantee);
            // panic unwinds re-freeze in the runtime's fatal path — a
            // panicked program never resumes, so the only escape the
            // window must close is the structured one. The pool
            // pointer is LOADED from its slot (the alloca for a local
            // pool, @sn_g_{n} for a global one — lvalue_addr resolves
            // both, and each is a ptr-to-slot).
            Stmt::Unfrozen { pool, body, .. } => {
                let (pa, _) = self.lvalue_addr(&Expr {
                    kind: ExprKind::Ident(pool.clone()),
                    span: Span::dummy(),
                });
                let pv = self.t();
                self.line(&format!("{pv} = load ptr, ptr {pa}"));
                self.line(&format!("call void @sn_pool_unfreeze(ptr {pv})"));
                for s in body {
                    self.stmt(s);
                }
                if !self.terminated {
                    self.line(&format!("call void @sn_pool_freeze(ptr {pv})"));
                }
            }
            // SWARM RABBIT HOLE — Wave 13 (Impl-R, Cohort Delta): the
            // WAVE REGION's lowering (W2B §4.2's event structure,
            // literalized):
            //   (e1) wave entry: allocate the SnWave context and
            //        CAPTURE the seam cells — one sn_wave_capture per
            //        cell the checker registered (CheckDb.
            //        wave_captures, sorted names), each cell loaded
            //        from its module slot @sn_g_{name} (the DIFF-4
            //        global-pool convention; lvalue_addr resolves the
            //        global). The capture registers pointer identity —
            //        the runtime's slot table is the read_W/contrib
            //        lookup, so aliases resolve to the same slot.
            //   (e2) the body: read_W/contrib lower against the
            //        innermost open wave (wave_stack.last()) — the
            //        checker guarantees exactly one (nested waves are
            //        E0812).
            //   (e3) wave exit = J(W): sn_wave_join — the J2 batched
            //        canonical fold (one atomic ⊔ per seam cell; the
            //        join frees the context). The checker rejects
            //        early returns in the body (the exit edge
            //        contrib→exit→J(W) is structural), so the join is
            //        reached on every path that leaves the block.
            Stmt::Wave { tile, body, span } => {
                let key = (span.file, span.start, span.end);
                let captures = self
                    .db
                    .wave_captures
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                let w = self.t();
                self.line(&format!(
                    "{w} = call ptr @sn_wave_new(i64 {})",
                    captures.len()
                ));
                let mut seam_vals: Vec<(String, String)> = Vec::with_capacity(captures.len());
                for (i, name) in captures.iter().enumerate() {
                    let (ca, _) = self.lvalue_addr(&Expr {
                        kind: ExprKind::Ident(name.clone()),
                        span: Span::dummy(),
                    });
                    let cv = self.t();
                    self.line(&format!("{cv} = load ptr, ptr {ca}"));
                    self.line(&format!(
                        "call void @sn_wave_capture(ptr {w}, i64 {i}, ptr {cv})"
                    ));
                    seam_vals.push((name.clone(), cv));
                }
                if let Some(tr) = tile {
                    // Wave Slice-2: parallel multi-tile lowering via sn_wave_run_tiles.
                    let (lo_v, _) = self.expr(&tr.lo);
                    let (hi_v, _) = self.expr(&tr.hi);
                    let ntiles = self.t();
                    self.line(&format!("{ntiles} = sub i64 {hi_v}, {lo_v}"));

                    let mut caps: Vec<String> = Vec::new();
                    collect_idents(body, &mut caps);
                    caps.retain(|n| self.locals.contains_key(n) && n != &tr.var);
                    caps.sort();
                    caps.dedup();

                    let seq = self.next_child();
                    let fname = format!("__sn_wave_tile_{}_{}", self.sym_key, seq);
                    // Pack: [caps (8B each), seam_vals (8B each), lo_v (8B)]
                    let nslots = caps.len() + seam_vals.len() + 1;
                    let nbytes = (nslots * 8) as i64;
                    let ctx_ptr = self.t();
                    self.emit_alloca(&format!("{ctx_ptr} = alloca [{nbytes} x i8], align 8"));

                    for (i, n) in caps.iter().enumerate() {
                        let (an, t) = self.locals.get(n).cloned().unwrap();
                        let v = self.t();
                        self.line(&format!("{v} = load {}, ptr {an}", llty(&t)));
                        let slot = self.t();
                        self.line(&format!(
                            "{slot} = getelementptr i8, ptr {ctx_ptr}, i64 {}",
                            i * 8
                        ));
                        if t.is_ptr() || matches!(t, Type::Optional(_)) {
                            self.line(&format!("store ptr {v}, ptr {slot}"));
                        } else {
                            self.line(&format!("store {} {v}, ptr {slot}", llty(&t)));
                        }
                    }
                    for (j, (_, cv)) in seam_vals.iter().enumerate() {
                        let slot = self.t();
                        self.line(&format!(
                            "{slot} = getelementptr i8, ptr {ctx_ptr}, i64 {}",
                            (caps.len() + j) * 8
                        ));
                        self.line(&format!("store ptr {cv}, ptr {slot}"));
                    }
                    let lo_slot = self.t();
                    self.line(&format!(
                        "{lo_slot} = getelementptr i8, ptr {ctx_ptr}, i64 {}",
                        (caps.len() + seam_vals.len()) * 8
                    ));
                    self.line(&format!("store i64 {lo_v}, ptr {lo_slot}"));

                    self.line(&format!(
                        "call void @sn_wave_run_tiles(ptr {w}, i64 {ntiles}, ptr @{fname}, ptr {ctx_ptr})"
                    ));
                    self.line(&format!("call void @sn_wave_join(ptr {w})"));

                    let cap_tys: Vec<(String, Type)> = caps
                        .iter()
                        .map(|n| (n.clone(), self.locals.get(n).unwrap().1.clone()))
                        .collect();
                    let seam_names: Vec<String> = seam_vals.into_iter().map(|(n, _)| n).collect();
                    let mut nested = Vec::new();
                    let buf = {
                        let (cf, cl, _) = self.cur_loc.unwrap_or((0, 1, 1));
                        let (child_sub, dbg_att) = self.dbg.sub_gated("<wave_tile>", cf, cl, &fname);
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
                            current_fn_ret: Type::Void,
                            defer_mark: None,
        has_gc_collect: false,
                            current_nursery: None,
                            spawn_parent_nursery: None,
                            active_locks: Vec::new(),
                            active_nurseries: Vec::new(),
                            active_regions: Vec::new(),
                            frozen_depth: 0,
                            wave_stack: vec!["%wave".to_string()],
                            contract_entry: Vec::new(),
                            contract_exit: Vec::new(),
                        };
                        if dbg_info_on() {
                            child.cur_loc = Some((cf, cl, 1));
                        }
                        for (i, (n, t)) in cap_tys.iter().enumerate() {
                            let slot = child.t();
                            child.line(&format!(
                                "{slot} = getelementptr i8, ptr %ctx, i64 {}",
                                i * 8
                            ));
                            let an = format!("%v_{n}");
                            child.emit_alloca(&format!("{an} = alloca {}", llty(t)));
                            let v = child.t();
                            child.line(&format!("{v} = load {}, ptr {slot}", llty(t)));
                            child.line(&format!("store {} {v}, ptr {an}", llty(t)));
                            child.locals.insert(n.clone(), (an, t.clone()));
                        }
                        for (j, sname) in seam_names.iter().enumerate() {
                            let slot = child.t();
                            child.line(&format!(
                                "{slot} = getelementptr i8, ptr %ctx, i64 {}",
                                (cap_tys.len() + j) * 8
                            ));
                            let an = format!("%v_seam_{j}");
                            child.emit_alloca(&format!("{an} = alloca ptr"));
                            let v = child.t();
                            child.line(&format!("{v} = load ptr, ptr {slot}"));
                            child.line(&format!("store ptr {v}, ptr {an}"));
                            child.locals.insert(sname.clone(), (an, Type::Ptr));
                        }
                        let lo_slot = child.t();
                        child.line(&format!(
                            "{lo_slot} = getelementptr i8, ptr %ctx, i64 {}",
                            (cap_tys.len() + seam_names.len()) * 8
                        ));
                        let lo_ld = child.t();
                        child.line(&format!("{lo_ld} = load i64, ptr {lo_slot}"));
                        let tid_val = child.t();
                        child.line(&format!("{tid_val} = add i64 {lo_ld}, %raw_tid"));
                        let tid_an = format!("%v_{}", tr.var);
                        child.emit_alloca(&format!("{tid_an} = alloca i64"));
                        child.line(&format!("store i64 {tid_val}, ptr {tid_an}"));
                        child.locals.insert(tr.var.clone(), (tid_an, Type::Int));

                        for s in body {
                            child.stmt(s);
                        }
                        if !child.terminated {
                            child.line("ret void");
                        }
                        let mut out = format!(
                            "define void @{fname}(ptr %wave, ptr %ctx, i64 %raw_tid){dbg_att} {{
entry:
"
                        );
                        for a in &child.allocas {
                            out.push_str(&format!("  {a}
"));
                        }
                        out.push_str(&child.buf);
                        out.push_str("}

");
                        out
                    };
                    self.extra_fns.extend(nested);
                    self.extra_fns.push(buf);
                } else {
                    self.wave_stack.push(w.clone());
                    for s in body {
                        self.stmt(s);
                    }
                    self.wave_stack.pop();
                    if !self.terminated {
                        self.line(&format!("call void @sn_wave_join(ptr {w})"));
                    }
                }
            }
            Stmt::Guard { cond, else_body, .. } => {
                let (c, _) = self.expr(cond);
                let c1 = self.as_i1(c);
                let l_ok = self.l("guard_ok");
                let l_else = self.l("guard_else");
                self.line(&format!("br i1 {c1}, label %{l_ok}, label %{l_else}"));
                self.raw(&format!("{l_else}:"));
                for s in else_body {
                    self.stmt(s);
                }
                // The else block must terminate before the ok label:
                // without this branch the label lands mid-block and
                // clang rejects the module ("expected instruction
                // opcode"). A body that already returned (or broke)
                // has its own terminator and needs no extra branch.
                if !self.terminated {
                    self.line(&format!("br label %{l_ok}"));
                }
                self.raw(&format!("{l_ok}:"));
            }
            Stmt::Asm { template, clobbers, .. } => {
                self.emit_asm(template, clobbers);
            }
            Stmt::NestedFn(f) => {
                let ret = f.ret.as_ref().map(ast_to_type).unwrap_or(Type::Void);
                let clos = self.lower_closure(&f.params, &ret, &f.body, Some(&f.name));
                let an = format!("%v_{}_{}", f.name, self.l("lv"));
                self.emit_alloca(&format!("{an} = alloca ptr"));
                self.line(&format!("store ptr {clos}, ptr {an}"));
                let ty = Type::Fn {
                    params: f.params.iter().map(|p| resolve_type_ast(&p.ty, self.db)).collect(),
                    ret: Box::new(ret),
                };
                self.locals.insert(f.name.clone(), (an, ty));
            }
        }
    }

    pub(super) fn release_locks_from(&mut self, depth: usize) {
        if depth >= self.active_locks.len() {
            return;
        }
        let locks: Vec<String> = self.active_locks[depth..].to_vec();
        for lk in locks.iter().rev() {
            self.line(&format!("call void @sn_lock_rel(ptr {lk})"));
        }
    }

    pub(super) fn release_active_locks(&mut self) {
        self.release_locks_from(0);
    }

    pub(super) fn exit_active_scopes(&mut self) {
        self.exit_active_scopes_with_err(None);
    }

    pub(super) fn exit_active_scopes_with_err(&mut self, err_cond: Option<&str>) {
        self.unwind_defers(err_cond);
        self.release_active_locks();
        let regions = self.active_regions.clone();
        for wm in regions.iter().rev() {
            self.line(&format!("call void @sn_lane_restore(i64 0, ptr {wm})"));
        }
        let waves = self.wave_stack.clone();
        for w in waves.iter().rev() {
            self.line(&format!("call void @sn_wave_join(ptr {w})"));
        }
        let nurseries = self.active_nurseries.clone();
        for n in nurseries.iter().rev() {
            self.line(&format!("call void @sn_nursery_wait(ptr {n})"));
        }
        if let Some(pn) = self.spawn_parent_nursery.clone() {
            self.line(&format!("call void @sn_nursery_leave_task(ptr {pn})"));
        }
    }

    /// True when any statement in the tree (outside nested fns) is a
    /// defer / errdefer. Frames without one pay nothing: no mark, no
    /// unwind call.
    pub(super) fn stmts_have_defer(stmts: &[Stmt]) -> bool {
        for s in stmts {
            match s {
                Stmt::Defer { .. } | Stmt::ErrDefer { .. } => return true,
                Stmt::If { then_body, else_ifs, else_body, .. } => {
                    if Self::stmts_have_defer(then_body) {
                        return true;
                    }
                    if else_ifs.iter().any(|(_, b)| Self::stmts_have_defer(b)) {
                        return true;
                    }
                    if let Some(b) = else_body {
                        if Self::stmts_have_defer(b) {
                            return true;
                        }
                    }
                }
                Stmt::While { body, .. }
                | Stmt::ForCount { body, .. }
                | Stmt::ForIn { body, .. }
                | Stmt::Region { body, .. }
                | Stmt::NurseryBlock { body, .. }
                | Stmt::Frozen { body, .. }
                | Stmt::Unfrozen { body, .. }
                | Stmt::LockBlock { body, .. }
                | Stmt::SpawnBlock { body, .. }
                | Stmt::GoroutineBlock { body, .. }
                | Stmt::Wave { body, .. } => {
                    if Self::stmts_have_defer(body) {
                        return true;
                    }
                }
                Stmt::Match { arms, default, .. } => {
                    if arms.iter().any(|(_, b)| Self::stmts_have_defer(b)) {
                        return true;
                    }
                    if let Some(b) = default {
                        if Self::stmts_have_defer(b) {
                            return true;
                        }
                    }
                }
                Stmt::Guard { else_body, .. } => {
                    if Self::stmts_have_defer(else_body) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Record the frame's defer-stack mark at function entry (only when
    /// the body actually contains a defer/errdefer).
    fn stmts_have_gc_collect(stmts: &[Stmt]) -> bool {
        for s in stmts {
            match s {
                Stmt::Expr(e) => {
                    if let ExprKind::Call { callee, .. } = &e.kind {
                        if matches!(&callee.kind, ExprKind::Ident(n) if n == "gc_collect") {
                            return true;
                        }
                    }
                }
                Stmt::If { then_body, else_ifs, else_body, .. } => {
                    if Self::stmts_have_gc_collect(then_body)
                        || else_ifs.iter().any(|(_, b)| Self::stmts_have_gc_collect(b))
                        || else_body.as_ref().is_some_and(|b| Self::stmts_have_gc_collect(b))
                    {
                        return true;
                    }
                }
                Stmt::While { body, .. }
                | Stmt::ForCount { body, .. }
                | Stmt::ForIn { body, .. }
                | Stmt::Region { body, .. }
                | Stmt::NurseryBlock { body, .. }
                | Stmt::Frozen { body, .. }
                | Stmt::Unfrozen { body, .. }
                | Stmt::LockBlock { body, .. }
                | Stmt::SpawnBlock { body, .. }
                | Stmt::GoroutineBlock { body, .. }
                | Stmt::Wave { body, .. } => {
                    if Self::stmts_have_gc_collect(body) {
                        return true;
                    }
                }
                Stmt::Match { arms, default, .. } => {
                    if arms.iter().any(|(_, b)| Self::stmts_have_gc_collect(b))
                        || default.as_ref().is_some_and(|b| Self::stmts_have_gc_collect(b))
                    {
                        return true;
                    }
                }
                Stmt::Guard { else_body, .. } => {
                    if Self::stmts_have_gc_collect(else_body) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn setup_defer_mark(&mut self, body: &[Stmt]) {
        self.has_gc_collect = Self::stmts_have_gc_collect(body);
        let owndrop = self
            .db
            .fns_with_owndrop
            .contains(&self.fn_key);
        if owndrop || Self::stmts_have_defer(body) {
            // A unique temp name, never `%v_<param>`: a hardcoded
            // `%v_dmark` collided with a user parameter literally named
            // `dmark` ("multiple definition of local value 'v_dmark'").
            let an = self.t();
            self.emit_alloca(&format!("{an} = alloca i64"));
            let m = self.t();
            self.line(&format!("{m} = call i64 @sn_defer_mark()"));
            self.line(&format!("store i64 {m}, ptr {an}"));
            self.defer_mark = Some(an);
        }
    }

    /// Run every defer/errdefer registered since this frame's mark, LIFO,
    /// and pop them. errdefer entries run only when `err_cond` says the
    /// frame is exiting with an error.
    pub(super) fn unwind_defers(&mut self, err_cond: Option<&str>) {
        let Some(mark) = self.defer_mark.clone() else { return };
        let m = self.t();
        self.line(&format!("{m} = load i64, ptr {mark}"));
        let e = match err_cond {
            None => "0".to_string(),
            Some("1") | Some("true") => "1".to_string(),
            Some(c) => {
                let z = self.t();
                self.line(&format!("{z} = zext i1 {c} to i64"));
                z
            }
        };
        self.line(&format!("call void @sn_defer_unwind(i64 {m}, i64 {e})"));
    }

    pub(super) fn if_chain(
        &mut self,
        cond: &Expr,
        then_body: &[Stmt],
        else_ifs: &[(Expr, Vec<Stmt>)],
        else_body: &Option<Vec<Stmt>>,
        idx: usize,
        end: &str,
    ) {
        let yes = self.l("ify");
        let no = self.l("ifn");
        let (c, _) = self.expr(cond);
        let c1 = self.as_i1(c);
        self.line(&format!("br i1 {c1}, label %{yes}, label %{no}"));
        self.raw(&format!("{yes}:"));
        for s in then_body {
            self.stmt(s);
        }
        self.line(&format!("br label %{end}"));
        self.raw(&format!("{no}:"));
        if idx < else_ifs.len() {
            let (c2, b2) = &else_ifs[idx];
            self.if_chain(c2, b2, else_ifs, else_body, idx + 1, end);
        } else if let Some(b) = else_body {
            for s in b {
                self.stmt(s);
            }
            self.line(&format!("br label %{end}"));
        } else {
            self.line(&format!("br label %{end}"));
        }
    }

    pub(super) fn spawn_block(&mut self, body: &[Stmt], _green: bool) {
        let active_nursery = self.current_nursery.clone();
        if let Some(ref nursery) = active_nursery {
            self.line(&format!("call void @sn_nursery_enter_task(ptr {nursery})"));
        }
        let mut caps: Vec<String> = Vec::new();
        collect_idents(body, &mut caps);
        caps.retain(|n| self.locals.contains_key(n));
        caps.sort();
        caps.dedup();
        // S4 (ARCH v4 §6): owner llvm symbol + the subtree-shared
        // ordinal — deterministic per function, no process-global
        // counter, and nested child Cxs can never re-emit a name (F22).
        let seq = self.next_child();
        let id = format!("{}_{}", self.sym_key, seq);
        let fname = format!("sn_spawn_{id}");
        let nursery_extra = if active_nursery.is_some() { 1 } else { 0 };
        let nbytes = ((caps.len() + nursery_extra) * 8) as i64;
        let env = if nbytes > 0 {
            let e = self.t();
            self.line(&format!("{e} = call ptr @sn_spawn_env_alloc(i64 {nbytes})"));
            e
        } else {
            "null".to_string()
        };
        for (i, n) in caps.iter().enumerate() {
            let (an, t) = self.locals.get(n).cloned().unwrap();
            let v = self.t();
            self.line(&format!("{v} = load {}, ptr {an}", llty(&t)));
            let slot = self.t();
            self.line(&format!(
                "{slot} = getelementptr i8, ptr {env}, i64 {}",
                i * 8
            ));
            if t.is_ptr() || matches!(t, Type::Optional(_)) {
                self.line(&format!("store ptr {v}, ptr {slot}"));
            } else {
                self.line(&format!("store i64 {v}, ptr {slot}"));
            }
        }
        if let Some(ref nursery) = active_nursery {
            let slot = self.t();
            self.line(&format!(
                "{slot} = getelementptr i8, ptr {env}, i64 {}",
                caps.len() * 8
            ));
            self.line(&format!("store ptr {nursery}, ptr {slot}"));
        }
        self.line(&format!("call void @sn_go_spawn(ptr @{fname}, ptr {env})"));
        let cap_tys: Vec<(String, Type)> = caps
            .iter()
            .map(|n| (n.clone(), self.locals.get(n).unwrap().1.clone()))
            .collect();
        let mut nested = Vec::new();
        let buf = {
            let (cf, cl, _) = self.cur_loc.unwrap_or((0, 1, 1));
            let (child_sub, dbg_att) = self.dbg.sub_gated("<closure>", cf, cl, &fname);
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
                // Wave 15 (Impl-T): synthetic child context — no
                // fn-level contract lowering (a closure/spawn body is
                // not the contracted function).
                contract_entry: Vec::new(),
                contract_exit: Vec::new(),
            };
            // S1b: the synthetic child's prologue inherits the parent's
            // location so its calls carry a valid !dbg when emission is on.
            if dbg_info_on() {
                child.cur_loc = Some((cf, cl, 1));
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
            let child_nursery = if active_nursery.is_some() {
                let slot = child.t();
                child.line(&format!(
                    "{slot} = getelementptr i8, ptr %env, i64 {}",
                    caps.len() * 8
                ));
                let cn = child.t();
                child.line(&format!("{cn} = load ptr, ptr {slot}"));
                child.current_nursery = Some(cn.clone());
                child.spawn_parent_nursery = Some(cn.clone());
                Some(cn)
            } else {
                None
            };
            if nbytes > 0 {
                child.line("call void @sn_spawn_env_free(ptr %env)");
            }
            child.setup_defer_mark(body);
            for s in body {
                child.stmt(s);
            }
            child.unwind_defers(None);
            child.release_active_locks();
            if !child.terminated {
                if let Some(ref cn) = child_nursery {
                    child.line(&format!("call void @sn_nursery_leave_task(ptr {cn})"));
                }
                child.line("ret void");
            }
            let mut out = format!("define void @{fname}(ptr %env){dbg_att} {{\nentry:\n");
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
    }

    pub(super) fn expr(&mut self, e: &Expr) -> (String, Type) {
        match &e.kind {
            ExprKind::Int(n) => (format!("{n}"), Type::Int),
            ExprKind::Float(f) => {
                let lit = format!("0x{:016X}", f.to_bits());
                (lit, Type::Float)
            }
            ExprKind::Dec { scaled, scale } => (format!("{scaled}"), Type::Dec(*scale)),
            ExprKind::Bool(b) => (if *b { "1".into() } else { "0".into() }, Type::Bool),
            ExprKind::None => ("null".into(), Type::None),
            ExprKind::Str(s) => {
                let _ = self.intern(s);
                (format!("@{}", str_obj_global(s)), Type::Str)
            }
            ExprKind::Self_ => {
                let (an, t) = self.locals.get("self").cloned().unwrap();
                if an.starts_with("%p_") {
                    return (an, t);
                }
                let v = self.t();
                let load_ty = match &t {
                    Type::Enum(en) if self.db.is_algebraic_enum(en) => "ptr".to_string(),
                    _ => llty(&t),
                };
                self.line(&format!("{v} = load {load_ty}, ptr {an}"));
                (v, t)
            }
            ExprKind::Ident(n) => {
                if let Some((an, t)) = self.locals.get(n).cloned() {
                    // A6: a fixed array passes its inline storage slot
                    // (like a record) — indexing/assignment gep into it.
                    if matches!(t, Type::Record(_) | Type::Array(_, _)) {
                        return (an, t);
                    }
                    let v = self.t();
                    self.line(&format!("{v} = load {}, ptr {an}", llty(&t)));
                    let want = self.lookup_ty(e);
                    // A8 (fixes GAPS 3.11's IR half): two instances of
                    // one generic blueprint share the template body's
                    // expr spans, so expr_ty's want can be the OTHER
                    // instance's type (Set<str> contaminating Set<int>'s
                    // key). The LOCAL's alloca decides representation —
                    // a ptr-ness disagreement is contamination, so the
                    // local wins and no cross-family coercion runs.
                    let want_ptrish = want.is_ptr() || matches!(want, Type::Optional(_));
                    let t_ptrish = t.is_ptr() || matches!(t, Type::Optional(_));
                    if want_ptrish != t_ptrish {
                        (v, t)
                    } else if want != t && want != Type::Int && (t.is_fixed_int() || t == Type::Int || matches!(t, Type::Optional(_))) {
                        let (v, wt) = self.coerce_narrow(v, &t, &want);
                        (v, wt)
                    } else if matches!((&t, &want), (Type::Optional(_), _)) && t != want {
                        self.coerce_narrow(v, &t, &want)
                    } else {
                        (v, t)
                    }
                } else if let Some(key) = self.db.resolved_calls.get(&(e.span.file, e.span.start, e.span.end)).cloned() {
                    let sig = self.db.funcs.get(&key).cloned().unwrap();
                    let c = self.fn_as_closure(&sig);
                    (c, Type::Fn {
                        params: sig.params.iter().map(|p| p.1.clone()).collect(),
                        ret: Box::new(sig.ret.clone()),
                    })
                } else if let Some(sig) = self.db.funcs.get(n).cloned() {
                    let c = self.fn_as_closure(&sig);
                    (c, Type::Fn {
                        params: sig.params.iter().map(|p| p.1.clone()).collect(),
                        ret: Box::new(sig.ret.clone()),
                    })
                } else if self.db.blueprints.contains_key(n) {
                    (n.clone(), Type::Blueprint(n.clone()))
                } else if let Some(v) = self.db.extern_consts.get(n).cloned() {
                    // A3 (PRODUCTION_READY_UPGRADE.md): extern consts fold
                    // to their literal — no storage, no init order.
                    (format!("{v}"), Type::Int)
                } else if let Some(t) = self.db.globals.get(n).cloned() {
                    if matches!(t, Type::Record(_) | Type::Array(_, _)) {
                        (format!("@sn_g_{n}"), t)
                    } else {
                        let v = self.t();
                        self.line(&format!("{v} = load {}, ptr @sn_g_{n}", llty(&t)));
                        let want = self.lookup_ty(e);
                        if want != t && want != Type::Int && (t.is_fixed_int() || t == Type::Int || matches!(t, Type::Optional(_))) {
                            let (v, wt) = self.coerce_narrow(v, &t, &want);
                            (v, wt)
                        } else if matches!((&t, &want), (Type::Optional(_), _)) && t != want {
                            self.coerce_narrow(v, &t, &want)
                        } else {
                            (v, t)
                        }
                    }
                } else {
                    (n.clone(), Type::Named(n.clone()))
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let want = self.lookup_ty(e);
                self.bin(*op, lhs, rhs, &want)
            }
            ExprKind::Unary { op, expr } => {
                let (v, t) = self.expr(expr);
                match op {
                    UnOp::Neg => {
                        if t == Type::Float {
                            let r = self.t();
                            self.line(&format!("{r} = fneg double {v}"));
                            return (r, t);
                        }
                        let r = self.t();
                        self.line(&format!("{r} = sub i64 0, {v}"));
                        (self.wrap_int(r, &t), t)
                    }
                    UnOp::Not => {
                        let r = self.t();
                        self.line(&format!("{r} = xor i64 {v}, 1"));
                        (r, Type::Bool)
                    }
                    UnOp::BitNot => {
                        let r = self.t();
                        self.line(&format!("{r} = xor i64 {v}, -1"));
                        let w = self.wrap_int(r, &t);
                        (w, t)
                    }
                }
            }
            ExprKind::Call { callee, type_args, args } => self.call(callee, type_args, args, e.span),
            ExprKind::Index { base, index } => {
                let (b, bt) = self.expr(base);
                let (i, _) = self.expr(index);
                match bt {
                    // A6 (PRODUCTION_READY_UPGRADE.md): the fixed array —
                    // bounds-checked inline gep; the oob edge is the
                    // fail-fast convention (sn_panic).
                    Type::Array(el, n) => {
                        let ok = self.t();
                        let l_ok = self.l("abok");
                        let l_bad = self.l("aboob");
                        self.line(&format!("{ok} = icmp ult i64 {i}, {n}"));
                        self.line(&format!("br i1 {ok}, label %{l_ok}, label %{l_bad}"));
                        self.raw(&format!("{l_bad}:"));
                        self.panic_msg("index out of bounds (fixed array)");
                        self.raw(&format!("br label %{l_ok}"));
                        self.raw(&format!("{l_ok}:"));
                        // B2: elements are PACKED ([N x i8/i16/i32/i64]) —
                        // load the packed cell, extend to the i64-resident
                        // in-language form.
                        let pty = llty_packed(&el);
                        let p = self.t();
                        self.line(&format!(
                            "{p} = getelementptr inbounds [{} x {}], ptr {b}, i64 0, i64 {i}",
                            n, pty
                        ));
                        if el.is_ptr() {
                            let r = self.t();
                            self.line(&format!("{r} = load ptr, ptr {p}"));
                            return (r, *el);
                        }
                        let raw = self.t();
                        self.line(&format!("{raw} = load {pty}, ptr {p}"));
                        let ext = packed_extend(&raw, &pty, &el);
                        let r = if ext == raw { raw } else { let t = self.t(); self.line(&format!("{t} = {ext}")); t };
                        let want = self.lookup_ty(e);
                        let (r2, wt) = self.coerce_narrow(r, &el, &want);
                        (r2, wt)
                    }
                    Type::List(el) => {
                        let r = self.t();
                        if el.is_ptr() || matches!(*el, Type::Optional(_)) {
                            self.line(&format!("{r} = call ptr @sn_list_get_ptr(ptr {b}, i64 {i})"));
                            (r, *el)
                        } else {
                            self.line(&format!("{r} = call i64 @sn_list_get_i64(ptr {b}, i64 {i})"));
                            let val = self.from_bits(r, &el);
                            (val, *el)
                        }
                    }
                    Type::Map(k, v) => {
                        let kb = self.as_bits(i, &k);
                        let bits = self.t();
                        self.line(&format!("{bits} = call i64 @sn_map_get(ptr {b}, i64 {kb})"));
                        (self.from_bits(bits, &v), *v)
                    }
                    Type::Str => {
                        let r = self.t();
                        let n = self.t();
                        self.line(&format!("{n} = add i64 {i}, 1"));
                        self.line(&format!("{r} = call ptr @sn_str_slice(ptr {b}, i64 {i}, i64 {n})"));
                        (r, Type::Str)
                    }
                    other => ("0".into(), other),
                }
            }
            ExprKind::Member { base, name } => self.member(base, name),
            ExprKind::Interpolate { parts } => {
                let mut acc: Option<String> = None;
                for p in parts {
                    let piece = match p {
                        InterpPart::Lit(s) => {
                            let (sym, slen) = self.intern(s);
                            let t = self.t();
                            self.line(&format!(
                                "{t} = call ptr @sn_str_new(ptr {sym}, i64 {slen})"
                            ));
                            t
                        }
                        InterpPart::Expr(ex) => {
                            let (v, t) = self.expr(ex);
                            self.to_str(v, &t)
                        }
                    };
                    acc = Some(match acc {
                        None => piece,
                        Some(a) => {
                            let r = self.t();
                            self.line(&format!("{r} = call ptr @sn_str_concat(ptr {a}, ptr {piece})"));
                            r
                        }
                    });
                }
                (acc.unwrap_or_else(|| {
                    let (sym, _) = self.intern("");
                    let t = self.t();
                    self.line(&format!("{t} = call ptr @sn_str_new(ptr {sym}, i64 0)"));
                    t
                }), Type::Str)
            }
            ExprKind::List(els) => {
                let et = if let Some(x) = els.first() {
                    self.lookup_ty(x)
                } else {
                    match self.lookup_ty(e) {
                        Type::List(inner) if !matches!(*inner, Type::Any) => *inner,
                        _ => Type::Int,
                    }
                };
                let kind = list_elem_kind(&et, self.db);
                let l = self.t();
                self.line(&format!("{l} = call ptr @sn_list_new(i64 {kind})"));
                for el in els {
                    let (v, vt) = self.expr(el);
                    if kind != 0 {
                        self.line(&format!("call void @sn_list_push_ptr(ptr {l}, ptr {v})"));
                    } else {
                        let vb = self.as_bits(v, &vt);
                        self.line(&format!("call void @sn_list_push_i64(ptr {l}, i64 {vb})"));
                    }
                }
                (l, Type::List(Box::new(et)))
            }
            ExprKind::Map(entries) => {
                let (kt, vt) = if let Some((k, v)) = entries.first() {
                    (self.lookup_ty(k), self.lookup_ty(v))
                } else {
                    let want = self.lookup_ty(e);
                    match want {
                        Type::Map(k, v) => (*k, *v),
                        _ => (Type::Str, Type::Int),
                    }
                };
                let kk = if matches!(kt, Type::Str) { 1 } else { 0 };
                let vk = if vt.is_ptr() { 1 } else { 0 };
                let m = self.t();
                self.line(&format!("{m} = call ptr @sn_map_new(i64 {kk}, i64 {vk})"));
                for (k, v) in entries {
                    let (kr, _) = self.expr(k);
                    let (vr, _) = self.expr(v);
                    let kb = self.as_bits(kr, &kt);
                    let vb = self.as_bits(vr, &vt);
                    self.line(&format!("call void @sn_map_set(ptr {m}, i64 {kb}, i64 {vb})"));
                }
                (m, Type::Map(Box::new(kt), Box::new(vt)))
            }
            ExprKind::Tuple(xs) => {
                let mut ts = Vec::new();
                let mut vs = Vec::new();
                for x in xs {
                    let (v, t) = self.expr(x);
                    vs.push(v);
                    ts.push(t);
                }
                let st = tuple_ll(&ts);
                let mut agg = "zeroinitializer".to_string();
                for (i, (v, t)) in vs.iter().zip(ts.iter()).enumerate() {
                    let n = self.t();
                    self.line(&format!("{n} = insertvalue {st} {agg}, {} {v}, {i}", llty(t)));
                    agg = n;
                }
                (agg, Type::Tuple(ts))
            }
            ExprKind::Cast { expr, ty } => {
                let (v, st) = self.expr(expr);
                let dt = ast_to_type(ty);
                (self.cast_val(v, &st, &dt), dt)
            }
            ExprKind::Await(inner) => {
                let (fut, _) = self.expr(inner);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_future_await(ptr {fut})"));
                (r, Type::Int)
            }
            ExprKind::SuperCall { method, args } => {
                let parent = self
                    .current_bp
                    .as_ref()
                    .and_then(|bp| self.db.blueprints.get(bp))
                    .and_then(|b| b.parent.clone())
                    .unwrap_or_default();
                let sig = self.db.funcs.get(&format!("{parent}::{method}")).cloned();
                let llvm = sig
                    .as_ref()
                    .map(|s| s.llvm.clone())
                    .unwrap_or_else(|| format!("sn_m_{parent}_{method}"));
                let self_val = if let Some((an, _)) = self.locals.get("self").cloned() {
                    if an.starts_with("%p_") {
                        an
                    } else {
                        let r = self.t();
                        self.line(&format!("{r} = load ptr, ptr {an}"));
                        r
                    }
                } else {
                    let r = self.t();
                    self.line(&format!("{r} = load ptr, ptr %v_self"));
                    r
                };
                // Bind arguments to the parent signature the same way a
                // direct method call does: positional by index, named by
                // name, defaults materialised for the rest, `inout`
                // parameters passed as addresses. Emitting only the written
                // arguments produced a call with the wrong arity whenever
                // the parent declared a defaulted parameter.
                let mut bound: Vec<Option<(String, Type)>> =
                    vec![None; sig.as_ref().map(|s| s.params.len()).unwrap_or(0)];
                let mut ppos = 0usize;
                for a in args {
                    match a {
                        Arg::Pos(e) | Arg::Inout(e) => {
                            let is_inout = sig
                                .as_ref()
                                .and_then(|s| s.inout_params.get(ppos).copied())
                                .unwrap_or(false)
                                || matches!(a, Arg::Inout(_));
                            let (v, t) = if is_inout {
                                self.lvalue_addr(e)
                            } else {
                                self.expr(e)
                            };
                            if ppos < bound.len() {
                                bound[ppos] = Some((v, t));
                            }
                            ppos += 1;
                        }
                        Arg::Named { name, value } => {
                            let idx = sig
                                .as_ref()
                                .and_then(|s| s.params.iter().position(|p| p.0 == *name));
                            let is_inout = idx
                                .and_then(|i| sig.as_ref().and_then(|s| s.inout_params.get(i).copied()))
                                .unwrap_or(false);
                            let (v, t) = if is_inout {
                                self.lvalue_addr(value)
                            } else {
                                self.expr(value)
                            };
                            if let Some(i) = idx {
                                bound[i] = Some((v, t));
                            }
                        }
                    }
                }
                let mut argv = Vec::new();
                if !sig.as_ref().map(|s| s.is_static).unwrap_or(false) {
                    argv.push(format!("ptr {self_val}"));
                }
                if let Some(sig) = sig.as_ref() {
                    for (i, p) in sig.params.iter().enumerate() {
                        let is_inout = sig.inout_params.get(i).copied().unwrap_or(false);
                        if let Some((v, t)) = bound[i].take() {
                            if is_inout {
                                argv.push(format!("ptr {v}"));
                            } else {
                                let (v2, _) = self.coerce(v, &t, &p.1);
                                argv.push(format!("{} {v2}", llty(&p.1)));
                            }
                        } else if let Some(Some(dflt)) = sig.defaults.get(i) {
                            let (dv, dt) = self.expr(dflt);
                            let (dv2, _) = self.coerce(dv, &dt, &p.1);
                            argv.push(format!("{} {dv2}", llty(&p.1)));
                        } else if is_inout || p.1.is_ptr() || matches!(p.1, Type::Optional(_)) {
                            argv.push("ptr null".into());
                        } else if p.1 == Type::Float {
                            argv.push("double 0.0".into());
                        } else if matches!(p.1, Type::Tuple(_)) {
                            argv.push(format!("{} zeroinitializer", llty(&p.1)));
                        } else {
                            argv.push(format!("{} 0", llty(&p.1)));
                        }
                    }
                    if sig.ret == Type::Void {
                        self.line(&format!("call void @{llvm}({})", argv.join(", ")));
                        ("0".into(), Type::Void)
                    } else {
                        let r = self.t();
                        self.line(&format!(
                            "{r} = call {} @{llvm}({})",
                            llty_ret(&sig.ret),
                            argv.join(", ")
                        ));
                        (r, sig.ret.clone())
                    }
                } else {
                    ("0".into(), Type::Void)
                }
            }
            ExprKind::Try(inner) => self.expr_try(inner),
            ExprKind::OptionalChain(inner) => self.expr(inner),
            ExprKind::ForceUnwrap(inner) => self.expr_unwrap(inner),
            ExprKind::Lambda { params, ret, body } => {
                let rt = ret.as_ref().map(ast_to_type).unwrap_or(Type::Void);
                let c = self.lower_closure(params, &rt, body, None);
                (
                    c,
                    Type::Fn {
                        params: params.iter().map(|p| resolve_type_ast(&p.ty, self.db)).collect(),
                        ret: Box::new(rt),
                    },
                )
            }
        }
    }

    pub(super) fn lookup_ty(&self, e: &Expr) -> Type {
        self.db
            .expr_ty
            .get(&(e.span.file, e.span.start, e.span.end))
            .cloned()
            .unwrap_or(Type::Int)
    }

    pub(super) fn bin(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, want: &Type) -> (String, Type) {
        match op {
            BinOp::And | BinOp::Or => {
                let (l, _) = self.expr(lhs);
                let yes = self.l("sc");
                let no = self.l("sc");
                let join = self.l("scj");
                let c1 = self.as_i1(l.clone());
                if op == BinOp::And {
                    self.line(&format!("br i1 {c1}, label %{yes}, label %{no}"));
                } else {
                    self.line(&format!("br i1 {c1}, label %{no}, label %{yes}"));
                }
                self.raw(&format!("{yes}:"));
                let (r, _) = self.expr(rhs);
                let rkeep = r.clone();
                let yes_end = self.cur_block.clone();
                self.line(&format!("br label %{join}"));
                self.raw(&format!("{no}:"));
                let constv = if op == BinOp::And { "0" } else { "1" };
                self.line(&format!("br label %{join}"));
                self.raw(&format!("{join}:"));
                let phi = self.t();
                self.line(&format!(
                    "{phi} = phi i64 [ {rkeep}, %{yes_end} ], [ {constv}, %{no} ]"
                ));
                (phi, Type::Bool)
            }
            BinOp::Otherwise => {
                let (l, lt) = self.expr(lhs);
                let yes = self.l("ow");
                let no = self.l("ow");
                let join = self.l("owj");
                let c = self.t();
                self.line(&format!("{c} = icmp ne ptr {l}, null"));
                self.line(&format!("br i1 {c}, label %{yes}, label %{no}"));
                self.raw(&format!("{yes}:"));
                let some = if matches!(lt, Type::Optional(ref i) if !i.is_ptr()) {
                    let u = self.t();
                    if matches!(lt, Type::Optional(ref i) if **i == Type::Float) {
                        self.line(&format!("{u} = call double @sn_unbox_f64(ptr {l})"));
                    } else {
                        self.line(&format!("{u} = call i64 @sn_unbox_i64(ptr {l})"));
                    }
                    u
                } else {
                    l.clone()
                };
                self.line(&format!("br label %{join}"));
                self.raw(&format!("{no}:"));
                let (r, rt) = self.expr(rhs);
                let no_end = self.cur_block.clone();
                self.line(&format!("br label %{join}"));
                self.raw(&format!("{join}:"));
                let inner = lt.unwrap_optional().cloned().unwrap_or(rt.clone());
                let phi = self.t();
                self.line(&format!(
                    "{phi} = phi {} [ {some}, %{yes} ], [ {r}, %{no_end} ]",
                    llty(&inner)
                ));
                (phi, inner)
            }
            BinOp::Add if self.lookup_ty(lhs) == Type::Str => {
                let (l, _) = self.expr(lhs);
                let (r, _) = self.expr(rhs);
                let t = self.t();
                self.line(&format!("{t} = call ptr @sn_str_concat(ptr {l}, ptr {r})"));
                (t, Type::Str)
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                let (l, lt) = self.expr(lhs);
                let (r, rt2) = self.expr(rhs);
                if lt == Type::Float || rt2 == Type::Float {
                    let (l, _) = self.coerce(l, &lt, &Type::Float);
                    let (r, _) = self.coerce(r, &rt2, &Type::Float);
                    let pred = match op {
                        BinOp::Eq => "oeq",
                        BinOp::Ne => "one",
                        BinOp::Lt => "olt",
                        BinOp::Gt => "ogt",
                        BinOp::Le => "ole",
                        BinOp::Ge => "oge",
                        _ => "oeq",
                    };
                    let c = self.t();
                    self.line(&format!("{c} = fcmp {pred} double {l}, {r}"));
                    let z = self.t();
                    self.line(&format!("{z} = zext i1 {c} to i64"));
                    return (z, Type::Bool);
                }
                let pred = match op {
                    BinOp::Eq => "eq",
                    BinOp::Ne => "ne",
                    BinOp::Lt => "slt",
                    BinOp::Gt => "sgt",
                    BinOp::Le => "sle",
                    BinOp::Ge => "sge",
                    _ => "eq",
                };
                let c = self.t();
                if let Type::Enum(en) = &lt {
                    if self.db.is_algebraic_enum(en) && matches!(op, BinOp::Eq | BinOp::Ne) {
                        let eq = self.t();
                        self.line(&format!("{eq} = call i64 @sn_enum_eq(ptr {l}, ptr {r})"));
                        if op == BinOp::Ne {
                            let x = self.t();
                            self.line(&format!("{x} = xor i64 {eq}, 1"));
                            return (x, Type::Bool);
                        }
                        return (eq, Type::Bool);
                    }
                }
                if lt == Type::Str || matches!(lt, Type::Optional(_)) || lt.is_ptr() && op != BinOp::Lt {
                    if lt == Type::Str && matches!(op, BinOp::Eq | BinOp::Ne) {
                        let eq = self.t();
                        self.line(&format!("{eq} = call i64 @sn_str_eq(ptr {l}, ptr {r})"));
                        if op == BinOp::Ne {
                            let x = self.t();
                            self.line(&format!("{x} = xor i64 {eq}, 1"));
                            return (x, Type::Bool);
                        }
                        return (eq, Type::Bool);
                    }
                    if lt == Type::Str && matches!(op, BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge) {
                        // Z0.4: ordered string comparison — lexicographic
                        // byte order via the runtime. The old lowering fell
                        // through to `icmp <pred> i64` on the two ptr values
                        // and died inside clang ("'%t1' defined with type
                        // 'ptr' but expected 'i64'").
                        let sc = self.t();
                        self.line(&format!("{sc} = call i64 @sn_str_cmp(ptr {l}, ptr {r})"));
                        self.line(&format!("{c} = icmp {pred} i64 {sc}, 0"));
                        let z = self.t();
                        self.line(&format!("{z} = zext i1 {c} to i64"));
                        return (z, Type::Bool);
                    }
                    if let Type::Record(rn) = &lt {
                        if matches!(op, BinOp::Eq | BinOp::Ne) {
                            let eq_res = self.emit_record_eq(rn, &l, &r);
                            if op == BinOp::Ne {
                                let x = self.t();
                                self.line(&format!("{x} = xor i64 {eq_res}, 1"));
                                return (x, Type::Bool);
                            }
                            return (eq_res, Type::Bool);
                        }
                    }
                    if matches!(op, BinOp::Eq | BinOp::Ne) {
                        self.line(&format!("{c} = icmp {pred} ptr {l}, {r}"));
                    } else {
                        self.line(&format!("{c} = icmp {pred} i64 {l}, {r}"));
                    }
                } else {
                    self.line(&format!("{c} = icmp {pred} i64 {l}, {r}"));
                }
                let z = self.t();
                self.line(&format!("{z} = zext i1 {c} to i64"));
                (z, Type::Bool)
            }
            BinOp::In => {
                let (l, lt) = self.expr(lhs);
                let (r, rt) = self.expr(rhs);
                let d = self.t();
                match rt {
                    // A str element type is known statically: compare by value rather than
                    // relying on the runtime's GC-tracked fallback (strs from JSON/FFI are
                    // not GC-tracked, which degraded membership to identity).
                    Type::List(el) if matches!(*el, Type::Str) => {
                        self.line(&format!(
                            "{d} = call i64 @sn_list_contains_str(ptr {r}, ptr {l})"
                        ));
                    }
                    Type::List(el) if el.is_ptr() => {
                        self.line(&format!(
                            "{d} = call i64 @sn_list_contains_ptr(ptr {r}, ptr {l})"
                        ));
                    }
                    Type::List(_) => {
                        self.line(&format!(
                            "{d} = call i64 @sn_list_contains_i64(ptr {r}, i64 {l})"
                        ));
                    }
                    Type::Str => {
                        self.line(&format!("{d} = call i64 @sn_str_contains(ptr {r}, ptr {l})"));
                    }
                    Type::Map(_, _) => {
                        let kb = self.as_bits(l, &lt);
                        self.line(&format!("{d} = call i64 @sn_map_has(ptr {r}, i64 {kb})"));
                    }
                    _ => {
                        self.line(&format!(
                            "{d} = call i64 @sn_list_contains_i64(ptr {r}, i64 {l})"
                        ));
                    }
                }
                let _ = lt;
                (d, Type::Bool)
            }
            arith => {
                let (l, lt) = self.expr(lhs);
                let (r, rt) = self.expr(rhs);
                let t = if lt == Type::Float || rt == Type::Float {
                    Type::Float
                } else if matches!(want, Type::Dec(_)) {
                    want.clone()
                } else if want.int_min_max().is_some() || *want == Type::Int {
                    want.clone()
                } else {
                    lt.clone()
                };
                let (l, _) = if t == Type::Float { self.coerce(l, &lt, &t) } else { (l, lt) };
                let (r, _) = if t == Type::Float { self.coerce(r, &rt, &t) } else { (r, rt) };
                let safe_div = matches!(arith, BinOp::Div | BinOp::Mod) && self.proven_safe_divisor(rhs);
                let mod_neg1 = matches!(arith, BinOp::Mod) && self.is_const_neg_one(rhs);
                if mod_neg1 && t != Type::Float && !matches!(t, Type::Dec(_)) {
                    ("0".to_string(), t)
                } else {
                    (self.arith_op_ex(arith, l, r, &t, safe_div), t)
                }
            }
        }
    }

    fn is_const_neg_one(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(-1) => true,
            ExprKind::Unary { op: crate::ast::UnOp::Neg, expr: inner } => matches!(inner.kind, ExprKind::Int(1)),
            _ => false,
        }
    }

    /// Proof-guided divisor safety check: returns true iff `rhs` is
    /// mathematically guaranteed != 0 and != -1 (either a compile-time
    /// non-zero, non--1 literal or an immutable int parameter proven
    /// >= 1 or <= -2 by the function's DBM or T1 Octagon entry zone).
    fn proven_safe_divisor(&self, rhs: &Expr) -> bool {
        match &rhs.kind {
            ExprKind::Int(k) => *k != 0 && *k != -1,
            ExprKind::Unary { op: crate::ast::UnOp::Neg, expr: inner } => {
                matches!(inner.kind, ExprKind::Int(k) if k != 0 && k != 1)
            }
            ExprKind::Ident(name) => {
                if !self.contract_key.is_empty() {
                    if let Some(ctx) = self.db.fn_contract_ctx.get(&self.contract_key) {
                        return ctx.proven_safe_divisors.contains(name);
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn emit_record_eq(&mut self, rn: &str, l: &str, r: &str) -> String {
        let Some(info) = self.db.records.get(rn).cloned() else {
            let c = self.t();
            self.line(&format!("{c} = icmp eq ptr {l}, {r}"));
            let z = self.t();
            self.line(&format!("{z} = zext i1 {c} to i64"));
            return z;
        };
        let mut acc = "1".to_string();
        for f in &info.fields {
            let lp = self.t();
            self.line(&format!("{lp} = getelementptr i8, ptr {l}, i64 {}", f.offset));
            let rp = self.t();
            self.line(&format!("{rp} = getelementptr i8, ptr {r}, i64 {}", f.offset));
            let feq = if let Type::Record(inner_rn) = &f.ty {
                self.emit_record_eq(inner_rn, &lp, &rp)
            } else {
                let (ft, _signed) = ll_field_ty(&f.ty);
                let lv = self.t();
                self.line(&format!("{lv} = load {ft}, ptr {lp}"));
                let rv = self.t();
                self.line(&format!("{rv} = load {ft}, ptr {rp}"));
                if f.ty == Type::Str {
                    let s = self.t();
                    self.line(&format!("{s} = call i64 @sn_str_eq(ptr {lv}, ptr {rv})"));
                    s
                } else if ft == "double" {
                    let c = self.t();
                    self.line(&format!("{c} = fcmp oeq double {lv}, {rv}"));
                    let z = self.t();
                    self.line(&format!("{z} = zext i1 {c} to i64"));
                    z
                } else {
                    let c = self.t();
                    self.line(&format!("{c} = icmp eq {ft} {lv}, {rv}"));
                    let z = self.t();
                    self.line(&format!("{z} = zext i1 {c} to i64"));
                    z
                }
            };
            if acc == "1" {
                acc = feq;
            } else {
                let nxt = self.t();
                self.line(&format!("{nxt} = and i64 {acc}, {feq}"));
                acc = nxt;
            }
        }
        acc
    }

    pub(super) fn arith_op(&mut self, op: BinOp, l: String, r: String, t: &Type) -> String {
        self.arith_op_ex(op, l, r, t, false)
    }

    pub(super) fn arith_op_ex(&mut self, op: BinOp, l: String, r: String, t: &Type, safe_div: bool) -> String {
        if *t == Type::Float {
            let d = self.t();
            match op {
                BinOp::Add => self.line(&format!("{d} = fadd double {l}, {r}")),
                BinOp::Sub => self.line(&format!("{d} = fsub double {l}, {r}")),
                BinOp::Mul => self.line(&format!("{d} = fmul double {l}, {r}")),
                BinOp::Div => self.line(&format!("{d} = fdiv double {l}, {r}")),
                BinOp::Mod => self.line(&format!("{d} = frem double {l}, {r}")),
                BinOp::Pow => self.line(&format!("{d} = call double @llvm.pow.f64(double {l}, double {r})")),
                _ => self.line(&format!("{d} = fadd double {l}, {r}")),
            }
            return d;
        }
        if let Type::Dec(scale) = t {
            let mut scale_factor = 1i64;
            for _ in 0..*scale {
                scale_factor *= 10;
            }
            let d = self.t();
            match op {
                BinOp::Add => self.line(&format!("{d} = add i64 {l}, {r}")),
                BinOp::Sub => self.line(&format!("{d} = sub i64 {l}, {r}")),
                BinOp::Mul => {
                    let prod = self.t();
                    self.line(&format!("{prod} = mul i64 {l}, {r}"));
                    self.line(&format!("{d} = call i64 @sn_div_i64(i64 {prod}, i64 {scale_factor})"));
                }
                BinOp::Div => {
                    let scaled = self.t();
                    self.line(&format!("{scaled} = mul i64 {l}, {scale_factor}"));
                    self.line(&format!("{d} = call i64 @sn_div_i64(i64 {scaled}, i64 {r})"));
                }
                BinOp::Mod => self.line(&format!("{d} = call i64 @sn_mod_i64(i64 {l}, i64 {r})")),
                BinOp::Pow => self.line(&format!("{d} = call i64 @sn_pow_i64(i64 {l}, i64 {r})")),
                _ => self.line(&format!("{d} = add i64 {l}, {r}")),
            }
            return d;
        }
        let d = self.t();
        match op {
            BinOp::Add => self.line(&format!("{d} = add i64 {l}, {r}")),
            BinOp::Sub => self.line(&format!("{d} = sub i64 {l}, {r}")),
            BinOp::Mul => self.line(&format!("{d} = mul i64 {l}, {r}")),
            BinOp::Div => {
                if safe_div {
                    self.line(&format!("{d} = sdiv i64 {l}, {r}"));
                } else {
                    self.line(&format!("{d} = call i64 @sn_div_i64(i64 {l}, i64 {r})"));
                }
            }
            BinOp::Mod => {
                if safe_div {
                    self.line(&format!("{d} = srem i64 {l}, {r}"));
                } else {
                    self.line(&format!("{d} = call i64 @sn_mod_i64(i64 {l}, i64 {r})"));
                }
            }
            BinOp::Pow => self.line(&format!("{d} = call i64 @sn_pow_i64(i64 {l}, i64 {r})")),
            BinOp::BitAnd => self.line(&format!("{d} = and i64 {l}, {r}")),
            BinOp::BitOr => self.line(&format!("{d} = or i64 {l}, {r}")),
            BinOp::BitXor => self.line(&format!("{d} = xor i64 {l}, {r}")),
            BinOp::Shl => {
                let sh = self.t();
                self.line(&format!("{sh} = and i64 {r}, 63"));
                self.line(&format!("{d} = shl i64 {l}, {sh}"));
            }
            BinOp::Shr => {
                let sh = self.t();
                self.line(&format!("{sh} = and i64 {r}, 63"));
                self.line(&format!("{d} = ashr i64 {l}, {sh}"));
            }
            _ => self.line(&format!("{d} = add i64 {l}, {r}")),
        }
        self.wrap_int(d.clone(), t)
    }

    pub(super) fn wrap_int(&mut self, v: String, t: &Type) -> String {
        match t {
            Type::U8 | Type::Byte => {
                let d = self.t();
                self.line(&format!("{d} = and i64 {v}, 255"));
                d
            }
            Type::U16 => {
                let d = self.t();
                self.line(&format!("{d} = and i64 {v}, 65535"));
                d
            }
            Type::U32 => {
                let d = self.t();
                self.line(&format!("{d} = and i64 {v}, 4294967295"));
                d
            }
            Type::I8 => {
                let s = self.t();
                let d = self.t();
                self.line(&format!("{s} = shl i64 {v}, 56"));
                self.line(&format!("{d} = ashr i64 {s}, 56"));
                d
            }
            Type::I16 => {
                let s = self.t();
                let d = self.t();
                self.line(&format!("{s} = shl i64 {v}, 48"));
                self.line(&format!("{d} = ashr i64 {s}, 48"));
                d
            }
            Type::I32 => {
                let s = self.t();
                let d = self.t();
                self.line(&format!("{s} = shl i64 {v}, 32"));
                self.line(&format!("{d} = ashr i64 {s}, 32"));
                d
            }
            _ => v,
        }
    }
}

impl Cx<'_> {
    /// S4 (F22): bump the owning function's subtree-shared ordinal —
    /// the ONE counter every child-fn name in this function's tree
    /// (lambdas, spawn bodies, owndrop closures, nested closures) draws
    /// from, so no two children of the same owner can ever share a name.
    pub(super) fn next_child(&mut self) -> u64 {
        let n = self.child_seq.get();
        self.child_seq.set(n + 1);
        n
    }

    pub(super) fn intern(&mut self, s: &str) -> (String, usize) {
        // S4: dedup — the emitter writes each unique literal once; the
        // reference is the content-addressed symbol, not an index.
        if !self.strings.iter().any(|x| x == s) {
            self.strings.push(s.to_string());
        }
        (format!("@{}", str_global(s)), s.len())
    }

    pub(super) fn panic_msg(&mut self, msg: &str) {
        let (sym, n) = self.intern(msg);
        let t = self.t();
        self.line(&format!(
            "{t} = call ptr @sn_str_new(ptr {sym}, i64 {n})"
        ));
        self.line(&format!("call void @sn_panic(ptr {t})"));
    }

    // -----------------------------------------------------------------
    // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε —
    // the degraded contract assertions' lowering. The engine is
    // compile-time; these are the ONLY contract artifacts the runtime
    // ever sees (the boundary rule's typed runtime assertions, each
    // carrying its atom text and classification, lowered through the
    // fail-fast convention: sn_contract_assert = fprintf + exit(1),
    // the E-LKIND/E-SFC pattern — never a silent drop).
    // -----------------------------------------------------------------

    /// One assertion: the condition value (an i64 bool per the
    /// comparison lowering) + the interned fail-fast message (the
    /// raw @.str global is already NUL-terminated — no SN string
    /// needed for a fprintf).
    pub(super) fn contract_assert(&mut self, cond_val: &str, msg: &str) {
        let (sym, _n) = self.intern(msg);
        self.line(&format!(
            "call void @sn_contract_assert(i64 {cond_val}, ptr {sym})"
        ));
    }

    /// The fn-exit check: bind `result` (when the fn returns a value
    /// and some degraded atom references it), evaluate each degraded
    /// ensures atom, assert. Called at every return and at the
    /// fall-through exit.
    pub(super) fn contract_exit_check(&mut self, ret_value: Option<(String, Type)>) {
        let checks = self.contract_exit.clone();
        if checks.is_empty() {
            return;
        }
        let mut saved_result: Option<Option<(String, Type)>> = None;
        if checks.iter().any(|ck| expr_refs_result(&ck.expr)) {
            let rt = self.current_fn_ret.clone();
            match ret_value {
                Some((v, t)) => {
                    let (vc, _) = self.coerce(v, &t, &rt);
                    self.line(&format!(
                        "store {} {vc}, ptr %v_contract_result",
                        llty(&rt)
                    ));
                }
                None => {
                    // the fall-through default (int fns: 0)
                    self.line(&format!(
                        "store {} 0, ptr %v_contract_result",
                        llty(&rt)
                    ));
                }
            }
            saved_result = Some(
                self.locals
                    .insert("result".into(), ("%v_contract_result".into(), rt)),
            );
        }
        for ck in checks {
            let (v, _) = self.expr(&ck.expr);
            self.contract_assert(&v, &ck.message);
        }
        if let Some(old) = saved_result {
            match old {
                Some((a, t)) => {
                    self.locals.insert("result".into(), (a, t));
                }
                None => {
                    self.locals.remove("result");
                }
            }
        }
    }

    /// The call-site check: bind each atom-referenced callee param to
    /// its ALREADY-EVALUATED argument value (one alloca per param —
    /// the argument expression is never re-evaluated), evaluate each
    /// degraded requires atom, assert, restore the caller's bindings.
    pub(super) fn contract_site_asserts(
        &mut self,
        sig: &FuncSig,
        vs: &[(String, Type)],
        checks: &[crate::check::ContractCheck],
    ) {
        if checks.is_empty() {
            return;
        }
        let mut saved: Vec<(String, Option<(String, Type)>)> = Vec::new();
        for (i, p) in sig.params.iter().enumerate() {
            if !checks.iter().any(|ck| expr_refs_name(&ck.expr, &p.0)) {
                continue;
            }
            let Some((v, t)) = vs.get(i) else { continue };
            // the alloca name carries the temp counter: two call
            // sites binding the same param name in one function must
            // not collide (each site's alloca is its own slot).
            self.tmp += 1;
            let uniq = self.tmp;
            let an = format!("%v_contract_p_{}_{uniq}", p.0);
            self.emit_alloca(&format!("{an} = alloca {}", llty(&p.1)));
            let (vc, _) = self.coerce(v.clone(), t, &p.1);
            self.line(&format!("store {} {vc}, ptr {an}", llty(&p.1)));
            saved.push((p.0.clone(), self.locals.insert(p.0.clone(), (an, p.1.clone()))));
        }
        for ck in checks {
            let (v, _) = self.expr(&ck.expr);
            self.contract_assert(&v, &ck.message);
        }
        for (name, old) in saved {
            match old {
                Some((a, t)) => {
                    self.locals.insert(name, (a, t));
                }
                None => {
                    self.locals.remove(&name);
                }
            }
        }
    }

    pub(super) fn expr_unwrap(&mut self, inner: &Expr) -> (String, Type) {
        let (v, t) = self.expr(inner);
        let inner_ty = t.unwrap_optional().cloned().unwrap_or(t.clone());
        let ok = self.l("uw");
        let bad = self.l("up");
        let c = self.t();
        self.line(&format!("{c} = icmp eq ptr {v}, null"));
        self.line(&format!("br i1 {c}, label %{bad}, label %{ok}"));
        self.raw(&format!("{bad}:"));
        self.panic_msg("unwrap of none");
        self.line("unreachable");
        self.raw(&format!("{ok}:"));
        if inner_ty.is_ptr() || matches!(inner_ty, Type::Optional(_) | Type::Json) {
            (v, inner_ty)
        } else if inner_ty == Type::Float {
            let u = self.t();
            self.line(&format!("{u} = call double @sn_unbox_f64(ptr {v})"));
            (u, inner_ty)
        } else {
            let u = self.t();
            self.line(&format!("{u} = call i64 @sn_unbox_i64(ptr {v})"));
            (u, inner_ty)
        }
    }

    pub(super) fn expr_try(&mut self, inner: &Expr) -> (String, Type) {
        let (v, t) = self.expr(inner);
        let Type::Tuple(ts) = t.clone() else {
            return (v, t);
        };
        if ts.len() != 2 {
            return (v, t);
        }
        let val_ty = ts[0].clone();
        let st = tuple_ll(&ts);
        let val = self.t();
        let err = self.t();
        self.line(&format!("{val} = extractvalue {st} {v}, 0"));
        self.line(&format!("{err} = extractvalue {st} {v}, 1"));
        let ok = self.l("tryok");
        let fail = self.l("tryerr");
        let c = self.t();
        self.line(&format!("{c} = icmp eq ptr {err}, null"));
        self.line(&format!("br i1 {c}, label %{ok}, label %{fail}"));
        self.raw(&format!("{fail}:"));
        self.exit_active_scopes_with_err(Some("1"));
        match &self.current_fn_ret.clone() {
            Type::Tuple(rts) if rts.len() == 2 && rts[1] == Type::Error => {
                let rst = tuple_ll(rts);
                let mut agg = "zeroinitializer".to_string();
                let n = self.t();
                self.line(&format!("{n} = insertvalue {rst} {agg}, ptr {err}, 1"));
                agg = n;
                if rts[0].is_ptr() || matches!(rts[0], Type::Optional(_) | Type::Json) {
                    let n2 = self.t();
                    self.line(&format!("{n2} = insertvalue {rst} {agg}, ptr null, 0"));
                    agg = n2;
                }
                self.line(&format!("ret {rst} {agg}"));
            }
            Type::Error => {
                self.line(&format!("ret ptr {err}"));
            }
            _ => {
                let m = self.t();
                self.line(&format!("{m} = call ptr @sn_error_msg(ptr {err})"));
                self.line(&format!("call void @sn_panic(ptr {m})"));
                self.line("unreachable");
            }
        }
        self.raw(&format!("{ok}:"));
        (val, val_ty)
    }

    pub(super) fn make_pair(
        &mut self,
        a: String,
        at: Type,
        b: String,
        bt: Type,
    ) -> (String, Type) {
        let ts = vec![at.clone(), bt.clone()];
        let st = tuple_ll(&ts);
        let n1 = self.t();
        self.line(&format!(
            "{n1} = insertvalue {st} zeroinitializer, {} {a}, 0",
            llty(&at)
        ));
        let n2 = self.t();
        self.line(&format!(
            "{n2} = insertvalue {st} {n1}, {} {b}, 1",
            llty(&bt)
        ));
        (n2, Type::Tuple(ts))
    }

    pub(super) fn make_triple(
        &mut self,
        a: String,
        at: Type,
        b: String,
        bt: Type,
        c: String,
        ct: Type,
    ) -> (String, Type) {
        let ts = vec![at.clone(), bt.clone(), ct.clone()];
        let st = tuple_ll(&ts);
        let n1 = self.t();
        self.line(&format!(
            "{n1} = insertvalue {st} zeroinitializer, {} {a}, 0",
            llty(&at)
        ));
        let n2 = self.t();
        self.line(&format!(
            "{n2} = insertvalue {st} {n1}, {} {b}, 1",
            llty(&bt)
        ));
        let n3 = self.t();
        self.line(&format!(
            "{n3} = insertvalue {st} {n2}, {} {c}, 2",
            llty(&ct)
        ));
        (n3, Type::Tuple(ts))
    }

    pub(super) fn http_req(&mut self, method: &str, vs: &[(String, Type)], has_body: bool) -> (String, Type) {
        self.http_req_ex(method, None, vs, has_body, None)
    }

    pub(super) fn http_req_ex(&mut self, method: &str, method_val: Option<&str>, vs: &[(String, Type)], has_body: bool, headers: Option<&str>) -> (String, Type) {
        let m = if let Some(v) = method_val {
            v.to_string()
        } else {
            let (sym, n) = self.intern(method);
            let t = self.t();
            self.line(&format!(
                "{t} = call ptr @sn_str_new(ptr {sym}, i64 {n})"
            ));
            t
        };
        let body_arg = if has_body && vs.len() > 1 {
            vs[1].0.clone()
        } else {
            "null".into()
        };
        let ob = self.t();
        let oe = self.t();
        self.emit_alloca(&format!("{ob} = alloca ptr"));
        self.emit_alloca(&format!("{oe} = alloca ptr"));
        let headers_arg = headers.unwrap_or("null");
        self.line(&format!(
            "call void @sn_http_request_ex(ptr {m}, ptr {}, ptr {headers_arg}, ptr {body_arg}, ptr {ob}, ptr {oe})",
            vs[0].0
        ));
        let b = self.t();
        let e = self.t();
        self.line(&format!("{b} = load ptr, ptr {ob}"));
        self.line(&format!("{e} = load ptr, ptr {oe}"));
        self.make_pair(b, Type::Str, e, Type::Error)
    }
}
