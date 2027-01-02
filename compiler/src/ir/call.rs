use super::*;

impl Cx<'_> {
    pub(super) fn call(&mut self, callee: &Expr, type_args: &[TypeAst], args: &[Arg], span: Span) -> (String, Type) {
        if let Some(key) = self.db.resolved_calls.get(&(span.file, span.start, span.end)).cloned() {
            if let Some(sig) = self.db.funcs.get(&key).cloned() {
                if sig.is_extern {
                    let vs = self.eval_args_for_sig(Some(&sig), args);
                    return self.ffi_call(&sig, &vs);
                }
                let vs = self.eval_args_for_sig(Some(&sig), args);
                if let Some(checks) = self
                    .db
                    .contract_site_checks
                    .get(&(span.file, span.start, span.end))
                    .cloned()
                {
                    self.contract_site_asserts(&sig, &vs, &checks);
                }
                return self.call_user_fn(&sig, &vs);
            }
        }
        if let ExprKind::Member { base, name } = &callee.kind {
            if let ExprKind::Ident(en) = &base.kind {
                if self.db.is_algebraic_enum(en) {
                    if let Some(vars) = self.db.enum_variants.get(en) {
                        if let Some((idx, var)) = vars.iter().enumerate().find(|(_, v)| &v.name == name) {
                            let nfields = args.len();
                            let sz = 24 + 8 * nfields as i64;
                            let obj = self.t();
                            self.line(&format!("{obj} = call ptr @sn_obj_new(i64 {sz}, i64 0, ptr inttoptr (i64 {idx} to ptr))"));
                            for (i, a) in args.iter().enumerate() {
                                let arg_expr = match a {
                                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                                };
                                let (ar, at) = self.expr(arg_expr);
                                let expected_ty = &var.fields[i].1;
                                let (ar, _) = self.coerce(ar, &at, expected_ty);
                                let fp = self.t();
                                let offset = 24 + 8 * i as i64;
                                self.line(&format!("{fp} = getelementptr inbounds i8, ptr {obj}, i64 {offset}"));
                                self.line(&format!("store {} {ar}, ptr {fp}", llty(expected_ty)));
                            }
                            return (obj, Type::Enum(en.clone()));
                        }
                    }
                }
            }
            return self.method(base, name, args, span);
        }
        if let ExprKind::Ident(n) = &callee.kind {
            return self.ident_call(n, type_args, args, span, callee.span);
        }
        let (c, ct) = self.expr(callee);
        if let Type::Fn { params, ret } = ct {
            return self.call_closure_val(c, &params, &ret, args);
        }
        ("0".into(), Type::Void)
    }

    /// Coerce a value to LLVM pointer type. Pointers pass through; integer
    /// literals (typically 0, meaning NULL) are cast.
    pub(super) fn as_ptr(&mut self, v: String, t: Type) -> String {
        match t {
            // A10: a closure value IS its Clos object pointer — pass
            // through (sn_clos_fn / sn_clos_env take it directly).
            Type::Fn { .. } => v,
            // A4 (PRODUCTION_READY_UPGRADE.md): an own<T> carries T's
            // representation — an own<ptr> passes its handle through;
            // an own<int> converts like an integer address.
            Type::Own(inner) => self.as_ptr(v, inner.as_ref().clone()),
            // B1 (PRODUCTION_READY_UPGRADE.md): a fixed array passes its
            // inline storage slot (like a record) — the byte buffers
            // read()/write() fill.
            Type::Array(_, _) => v,
            Type::Ptr | Type::List(_) | Type::Map(_, _) | Type::Blueprint(_)
            | Type::Record(_) | Type::Contract(_) | Type::Any | Type::Optional(_)
            | Type::Ref(_) | Type::Chan(_) | Type::Json | Type::Named(_)
            // Wave 14 (Impl-S): the SFC layouts are pointer-like
            // values (the lane-backed header pointer) — pass through.
            | Type::Morton(_, _) | Type::Hilbert(_, _)
            // Wave 16 (Impl-U): the tape is a pointer-like value (the
            // lane-backed chronicle header) — the same pass-through.
            | Type::Tape(_) => v,
            Type::Enum(en) if self.db.is_algebraic_enum(&en) => v,
            _ => {
                let p = self.t();
                self.line(&format!("{p} = inttoptr i64 {v} to ptr"));
                p
            }
        }
    }
}

impl Cx<'_> {
    pub(super) fn lvalue_addr(&mut self, e: &Expr) -> (String, Type) {
        match &e.kind {
            ExprKind::Ident(nm) => {
                if let Some((an, ty)) = self.locals.get(nm).cloned() {
                    return (an, ty);
                }
                if let Some(gt) = self.db.globals.get(nm).cloned() {
                    return (format!("@sn_g_{nm}"), gt);
                }
                // A3 (PRODUCTION_READY_UPGRADE.md): extern consts fold
                // to their literal — no storage, no init order.
                if let Some(v) = self.db.extern_consts.get(nm) {
                    return (format!("{v}"), Type::Int);
                }
            }
            ExprKind::Index { base, index } => {
                let (b, bt) = self.expr(base);
                let (i, _) = self.expr(index);
                // A6 (PRODUCTION_READY_UPGRADE.md): the fixed array —
                // bounds-checked, inline gep. The oob edge is the
                // fail-fast convention (sn_panic), the same contract as
                // the list elem runtime check.
                if let Type::Array(el, n) = bt {
                    let ok = self.t();
                    let l_ok = self.l("abok");
                    let l_bad = self.l("aboob");
                    self.line(&format!("{ok} = icmp ult i64 {i}, {n}"));
                    self.line(&format!("br i1 {ok}, label %{l_ok}, label %{l_bad}"));
                    self.raw(&format!("{l_bad}:"));
                    self.panic_msg("index out of bounds (fixed array)");
                    self.raw(&format!("br label %{l_ok}"));
                    self.raw(&format!("{l_ok}:"));
                    let p = self.t();
                    self.line(&format!(
                        "{p} = getelementptr inbounds [{} x {}], ptr {b}, i64 0, i64 {i}",
                        n,
                        llty(&el)
                    ));
                    if llty(&el) == "ptr" {
                        let r = self.t();
                        self.line(&format!("{r} = load ptr, ptr {p}"));
                        return (r, *el);
                    }
                    let r = self.t();
                    self.line(&format!("{r} = load {}, ptr {p}", llty(&el)));
                    let want = self.lookup_ty(e);
                    let (r, wt) = self.coerce_narrow(r, &el, &want);
                    return (r, wt);
                }
                if let Type::List(elem) = bt {
                    let r = self.t();
                    self.line(&format!("{r} = call ptr @sn_list_elem_addr(ptr {b}, i64 {i})"));
                    return (r, *elem);
                }
            }
            ExprKind::Member { base, name } => {
                let (b, bt) = self.expr(base);
                match bt {
                    Type::Record(rn) => {
                        if let Some(info) = self.db.records.get(&rn) {
                            if let Some(f) = info.fields.iter().find(|f| f.name == *name) {
                                let fp = self.t();
                                self.line(&format!("{fp} = getelementptr i8, ptr {b}, i64 {}", f.offset));
                                return (fp, f.ty.clone());
                            }
                        }
                    }
                    Type::Blueprint(bp) => {
                        if let Some(info) = self.db.blueprints.get(&bp) {
                            if let Some(f) = info.fields.iter().find(|f| f.name == *name) {
                                let fp = self.t();
                                self.line(&format!("{fp} = getelementptr i8, ptr {b}, i64 {}", f.offset));
                                return (fp, f.ty.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        let (v, t) = self.expr(e);
        (v, t)
    }

    pub(super) fn eval_args_for_sig(&mut self, sig: Option<&FuncSig>, args: &[Arg]) -> Vec<(String, Type)> {
        let is_method = sig
            .map(|s| s.is_method && !s.is_static && s.params.first().map(|p| p.0 == "self").unwrap_or(false))
            .unwrap_or(false);
        let offset = if is_method { 1 } else { 0 };
        let mut vs = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let is_inout_param = sig
                .and_then(|s| s.inout_params.get(i + offset))
                .copied()
                .unwrap_or(false);
            let is_ref_param = sig
                .and_then(|s| s.params.get(i + offset))
                .map(|p| matches!(p.1, Type::Ref(_) | Type::Mut(_)))
                .unwrap_or(false);
            match a {
                Arg::Inout(e) => {
                    vs.push(self.lvalue_addr(e));
                }
                Arg::Pos(e) | Arg::Named { value: e, .. } => {
                    // ARC Borrow Elision:
                    // If the parameter is passed by ref<T> or inout, or if the argument value
                    // is guaranteed live by the caller stack frame, skip emitting redundant
                    // sn_retain/sn_release pairs.
                    let _borrow_elided = is_ref_param || is_inout_param || self.is_caller_stack_live(e);
                    if is_inout_param {
                        vs.push(self.lvalue_addr(e));
                    } else {
                        vs.push(self.expr(e));
                    }
                }
            }
        }
        vs
    }

    /// Call a user-declared function, materialising default arguments and
    /// coercing each parameter to its declared type.
    pub(super) fn call_user_fn(&mut self, sig: &FuncSig, vs: &[(String, Type)]) -> (String, Type) {
        let mut argv = Vec::new();
        for (i, p) in sig.params.iter().enumerate() {
            let is_inout = sig.inout_params.get(i).copied().unwrap_or(false);
            if i < vs.len() {
                if is_inout {
                    argv.push(format!("ptr {}", vs[i].0));
                } else {
                    let (v2, _) = self.coerce(vs[i].0.clone(), &vs[i].1, &p.1);
                    argv.push(format!("{} {}", llty(&p.1), v2));
                }
            } else if let Some(Some(dflt)) = sig.defaults.get(i) {
                let (dv, dt) = self.expr(dflt);
                argv.push(format!("{} {dv}", llty(&dt)));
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
        let attr = if self.has_gc_collect { " noinline" } else { "" };
        if sig.ret == Type::Void {
            self.line(&format!("call void @{}({}){attr}", sig.llvm, argv.join(", ")));
            return ("0".into(), Type::Void);
        }
        let r = self.t();
        self.line(&format!(
            "{r} = call {} @{}({}){attr}",
            llty_ret(&sig.ret),
            sig.llvm,
            argv.join(", ")
        ));
        (r, sig.ret.clone())
    }

    pub(super) fn ident_call(&mut self, n: &str, type_args: &[TypeAst], args: &[Arg], span: Span, callee_span: Span) -> (String, Type) {
        if let Some(mono) = self.db.resolved_calls.get(&(span.file, span.start, span.end)).cloned()
            .or_else(|| self.db.resolved_calls.get(&(callee_span.file, callee_span.start, callee_span.end)).cloned())
        {
            if let Some(sig) = self.db.funcs.get(&mono).cloned() {
                let vs = self.eval_args_for_sig(Some(&sig), args);
                return self.call_user_fn(&sig, &vs);
            }
        }
        if let Some(sig) = self.db.funcs.get(n).cloned() {
            if sig.is_extern {
                let vs = self.eval_args_for_sig(Some(&sig), args);
                return self.ffi_call(&sig, &vs);
            }
            let vs = self.eval_args_for_sig(Some(&sig), args);
            // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta):
            // Salt ε — this call site's degraded requires atoms
            // (span-keyed, exactly the resolved_calls precedent). The
            // arguments are already evaluated once; the assertions
            // bind the callee's params to those values — the
            // argument expressions are never re-evaluated.
            if let Some(checks) = self
                .db
                .contract_site_checks
                .get(&(span.file, span.start, span.end))
                .cloned()
            {
                self.contract_site_asserts(&sig, &vs, &checks);
            }
            return self.call_user_fn(&sig, &vs);
        }
        let vs = self.eval_args_for_sig(None, args);
        if let Some(template) = self.db.fn_templates.get(n).cloned() {
            let mut eff_args = type_args.to_vec();
            if eff_args.is_empty() {
                let mut inferred = HashMap::new();
                let tp_names = template_param_names(&template.type_params);
                for (p, v) in template.params.iter().zip(vs.iter()) {
                    infer_type_param(&p.ty, &v.1, &tp_names, &mut inferred);
                }
                for tp in &template.type_params {
                    eff_args.push(inferred.get(&tp.name).cloned().unwrap_or(TypeAst::Int));
                }
            }
            let mono = mono_name(&template.name, &eff_args);
            if let Some(sig) = self.db.funcs.get(&mono).cloned() {
                return self.call_user_fn(&sig, &vs);
            }
        }
        match n {
            "print" | "printn" => {
                let nl = n == "print";
                if let Some((v, t)) = vs.first() {
                    self.print_val(v.clone(), t, nl);
                }
                ("0".into(), Type::Void)
            }
            "input" => {
                let p = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_input(ptr {p})"));
                (r, Type::Str)
            }
            "file_read" => {
                let r = self.t();
                let a0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                self.line(&format!("{r} = call ptr @sn_file_read(ptr {a0})"));
                (r, Type::Str)
            }
            "file_write" => {
                let r = self.t();
                let a0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let a1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                self.line(&format!(
                    "{r} = call i64 @sn_file_write(ptr {a0}, ptr {a1})"
                ));
                (r, Type::Bool)
            }
            "file_read_ex" => {
                let body = self.t();
                let err = self.t();
                let a0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                self.emit_alloca(&format!("{body} = alloca ptr"));
                self.emit_alloca(&format!("{err} = alloca ptr"));
                self.line(&format!(
                    "call void @sn_file_read_ex(ptr {a0}, ptr {body}, ptr {err})"
                ));
                let b = self.t();
                let e = self.t();
                self.line(&format!("{b} = load ptr, ptr {body}"));
                self.line(&format!("{e} = load ptr, ptr {err}"));
                self.make_pair(b, Type::Str, e, Type::Error)
            }
            "file_write_ex" | "file_append" | "file_delete" | "file_copy" | "file_move"
            | "file_mkdir" | "file_rmdir" => {
                let r = self.t();
                let callee = match n {
                    "file_write_ex" => "sn_file_write_ex",
                    "file_append" => "sn_file_append",
                    "file_delete" => "sn_file_delete",
                    "file_copy" => "sn_file_copy",
                    "file_move" => "sn_file_move",
                    "file_mkdir" => "sn_file_mkdir",
                    _ => "sn_file_rmdir",
                };
                if vs.len() == 1 {
                    self.line(&format!("{r} = call ptr @{callee}(ptr {})", vs[0].0));
                } else {
                    self.line(&format!(
                        "{r} = call ptr @{callee}(ptr {}, ptr {})",
                        vs[0].0, vs[1].0
                    ));
                }
                (r, Type::Error)
            }
            "file_exists" => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_file_exists(ptr {})", vs[0].0));
                (r, Type::Bool)
            }
            "file_list" => {
                let body = self.t();
                let err = self.t();
                self.emit_alloca(&format!("{body} = alloca ptr"));
                self.emit_alloca(&format!("{err} = alloca ptr"));
                self.line(&format!(
                    "call void @sn_file_list(ptr {}, ptr {body}, ptr {err})",
                    vs[0].0
                ));
                let b = self.t();
                let e = self.t();
                self.line(&format!("{b} = load ptr, ptr {body}"));
                self.line(&format!("{e} = load ptr, ptr {err}"));
                self.make_pair(b, Type::List(Box::new(Type::Str)), e, Type::Error)
            }
            "path_join" => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_path_join(ptr {}, ptr {})",
                    vs[0].0, vs[1].0
                ));
                (r, Type::Str)
            }
            "path_base" | "path_dir" | "path_ext" => {
                let r = self.t();
                let callee = match n {
                    "path_base" => "sn_path_base",
                    "path_dir" => "sn_path_dir",
                    _ => "sn_path_ext",
                };
                self.line(&format!("{r} = call ptr @{callee}(ptr {})", vs[0].0));
                (r, Type::Str)
            }
            "os_getenv" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_os_getenv(ptr {})", vs[0].0));
                (r, Type::Optional(Box::new(Type::Str)))
            }
            "os_exit" => {
                self.line(&format!("call void @sn_os_exit(i64 {})", vs[0].0));
                ("0".into(), Type::Void)
            }
            "os_args" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_os_args()"));
                (r, Type::List(Box::new(Type::Str)))
            }
            "os_system" => {
                let code_slot = self.t();
                let out_slot = self.t();
                let err_slot = self.t();
                self.emit_alloca(&format!("{code_slot} = alloca i64"));
                self.emit_alloca(&format!("{out_slot} = alloca ptr"));
                self.emit_alloca(&format!("{err_slot} = alloca ptr"));
                self.line(&format!(
                    "call void @sn_os_system(ptr {}, ptr {code_slot}, ptr {out_slot}, ptr {err_slot})",
                    vs[0].0
                ));
                let c = self.t();
                let o = self.t();
                let e = self.t();
                self.line(&format!("{c} = load i64, ptr {code_slot}"));
                self.line(&format!("{o} = load ptr, ptr {out_slot}"));
                self.line(&format!("{e} = load ptr, ptr {err_slot}"));
                self.make_triple(c, Type::Int, o, Type::Str, e, Type::Error)
            }
            "os_exec" => {
                let code_slot = self.t();
                let out_slot = self.t();
                let err_slot = self.t();
                self.emit_alloca(&format!("{code_slot} = alloca i64"));
                self.emit_alloca(&format!("{out_slot} = alloca ptr"));
                self.emit_alloca(&format!("{err_slot} = alloca ptr"));
                self.line(&format!(
                    "call void @sn_os_exec(ptr {}, ptr {}, ptr {code_slot}, ptr {out_slot}, ptr {err_slot})",
                    vs[0].0, vs[1].0
                ));
                let c = self.t();
                let o = self.t();
                let e = self.t();
                self.line(&format!("{c} = load i64, ptr {code_slot}"));
                self.line(&format!("{o} = load ptr, ptr {out_slot}"));
                self.line(&format!("{e} = load ptr, ptr {err_slot}"));
                self.make_triple(c, Type::Int, o, Type::Str, e, Type::Error)
            }
            "panic" => {
                self.line(&format!("call void @sn_panic(ptr {})", vs[0].0));
                ("0".into(), Type::Void)
            }
            "well_trap" => {
                self.line(&format!("call void @sn_well_trap(ptr {}, ptr {})", vs[0].0, vs[1].0));
                ("0".into(), Type::Void)
            }
            "error" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_error_new(ptr {})", vs[0].0));
                (r, Type::Error)
            }
            "json_parse" => {
                let body = self.t();
                let err = self.t();
                self.emit_alloca(&format!("{body} = alloca ptr"));
                self.emit_alloca(&format!("{err} = alloca ptr"));
                self.line(&format!(
                    "call void @sn_json_parse(ptr {}, ptr {body}, ptr {err})",
                    vs[0].0
                ));
                let b = self.t();
                let e = self.t();
                self.line(&format!("{b} = load ptr, ptr {body}"));
                self.line(&format!("{e} = load ptr, ptr {err}"));
                self.make_pair(b, Type::Json, e, Type::Error)
            }
            "json_encode" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_encode(ptr {})", vs[0].0));
                (r, Type::Str)
            }
            "json_object_new" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_object()"));
                (r, Type::Json)
            }
            "json_array_new" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_array()"));
                (r, Type::Json)
            }
            "json_string_new" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_string(ptr {})", vs[0].0));
                (r, Type::Json)
            }
            "json_int_new" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_int(i64 {})", vs[0].0));
                (r, Type::Json)
            }
            "json_float_new" => {
                let fv = match vs[0].1 {
                    Type::Float => vs[0].0.clone(),
                    Type::Dec(scale) => {
                        let c = self.t();
                        self.line(&format!("{c} = sitofp i64 {} to double", vs[0].0));
                        if scale == 0 {
                            c
                        } else {
                            let div = 10f64.powi(scale as i32);
                            let d = self.t();
                            self.line(&format!("{d} = fdiv double {c}, {div:.1}"));
                            d
                        }
                    }
                    _ => {
                        let c = self.t();
                        self.line(&format!("{c} = sitofp i64 {} to double", vs[0].0));
                        c
                    }
                };
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_float(double {fv})"));
                (r, Type::Json)
            }
            "json_bool_new" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_bool(i64 {})", vs[0].0));
                (r, Type::Json)
            }
            "json_null_new" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_null()"));
                (r, Type::Json)
            }
            "json_set" => {
                self.line(&format!("call void @sn_json_set(ptr {}, ptr {}, ptr {})", vs[0].0, vs[1].0, vs[2].0));
                ("0".into(), Type::Void)
            }
            "json_push" => {
                self.line(&format!("call void @sn_json_push(ptr {}, ptr {})", vs[0].0, vs[1].0));
                ("0".into(), Type::Void)
            }
            "http_get" => self.http_req("GET", &vs, false),
            "http_post" => self.http_req("POST", &vs, true),
            "http_request" => {
                let args = vec![vs[1].clone(), vs[3].clone()];
                self.http_req_ex("", Some(&vs[0].0), &args, true, Some(&vs[2].0))
            }
            "http_serve_once" => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_http_serve_once(i64 {}, ptr {})",
                    vs[0].0, vs[1].0
                ));
                (r, Type::Error)
            }
            "time_now_ms" => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_time_now_ms()"));
                (r, Type::Int)
            }
            "time_sleep_ms" => {
                self.line(&format!("call void @sn_time_sleep_ms(i64 {})", vs[0].0));
                ("0".into(), Type::Void)
            }
            "time_format" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_time_format(i64 {})", vs[0].0));
                (r, Type::Str)
            }
            "sleep_async" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_async_sleep(i64 {})", vs[0].0));
                (r, Type::Named("future".into()))
            }
            "hton16" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_hton16(i64 {})", vs[0].0)); (r, Type::Int) }
            "ntoh16" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_ntoh16(i64 {})", vs[0].0)); (r, Type::Int) }
            "hton32" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_hton32(i64 {})", vs[0].0)); (r, Type::Int) }
            "ntoh32" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_ntoh32(i64 {})", vs[0].0)); (r, Type::Int) }
            "hton64" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_hton64(i64 {})", vs[0].0)); (r, Type::Int) }
            "ntoh64" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_ntoh64(i64 {})", vs[0].0)); (r, Type::Int) }
            "swap16" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_swap16_i64(i64 {})", vs[0].0)); (r, Type::Int) }
            "swap32" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_swap32_i64(i64 {})", vs[0].0)); (r, Type::Int) }
            "swap64" => { let r = self.t(); self.line(&format!("{r} = call i64 @sn_swap64_i64(i64 {})", vs[0].0)); (r, Type::Int) }
            "select" => {
                let mut chan_vs = Vec::new();
                let mut timeout = "-1".to_string();
                for a in args {
                    match a {
                        Arg::Pos(e) | Arg::Inout(e) => {
                            let (v, t) = self.expr(e);
                            if t == Type::Int {
                                timeout = v;
                            } else {
                                chan_vs.push(v);
                            }
                        }
                        Arg::Named { value, .. } => {
                            let (v, t) = self.expr(value);
                            if t == Type::Int {
                                timeout = v;
                            } else {
                                chan_vs.push(v);
                            }
                        }
                    }
                }
                let n = chan_vs.len();
                let arr = self.t();
                self.emit_alloca(&format!("{arr} = alloca [{n} x ptr]"));
                for (i, v) in chan_vs.iter().enumerate() {
                    let slot = self.t();
                    self.line(&format!(
                        "{slot} = getelementptr [{n} x ptr], ptr {arr}, i32 0, i32 {i}"
                    ));
                    self.line(&format!("store ptr {v}, ptr {slot}"));
                }
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_chan_select(i64 {n}, ptr {arr}, i64 {timeout})"
                ));
                (r, Type::Int)
            }
            "get_async" => {
                let r = self.t();
                let a0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                self.line(&format!("{r} = call ptr @sn_async_http_get(ptr {a0})"));
                (r, Type::Named("future".into()))
            }
            "future_data" => {
                let r = self.t();
                let f = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                self.line(&format!("{r} = call ptr @sn_future_data(ptr {f})"));
                (r, Type::Str)
            }
            "tcp_listen" | "tcp_listen_any" => {
                let port = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                if n == "tcp_listen" {
                    self.line(&format!("{r} = call i64 @sn_tcp_listen(i64 {port})"));
                } else {
                    self.line(&format!("{r} = call i64 @sn_tcp_listen_any(i64 {port})"));
                }
                (r, Type::Int)
            }
            "tcp_local_port" => {
                let fd = vs.first().map(|x| x.0.clone()).unwrap_or("-1".into());
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_tcp_local_port(i64 {fd})"));
                (r, Type::Int)
            }
            "tcp_connect" => {
                let host_obj = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let host = self.t();
                self.line(&format!("{host} = call ptr @sn_str_cstr(ptr {host_obj})"));
                let port = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let tmo = vs.get(2).map(|x| x.0.clone()).unwrap_or("30000".into());
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_tcp_connect(ptr {host}, i64 {port}, i64 {tmo})"
                ));
                (r, Type::Int)
            }
            "tcp_accept" => {
                let fd = vs.first().map(|x| x.0.clone()).unwrap_or("-1".into());
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_tcp_accept(i64 {fd})"));
                (r, Type::Int)
            }
            "tcp_read" => {
                let fd = vs.first().map(|x| x.0.clone()).unwrap_or("-1".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_tcp_read(i64 {fd})"));
                (r, Type::Str)
            }
            "tcp_write" => {
                let fd = vs.first().map(|x| x.0.clone()).unwrap_or("-1".into());
                let data = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let len = self.t();
                self.line(&format!(
                    "{len} = call i64 @sn_str_len(ptr {data})"
                ));
                let cstr = self.t();
                self.line(&format!("{cstr} = call ptr @sn_str_cstr(ptr {data})"));
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_tcp_write(i64 {fd}, ptr {cstr}, i64 {len})"
                ));
                (r, Type::Int)
            }
            "tcp_close" => {
                let fd = vs.first().map(|x| x.0.clone()).unwrap_or("-1".into());
                self.line(&format!("call void @sn_tcp_close(i64 {fd})"));
                ("0".into(), Type::Void)
            }
            "bytearray_new" => {
                let cap = vs.first().map(|x| x.0.clone()).unwrap_or("8".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_bytearray_new(i64 {cap})"));
                (r, Type::Ptr)
            }
            "sb_new" => {
                let cap = vs.first().map(|x| x.0.clone()).unwrap_or("64".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_sb_new(i64 {cap})"));
                (r, Type::Ptr)
            }
            "sb_append" | "sb_append_str" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let s = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                self.line(&format!("call void @sn_sb_append_str(ptr {p}, ptr {s})"));
                ("0".into(), Type::Void)
            }
            "sb_append_cstr" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let cs = self.as_ptr(
                    vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let len = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_sb_append_cstr(ptr {p}, ptr {cs}, i64 {len})"));
                ("0".into(), Type::Void)
            }
            "sb_append_int" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let v = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_sb_append_i64(ptr {p}, i64 {v})"));
                ("0".into(), Type::Void)
            }
            "sb_append_byte" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let b = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_sb_append_byte(ptr {p}, i64 {b})"));
                ("0".into(), Type::Void)
            }
            "sb_to_str" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_sb_to_str(ptr {p})"));
                (r, Type::Str)
            }
            "sb_len" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_sb_len(ptr {p})"));
                (r, Type::Int)
            }
            "sb_clear" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                self.line(&format!("call void @sn_sb_clear(ptr {p})"));
                ("0".into(), Type::Void)
            }
            "bytearray_len" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_bytearray_len(ptr {p})"));
                (r, Type::Int)
            }
            "bytearray_reserve" | "bytearray_clear" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                if n == "bytearray_reserve" {
                    let amt = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                    self.line(&format!("call void @sn_bytearray_reserve(ptr {p}, i64 {amt})"));
                } else {
                    self.line(&format!("call void @sn_bytearray_clear(ptr {p})"));
                }
                ("0".into(), Type::Void)
            }
            "bytearray_push" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let b = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_bytearray_push(ptr {p}, i64 {b})"));
                (r, Type::Int)
            }
            "bytearray_get" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let i = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_bytearray_get(ptr {p}, i64 {i})"));
                (r, Type::Int)
            }
            "bytearray_set" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let i = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let v = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!(
                    "call void @sn_bytearray_set(ptr {p}, i64 {i}, i64 {v})"
                ));
                ("0".into(), Type::Void)
            }
            "bytearray_append_str" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let s = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_bytearray_append_str(ptr {p}, ptr {s})"));
                (r, Type::Ptr)
            }
            "bytearray_append_bytes" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let s = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let len = self.t();
                self.line(&format!("{len} = call i64 @sn_str_len(ptr {s})"));
                let cs = self.t();
                self.line(&format!("{cs} = call ptr @sn_str_cstr(ptr {s})"));
                self.line(&format!(
                    "call void @sn_bytearray_append_bytes(ptr {p}, ptr {cs}, i64 {len})"
                ));
                ("0".into(), Type::Void)
            }
            "bytearray_slice" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let a = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let b = vs.get(2).map(|x| x.0.clone()).unwrap_or("-1".into());
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_bytearray_slice(ptr {p}, i64 {a}, i64 {b})"
                ));
                (r, Type::Ptr)
            }
            "bytearray_write_at" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let off = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let s = vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into());
                let len = self.t();
                self.line(&format!("{len} = call i64 @sn_str_len(ptr {s})"));
                let cs = self.t();
                self.line(&format!("{cs} = call ptr @sn_str_cstr(ptr {s})"));
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_bytearray_write_at(ptr {p}, i64 {off}, ptr {cs}, i64 {len})"
                ));
                (r, Type::Int)
            }
            "bytearray_find" | "bytearray_rfind" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let b = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                if n == "bytearray_find" {
                    let f = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                    self.line(&format!(
                        "{r} = call i64 @sn_bytearray_find(ptr {p}, i64 {b}, i64 {f})"
                    ));
                } else {
                    self.line(&format!("{r} = call i64 @sn_bytearray_rfind(ptr {p}, i64 {b})"));
                }
                (r, Type::Int)
            }
            "bytearray_truncate" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let v = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_bytearray_truncate(ptr {p}, i64 {v})"));
                ("0".into(), Type::Void)
            }
            "bytearray_fill" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let b = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let c = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_bytearray_fill(ptr {p}, i64 {b}, i64 {c})"));
                ("0".into(), Type::Void)
            }
            "bytearray_data" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_bytearray_data(ptr {p})"));
                (r, Type::Ptr)
            }
            "sha256" | "sha512" | "md5" | "digest_sha256" | "digest_sha512"
            | "digest_md5" => {
                // (data, len, out) -> fills a raw buffer; returns its address.
                let s = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let len = self.t();
                self.line(&format!("{len} = call i64 @sn_str_len(ptr {s})"));
                let cs = self.t();
                self.line(&format!("{cs} = call ptr @sn_str_cstr(ptr {s})"));
                // (str, out)
                // (str, out): `out` is a bytearray; the runtime writes the
                // digest into its bytes and fixes up the length.
                let ba = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let sym = match n {
                    "sha256" | "digest_sha256" => "sn_bytearray_sha256",
                    "sha512" | "digest_sha512" => "sn_bytearray_sha512",
                    _ => "sn_bytearray_md5",
                };
                self.line(&format!("call void @{sym}(ptr {cs}, i64 {len}, ptr {ba})"));
                (ba, Type::Ptr)
            }
            "hmac_sha256" | "digest_hmac_sha256" => {
                let key = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let klen = self.t();
                self.line(&format!("{klen} = call i64 @sn_str_len(ptr {key})"));
                let kcs = self.t();
                self.line(&format!("{kcs} = call ptr @sn_str_cstr(ptr {key})"));
                let msg = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let mlen = self.t();
                self.line(&format!("{mlen} = call i64 @sn_str_len(ptr {msg})"));
                let mcs = self.t();
                self.line(&format!("{mcs} = call ptr @sn_str_cstr(ptr {msg})"));
                let ba = vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into());
                self.line(&format!(
                    "call void @sn_bytearray_hmac_sha256(ptr {kcs}, i64 {klen}, ptr {mcs}, i64 {mlen}, ptr {ba})"
                ));
                (ba, Type::Ptr)
            }
            "crc32" | "crc32_update" | "digest_crc32" | "digest_crc32_update" => {
                // crc32(data) | crc32_update(seed, data)
                let (seed, d) = if n == "crc32_update" || n == "digest_crc32_update" {
                    (vs.first().map(|x| x.0.clone()).unwrap_or("0".into()),
                     vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into()))
                } else {
                    ("0".to_string(), vs.first().map(|x| x.0.clone()).unwrap_or("null".into()))
                };
                let len = self.t();
                self.line(&format!("{len} = call i64 @sn_str_len(ptr {d})"));
                let cs = self.t();
                self.line(&format!("{cs} = call ptr @sn_str_cstr(ptr {d})"));
                let r = self.t();
                if n == "crc32" || n == "digest_crc32" {
                    self.line(&format!("{r} = call i64 @sn_crc32(ptr {cs}, i64 {len})"));
                } else {
                    self.line(&format!(
                        "{r} = call i64 @sn_crc32_update(i64 {seed}, ptr {cs}, i64 {len})"
                    ));
                }
                (r, Type::Int)
            }
            "consttime_eq" => {
                let a = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let b = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let alen = self.t();
                self.line(&format!("{alen} = call i64 @sn_str_len(ptr {a})"));
                let acs = self.t();
                self.line(&format!("{acs} = call ptr @sn_str_cstr(ptr {a})"));
                let blen = self.t();
                self.line(&format!("{blen} = call i64 @sn_str_len(ptr {b})"));
                let bcs = self.t();
                self.line(&format!("{bcs} = call ptr @sn_str_cstr(ptr {b})"));
                let mbit = self.t();
                self.line(&format!("{mbit} = icmp eq i64 {alen}, {blen}"));
                let m = self.t();
                self.line(&format!("{m} = zext i1 {mbit} to i64"));
                let cm = self.t();
                self.line(&format!(
                    "{cm} = call i64 @sn_consttime_eq(ptr {acs}, ptr {bcs}, i64 {alen})"
                ));
                let both = self.t();
                self.line(&format!("{both} = and i64 {m}, {cm}"));
                let bit = self.t();
                self.line(&format!("{bit} = icmp ne i64 {both}, 0"));
                let r = self.t();
                self.line(&format!("{r} = zext i1 {bit} to i64"));
                (r, Type::Bool)
            }
            "secure_zero" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let len = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_secure_zero(ptr {p}, i64 {len})"));
                ("0".into(), Type::Void)
            }
            "int_ptr" => {
                let v = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let p = self.t();
                self.line(&format!("{p} = inttoptr i64 {v} to ptr"));
                (p, Type::Ptr)
            }
            "raw_load_u8" | "raw_load_i32" | "raw_load_u32" | "raw_load_i64" | "raw_load_ptr" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let off = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let gep = self.t();
                self.line(&format!("{gep} = getelementptr i8, ptr {base}, i64 {off}"));
                match n {
                    "raw_load_u8" => {
                        let b = self.t();
                        self.line(&format!("{b} = load i8, ptr {gep}"));
                        let r = self.t();
                        self.line(&format!("{r} = zext i8 {b} to i64"));
                        (r, Type::Int)
                    }
                    "raw_load_i32" => {
                        let b = self.t();
                        self.line(&format!("{b} = load i32, ptr {gep}"));
                        let r = self.t();
                        self.line(&format!("{r} = sext i32 {b} to i64"));
                        (r, Type::Int)
                    }
                    "raw_load_u32" => {
                        let b = self.t();
                        self.line(&format!("{b} = load i32, ptr {gep}"));
                        let r = self.t();
                        self.line(&format!("{r} = zext i32 {b} to i64"));
                        (r, Type::Int)
                    }
                    "raw_load_i64" => {
                        let r = self.t();
                        self.line(&format!("{r} = load i64, ptr {gep}"));
                        (r, Type::Int)
                    }
                    _ => {
                        let r = self.t();
                        self.line(&format!("{r} = load ptr, ptr {gep}"));
                        (r, Type::Ptr)
                    }
                }
            }
            "raw_store_u8" | "raw_store_i32" | "raw_store_i64" | "raw_store_ptr" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let off = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let val_pair = vs.get(2).cloned().unwrap_or(("0".into(), Type::Int));
                let gep = self.t();
                self.line(&format!("{gep} = getelementptr i8, ptr {base}, i64 {off}"));
                match n {
                    "raw_store_u8" => {
                        let b = self.t();
                        self.line(&format!("{b} = trunc i64 {} to i8", val_pair.0));
                        self.line(&format!("store i8 {b}, ptr {gep}"));
                    }
                    "raw_store_i32" => {
                        let b = self.t();
                        self.line(&format!("{b} = trunc i64 {} to i32", val_pair.0));
                        self.line(&format!("store i32 {b}, ptr {gep}"));
                    }
                    "raw_store_i64" => {
                        self.line(&format!("store i64 {}, ptr {gep}", val_pair.0));
                    }
                    _ => {
                        let vp = self.as_ptr(val_pair.0, val_pair.1);
                        self.line(&format!("store ptr {vp}, ptr {gep}"));
                    }
                }
                ("0".into(), Type::Void)
            }
            "raw_mem_copy" => {
                let d0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let dst = self.as_ptr(d0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let s0 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let src = self.as_ptr(s0, vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let len = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!(
                    "call void @llvm.memcpy.p0.p0.i64(ptr {dst}, ptr {src}, i64 {len}, i1 false)"
                ));
                ("0".into(), Type::Void)
            }
            "raw_mem_fill" => {
                let d0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let dst = self.as_ptr(d0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let val = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let len = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                let b = self.t();
                self.line(&format!("{b} = trunc i64 {val} to i8"));
                self.line(&format!(
                    "call void @llvm.memset.p0.i64(ptr {dst}, i8 {b}, i64 {len}, i1 false)"
                ));
                ("0".into(), Type::Void)
            }
            "wasm_mem_size" => {
                let s = self.t();
                self.line(&format!("{s} = call i32 @llvm.wasm.memory.size.i32(i32 0)"));
                let r = self.t();
                self.line(&format!("{r} = zext i32 {s} to i64"));
                (r, Type::Int)
            }
            "wasm_mem_grow" => {
                let pages = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let p32 = self.t();
                self.line(&format!("{p32} = trunc i64 {pages} to i32"));
                let s = self.t();
                self.line(&format!("{s} = call i32 @llvm.wasm.memory.grow.i32(i32 0, i32 {p32})"));
                let r = self.t();
                self.line(&format!("{r} = sext i32 {s} to i64"));
                (r, Type::Int)
            }
            "wasm_heap_base" => ("@__heap_base".into(), Type::Ptr),
            "raw_tls_lanes" => ("@g_tls_lanes".into(), Type::Ptr),
            "str_data_ptr" => {
                let s = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_str_cstr(ptr {s})"));
                (r, Type::Ptr)
            }
            // A10 (PRODUCTION_READY_UPGRADE.md): the closure halves —
            // fn slot (the C-ABI callback) and env (the user_data).
            "sn_clos_fn" | "sn_clos_env" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let fnm = if n == "sn_clos_fn" { "sn_clos_fn" } else { "sn_clos_env" };
                let r = self.t();
                self.line(&format!("{r} = call ptr @{fnm}(ptr {p})"));
                (r, Type::Ptr)
            }
            "str_from_bytes" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let len = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_str_new(ptr {base}, i64 {len})"));
                (r, Type::Str)
            }
            "raw_init_globals" => {
                self.line("call void @sn_init_globals()");
                ("0".into(), Type::Void)
            }
            "free_checked" | "check_live" | "alloc_size" => {
                let p = self.as_ptr(
                    vs.first().map(|x| x.0.clone()).unwrap_or("null".into()),
                    vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr),
                );
                let r = self.t();
                let sym = match n {
                    "free_checked" => "sn_free_checked",
                    "check_live" => "sn_check_live",
                    _ => "sn_alloc_size",
                };
                self.line(&format!("{r} = call i64 @{sym}(ptr {p})"));
                (r, Type::Int)
            }
            "alloc_live_count" => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_alloc_live_count()"));
                (r, Type::Int)
            }
            "alloc_freed_count" => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_alloc_freed_count()"));
                (r, Type::Int)
            }
            "alloc_guard" => {
                let v = vs.first().map(|x| x.0.clone()).unwrap_or("1".into());
                self.line(&format!("call void @sn_alloc_guard(i64 {v})"));
                ("0".into(), Type::Void)
            }
            "gc_count" => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_gc_object_count()"));
                (r, Type::Int)
            }
            "gc_collect" => {
                // Pass every GC-visible local that is live here. Taking the
                // address of a slot keeps its value in memory, so the
                // collector sees exactly what the program can still reach.
                let mut names: Vec<String> = self.locals.keys().cloned().collect();
                names.sort();
                for nm in names {
                    if self.loop_locals.contains(&nm) {
                        continue; // storage does not dominate this point
                    }
                    if let Some((an, t)) = self.locals.get(&nm).cloned() {
                        if let Type::Record(rn) = &t {
                            // Local record is stored inline in alloca `%an`: push every
                            // pointer field at its exact byte offset (never offset 0 blindly).
                            let mut stack_recs: Vec<(String, i64)> = vec![(rn.clone(), 0)];
                            while let Some((rec_name, base_off)) = stack_recs.pop() {
                                if let Some(info) = self.db.records.get(&rec_name).cloned() {
                                    for f in &info.fields {
                                        let off = base_off + f.offset as i64;
                                        if let Type::Record(inner_rn) = &f.ty {
                                            stack_recs.push((inner_rn.clone(), off));
                                        } else if f.ty.is_ptr() || matches!(f.ty, Type::Optional(_)) {
                                            let fp = self.t();
                                            self.line(&format!("{fp} = getelementptr i8, ptr {an}, i64 {off}"));
                                            let val = self.t();
                                            self.line(&format!("{val} = load ptr, ptr {fp}"));
                                            self.line(&format!("call void @sn_gc_root_push(ptr {val})"));
                                        }
                                    }
                                }
                            }
                        } else if t.is_ptr()
                            || matches!(
                                t,
                                Type::Str
                                    | Type::Error
                                    | Type::Json
                                    | Type::List(_)
                                    | Type::Map(_, _)
                                    | Type::Blueprint(_)
                                    | Type::Contract(_)
                                    | Type::Optional(_)
                                    | Type::Ref(_)
                                    | Type::Chan(_)
                                    | Type::Ptr
                                    | Type::Named(_)
                            )
                        {
                            // Root the local's *value*: the pointer the
                            // program can still reach, not the slot address.
                            let val = self.t();
                            self.line(&format!("{val} = load ptr, ptr {an}"));
                            self.line(&format!("call void @sn_gc_root_push(ptr {val})"));
                        }
                    }
                }
                self.line("call void @sn_gc_collect_roots()");
                ("0".into(), Type::Void)
            }
            "gc_set_threshold" => {
                let v = vs.first().map(|x| x.0.clone()).unwrap_or("4096".into());
                self.line(&format!("call void @sn_gc_set_threshold(i64 {v})"));
                ("0".into(), Type::Void)
            }
            "ptr_load" | "ptr_load_byte" | "ptr_load_f64" | "ptr_alloc" | "ptr_int" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0.clone(), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let off = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                match n {
                    "ptr_int" => {
                        let r = self.t();
                        self.line(&format!("{r} = ptrtoint ptr {base} to i64"));
                        (r, Type::Int)
                    }
                    "ptr_alloc" => {
                        let r = self.t();
                        self.line(&format!("{r} = call ptr @sn_ptr_alloc(i64 {p0})"));
                        (r, Type::Ptr)
                    }
                    "ptr_load_byte" => {
                        let r = self.t();
                        self.line(&format!(
                            "{r} = call i64 @sn_ptr_load_byte(ptr {base}, i64 {off})"
                        ));
                        (r, Type::Int)
                    }
                    "ptr_load_f64" => {
                        let r = self.t();
                        self.line(&format!(
                            "{r} = call double @sn_ptr_load_f64(ptr {base}, i64 {off})"
                        ));
                        (r, Type::Float)
                    }
                    _ => {
                        let r = self.t();
                        self.line(&format!("{r} = call i64 @sn_ptr_load(ptr {base}, i64 {off})"));
                        (r, Type::Int)
                    }
                }
            }
            "ptr_store" | "ptr_store_byte" | "ptr_store_f64" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0.clone(), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let off = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let val = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                match n {
                    "ptr_store_byte" => self.line(&format!(
                        "call void @sn_ptr_store_byte(ptr {base}, i64 {off}, i64 {val})"
                    )),
                    "ptr_store_f64" => self.line(&format!(
                        "call void @sn_ptr_store_f64(ptr {base}, i64 {off}, double {val})"
                    )),
                    _ => self.line(&format!(
                        "call void @sn_ptr_store(ptr {base}, i64 {off}, i64 {val})"
                    )),
                }
                ("0".into(), Type::Void)
            }
            "gemm_f64" => {
                let pa = self.as_ptr(vs.first().map(|x| x.0.clone()).unwrap_or("null".into()), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let pb = self.as_ptr(vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into()), vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let pc = self.as_ptr(vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into()), vs.get(2).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let m = vs.get(3).map(|x| x.0.clone()).unwrap_or("0".into());
                let k = vs.get(4).map(|x| x.0.clone()).unwrap_or("0".into());
                let nn = vs.get(5).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_gemm_f64(ptr {pa}, ptr {pb}, ptr {pc}, i64 {m}, i64 {k}, i64 {nn})"));
                ("0".into(), Type::Void)
            }
            "fwht_f64" => {
                let px = self.as_ptr(vs.first().map(|x| x.0.clone()).unwrap_or("null".into()), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let nn = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_fwht_f64(ptr {px}, i64 {nn})"));
                ("0".into(), Type::Void)
            }
            "tmac_pack_ternary" => {
                let pw = self.as_ptr(vs.first().map(|x| x.0.clone()).unwrap_or("null".into()), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let pp = self.as_ptr(vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into()), vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let m = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                let k = vs.get(3).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_tmac_pack_ternary(ptr {pw}, ptr {pp}, i64 {m}, i64 {k})"));
                ("0".into(), Type::Void)
            }
            "tmac_gemv_f64" => {
                let pp = self.as_ptr(vs.first().map(|x| x.0.clone()).unwrap_or("null".into()), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let px = self.as_ptr(vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into()), vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let py = self.as_ptr(vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into()), vs.get(2).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let m = vs.get(3).map(|x| x.0.clone()).unwrap_or("0".into());
                let k = vs.get(4).map(|x| x.0.clone()).unwrap_or("0".into());
                let sc = vs.get(5).map(|x| x.0.clone()).unwrap_or("1.0".into());
                self.line(&format!("call void @sn_tmac_gemv_f64(ptr {pp}, ptr {px}, ptr {py}, i64 {m}, i64 {k}, double {sc})"));
                ("0".into(), Type::Void)
            }
            "ntt_conv_i64" => {
                let pa = self.as_ptr(vs.first().map(|x| x.0.clone()).unwrap_or("null".into()), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let pb = self.as_ptr(vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into()), vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let po = self.as_ptr(vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into()), vs.get(2).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let nn = vs.get(3).map(|x| x.0.clone()).unwrap_or("0".into());
                let pp = vs.get(4).map(|x| x.0.clone()).unwrap_or("0".into());
                let gg = vs.get(5).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_ntt_conv_i64(ptr {pa}, ptr {pb}, ptr {po}, i64 {nn}, i64 {pp}, i64 {gg})"));
                ("0".into(), Type::Void)
            }
            "ptr_load_str" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0.clone(), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let off = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_ptr_load_str(ptr {base}, i64 {off})"));
                (r, Type::Str)
            }
            "ptr_store_str" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0.clone(), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let off = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let s = vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into());
                let len = self.t();
                self.line(&format!("{len} = call i64 @sn_str_len(ptr {s})"));
                let cs = self.t();
                self.line(&format!("{cs} = call ptr @sn_str_cstr(ptr {s})"));
                self.line(&format!(
                    "call void @sn_ptr_store_str(ptr {base}, i64 {off}, ptr {cs}, i64 {len})"
                ));
                ("0".into(), Type::Void)
            }
            "ptr_free" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let base = self.as_ptr(p0.clone(), vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                self.line(&format!("call void @sn_ptr_free(ptr {base})"));
                ("0".into(), Type::Void)
            }
            "select_read" => {
                // select_read(list<int> fds, timeout_ms) -> index
                let arr = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let tmo = vs.get(1).map(|x| x.0.clone()).unwrap_or("-1".into());
                let cnt = self.t();
                self.line(&format!("{cnt} = call i64 @sn_list_len(ptr {arr})"));
                let p = self.t();
                self.line(&format!("{p} = call ptr @sn_list_data(ptr {arr})"));
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_select_read(i64 {cnt}, ptr {p}, i64 {tmo})"
                ));
                (r, Type::Int)
            }
            "any_box" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_any_box_i64(i64 {})", vs[0].0));
                (r, Type::Any)
            }
            "lane_alloc" => {
                // SWARM RABBIT HOLE — D0 gap #2 (Impl-B, Wave 5): inline
                // constant-size bump on lane 0 — W2F §1(b)'s TLS-reloaded
                // load/gep/store core. `top` is 8-aligned by construction
                // (page-aligned base, every bump rounded to 8), so the
                // constant size is pre-rounded and no alignment math is
                // emitted (W2F §6: alignment by construction). The
                // limit+frozen guard routes overflow, an uninitialized
                // lane (top == limit == null ⇒ ugt) and a frozen lane to
                // @sn_lane_alloc, which errors loudly (W2F §3: check-based
                // POSIX design, no trap handlers). Dynamic sizes, other
                // lanes and lexically frozen bodies keep the runtime call.
                //
                // Wave 6 (Impl-D, bench/RESULTS.md §5): in poison emission
                // mode every path this arm can take fills 0xAA itself —
                // the T-FIBR debug guarantee no longer depends on which
                // codegen path ran (the inline bump used to silently skip
                // the runtime's SN_POISON fill).
                let lane0_const = matches!(
                    args.get(0),
                    Some(Arg::Pos(e)) if matches!(e.kind, ExprKind::Int(0))
                );
                let size_const: Option<i64> = match args.get(1) {
                    Some(Arg::Pos(e)) => match &e.kind {
                        ExprKind::Int(n) if *n > 0 => Some(*n),
                        _ => None,
                    },
                    _ => None,
                };
                let inline_ok = lane_inline_on()
                    && self.frozen_depth == 0
                    && lane0_const
                    && size_const.is_some();
                if inline_ok {
                    let sz = size_const.unwrap();
                    let sz8 = (sz + 7) & !7;
                    let top_addr = self.lane_field_addr("0", 1);
                    let old = self.t();
                    self.line(&format!("{old} = load ptr, ptr {top_addr}"));
                    let new_top = self.t();
                    self.line(&format!("{new_top} = getelementptr i8, ptr {old}, i64 {sz8}"));
                    let lim_addr = self.lane_field_addr("0", 3);
                    let lim = self.t();
                    self.line(&format!("{lim} = load ptr, ptr {lim_addr}"));
                    let frz_addr = self.lane_field_addr("0", 5);
                    let frz = self.t();
                    self.line(&format!("{frz} = load i32, ptr {frz_addr}"));
                    let oob = self.t();
                    self.line(&format!("{oob} = icmp ugt ptr {new_top}, {lim}"));
                    let frozen_bad = self.t();
                    self.line(&format!("{frozen_bad} = icmp ne i32 {frz}, 0"));
                    let bad = self.t();
                    self.line(&format!("{bad} = or i1 {oob}, {frozen_bad}"));
                    let l_fast = self.l("lanefast");
                    let l_slow = self.l("laneslow");
                    let l_join = self.l("lanejoin");
                    self.line(&format!("br i1 {bad}, label %{l_slow}, label %{l_fast}"));
                    self.raw(&format!("{l_fast}:"));
                    self.line(&format!("store ptr {new_top}, ptr {top_addr}"));
                    if lane_poison_on() {
                        self.emit_poison_const(&old, sz);
                    }
                    self.line(&format!("br label %{l_join}"));
                    self.raw(&format!("{l_slow}:"));
                    let slow_r = self.t();
                    self.line(&format!(
                        "{slow_r} = call ptr @sn_lane_alloc(i64 0, i64 {sz})"
                    ));
                    if lane_poison_on() {
                        self.emit_poison_const(&slow_r, sz);
                    }
                    self.line(&format!("br label %{l_join}"));
                    self.raw(&format!("{l_join}:"));
                    let r = self.t();
                    self.line(&format!(
                        "{r} = phi ptr [ {old}, %{l_fast} ], [ {slow_r}, %{l_slow} ]"
                    ));
                    (r, Type::Ptr)
                } else {
                    let (lane_id, bytes) = if vs.len() >= 2 {
                        (vs[0].0.clone(), vs[1].0.clone())
                    } else if vs.len() == 1 {
                        ("0".into(), vs[0].0.clone())
                    } else {
                        ("0".into(), "0".into())
                    };
                    let r = self.t();
                    self.line(&format!("{r} = call ptr @sn_lane_alloc(i64 {lane_id}, i64 {bytes})"));
                    if lane_poison_on() {
                        self.emit_poison_dynamic(&r, &bytes);
                    }
                    (r, Type::Ptr)
                }
            }
            "lane_save" => {
                let lane_id = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_lane_save(i64 {lane_id})"));
                (r, Type::Ptr)
            }
            "lane_restore" => {
                let (lane_id, wm) = if vs.len() >= 2 {
                    (vs[0].0.clone(), self.as_ptr(vs[1].0.clone(), vs[1].1.clone()))
                } else if vs.len() == 1 {
                    ("0".into(), self.as_ptr(vs[0].0.clone(), vs[0].1.clone()))
                } else {
                    ("0".into(), "null".into())
                };
                self.line(&format!("call void @sn_lane_restore(i64 {lane_id}, ptr {wm})"));
                ("0".into(), Type::Void)
            }
            "lane_used" => {
                let lane_id = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_lane_used(i64 {lane_id})"));
                (r, Type::Int)
            }
            "lane_freeze" => {
                let lane_id = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_lane_freeze(i64 {lane_id})"));
                ("0".into(), Type::Void)
            }
            "lane_unfreeze" => {
                let lane_id = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_lane_unfreeze(i64 {lane_id})"));
                ("0".into(), Type::Void)
            }
            "pool_new" => {
                let (elem_kind, elem_size) = if !type_args.is_empty() {
                    let elem = resolve_type_ast(&type_args[0], self.db);
                    let kind = if elem.is_ptr() || matches!(elem, Type::Optional(_)) { 1i64 } else { 0i64 };
                    let size = elem.abi_size();
                    (format!("{kind}"), format!("{size}"))
                } else if vs.len() >= 2 {
                    (vs[0].0.clone(), vs[1].0.clone())
                } else if vs.len() == 1 {
                    ("0".into(), vs[0].0.clone())
                } else {
                    ("0".into(), "8".into())
                };
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_pool_new(i64 {elem_kind}, i64 {elem_size})"));
                let ret_ty = if !type_args.is_empty() {
                    Type::Pool(Box::new(resolve_type_ast(&type_args[0], self.db)))
                } else {
                    Type::Ptr
                };
                (r, ret_ty)
            }
            "pool_insert" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                if let Some(val) = vs.get(1) {
                    if let Type::Record(rn) = &val.1 {
                        let sz = self.db.records.get(rn).map(|rec| rec.size).unwrap_or(8);
                        self.line(&format!("{r} = call i64 @sn_pool_insert_rec(ptr {p}, ptr {}, i64 {sz})", val.0));
                    } else {
                        let vb = self.as_bits(val.0.clone(), &val.1);
                        self.line(&format!("{r} = call i64 @sn_pool_insert_i64(ptr {p}, i64 {vb})"));
                    }
                    (r, Type::Int)
                } else {
                    self.line(&format!("{r} = call i64 @sn_pool_insert_i64(ptr {p}, i64 0)"));
                    (r, Type::Int)
                }
            }
            "pool_get" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let h = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_pool_get_i64(ptr {p}, i64 {h})"));
                if let Some((_, Type::Pool(elem))) = vs.first() {
                    let val = self.from_bits(r, elem);
                    (val, (**elem).clone())
                } else {
                    (r, Type::Int)
                }
            }
            "pool_set" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let h = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let val = vs.get(2).cloned().unwrap_or(("0".into(), Type::Int));
                let vb = self.as_bits(val.0, &val.1);
                self.line(&format!("call void @sn_pool_set_i64(ptr {p}, i64 {h}, i64 {vb})"));
                ("0".into(), Type::Void)
            }
            "pool_remove" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let h = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_pool_remove(ptr {p}, i64 {h})"));
                ("0".into(), Type::Void)
            }
            "pool_is_valid" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let h = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_pool_is_valid(ptr {p}, i64 {h})"));
                (r, Type::Bool)
            }
            "pool_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_pool_len(ptr {p})"));
                (r, Type::Int)
            }
            /* Tier-G Z-set builtins (SWARM RABBIT HOLE, P5 slice 1; W2C §1.1):
               count += delta / count -= delta (exact retraction, O(1)/key),
               merge = pointwise ⊕, delta = the 𝒟 (dst − prev), apply = ⊕. */
            "zset_new" => {
                let kk = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_zset_new(i64 {kk})"));
                (r, Type::Ptr)
            }
            "zset_add" | "zset_remove" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let key = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let kb = self.as_bits(key.0, &key.1);
                let d = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                if n == "zset_add" {
                    self.line(&format!("call void @sn_zset_add(ptr {p}, i64 {kb}, i64 {d})"));
                } else {
                    self.line(&format!("call void @sn_zset_remove(ptr {p}, i64 {kb}, i64 {d})"));
                }
                ("0".into(), Type::Void)
            }
            "zset_merge" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let dst = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let s1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let src = self.as_ptr(s1, vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                self.line(&format!("call void @sn_zset_merge(ptr {dst}, ptr {src})"));
                ("0".into(), Type::Void)
            }
            "zset_delta" | "zset_apply" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let a = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let p1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let b = self.as_ptr(p1, vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                if n == "zset_delta" {
                    self.line(&format!("{r} = call ptr @sn_zset_delta(ptr {a}, ptr {b})"));
                } else {
                    self.line(&format!("{r} = call ptr @sn_zset_apply(ptr {a}, ptr {b})"));
                }
                (r, Type::Ptr)
            }
            "zset_copy" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_zset_copy(ptr {p})"));
                (r, Type::Ptr)
            }
            "zset_count" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let key = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let kb = self.as_bits(key.0, &key.1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_zset_count(ptr {p}, i64 {kb})"));
                (r, Type::Int)
            }
            "zset_total" | "zset_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                if n == "zset_total" {
                    self.line(&format!("{r} = call i64 @sn_zset_total(ptr {p})"));
                } else {
                    self.line(&format!("{r} = call i64 @sn_zset_len(ptr {p})"));
                }
                (r, Type::Int)
            }
            "zset_keys" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_zset_keys(ptr {p})"));
                (r, Type::List(Box::new(Type::Int)))
            }
/* A5b (PRODUCTION_READY_UPGRADE): the std.set builtins — the map
               table with a unit value; the typed surface is stdlib
               set.sn's Set<T>. */
            "set_new" => {
                let kk = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_set_new(i64 {kk})"));
                (r, Type::Ptr)
            }
            "set_add" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let key = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let kb = self.as_bits(key.0, &key.1);
                self.line(&format!("call void @sn_set_add(ptr {p}, i64 {kb})"));
                ("0".into(), Type::Void)
            }
            "set_has" | "set_remove" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let key = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let kb = self.as_bits(key.0, &key.1);
                let fnm = if n == "set_has" { "sn_set_has" } else { "sn_set_remove" };
                let r = self.t();
                self.line(&format!("{r} = call i64 @{fnm}(ptr {p}, i64 {kb})"));
                (r, Type::Bool)
            }
            "set_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_set_len(ptr {p})"));
                (r, Type::Int)
            }
            "set_keys" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_set_keys(ptr {p})"));
                // The element type rides the explicit <T> (checker's
                // pool_new precedent); the value is a list object ptr.
                let elem = if type_args.is_empty() {
                    Type::Int
                } else {
                    resolve_type_ast(&type_args[0], self.db)
                };
                (r, Type::List(Box::new(elem)))
            }
            "zset_set_prune" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let f = vs.get(1).map(|x| x.0.clone()).unwrap_or("1".into());
                self.line(&format!("call void @sn_zset_set_prune(ptr {p}, i64 {f})"));
                ("0".into(), Type::Void)
            }
            /* Tier-L join-semilattice builtins (SWARM RABBIT HOLE, Wave 9,
               Impl-M; W2C §1.1 Tier L): inflate is the only mutator (the
               LVar/CRDT monotone discipline), merge = the ⊔ join (mutating),
               delta = the mutator-law fragment m^δ (pure, a new cell),
               apply = base ⊔ delta (pure). NO lcell_retract arm exists:
               the checker ALWAYS rejects it (E-LRET — the (L, exact)
               capability is impossible on the idempotent carrier), so
               lowering never sees the name. */
            "lcell_new" => {
                let carrier = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_lcell_new(i64 {carrier})"));
                (r, Type::Ptr)
            }
            "lcell_inflate" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let a = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let ab = self.as_bits(a.0, &a.1);
                let b = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                self.line(&format!("call void @sn_lcell_inflate(ptr {p}, i64 {ab}, i64 {b})"));
                ("0".into(), Type::Void)
            }
            "lcell_merge" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let dst = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let s1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let src = self.as_ptr(s1, vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                self.line(&format!("call void @sn_lcell_merge(ptr {dst}, ptr {src})"));
                ("0".into(), Type::Void)
            }
            "lcell_delta" | "lcell_apply" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let a = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let p1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let b = self.as_ptr(p1, vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                if n == "lcell_delta" {
                    self.line(&format!("{r} = call ptr @sn_lcell_delta(ptr {a}, ptr {b})"));
                } else {
                    self.line(&format!("{r} = call ptr @sn_lcell_apply(ptr {a}, ptr {b})"));
                }
                (r, Type::Ptr)
            }
            "lcell_len" | "lcell_value" | "lcell_carrier" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                let f = if n == "lcell_len" {
                    "sn_lcell_len"
                } else if n == "lcell_value" {
                    "sn_lcell_value"
                } else {
                    "sn_lcell_carrier"
                };
                self.line(&format!("{r} = call i64 @{f}(ptr {p})"));
                (r, Type::Int)
            }
            "lcell_has" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let e = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let eb = self.as_bits(e.0, &e.1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_lcell_has(ptr {p}, i64 {eb})"));
                (r, Type::Bool)
            }
            /* SWARM RABBIT HOLE — Wave 13 (Impl-R): the wave seam's
               read-mode surface (W2B §3), lowered. read_W/contrib
               run against the ENCLOSING wave context (wave_stack's
               innermost entry — the checker guarantees it exists:
               outside a wave both are E-R1 refusals, and nested waves
               are E0812). read_J lowers to the same sn_lcell_value
               the fallback read uses — the fold-valued MODE is the
               checked temporal claim (E-R1 at the call), the value
               is the fold J(W) left in the cell. */
            "read_W" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let cell = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let w = self.wave_stack.last().cloned().unwrap_or("null".into());
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_wave_read_w(ptr {w}, ptr {cell})"
                ));
                (r, Type::Int)
            }
            "contrib" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let cell = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let a = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let ab = self.as_bits(a.0, &a.1);
                let b = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                let w = self.wave_stack.last().cloned().unwrap_or("null".into());
                self.line(&format!(
                    "call void @sn_wave_contrib(ptr {w}, ptr {cell}, i64 {ab}, i64 {b})"
                ));
                ("0".into(), Type::Void)
            }
            "read_J" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_lcell_value(ptr {p})"));
                (r, Type::Int)
            }
            /* SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the
               SFC layouts, lowered (A2 §2.4's decision table
               executable). Every intrinsic is ONE runtime call — the
               addr arithmetic (interleave) is feature-dispatched ONCE
               PER PROCESS inside the runtime (C2.8: PDEP/PEXT on
               x86-64 BMI2, the software shift-or path elsewhere),
               never inlined into the IR, so the dispatch knob
               (SN_SFC_FORCE_PATH) and the equivalence probes see the
               one definition. The collection args lower as ptr (the
               lane-backed header pointer); the dims/k ride as i64
               immediates from the checker-validated literals. */
            "morton_new" => {
                let d1 = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let d2 = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_morton_new(i64 {d1}, i64 {d2})"));
                (r, Type::Morton(Box::new(Type::Int), vec![]))
            }
            "morton_from_lex" => {
                let s0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let src = self.as_ptr(s0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let d1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let d2 = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_morton_from_lex(ptr {src}, i64 {d1}, i64 {d2})"
                ));
                (r, Type::Morton(Box::new(Type::Int), vec![]))
            }
            "morton_from_bytes" => {
                let b0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let bytes = self.as_ptr(b0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let d1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                let d2 = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_morton_from_bytes(ptr {bytes}, i64 {d1}, i64 {d2})"
                ));
                (r, Type::Morton(Box::new(Type::Int), vec![]))
            }
            "morton_get" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let i = self.sfc_i(&vs, 1);
                let j = self.sfc_i(&vs, 2);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton_get(ptr {p}, i64 {i}, i64 {j})"));
                (r, Type::Int)
            }
            "morton_set" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let i = self.sfc_i(&vs, 1);
                let j = self.sfc_i(&vs, 2);
                let v = self.sfc_i(&vs, 3);
                self.line(&format!(
                    "call void @sn_morton_set(ptr {p}, i64 {i}, i64 {j}, i64 {v})"
                ));
                ("0".into(), Type::Void)
            }
            "morton_index" => {
                let i = self.sfc_i(&vs, 0);
                let j = self.sfc_i(&vs, 1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton_index(i64 {i}, i64 {j})"));
                (r, Type::Int)
            }
            "morton_x" | "morton_y" => {
                let k = self.sfc_i(&vs, 0);
                let r = self.t();
                let f = if n == "morton_x" { "sn_morton_x" } else { "sn_morton_y" };
                self.line(&format!("{r} = call i64 @{f}(i64 {k})"));
                (r, Type::Int)
            }
            "morton_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton_len(ptr {p})"));
                (r, Type::Int)
            }
            "morton_scan_get" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let k = self.sfc_i(&vs, 1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton_scan_get(ptr {p}, i64 {k})"));
                (r, Type::Int)
            }
            "morton_to_bytes" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_morton_to_bytes(ptr {p})"));
                (r, Type::Ptr)
            }
            "hilbert_new" => {
                let k = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_hilbert_new(i64 {k})"));
                (r, Type::Hilbert(Box::new(Type::Int), Box::new(Type::Int)))
            }
            "hilbert_code" => {
                let x = self.sfc_i(&vs, 0);
                let y = self.sfc_i(&vs, 1);
                let k = self.sfc_i(&vs, 2);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert_code(i64 {x}, i64 {y}, i64 {k})"));
                (r, Type::Int)
            }
            "hilbert_dx" | "hilbert_dy" => {
                let c = self.sfc_i(&vs, 0);
                let k = self.sfc_i(&vs, 1);
                let r = self.t();
                let f = if n == "hilbert_dx" { "sn_hilbert_dx" } else { "sn_hilbert_dy" };
                self.line(&format!("{r} = call i64 @{f}(i64 {c}, i64 {k})"));
                (r, Type::Int)
            }
            "hilbert_insert" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let v = self.sfc_i(&vs, 3);
                self.line(&format!(
                    "call void @sn_hilbert_insert(ptr {p}, i64 {x}, i64 {y}, i64 {v})"
                ));
                ("0".into(), Type::Void)
            }
            "hilbert_get" | "hilbert_has" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let r = self.t();
                if n == "hilbert_get" {
                    self.line(&format!("{r} = call i64 @sn_hilbert_get(ptr {p}, i64 {x}, i64 {y})"));
                    (r, Type::Int)
                } else {
                    self.line(&format!("{r} = call i64 @sn_hilbert_has(ptr {p}, i64 {x}, i64 {y})"));
                    (r, Type::Bool)
                }
            }
            "hilbert_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert_len(ptr {p})"));
                (r, Type::Int)
            }
            "hilbert_entry_key" | "hilbert_entry_x" | "hilbert_entry_y" | "hilbert_entry_val" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let idx = self.sfc_i(&vs, 1);
                let r = self.t();
                let f = match n {
                    "hilbert_entry_key" => "sn_hilbert_entry_key",
                    "hilbert_entry_x" => "sn_hilbert_entry_x",
                    "hilbert_entry_y" => "sn_hilbert_entry_y",
                    _ => "sn_hilbert_entry_val",
                };
                self.line(&format!("{r} = call i64 @{f}(ptr {p}, i64 {idx})"));
                (r, Type::Int)
            }
            "hilbert_box_first" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x0 = self.sfc_i(&vs, 1);
                let y0 = self.sfc_i(&vs, 2);
                let x1 = self.sfc_i(&vs, 3);
                let y1 = self.sfc_i(&vs, 4);
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_hilbert_box_first(ptr {p}, i64 {x0}, i64 {y0}, i64 {x1}, i64 {y1})"
                ));
                (r, Type::Int)
            }
            "hilbert_box_next" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x0 = self.sfc_i(&vs, 1);
                let y0 = self.sfc_i(&vs, 2);
                let x1 = self.sfc_i(&vs, 3);
                let y1 = self.sfc_i(&vs, 4);
                let idx = self.sfc_i(&vs, 5);
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @sn_hilbert_box_next(ptr {p}, i64 {x0}, i64 {y0}, i64 {x1}, i64 {y1}, i64 {idx})"
                ));
                (r, Type::Int)
            }
            "morton_new_padded" => {
                let d1 = self.sfc_i(&vs, 0);
                let d2 = self.sfc_i(&vs, 1);
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_morton_new_padded(i64 {d1}, i64 {d2})"));
                (r, Type::Morton(Box::new(Type::Int), Vec::new()))
            }
            "morton_from_lex_padded" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let d1 = self.sfc_i(&vs, 1);
                let d2 = self.sfc_i(&vs, 2);
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_morton_from_lex_padded(ptr {p}, i64 {d1}, i64 {d2})"));
                (r, Type::Morton(Box::new(Type::Int), Vec::new()))
            }
            "morton_from_bytes_padded" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let d1 = self.sfc_i(&vs, 1);
                let d2 = self.sfc_i(&vs, 2);
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_morton_from_bytes_padded(ptr {p}, i64 {d1}, i64 {d2})"));
                (r, Type::Morton(Box::new(Type::Int), Vec::new()))
            }
            "morton_logical_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton_logical_len(ptr {p})"));
                (r, Type::Int)
            }
            "hilbert_insert_unordered" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let v = self.sfc_i(&vs, 3);
                self.line(&format!("call void @sn_hilbert_insert_unordered(ptr {p}, i64 {x}, i64 {y}, i64 {v})"));
                ("0".into(), Type::Void)
            }
            "hilbert_rebuild" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert_rebuild(ptr {p})"));
                (r, Type::Int)
            }
            "hilbert_epoch" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert_epoch(ptr {p})"));
                (r, Type::Int)
            }
            "hilbert_is_dirty" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert_is_dirty(ptr {p})"));
                (r, Type::Bool)
            }
            "sfc_path" => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_sfc_path()"));
                (r, Type::Int)
            }
            "wave_stream_new" => {
                let n = self.sfc_i(&vs, 0);
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_wave_stream_new(i64 {n})"));
                (r, Type::Ptr)
            }
            "wave_emit" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let tid = self.sfc_i(&vs, 1);
                let seq = self.sfc_i(&vs, 2);
                let a = self.sfc_i(&vs, 3);
                let b = self.sfc_i(&vs, 4);
                self.line(&format!("call void @sn_wave_emit(ptr {p}, i64 {tid}, i64 {seq}, i64 {a}, i64 {b})"));
                ("0".into(), Type::Void)
            }
            "wave_stream_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_wave_stream_len(ptr {p})"));
                (r, Type::Int)
            }
            "wave_stream_drain_a" | "wave_stream_drain_b" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let f = if n == "wave_stream_drain_a" { "sn_wave_stream_drain_a" } else { "sn_wave_stream_drain_b" };
                let r = self.t();
                self.line(&format!("{r} = call ptr @{f}(ptr {p})"));
                (r, Type::List(Box::new(Type::Int)))
            }
            "wave_stream_free" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                self.line(&format!("call void @sn_wave_stream_free(ptr {p})"));
                ("0".into(), Type::Void)
            }
            "morton3_index" => {
                let x = self.sfc_i(&vs, 0);
                let y = self.sfc_i(&vs, 1);
                let z = self.sfc_i(&vs, 2);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton3_index(i64 {x}, i64 {y}, i64 {z})"));
                (r, Type::Int)
            }
            "morton3_x" | "morton3_y" | "morton3_z" => {
                let c = self.sfc_i(&vs, 0);
                let f = match n { "morton3_x" => "sn_morton3_x", "morton3_y" => "sn_morton3_y", _ => "sn_morton3_z" };
                let r = self.t();
                self.line(&format!("{r} = call i64 @{f}(i64 {c})"));
                (r, Type::Int)
            }
            "morton3_new" => {
                let d1 = self.sfc_i(&vs, 0);
                let d2 = self.sfc_i(&vs, 1);
                let d3 = self.sfc_i(&vs, 2);
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_morton3_new(i64 {d1}, i64 {d2}, i64 {d3})"));
                (r, Type::Ptr)
            }
            "morton3_get" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let z = self.sfc_i(&vs, 3);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton3_get(ptr {p}, i64 {x}, i64 {y}, i64 {z})"));
                (r, Type::Int)
            }
            "morton3_set" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let z = self.sfc_i(&vs, 3);
                let v = self.sfc_i(&vs, 4);
                self.line(&format!("call void @sn_morton3_set(ptr {p}, i64 {x}, i64 {y}, i64 {z}, i64 {v})"));
                ("0".into(), Type::Void)
            }
            "morton3_len" | "morton3_logical_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let f = if n == "morton3_len" { "sn_morton3_len" } else { "sn_morton3_logical_len" };
                let r = self.t();
                self.line(&format!("{r} = call i64 @{f}(ptr {p})"));
                (r, Type::Int)
            }
            "morton3_scan_get" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let k = self.sfc_i(&vs, 1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_morton3_scan_get(ptr {p}, i64 {k})"));
                (r, Type::Int)
            }
            "hilbert_nd_code" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let k = self.sfc_i(&vs, 1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert_nd_code(ptr {p}, i64 {k})"));
                (r, Type::Int)
            }
            "hilbert_nd_decode" => {
                let code = self.sfc_i(&vs, 0);
                let dims = self.sfc_i(&vs, 1);
                let k = self.sfc_i(&vs, 2);
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_hilbert_nd_decode(i64 {code}, i64 {dims}, i64 {k})"));
                (r, Type::List(Box::new(Type::Int)))
            }
            "hilbert3_code" => {
                let x = self.sfc_i(&vs, 0);
                let y = self.sfc_i(&vs, 1);
                let z = self.sfc_i(&vs, 2);
                let k = self.sfc_i(&vs, 3);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert3_code(i64 {x}, i64 {y}, i64 {z}, i64 {k})"));
                (r, Type::Int)
            }
            "hilbert3_dx" | "hilbert3_dy" | "hilbert3_dz" => {
                let c = self.sfc_i(&vs, 0);
                let k = self.sfc_i(&vs, 1);
                let f = match n { "hilbert3_dx" => "sn_hilbert3_dx", "hilbert3_dy" => "sn_hilbert3_dy", _ => "sn_hilbert3_dz" };
                let r = self.t();
                self.line(&format!("{r} = call i64 @{f}(i64 {c}, i64 {k})"));
                (r, Type::Int)
            }
            "hilbert3_new" => {
                let k = self.sfc_i(&vs, 0);
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_hilbert3_new(i64 {k})"));
                (r, Type::Ptr)
            }
            "hilbert3_insert" | "hilbert3_insert_unordered" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let z = self.sfc_i(&vs, 3);
                let v = self.sfc_i(&vs, 4);
                let f = if n == "hilbert3_insert" { "sn_hilbert3_insert" } else { "sn_hilbert3_insert_unordered" };
                self.line(&format!("call void @{f}(ptr {p}, i64 {x}, i64 {y}, i64 {z}, i64 {v})"));
                ("0".into(), Type::Void)
            }
            "hilbert3_rebuild" | "hilbert3_epoch" | "hilbert3_len" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let f = match n { "hilbert3_rebuild" => "sn_hilbert3_rebuild", "hilbert3_epoch" => "sn_hilbert3_epoch", _ => "sn_hilbert3_len" };
                let r = self.t();
                self.line(&format!("{r} = call i64 @{f}(ptr {p})"));
                (r, Type::Int)
            }
            "hilbert3_is_dirty" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert3_is_dirty(ptr {p})"));
                (r, Type::Bool)
            }
            "hilbert3_get" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let z = self.sfc_i(&vs, 3);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert3_get(ptr {p}, i64 {x}, i64 {y}, i64 {z})"));
                (r, Type::Int)
            }
            "hilbert3_has" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x = self.sfc_i(&vs, 1);
                let y = self.sfc_i(&vs, 2);
                let z = self.sfc_i(&vs, 3);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert3_has(ptr {p}, i64 {x}, i64 {y}, i64 {z})"));
                (r, Type::Bool)
            }
            "hilbert3_entry_key" | "hilbert3_entry_x" | "hilbert3_entry_y"
            | "hilbert3_entry_z" | "hilbert3_entry_val" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let idx = self.sfc_i(&vs, 1);
                let f = match n {
                    "hilbert3_entry_key" => "sn_hilbert3_entry_key",
                    "hilbert3_entry_x" => "sn_hilbert3_entry_x",
                    "hilbert3_entry_y" => "sn_hilbert3_entry_y",
                    "hilbert3_entry_z" => "sn_hilbert3_entry_z",
                    _ => "sn_hilbert3_entry_val",
                };
                let r = self.t();
                self.line(&format!("{r} = call i64 @{f}(ptr {p}, i64 {idx})"));
                (r, Type::Int)
            }
            "hilbert3_box_first" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x0 = self.sfc_i(&vs, 1); let y0 = self.sfc_i(&vs, 2); let z0 = self.sfc_i(&vs, 3);
                let x1 = self.sfc_i(&vs, 4); let y1 = self.sfc_i(&vs, 5); let z1 = self.sfc_i(&vs, 6);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert3_box_first(ptr {p}, i64 {x0}, i64 {y0}, i64 {z0}, i64 {x1}, i64 {y1}, i64 {z1})"));
                (r, Type::Int)
            }
            "hilbert3_box_next" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let x0 = self.sfc_i(&vs, 1); let y0 = self.sfc_i(&vs, 2); let z0 = self.sfc_i(&vs, 3);
                let x1 = self.sfc_i(&vs, 4); let y1 = self.sfc_i(&vs, 5); let z1 = self.sfc_i(&vs, 6);
                let idx = self.sfc_i(&vs, 7);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_hilbert3_box_next(ptr {p}, i64 {x0}, i64 {y0}, i64 {z0}, i64 {x1}, i64 {y1}, i64 {z1}, i64 {idx})"));
                (r, Type::Int)
            }
            /* Tape builtins (SWARM RABBIT HOLE, Wave 16, Impl-U,
               Cohort Delta; W2C §36–§38 + §48 item 4 — the P5↔P2
               elevation plan made executable). The chronicle header
               is lane-backed; the record kinds are 0=opaque,
               1=delta, 2=checkpoint. The checker guarantees the kind
               is a LITERAL, so the kind string is read here to pick
               the ABI: kind 0 → sn_tape_record_i (the int payload),
               kinds 1/2 → sn_tape_record_p (the carrier pointers);
               anything else falls to the int form and the runtime's
               unknown-kind [E-TAPE] refusal catches it (the
               checker-refused shapes never reach here). */
            "tape_new" => {
                /* The name is a str value — already a ptr-typed SSA
                   (the path_join/sb_append_str precedent: no as_ptr
                   on str args). */
                let s = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_tape_new(ptr {s})"));
                (r, Type::Tape(Box::new(Type::Int)))
            }
            "tape_record" => {
                let t0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let t = self.as_ptr(t0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let kind = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                if kind == "0" {
                    let v = vs.get(2).cloned().unwrap_or(("0".into(), Type::Int));
                    let vb = self.as_bits(v.0, &v.1);
                    self.line(&format!(
                        "call void @sn_tape_record_i(ptr {t}, i64 {kind}, i64 {vb})"
                    ));
                } else {
                    let a0 = vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into());
                    let a = self.as_ptr(a0, vs.get(2).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                    let b0 = vs.get(3).map(|x| x.0.clone()).unwrap_or("null".into());
                    let b = self.as_ptr(b0, vs.get(3).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                    self.line(&format!(
                        "call void @sn_tape_record_p(ptr {t}, i64 {kind}, ptr {a}, ptr {b})"
                    ));
                }
                ("0".into(), Type::Void)
            }
            "tape_replay" => {
                let t0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let t = self.as_ptr(t0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let g0 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let g = self.as_ptr(g0, vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                self.line(&format!("call void @sn_tape_replay(ptr {t}, ptr {g})"));
                ("0".into(), Type::Void)
            }
            "tape_len" => {
                let t0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let t = self.as_ptr(t0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_tape_len(ptr {t})"));
                (r, Type::Int)
            }
            "tape_rec_kind" | "tape_rec_payload" => {
                let t0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let t = self.as_ptr(t0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let i = self.sfc_i(&vs, 1);
                let r = self.t();
                let f = if n == "tape_rec_kind" {
                    "sn_tape_rec_kind"
                } else {
                    "sn_tape_rec_payload"
                };
                self.line(&format!("{r} = call i64 @{f}(ptr {t}, i64 {i})"));
                (r, Type::Int)
            }
            /* Salt-ζ fixpoint builtins (SWARM RABBIT HOLE, Wave 9,
               Impl-N; W2C §3.3–§3.5): the admitted closure bracket over
               Tier-G (zfix_new) and Tier-L (zfix_new_l) carriers, the
               semi-naïve round/run primitives, and the readouts.
               NO zfix_count / zfix_negate arms exist: the admission
               checker ALWAYS rejects them (E-ZADM — the two named
               divergence classes: infinite-height carrier;
               non-monotone body), so lowering never sees the names. */
            "zfix_new" | "zfix_new_l" => {
                let e0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let edges = self.as_ptr(e0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let s1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                let seed = self.as_ptr(s1, vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                let f = if n == "zfix_new" {
                    "sn_zfix_new"
                } else {
                    "sn_zfix_new_l"
                };
                self.line(&format!("{r} = call ptr @{f}(ptr {edges}, ptr {seed})"));
                (r, Type::Ptr)
            }
            "zfix_round" | "zfix_run" | "zfix_rounds" | "zfix_len" | "zfix_probes" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                let f = match n {
                    "zfix_round" => "sn_zfix_round",
                    "zfix_run" => "sn_zfix_run",
                    "zfix_rounds" => "sn_zfix_rounds",
                    "zfix_len" => "sn_zfix_len",
                    _ => "sn_zfix_probes",
                };
                self.line(&format!("{r} = call i64 @{f}(ptr {p})"));
                (r, Type::Int)
            }
            "zfix_has" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let e = vs.get(1).cloned().unwrap_or(("0".into(), Type::Int));
                let eb = self.as_bits(e.0, &e.1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_zfix_has(ptr {p}, i64 {eb})"));
                (r, Type::Bool)
            }
            "zfix_quiescent_g" | "zfix_quiescent_l" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                let f = if n == "zfix_quiescent_g" {
                    "sn_zfix_quiescent_g"
                } else {
                    "sn_zfix_quiescent_l"
                };
                self.line(&format!("{r} = call i64 @{f}(ptr {p})"));
                (r, Type::Bool)
            }
            "zfix_state" => {
                let p0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                let p = self.as_ptr(p0, vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr));
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_zfix_state(ptr {p})"));
                (r, Type::Ptr)
            }
            /* SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the
               self-relative link intrinsics (kills G1 §1 A2 → S4) — the
               runtime half of the E0801 seam closure. The lowering
               resolves the record's layout (size + the link fields'
               offsets/names/target labels) from the explicit type
               argument and emits the runtime calls the verbatim
               diagnostics name; the source/destination labels come from
               the call's argument expressions. relocate_node /
               relocate_range re-encode every delta against the new
               field address (|δ'| ≤ 32767 else the E0801 (relocate)
               fail-fast); link_to_bytes runs the O(N) sender-side
               self-containedness scan before packing (a cross-slice
               link → the E0801 (serialize) fail-fast); the _raw twin is
               the bench-only comparator that prices the scan. */
            "link_block_new" | "link_set" | "link_get" | "link_elem" | "relocate_node"
            | "relocate_range" | "link_to_bytes" | "link_to_bytes_raw" => {
                // The record layout from the explicit type argument.
                let Some(ta) = type_args.first() else {
                    return ("0".into(), Type::Ptr);
                };
                let t = resolve_type_ast(ta, self.db);
                let Type::Record(rn) = &t else {
                    return ("0".into(), Type::Ptr);
                };
                let (sz, links) = match self.db.records.get(rn) {
                    Some(r) => (
                        r.size,
                        r.fields
                            .iter()
                            .filter(|f| matches!(f.ty, Type::Link(_)))
                            .map(|f| {
                                let target = match &f.ty {
                                    Type::Link(inner) => inner.to_string(),
                                    _ => String::new(),
                                };
                                (f.offset, f.name.clone(), target)
                            })
                            .collect::<Vec<_>>(),
                    ),
                    None => return ("0".into(), Type::Ptr),
                };
                let offs: Vec<i64> = (0..4)
                    .map(|j| links.get(j).map(|x| x.0).unwrap_or(-1))
                    .collect();
                // The fixed 4-slot name/target windows the runtime
                // diagnostics read (empty slots are padded with "").
                let mut names = Vec::new();
                for j in 0..4 {
                    let s = links.get(j).map(|x| x.1.clone()).unwrap_or_default();
                    let (sym, _) = self.intern(&s);
                    names.push(sym);
                }
                let mut targets = Vec::new();
                for j in 0..4 {
                    let s = links.get(j).map(|x| x.2.clone()).unwrap_or_default();
                    let (sym, _) = self.intern(&s);
                    targets.push(sym);
                }
                // The labels of an argument expression, for the
                // diagnostics' {src}/{dst}/{xs} fills.
                let lbl = |k: usize| link_arg_label(args, k);
                match n {
                    "link_block_new" => {
                        let cnt = vs.first().map(|x| x.0.clone()).unwrap_or("0".into());
                        let r = self.t();
                        self.line(&format!(
                            "{r} = call ptr @sn_link_block_new(i64 {cnt}, i64 {sz})"
                        ));
                        (r, Type::Ptr)
                    }
                    "link_elem" => {
                        let b = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                        let bt = vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                        let p = self.as_ptr(b, bt);
                        let i = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                        let r = self.t();
                        self.line(&format!(
                            "{r} = call ptr @sn_link_elem(ptr {p}, i64 {i}, i64 {sz})"
                        ));
                        (r, Type::Ptr)
                    }
                    "link_set" | "link_get" => {
                        // The link-field ordinal is a checker-validated
                        // integer literal: the offset is an immediate.
                        let ord = match args.get(2) {
                            Some(Arg::Pos(e)) => match &e.kind {
                                ExprKind::Int(v) => (*v).clamp(0, 3),
                                _ => 0,
                            },
                            _ => 0,
                        };
                        let off = offs[ord as usize];
                        let fname = names[ord as usize].clone();
                        let tname = targets[ord as usize].clone();
                        let b0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                        let bt0 = vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                        let p0 = self.as_ptr(b0, bt0);
                        let i0 = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                        if n == "link_set" {
                            let b1 = vs.get(3).map(|x| x.0.clone()).unwrap_or("null".into());
                            let bt1 = vs.get(3).map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                            let p1 = self.as_ptr(b1, bt1);
                            let i1 = vs.get(4).map(|x| x.0.clone()).unwrap_or("0".into());
                            self.line(&format!(
                                "call void @sn_link_set(ptr {p0}, i64 {i0}, i64 {off}, \
                                 ptr {p1}, i64 {i1}, i64 {sz}, ptr {fname}, ptr {tname})"
                            ));
                            ("0".into(), Type::Void)
                        } else {
                            let r = self.t();
                            self.line(&format!(
                                "{r} = call i64 @sn_link_get(ptr {p0}, i64 {i0}, i64 {off}, i64 {sz})"
                            ));
                            (r, Type::Int)
                        }
                    }
                    "relocate_node" => {
                        let nl = links.len() as i64;
                        let src_label = format!("{}[{}]", lbl(0), lbl(1));
                        let dst_label = format!("{}[{}]", lbl(2), lbl(3));
                        let (sid, _) = self.intern(&src_label);
                        let (did, _) = self.intern(&dst_label);
                        let b0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                        let bt0 = vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                        let p0 = self.as_ptr(b0, bt0);
                        let i0 = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                        let b1 = vs.get(2).map(|x| x.0.clone()).unwrap_or("null".into());
                        let bt1 = vs.get(2).map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                        let p1 = self.as_ptr(b1, bt1);
                        let i1 = vs.get(3).map(|x| x.0.clone()).unwrap_or("0".into());
                        self.line(&format!(
                            "call void @sn_relocate_node(ptr {p0}, i64 {i0}, ptr {p1}, i64 {i1}, \
                             i64 {sz}, i64 {nl}, i64 {}, i64 {}, i64 {}, i64 {}, \
                             ptr {}, ptr {}, ptr {}, ptr {}, \
                             ptr {}, ptr {}, ptr {}, ptr {}, \
                             ptr {sid}, ptr {did})",
                            offs[0], offs[1], offs[2], offs[3],
                            names[0], names[1], names[2], names[3],
                            targets[0], targets[1], targets[2], targets[3],
                        ));
                        ("0".into(), Type::Void)
                    }
                    "relocate_range" => {
                        let nl = links.len() as i64;
                        let src_label = lbl(0);
                        let dst_label = lbl(1);
                        let (sid, _) = self.intern(&src_label);
                        let (did, _) = self.intern(&dst_label);
                        let b0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                        let bt0 = vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                        let p0 = self.as_ptr(b0, bt0);
                        let b1 = vs.get(1).map(|x| x.0.clone()).unwrap_or("null".into());
                        let bt1 = vs.get(1).map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                        let p1 = self.as_ptr(b1, bt1);
                        let cnt = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                        self.line(&format!(
                            "call void @sn_relocate_range(ptr {p0}, ptr {p1}, i64 {cnt}, \
                             i64 {sz}, i64 {nl}, i64 {}, i64 {}, i64 {}, i64 {}, \
                             ptr {}, ptr {}, ptr {}, ptr {}, \
                             ptr {}, ptr {}, ptr {}, ptr {}, \
                             ptr {sid}, ptr {did})",
                            offs[0], offs[1], offs[2], offs[3],
                            names[0], names[1], names[2], names[3],
                            targets[0], targets[1], targets[2], targets[3],
                        ));
                        ("0".into(), Type::Void)
                    }
                    _ => {
                        // link_to_bytes / link_to_bytes_raw: the raw twin
                        // is the bench-only comparator that prices the
                        // sender-side scan (raw=1 skips the scan).
                        let nl = links.len() as i64;
                        let xs_label = lbl(0);
                        let (xid, _) = self.intern(&xs_label);
                        let b0 = vs.first().map(|x| x.0.clone()).unwrap_or("null".into());
                        let bt0 = vs.first().map(|x| x.1.clone()).unwrap_or(Type::Ptr);
                        let p0 = self.as_ptr(b0, bt0);
                        let a = vs.get(1).map(|x| x.0.clone()).unwrap_or("0".into());
                        let b = vs.get(2).map(|x| x.0.clone()).unwrap_or("0".into());
                        let raw = if n == "link_to_bytes_raw" { 1 } else { 0 };
                        let r = self.t();
                        self.line(&format!(
                            "{r} = call ptr @sn_link_to_bytes(ptr {p0}, i64 {a}, i64 {b}, \
                             i64 {sz}, i64 {nl}, i64 {}, i64 {}, i64 {}, i64 {}, \
                             ptr {xid}, \
                             ptr {}, ptr {}, ptr {}, ptr {}, \
                             ptr {}, ptr {}, ptr {}, ptr {}, \
                             i64 {raw})",
                            offs[0], offs[1], offs[2], offs[3],
                            names[0], names[1], names[2], names[3],
                            targets[0], targets[1], targets[2], targets[3],
                        ));
                        (r, Type::Ptr)
                    }
                }
            }
            "alloc" => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_alloc(i64 {})", vs[0].0));
                (r, Type::Ref(Box::new(Type::Byte)))
            }
            "free" => {
                self.line(&format!("call void @sn_free(ptr {})", vs[0].0));
                ("0".into(), Type::Void)
            }
            "address" => {
                if let Some(Arg::Pos(e)) = args[0..]
                    .first()
                {
                    match &e.kind {
                        ExprKind::Ident(nm) => {
                            if let Some((an, ty)) = self.locals.get(nm).cloned() {
                                return (an, Type::Ref(Box::new(ty)));
                            }
                            if self.db.globals.contains_key(nm) {
                                let gt = self.db.globals.get(nm).cloned().unwrap_or(Type::Int);
                                return (format!("@sn_g_{nm}"), Type::Ref(Box::new(gt)));
                            }
                        }
                        ExprKind::Index { base, index } => {
                            let (b, bt) = self.expr(base);
                            let (i, _) = self.expr(index);
                            if let Type::List(elem) = bt {
                                let r = self.t();
                                self.line(&format!("{r} = call ptr @sn_list_elem_addr(ptr {b}, i64 {i})"));
                                return (r, Type::Ref(elem));
                            }
                        }
                        ExprKind::Member { base, name } => {
                            let (b, bt) = self.expr(base);
                            match bt {
                                Type::Record(rn) => {
                                    if let Some(info) = self.db.records.get(&rn) {
                                        if let Some(f) = info.fields.iter().find(|f| f.name == *name) {
                                            let fp = self.t();
                                            self.line(&format!("{fp} = getelementptr i8, ptr {b}, i64 {}", f.offset));
                                            return (fp, Type::Ref(Box::new(f.ty.clone())));
                                        }
                                    }
                                }
                                Type::Blueprint(bp) => {
                                    if let Some(info) = self.db.blueprints.get(&bp) {
                                        if let Some(f) = info.fields.iter().find(|f| f.name == *name) {
                                            let fp = self.t();
                                            self.line(&format!("{fp} = getelementptr i8, ptr {b}, i64 {}", f.offset));
                                            return (fp, Type::Ref(Box::new(f.ty.clone())));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                ("null".into(), Type::Ref(Box::new(Type::Int)))
            }
            "value" => {
                let inner_ty = match &vs[0].1 {
                    Type::Ref(t) | Type::Mut(t) => (**t).clone(),
                    _ => Type::Int,
                };
                if let Type::Record(rn) = &inner_ty {
                    let sz = self.db.records.get(rn).map(|r| r.size).unwrap_or(8);
                    let dst = self.t();
                    self.emit_alloca(&format!("{dst} = alloca i8, i64 {sz}"));
                    self.line(&format!("call void @sn_record_copy(ptr {dst}, ptr {}, i64 {sz})", vs[0].0));
                    return (dst, inner_ty);
                }
                let lt = llty(&inner_ty);
                let r = self.t();
                self.line(&format!("{r} = load {lt}, ptr {}", vs[0].0));
                (r, inner_ty)
            }
            "set" => {
                let inner_ty = match &vs[0].1 {
                    Type::Ref(t) | Type::Mut(t) => (**t).clone(),
                    _ => vs[1].1.clone(),
                };
                if let Type::Record(rn) = &inner_ty {
                    let sz = self.db.records.get(rn).map(|r| r.size).unwrap_or(8);
                    self.line(&format!("call void @sn_record_copy(ptr {}, ptr {}, i64 {sz})", vs[0].0, vs[1].0));
                } else {
                    let (v_coerced, _) = self.coerce(vs[1].0.clone(), &vs[1].1, &inner_ty);
                    let lt = llty(&inner_ty);
                    self.line(&format!("store {lt} {v_coerced}, ptr {}", vs[0].0));
                }
                ("0".into(), Type::Void)
            }
            other => {
                if let Some((an, Type::Fn { params, ret })) = self.locals.get(other).cloned() {
                    let c = self.t();
                    self.line(&format!("{c} = load ptr, ptr {an}"));
                    return self.call_closure_val(c, &params, &ret, args);
                }
                if let Some(sig) = self.db.funcs.get(other).cloned() {
                    self.call_user_fn(&sig, &vs)
                } else {
                    ("0".into(), Type::Int)
                }
            }
        }
    }

    pub(super) fn lookup_blueprint_method(&self, bp: &str, m: &str) -> Option<FuncSig> {
        let mut cur: Option<String> = Some(bp.to_string());
        while let Some(c) = cur {
            let key = format!("{c}::{m}");
            if let Some(sig) = self.db.funcs.get(&key) {
                return Some(sig.clone());
            }
            cur = self.db.blueprints.get(&c).and_then(|b| b.parent.clone());
        }
        None
    }

    pub(super) fn lookup_contract_method(&self, c: &str, m: &str) -> Option<FuncSig> {
        if let Some(ct) = self.db.contracts.get(c) {
            for cm in &ct.methods {
                if cm.name == m {
                    return Some(cm.clone());
                }
            }
        }
        None
    }

    pub(super) fn vcall(&mut self, b: &str, m: &str, sig: &FuncSig, vs: &[(String, Type)]) -> (String, Type) {
        let mut argv = vec![format!("ptr {b}")];
        for (i, p) in sig.params.iter().enumerate() {
            if i < vs.len() {
                argv.push(format!("{} {}", llty(&p.1), vs[i].0));
            }
        }
        let Some(&slot) = self.db.method_slots.get(m) else {
            // no slot known (shouldn't happen for a valid method): fall back to void-safe no-op
            return if sig.ret == Type::Void {
                ("0".into(), Type::Void)
            } else {
                ("0".into(), sig.ret.clone())
            };
        };
        let g = self.db.vtable_methods.len();
        let vp = self.t();
        self.line(&format!("{vp} = getelementptr i8, ptr {b}, i64 16"));
        let vt = self.t();
        self.line(&format!("{vt} = load ptr, ptr {vp}"));
        let sp = self.t();
        self.line(&format!(
            "{sp} = getelementptr [{g} x ptr], ptr {vt}, i32 0, i32 {slot}"
        ));
        let ff = self.t();
        self.line(&format!("{ff} = load ptr, ptr {sp}"));
        if sig.ret == Type::Void {
            self.line(&format!("call void {ff}({})", argv.join(", ")));
            ("0".into(), Type::Void)
        } else {
            let r = self.t();
            self.line(&format!(
                "{r} = call {} {ff}({})",
                llty_ret(&sig.ret),
                argv.join(", ")
            ));
            (r, sig.ret.clone())
        }
    }

    pub(super) fn direct_method_call(
        &mut self,
        b: &str,
        sig: &FuncSig,
        vs: &[(String, Type)],
        is_static: bool,
    ) -> (String, Type) {
        let mut argv = Vec::new();
        if !is_static {
            argv.push(format!("ptr {b}"));
        }
        for (i, p) in sig.params.iter().enumerate() {
            let is_inout = sig.inout_params.get(i).copied().unwrap_or(false);
            if i < vs.len() {
                if is_inout {
                    argv.push(format!("ptr {}", vs[i].0));
                } else {
                    let (v2, _) = self.coerce(vs[i].0.clone(), &vs[i].1, &p.1);
                    argv.push(format!("{} {}", llty(&p.1), v2));
                }
            } else if let Some(Some(dflt)) = sig.defaults.get(i) {
                let (dv, dt) = self.expr(dflt);
                argv.push(format!("{} {dv}", llty(&dt)));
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
            self.line(&format!("call void @{}({})", sig.llvm, argv.join(", ")));
            ("0".into(), Type::Void)
        } else {
            let r = self.t();
            self.line(&format!(
                "{r} = call {} @{}({})",
                llty_ret(&sig.ret),
                sig.llvm,
                argv.join(", ")
            ));
            (r, sig.ret.clone())
        }
    }

    /// Checks whether an expression's value is guaranteed to stay live across a call
    /// by the caller's stack frame (e.g. local variable alloca, parameter, or immutable borrow).
    /// Used for ARC Borrow Elision: skip redundant sn_retain/sn_release pairs.
    pub(super) fn is_caller_stack_live(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Ident(name) => self.locals.contains_key(name),
            ExprKind::Self_ => true,
            ExprKind::Member { base, .. } => self.is_caller_stack_live(base),
            ExprKind::Index { base, .. } => self.is_caller_stack_live(base),
            _ => false,
        }
    }

    pub(super) fn method(&mut self, base: &Expr, name: &str, args: &[Arg], call_span: Span) -> (String, Type) {
        if let ExprKind::OptionalChain(inner) = &base.kind {
            let (b, _bt) = self.expr(inner);
            let yes = self.l("omy");
            let no = self.l("omn");
            let join = self.l("omj");
            let c = self.t();
            self.line(&format!("{c} = icmp ne ptr {b}, null"));
            self.line(&format!("br i1 {c}, label %{yes}, label %{no}"));
            self.raw(&format!("{yes}:"));
            let dummy = Expr {
                kind: ExprKind::Ident("__optbase".into()),
                span: inner.span,
            };
            let an = format!("%v_optbase_{}", self.l("ob"));
            self.emit_alloca(&format!("{an} = alloca ptr"));
            self.line(&format!("store ptr {b}, ptr {an}"));
            self.locals
                .insert("__optbase".into(), (an, self.lookup_ty(inner)));
            let (sv, st) = self.method(&dummy, name, args, call_span);
            self.locals.remove("__optbase");
            let some_v = if st.is_ptr() || matches!(st, Type::Optional(_) | Type::Json) {
                sv.clone()
            } else if matches!(st, Type::Void) {
                sv.clone()
            } else if matches!(st, Type::Float) {
                let boxed = self.t();
                self.line(&format!("{boxed} = call ptr @sn_box_f64(double {sv})"));
                boxed
            } else {
                let boxed = self.t();
                self.line(&format!("{boxed} = call ptr @sn_box_i64(i64 {sv})"));
                boxed
            };
            let yes_end = self.cur_block.clone();
            self.line(&format!("br label %{join}"));
            self.raw(&format!("{no}:"));
            self.line(&format!("br label %{join}"));
            self.raw(&format!("{join}:"));
            if matches!(st, Type::Void) {
                return ("0".into(), Type::Void);
            }
            let phi = self.t();
            self.line(&format!(
                "{phi} = phi ptr [ {some_v}, %{yes_end} ], [ null, %{no} ]"
            ));
            let rt = if matches!(st, Type::Optional(_)) {
                st
            } else {
                Type::Optional(Box::new(st))
            };
            return (phi, rt);
        }
        let (b, bt) = self.expr(base);
        let mut vs = Vec::new();
        for a in args {
            match a {
                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => vs.push(self.expr(e)),
            }
        }
        let base_ty = match &bt {
            Type::Optional(i) => i.as_ref().clone(),
            other => other.clone(),
        };
        match (&base_ty, name) {
            (Type::Str, "length") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_str_len(ptr {b})"));
                (r, Type::Int)
            }
            // A5a (PRODUCTION_READY_UPGRADE): display metrics — terminal
            // columns (wcwidth table in the runtime) and codepoint count.
            (Type::Str, "width") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_str_width(ptr {b})"));
                (r, Type::Int)
            }
            (Type::Str, "char_count") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_str_char_count(ptr {b})"));
                (r, Type::Int)
            }
            // A7 (PRODUCTION_READY_UPGRADE.md): user-perceived
            // characters — clusters, not codepoints.
            (Type::Str, "grapheme_count") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_str_grapheme_count(ptr {b})"));
                (r, Type::Int)
            }
            (Type::Str, "slice") => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_str_slice(ptr {b}, i64 {}, i64 {})",
                    vs[0].0, vs[1].0
                ));
                (r, Type::Str)
            }
            (Type::Str, "find") => {
                let r = self.t();
                if vs.len() >= 2 {
                    self.line(&format!(
                        "{r} = call i64 @sn_str_find_from(ptr {b}, ptr {}, i64 {})",
                        vs[0].0, vs[1].0
                    ));
                } else {
                    self.line(&format!("{r} = call i64 @sn_str_find(ptr {b}, ptr {})", vs[0].0));
                }
                (r, Type::Int)
            }
            (Type::Str, "contains") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_str_contains(ptr {b}, ptr {})", vs[0].0));
                (r, Type::Bool)
            }
            (Type::Str, "split") => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_str_split(ptr {b}, ptr {})", vs[0].0));
                (r, Type::List(Box::new(Type::Str)))
            }
            (Type::Str, "replace") => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_str_replace(ptr {b}, ptr {}, ptr {})",
                    vs[0].0, vs[1].0
                ));
                (r, Type::Str)
            }
            (Type::Str, "upper") => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_str_upper(ptr {b})"));
                (r, Type::Str)
            }
            (Type::Str, "lower") => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_str_lower(ptr {b})"));
                (r, Type::Str)
            }
            (Type::List(elem), "push") => {
                let (v, vt) = vs[0].clone();
                let (v, _) = self.coerce(v, &vt, elem);
                let kind = if elem.is_ptr() || matches!(**elem, Type::Optional(_)) { "ptr" } else { "i64" };
                if kind == "ptr" {
                    self.line(&format!("call void @sn_list_push_ptr(ptr {b}, ptr {v})"));
                } else {
                    let vb = self.as_bits(v, elem);
                    self.line(&format!("call void @sn_list_push_i64(ptr {b}, i64 {vb})"));
                }
                ("0".into(), Type::Void)
            }
            (Type::List(elem), "push_ref") => {
                let idx = self.t();
                self.line(&format!("{idx} = call i64 @sn_list_len(ptr {b})"));
                let (v, vt) = vs[0].clone();
                let (v, _) = self.coerce(v, &vt, elem);
                let kind = if elem.is_ptr() || matches!(**elem, Type::Optional(_)) { "ptr" } else { "i64" };
                if kind == "ptr" {
                    self.line(&format!("call void @sn_list_push_ptr(ptr {b}, ptr {v})"));
                } else {
                    let vb = self.as_bits(v, elem);
                    self.line(&format!("call void @sn_list_push_i64(ptr {b}, i64 {vb})"));
                }
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_list_elem_addr(ptr {b}, i64 {idx})"));
                (r, Type::Ref(elem.clone()))
            }
            (Type::List(elem), "pop") => {
                let kind = if elem.is_ptr() || matches!(**elem, Type::Optional(_)) { "ptr" } else { "i64" };
                if kind == "ptr" {
                    let r = self.t();
                    self.line(&format!("{r} = call ptr @sn_list_pop_ptr(ptr {b})"));
                    (r, (**elem).clone())
                } else {
                    let raw = self.t();
                    self.line(&format!("{raw} = call i64 @sn_list_pop_i64(ptr {b})"));
                    let r = self.from_bits(raw, elem);
                    (r, (**elem).clone())
                }
            }
            (Type::List(_), "clear") => {
                self.line(&format!("call void @sn_list_clear(ptr {b})"));
                ("0".into(), Type::Void)
            }
            // A6: the fixed array's length is the type's dimension.
            (Type::Array(_, n), "length") => (format!("{n}"), Type::Int),
            (Type::List(_), "length") | (Type::Map(_, _), "length") => {
                let r = self.t();
                let fnm = if matches!(base_ty, Type::List(_)) {
                    "sn_list_len"
                } else {
                    "sn_map_len"
                };
                self.line(&format!("{r} = call i64 @{fnm}(ptr {b})"));
                (r, Type::Int)
            }
            (Type::Map(k, _), "keys") => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_map_keys(ptr {b})"));
                (r, Type::List(k.clone()))
            }
            (Type::Map(_, v), "values") => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_map_values(ptr {b})"));
                (r, Type::List(v.clone()))
            }
            (Type::Map(_, _), "contains") | (Type::Map(_, _), "has") => {
                let kb = self.as_bits(vs[0].0.clone(), &vs[0].1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_map_has(ptr {b}, i64 {kb})"));
                (r, Type::Bool)
            }
            // A5b: exact removal (backward-shift hash delete in the
            // runtime, ARC-aware for owned keys/values).
            (Type::Map(_, _), "remove") => {
                let kb = self.as_bits(vs[0].0.clone(), &vs[0].1);
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_map_remove(ptr {b}, i64 {kb})"));
                (r, Type::Bool)
            }
            // Pre-existing checker/IR asymmetry fix: the checker has
            // accepted map.insert(k, v) since the E0801 insert-twin arm,
            // but no lowering existed — the call silently fell through
            // to the method-call default ("0", Void), a silent no-op.
            // Index assignment (m[k] = v) always worked; this makes the
            // method form honest.
            (Type::Map(_, _), "insert") => {
                let kb = self.as_bits(vs[0].0.clone(), &vs[0].1);
                let vb = self.as_bits(vs[1].0.clone(), &vs[1].1);
                self.line(&format!("call void @sn_map_set(ptr {b}, i64 {kb}, i64 {vb})"));
                ("0".into(), Type::Void)
            }
            (Type::Chan(_), "send") => {
                let bits = self.as_bits(vs[0].0.clone(), &vs[0].1);
                self.line(&format!("call void @sn_chan_send(ptr {b}, i64 {bits})"));
                ("0".into(), Type::Void)
            }
            (Type::Chan(t), "receive") => {
                let want_tuple = match self.db.expr_ty.get(&(call_span.file, call_span.start, call_span.end)) {
                    Some(Type::Tuple(ts)) if ts.len() == 2 => true,
                    _ => false,
                };
                if want_tuple {
                    let out_val = self.t();
                    self.emit_alloca(&format!("{out_val} = alloca i64"));
                    let ok_i64 = self.t();
                    self.line(&format!("{ok_i64} = call i64 @sn_chan_recv_ok(ptr {b}, ptr {out_val})"));
                    let raw = self.t();
                    self.line(&format!("{raw} = load i64, ptr {out_val}"));
                    let val = self.from_bits(raw, t);
                    let ts = vec![*t.clone(), Type::Bool];
                    let st = tuple_ll(&ts);
                    let agg = self.t();
                    self.line(&format!("{agg} = insertvalue {st} zeroinitializer, {} {val}, 0", llty(t)));
                    let res = self.t();
                    self.line(&format!("{res} = insertvalue {st} {agg}, i64 {ok_i64}, 1"));
                    (res, Type::Tuple(ts))
                } else {
                    let bits = self.t();
                    self.line(&format!("{bits} = call i64 @sn_chan_recv(ptr {b})"));
                    (self.from_bits(bits, t), *t.clone())
                }
            }
            (Type::Chan(_), "close") => {
                self.line(&format!("call void @sn_chan_close(ptr {b})"));
                ("0".into(), Type::Void)
            }
            (Type::Error, "message") => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_error_msg(ptr {b})"));
                (r, Type::Str)
            }
            (Type::Json, "encode") | (Type::Json, "as_str") => {
                let r = self.t();
                let fnm = if name == "as_str" {
                    "sn_json_as_str"
                } else {
                    "sn_json_encode"
                };
                self.line(&format!("{r} = call ptr @{fnm}(ptr {b})"));
                (r, Type::Str)
            }
            (Type::Json, "as_int") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_as_int(ptr {b})"));
                (r, Type::Int)
            }
            (Type::Json, "as_float") => {
                let r = self.t();
                self.line(&format!("{r} = call double @sn_json_as_float(ptr {b})"));
                (r, Type::Float)
            }
            (Type::Json, "as_bool") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_as_bool(ptr {b})"));
                (r, Type::Bool)
            }
            (Type::Json, "is_null") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_is_null(ptr {b})"));
                (r, Type::Bool)
            }
            (Type::Json, "is_object") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_is_object(ptr {b})"));
                (r, Type::Bool)
            }
            (Type::Json, "is_list") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_is_list(ptr {b})"));
                (r, Type::Bool)
            }
            (Type::Json, "is_int") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_is_int(ptr {b})"));
                (r, Type::Bool)
            }
            (Type::Json, "is_float") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_is_float(ptr {b})"));
                (r, Type::Bool)
            }
            (Type::Json, "length") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_json_len(ptr {b})"));
                (r, Type::Int)
            }
            (Type::Json, "get") => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_json_get(ptr {b}, ptr {})",
                    vs[0].0
                ));
                (r, Type::Json)
            }
            (Type::Json, "at") => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @sn_json_at(ptr {b}, i64 {})",
                    vs[0].0
                ));
                (r, Type::Json)
            }
            (Type::Json, "keys") => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_json_keys(ptr {b})"));
                (r, Type::List(Box::new(Type::Str)))
            }
            (Type::Pool(elem), "insert") => {
                let (v, vt) = vs[0].clone();
                let r = self.t();
                if let Type::Record(rn) = &vt {
                    let sz = self.db.records.get(rn).map(|rec| rec.size).unwrap_or(8);
                    self.line(&format!("{r} = call i64 @sn_pool_insert_rec(ptr {b}, ptr {v}, i64 {sz})"));
                } else {
                    let vb = self.as_bits(v, elem);
                    self.line(&format!("{r} = call i64 @sn_pool_insert_i64(ptr {b}, i64 {vb})"));
                }
                (r, Type::Handle(elem.clone()))
            }
            (Type::Pool(elem), "get") => {
                let h = vs[0].0.clone();
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_pool_get_i64(ptr {b}, i64 {h})"));
                let val = self.from_bits(r, elem);
                (val, (**elem).clone())
            }
            (Type::Pool(elem), "get_ref") => {
                let h = vs[0].0.clone();
                let r = self.t();
                self.line(&format!("{r} = call ptr @sn_pool_get_ptr(ptr {b}, i64 {h})"));
                (r, Type::Ref(elem.clone()))
            }
            (Type::Pool(elem), "set") => {
                let h = vs[0].0.clone();
                let (v, _) = vs[1].clone();
                let vb = self.as_bits(v, elem);
                self.line(&format!("call void @sn_pool_set_i64(ptr {b}, i64 {h}, i64 {vb})"));
                ("0".into(), Type::Void)
            }
            (Type::Pool(_), "remove") => {
                let h = vs[0].0.clone();
                self.line(&format!("call void @sn_pool_remove(ptr {b}, i64 {h})"));
                ("0".into(), Type::Void)
            }
            (Type::Pool(_), "is_valid") => {
                let h = vs[0].0.clone();
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_pool_is_valid(ptr {b}, i64 {h})"));
                (r, Type::Bool)
            }
            (Type::Pool(_), "length") | (Type::Pool(_), "len") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_pool_len(ptr {b})"));
                (r, Type::Int)
            }
            (Type::Blueprint(bp), m) => {
                let sig = self.lookup_blueprint_method(bp, m);
                let Some(sig) = sig else {
                    return ("0".into(), Type::Void);
                };
                if sig.is_static {
                    return self.direct_method_call(&b, &sig, &vs, true);
                }

                // Method Devirtualization:
                // Detect when receiver's concrete type is known at compile time:
                // 1. From local variable type/instantiation (`new Name(...)`), or
                // 2. Blueprint has no overriding subclasses for method `m`.
                let known_concrete_bp = match &base.kind {
                    ExprKind::Ident(id) => self.concrete_types.get(id).cloned(),
                    ExprKind::Self_ => self.current_bp.clone(),
                    _ => None,
                };

                let devirtualize = if known_concrete_bp.is_some() {
                    true
                } else {
                    !has_overriding_subclasses(self.db, bp, m)
                };

                if devirtualize {
                    let target_bp = known_concrete_bp.as_deref().unwrap_or(bp);
                    if let Some(target_sig) = self.lookup_blueprint_method(target_bp, m) {
                        let is_abstract = target_sig
                            .blueprint
                            .as_ref()
                            .and_then(|owner| self.db.blueprints.get(owner))
                            .map(|info| info.abstract_methods.iter().any(|am| am == m))
                            .unwrap_or(false);
                        if !is_abstract {
                            return self.direct_method_call(&b, &target_sig, &vs, false);
                        }
                    }
                }

                self.vcall(&b, m, &sig, &vs)
            }
            (Type::Record(rn), m) | (Type::Enum(rn), m) => {
                let key = format!("{rn}::{m}");
                if let Some(sig) = self.db.funcs.get(&key).cloned() {
                    let self_is_non_ptr = matches!(&bt, Type::Enum(en) if !self.db.is_algebraic_enum(en));
                    let self_ll = if self_is_non_ptr { llty(&bt) } else { "ptr".to_string() };
                    let mut argv = vec![format!("{self_ll} {b}")];
                    let extra_params = if sig.params.first().is_some_and(|p| p.0 == "self") {
                        &sig.params[1..]
                    } else {
                        &sig.params[..]
                    };
                    for (i, p) in extra_params.iter().enumerate() {
                        if i < vs.len() {
                            let (v2, _) = self.coerce(vs[i].0.clone(), &vs[i].1, &p.1);
                            let pll = match &p.1 {
                                Type::Enum(en) if self.db.is_algebraic_enum(en) => "ptr".to_string(),
                                _ => llty(&p.1),
                            };
                            argv.push(format!("{pll} {v2}"));
                        }
                    }
                    let rty = llty_ret(&sig.ret);
                    if rty == "void" {
                        self.line(&format!("call void @{}({})", sig.llvm, argv.join(", ")));
                        return ("0".into(), Type::Void);
                    }
                    let r = self.t();
                    self.line(&format!("{r} = call {rty} @{}({})", sig.llvm, argv.join(", ")));
                    return (r, sig.ret.clone());
                }
                ("0".into(), Type::Void)
            }
            (Type::Contract(c), m) => {
                let sig = self.lookup_contract_method(c, m);
                let Some(sig) = sig else {
                    return ("0".into(), Type::Void);
                };
                if let ExprKind::Ident(id) = &base.kind {
                    if let Some(concrete_bp) = self.concrete_types.get(id).cloned() {
                        if let Some(target_sig) = self.lookup_blueprint_method(&concrete_bp, m) {
                            let is_abstract = target_sig
                                .blueprint
                                .as_ref()
                                .and_then(|owner| self.db.blueprints.get(owner))
                                .map(|info| info.abstract_methods.iter().any(|am| am == m))
                                .unwrap_or(false);
                            if !is_abstract {
                                return self.direct_method_call(&b, &target_sig, &vs, false);
                            }
                        }
                    }
                }
                self.vcall(&b, m, &sig, &vs)
            }
            (Type::Str, m) if self.db.funcs.contains_key(&format!("str::{m}")) => {
                let sig = self.db.funcs.get(&format!("str::{m}")).cloned().unwrap();
                let mut argv = vec![format!("ptr {b}")];
                for (i, p) in sig.params.iter().enumerate() {
                    if i < vs.len() {
                        argv.push(format!("{} {}", llty(&p.1), vs[i].0));
                    }
                }
                if sig.ret == Type::Void {
                    self.line(&format!("call void @{}({})", sig.llvm, argv.join(", ")));
                    ("0".into(), Type::Void)
                } else {
                    let r = self.t();
                    self.line(&format!(
                        "{r} = call {} @{}({})",
                        llty_ret(&sig.ret),
                        sig.llvm,
                        argv.join(", ")
                    ));
                    (r, sig.ret.clone())
                }
            }
            (Type::Any, m) => {
                let r = self.t();
                match m {
                    "as_int" => {
                        self.line(&format!("{r} = call i64 @sn_any_as_int(ptr {b})"));
                        (r, Type::Int)
                    }
                    "as_str" => {
                        self.line(&format!("{r} = call ptr @sn_any_as_str(ptr {b})"));
                        (r, Type::Str)
                    }
                    "as_bool" => {
                        self.line(&format!("{r} = call i64 @sn_any_as_bool(ptr {b})"));
                        (r, Type::Bool)
                    }
                    "type_name" => {
                        self.line(&format!("{r} = call ptr @sn_any_type_name(ptr {b})"));
                        (r, Type::Str)
                    }
                    _ => ("0".into(), Type::Void),
                }
            }
            _ => ("0".into(), Type::Void),
        }
    }

    pub(super) fn member(&mut self, base: &Expr, name: &str) -> (String, Type) {
        if let ExprKind::OptionalChain(inner) = &base.kind {
            let (b, bt) = self.expr(inner);
            let bp_ty = match &bt {
                Type::Optional(inner) => inner.as_ref().clone(),
                other => other.clone(),
            };
            let yes = self.l("omy");
            let no = self.l("omn");
            let join = self.l("omj");
            let c = self.t();
            self.line(&format!("{c} = icmp ne ptr {b}, null"));
            self.line(&format!("br i1 {c}, label %{yes}, label %{no}"));
            self.raw(&format!("{yes}:"));
            let dummy = Expr {
                kind: ExprKind::Ident("__optbase".into()),
                span: inner.span,
            };
            let an = format!("%v_optbase_{}", self.l("ob"));
            self.emit_alloca(&format!("{an} = alloca ptr"));
            self.line(&format!("store ptr {b}, ptr {an}"));
            self.locals.insert("__optbase".into(), (an, bp_ty));
            let (sv, st) = self.member(&dummy, name);
            self.locals.remove("__optbase");
            let some_v = if st.is_ptr() || matches!(st, Type::Optional(_) | Type::Json) {
                sv.clone()
            } else if matches!(st, Type::Void) {
                sv.clone()
            } else if matches!(st, Type::Float) {
                let boxed = self.t();
                self.line(&format!("{boxed} = call ptr @sn_box_f64(double {sv})"));
                boxed
            } else {
                let boxed = self.t();
                self.line(&format!("{boxed} = call ptr @sn_box_i64(i64 {sv})"));
                boxed
            };
            let yes_end = self.cur_block.clone();
            self.line(&format!("br label %{join}"));
            self.raw(&format!("{no}:"));
            self.line(&format!("br label %{join}"));
            self.raw(&format!("{join}:"));
            if matches!(st, Type::Void) {
                return ("0".into(), Type::Void);
            }
            let res_ty = if matches!(st, Type::Optional(_)) {
                st
            } else {
                Type::Optional(Box::new(st))
            };
            let phi = self.t();
            self.line(&format!("{phi} = phi ptr [ {some_v}, %{yes_end} ], [ null, %{no} ]"));
            return (phi, res_ty);
        }
        if let ExprKind::Ident(en) = &base.kind {
            if self.db.is_algebraic_enum(en) {
                if let Some(vars) = self.db.enums.get(en).cloned() {
                    if let Some(idx) = vars.iter().position(|v| v == name) {
                        let obj = self.t();
                        self.line(&format!("{obj} = call ptr @sn_obj_new(i64 24, i64 0, ptr inttoptr (i64 {idx} to ptr))"));
                        return (obj, Type::Enum(en.clone()));
                    }
                }
            } else if let Some(vars) = self.db.enums.get(en).cloned() {
                if let Some(idx) = vars.iter().position(|v| v == name) {
                    return (format!("{}", idx as i64), Type::Enum(en.clone()));
                }
            }
        }
        let (b, bt) = self.expr(base);
        match (&bt, name) {
            (Type::Str, "length") | (Type::List(_), "length") => {
                self.method(base, "length", &[], base.span)
            }
            (Type::Chan(_), "open") => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_chan_open(ptr {b})"));
                (r, Type::Bool)
            }
            (Type::Error, "message") => self.method(base, "message", &[], base.span),
            (Type::Record(rn), field) => {
                if let Some(info) = self.db.records.get(rn) {
                    if let Some(f) = info.fields.iter().find(|f| f.name == *field) {
                        let fp = self.t();
                        self.line(&format!(
                            "{fp} = getelementptr i8, ptr {b}, i64 {}",
                            f.offset
                        ));
                        if matches!(f.ty, Type::Record(_)) {
                            return (fp, f.ty.clone());
                        }
                        let (ft, signed) = ll_field_ty(&f.ty);
                        if ft == "i64" {
                            let v = self.t();
                            self.line(&format!("{v} = load i64, ptr {fp}"));
                            return (v, f.ty.clone());
                        } else if ft == "double" {
                            let v = self.t();
                            self.line(&format!("{v} = load double, ptr {fp}"));
                            return (v, f.ty.clone());
                        } else if ft == "ptr" {
                            let v = self.t();
                            self.line(&format!("{v} = load ptr, ptr {fp}"));
                            return (v, f.ty.clone());
                        } else {
                            let raw = self.t();
                            self.line(&format!("{raw} = load {ft}, ptr {fp}"));
                            let v = self.t();
                            if signed {
                                self.line(&format!("{v} = sext {ft} {raw} to i64"));
                            } else {
                                self.line(&format!("{v} = zext {ft} {raw} to i64"));
                            }
                            return (v, f.ty.clone());
                        }
                    }
                }
                (b, bt)
            }
            (Type::Blueprint(bp), field) => {
                if let Some(info) = self.db.blueprints.get(bp) {
                    if let Some(f) = info.fields.iter().find(|f| f.name == *field) {
                        let fp = self.t();
                        self.line(&format!(
                            "{fp} = getelementptr i8, ptr {b}, i64 {}",
                            f.offset
                        ));
                        let v = self.t();
                        self.line(&format!("{v} = load {}, ptr {fp}", llty(&f.ty)));
                        return (v, f.ty.clone());
                    }
                }
                (b, bt)
            }
            (Type::Optional(inner), field) => {
                // A plain '.' on an optional is an unchecked access: the checker
                // types it as the inner field's type (check.rs::check_member
                // strips the optional before resolving the member), so lowering
                // must yield that same value type. Access the inner type
                // directly - no null check, no boxing, no Optional phi. Use '?.'
                // (ExprKind::OptionalChain) for the null-safe boxed form.
                let inner_ty = inner.as_ref().clone();
                let dummy = Expr {
                    kind: ExprKind::Ident("__optbase".into()),
                    span: base.span,
                };
                let an = format!("%v_optbase_{}", self.l("ob"));
                self.emit_alloca(&format!("{an} = alloca ptr"));
                self.line(&format!("store ptr {b}, ptr {an}"));
                self.locals.insert("__optbase".into(), (an, inner_ty));
                let r = self.member(&dummy, field);
                self.locals.remove("__optbase");
                r
            }
            _ => (b, bt),
        }
    }

    pub(super) fn print_val(&mut self, v: String, t: &Type, nl: bool) {
        let pi = if nl { "sn_print_i64" } else { "sn_printn_i64" };
        let pb = if nl { "sn_print_bool" } else { "sn_printn_bool" };
        let ps = if nl { "sn_print_str" } else { "sn_printn_str" };
        let pn = if nl { "sn_print_none" } else { "sn_printn_none" };
        match t {
            Type::Float => {
                let pf = if nl { "sn_print_f64" } else { "sn_printn_f64" };
                self.line(&format!("call void @{pf}(double {v})"));
            }
            Type::Dec(sc) => {
                let st = self.t();
                self.line(&format!("{st} = call ptr @sn_str_from_dec(i64 {v}, i64 {sc})"));
                self.line(&format!("call void @{ps}(ptr {st})"));
            }
            Type::Enum(_) => {
                let st = self.to_str(v, t);
                self.line(&format!("call void @{ps}(ptr {st})"));
            }
            Type::Int | Type::Byte | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32 | Type::U64 => {
                self.line(&format!("call void @{pi}(i64 {v})"));
            }
            Type::Bool => self.line(&format!("call void @{pb}(i64 {v})")),
            Type::Str => self.line(&format!("call void @{ps}(ptr {v})")),
            Type::None | Type::Optional(_) => {
                let c = self.t();
                self.line(&format!("{c} = icmp eq ptr {v}, null"));
                let y = self.l("pn");
                let n = self.l("ps");
                let j = self.l("pj");
                self.line(&format!("br i1 {c}, label %{y}, label %{n}"));
                self.raw(&format!("{y}:"));
                self.line(&format!("call void @{pn}()"));
                self.line(&format!("br label %{j}"));
                self.raw(&format!("{n}:"));
                if matches!(t, Type::Optional(inner) if !inner.is_ptr() && !matches!(**inner, Type::Optional(_) | Type::Json))
                {
                    if let Type::Optional(inner) = t {
                        if inner.as_ref() == &Type::Float {
                            let u = self.t();
                            self.line(&format!("{u} = call double @sn_unbox_f64(ptr {v})"));
                            let pf = if nl { "sn_print_f64" } else { "sn_printn_f64" };
                            self.line(&format!("call void @{pf}(double {u})"));
                        } else {
                            let u = self.t();
                            self.line(&format!("{u} = call i64 @sn_unbox_i64(ptr {v})"));
                            match inner.as_ref() {
                                Type::Dec(sc) => {
                                    let st = self.t();
                                    self.line(&format!("{st} = call ptr @sn_str_from_dec(i64 {u}, i64 {sc})"));
                                    self.line(&format!("call void @{ps}(ptr {st})"));
                                }
                                Type::Enum(_) => {
                                    let st = self.to_str(u, inner.as_ref());
                                    self.line(&format!("call void @{ps}(ptr {st})"));
                                }
                                Type::Bool => {
                                    self.line(&format!("call void @{pb}(i64 {u})"));
                                }
                                _ => {
                                    self.line(&format!("call void @{pi}(i64 {u})"));
                                }
                            }
                        }
                    }
                } else {
                    self.line(&format!("call void @{ps}(ptr {v})"));
                }
                self.line(&format!("br label %{j}"));
                self.raw(&format!("{j}:"));
            }
            Type::Tuple(ts) => {
                for i in 0..ts.len() {
                    let el = self.t();
                    self.line(&format!("{el} = extractvalue {} {v}, {i}", tuple_ll(ts)));
                    self.print_val(el, &ts[i], nl);
                }
            }
            Type::Error => {
                let m = self.t();
                self.line(&format!("{m} = call ptr @sn_error_msg(ptr {v})"));
                self.line(&format!("call void @{ps}(ptr {m})"));
            }
            Type::Json => {
                let m = self.t();
                self.line(&format!("{m} = call ptr @sn_json_encode(ptr {v})"));
                self.line(&format!("call void @{ps}(ptr {m})"));
            }
            _ => self.line(&format!("call void @{pi}(i64 0)")),
        }
    }

    pub(super) fn to_str(&mut self, v: String, t: &Type) -> String {
        let r = self.t();
        match t {
            Type::Str => return v,
            Type::Float => self.line(&format!("{r} = call ptr @sn_str_from_f64(double {v})")),
            Type::Enum(en) => {
                let tag_val = if self.db.is_algebraic_enum(en) {
                    let tag_ptr = self.t();
                    let tv = self.t();
                    self.line(&format!("{tag_ptr} = getelementptr inbounds i8, ptr {v}, i64 16"));
                    self.line(&format!("{tv} = load i64, ptr {tag_ptr}"));
                    tv
                } else {
                    v.clone()
                };
                if let Some(variants) = self.db.enums.get(en).cloned() {
                    let sw_end = self.l("enum_str_end");
                    let def_lbl = self.l("enum_str_def");
                    let mut labels = Vec::new();
                    for (idx, _name) in variants.iter().enumerate() {
                        labels.push((idx, self.l("enum_v")));
                    }
                    let cases: Vec<String> = labels
                        .iter()
                        .map(|(idx, l)| format!("i64 {idx}, label %{l}"))
                        .collect();
                    self.line(&format!("switch i64 {tag_val}, label %{def_lbl} [ {} ]", cases.join(" ")));
                    let phi_res = self.t();
                    let mut incoming = Vec::new();
                    for (idx, lbl) in &labels {
                        self.raw(&format!("{lbl}:"));
                        let name = &variants[*idx];
                        let (id, _) = self.intern(name);
                        let s_ptr = self.t();
                        self.line(&format!("{s_ptr} = call ptr @sn_str_new(ptr {id}, i64 {})", name.len()));
                        incoming.push(format!("[ {s_ptr}, %{lbl} ]"));
                        self.line(&format!("br label %{sw_end}"));
                    }
                    self.raw(&format!("{def_lbl}:"));
                    let unk_ptr = self.t();
                    self.line(&format!("{unk_ptr} = call ptr @sn_str_from_i64(i64 {tag_val})"));
                    incoming.push(format!("[ {unk_ptr}, %{def_lbl} ]"));
                    self.line(&format!("br label %{sw_end}"));
                    self.raw(&format!("{sw_end}:"));
                    self.line(&format!("{phi_res} = phi ptr {}", incoming.join(", ")));
                    return phi_res;
                } else {
                    self.line(&format!("{r} = call ptr @sn_str_from_i64(i64 {tag_val})"));
                }
            }
            Type::Int | Type::Byte | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32 | Type::U64 => self.line(&format!("{r} = call ptr @sn_str_from_i64(i64 {v})")),
            Type::Bool => self.line(&format!("{r} = call ptr @sn_str_from_bool(i64 {v})")),
            Type::Dec(s) => self.line(&format!("{r} = call ptr @sn_str_from_dec(i64 {v}, i64 {s})")),
            _ => self.line(&format!("{r} = call ptr @sn_str_from_cstr(ptr null)")),
        }
        r
    }
}
