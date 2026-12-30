use super::*;

pub(super) fn hierarchy(bps: &HashMap<String, BlueprintInfo>, name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    let mut cur = name.to_string();
    while let Some(p) = bps.get(&cur).and_then(|b| b.parent.clone()) {
        out.push(p.clone());
        cur = p;
    }
    out
}

pub(super) fn extension_key(ty: &TypeAst) -> String {
    match ty {
        TypeAst::Str => "str".into(),
        TypeAst::Int => "int".into(),
        TypeAst::Bool => "bool".into(),
        TypeAst::List(_) => "list".into(),
        TypeAst::Named(n) => n.clone(),
        _ => "unknown".into(),
    }
}

pub fn mono_name(base: &str, args: &[TypeAst]) -> String {
    if args.is_empty() {
        return base.to_string();
    }
    let parts: Vec<String> = args.iter().map(type_ast_label).collect();
    format!("{}_{}", base, parts.join("_"))
}

pub fn type_ast_label(t: &TypeAst) -> String {
    match t {
        TypeAst::Int => "int".into(),
        TypeAst::I8 => "i8".into(),
        TypeAst::I16 => "i16".into(),
        TypeAst::I32 => "i32".into(),
        TypeAst::U8 => "u8".into(),
        TypeAst::U16 => "u16".into(),
        TypeAst::U32 => "u32".into(),
        TypeAst::U64 => "u64".into(),
        TypeAst::Float => "float".into(),
        TypeAst::Str => "str".into(),
        TypeAst::Bool => "bool".into(),
        TypeAst::Byte => "byte".into(),
        TypeAst::Named(n) => n.clone(),
        TypeAst::List(i) => format!("list_{}", type_ast_label(i)),
        TypeAst::Generic(n, args) => {
            let parts: Vec<String> = args.iter().map(type_ast_label).collect();
            format!("{}_{}", n, parts.join("_"))
        }
        _ => "T".into(),
    }
}

pub fn substitute_type(t: &TypeAst, params: &[String], args: &[TypeAst]) -> TypeAst {
    if let TypeAst::Named(n) = t {
        if let Some(i) = params.iter().position(|p| p == n) {
            return args.get(i).cloned().unwrap_or(TypeAst::Int);
        }
    }
    match t {
        TypeAst::List(i) => TypeAst::List(Box::new(substitute_type(i, params, args))),
        TypeAst::Optional(i) => TypeAst::Optional(Box::new(substitute_type(i, params, args))),
        TypeAst::Ref(i) => TypeAst::Ref(Box::new(substitute_type(i, params, args))),
    TypeAst::Own(i) => TypeAst::Own(Box::new(substitute_type(i, params, args))),
        TypeAst::Mut(i) => TypeAst::Mut(Box::new(substitute_type(i, params, args))),
        TypeAst::Pool(i) => TypeAst::Pool(Box::new(substitute_type(i, params, args))),
        TypeAst::Handle(i) => TypeAst::Handle(Box::new(substitute_type(i, params, args))),
        TypeAst::Chan(i) => TypeAst::Chan(Box::new(substitute_type(i, params, args))),
        TypeAst::Map(k, v) => TypeAst::Map(
            Box::new(substitute_type(k, params, args)),
            Box::new(substitute_type(v, params, args)),
        ),
        TypeAst::Tuple(parts) => TypeAst::Tuple(
            parts.iter().map(|p| substitute_type(p, params, args)).collect(),
        ),
        TypeAst::Generic(name, g_args) => TypeAst::Generic(
            name.clone(),
            g_args.iter().map(|a| substitute_type(a, params, args)).collect(),
        ),
        _ => t.clone(),
    }
}

pub fn infer_type_param(
    param_ast: &TypeAst,
    arg_type: &Type,
    type_param_names: &[String],
    inferred: &mut HashMap<String, TypeAst>,
) {
    match (param_ast, arg_type) {
        (TypeAst::Named(name), ty) if type_param_names.contains(name) => {
            inferred.entry(name.clone()).or_insert_with(|| ty.to_type_ast());
        }
        (TypeAst::List(p_inner), Type::List(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Map(pk, pv), Type::Map(ak, av)) => {
            infer_type_param(pk, ak, type_param_names, inferred);
            infer_type_param(pv, av, type_param_names, inferred);
        }
        (TypeAst::Optional(p_inner), Type::Optional(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Ref(p_inner), Type::Ref(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Own(p_inner), Type::Own(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Mut(p_inner), Type::Mut(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Pool(p_inner), Type::Pool(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Handle(p_inner), Type::Handle(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Chan(p_inner), Type::Chan(a_inner)) => {
            infer_type_param(p_inner, a_inner, type_param_names, inferred);
        }
        (TypeAst::Tuple(p_parts), Type::Tuple(a_parts)) => {
            for (p, a) in p_parts.iter().zip(a_parts.iter()) {
                infer_type_param(p, a, type_param_names, inferred);
            }
        }
        _ => {}
    }
}

pub fn substitute_stmts(stmts: &mut [Stmt], params: &[String], args: &[TypeAst]) {
    for s in stmts {
        substitute_stmt(s, params, args);
    }
}

pub fn substitute_stmt(s: &mut Stmt, params: &[String], args: &[TypeAst]) {
    match s {
        Stmt::Expr(e) => substitute_expr(e, params, args),
        Stmt::Decl { ty, value, .. } => {
            if let Some(t) = ty {
                *t = substitute_type(t, params, args);
            }
            if let Some(v) = value {
                substitute_expr(v, params, args);
            }
        }
        Stmt::Assign { target, value, .. } => {
            substitute_expr(target, params, args);
            substitute_expr(value, params, args);
        }
        Stmt::If { cond, then_body, else_ifs, else_body, .. } => {
            substitute_expr(cond, params, args);
            substitute_stmts(then_body, params, args);
            for (c, b) in else_ifs {
                substitute_expr(c, params, args);
                substitute_stmts(b, params, args);
            }
            if let Some(eb) = else_body {
                substitute_stmts(eb, params, args);
            }
        }
        Stmt::While { cond, body, .. } => {
            substitute_expr(cond, params, args);
            substitute_stmts(body, params, args);
        }
        Stmt::ForCount { init, cond, step, body, .. } => {
            substitute_stmt(init, params, args);
            substitute_expr(cond, params, args);
            substitute_stmt(step, params, args);
            substitute_stmts(body, params, args);
        }
        Stmt::ForIn { iter, body, .. } => {
            substitute_expr(iter, params, args);
            substitute_stmts(body, params, args);
        }
        Stmt::Match { expr, arms, default, .. } => {
            substitute_expr(expr, params, args);
            for (p, b) in arms {
                substitute_expr(p, params, args);
                substitute_stmts(b, params, args);
            }
            if let Some(d) = default {
                substitute_stmts(d, params, args);
            }
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                substitute_expr(v, params, args);
            }
        }
        Stmt::SpawnBlock { body, .. }
        | Stmt::GoroutineBlock { body, .. }
        | Stmt::LockBlock { body, .. }
        | Stmt::Defer { body, .. }
        | Stmt::ErrDefer { body, .. }
        | Stmt::Region { body, .. }
        | Stmt::NurseryBlock { body, .. }
        | Stmt::Frozen { body, .. } => {
            substitute_stmts(body, params, args);
        }
        // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
        // substitute walk recurses into the Unfrozen window body.
        Stmt::Unfrozen { body, .. } => {
            substitute_stmts(body, params, args);
        }
        Stmt::Guard { cond, else_body, .. } => {
            substitute_expr(cond, params, args);
            substitute_stmts(else_body, params, args);
        }
        Stmt::SpawnExpr { expr, .. } => {
            substitute_expr(expr, params, args);
        }
        Stmt::New { ty, type_args, args: new_args, .. } => {
            if let Some(i) = params.iter().position(|p| p == ty) {
                if let Some(replacement) = args.get(i) {
                    *ty = type_ast_label(replacement);
                }
            }
            for a in type_args {
                *a = substitute_type(a, params, args);
            }
            for a in new_args {
                match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => substitute_expr(e, params, args),
                }
            }
        }
        Stmt::NestedFn(f) => {
            for p in &mut f.params {
                p.ty = substitute_type(&p.ty, params, args);
            }
            if let Some(r) = &mut f.ret {
                *r = substitute_type(r, params, args);
            }
            substitute_stmts(&mut f.body, params, args);
        }
        _ => {}
    }
}

pub fn substitute_expr(e: &mut Expr, params: &[String], args: &[TypeAst]) {
    match &mut e.kind {
        ExprKind::Binary { lhs, rhs, .. } => {
            substitute_expr(lhs, params, args);
            substitute_expr(rhs, params, args);
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Await(expr)
        | ExprKind::Try(expr)
        | ExprKind::OptionalChain(expr)
        | ExprKind::ForceUnwrap(expr) => {
            substitute_expr(expr, params, args);
        }
        ExprKind::Call { callee, type_args, args: call_args } => {
            substitute_expr(callee, params, args);
            for a in type_args {
                *a = substitute_type(a, params, args);
            }
            for a in call_args {
                match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => substitute_expr(e, params, args),
                }
            }
        }
        ExprKind::Index { base, index } => {
            substitute_expr(base, params, args);
            substitute_expr(index, params, args);
        }
        ExprKind::Member { base, .. } => {
            substitute_expr(base, params, args);
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for item in items {
                substitute_expr(item, params, args);
            }
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                substitute_expr(k, params, args);
                substitute_expr(v, params, args);
            }
        }
        ExprKind::Cast { expr, ty } => {
            substitute_expr(expr, params, args);
            *ty = substitute_type(ty, params, args);
        }
        ExprKind::SuperCall { args: sc_args, .. } => {
            for a in sc_args {
                match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => substitute_expr(e, params, args),
                }
            }
        }
        ExprKind::Interpolate { parts } => {
            for p in parts {
                if let InterpPart::Expr(ex) = p {
                    substitute_expr(ex, params, args);
                }
            }
        }
        ExprKind::Lambda { params: l_params, ret, body } => {
            for p in l_params {
                p.ty = substitute_type(&p.ty, params, args);
            }
            if let Some(r) = ret {
                *r = substitute_type(r, params, args);
            }
            substitute_stmts(body, params, args);
        }
        _ => {}
    }
}

pub(super) fn check_type_arg_bounds_fn(
    db: &CheckDb,
    template: &FnItem,
    args: &[TypeAst],
    span: Span,
    diag: &mut Diagnostics,
) {
    for (i, tp) in template.type_params.iter().enumerate() {
        let Some(bound) = &tp.bound else { continue };
        let Some(arg) = args.get(i) else { continue };
        let aty = resolve_type_ast(arg, db);
        if matches!(aty, Type::Any) {
            continue;
        }
        if !satisfies_bound(db, &aty, bound) {
            diag.error(
                span,
                format!(
                    "type argument '{}' does not satisfy bound '{bound}' on '{}'",
                    type_ast_label(arg),
                    tp.name
                ),
            );
        }
    }
}

pub(super) fn instantiate_blueprint(db: &mut CheckDb, template: &BlueprintItem, args: &[TypeAst], diag: &mut Diagnostics) {
    let mono = mono_name(&template.name, args);
    if db.blueprints.contains_key(&mono) && db.blueprints[&mono].size > 0 {
        return;
    }
    let mut inst = template.clone();
    inst.name = mono.clone();
    inst.type_params.clear();
    for f in &mut inst.fields {
        f.ty = substitute_type(&f.ty, &template_param_names(&template.type_params), args);
    }
    for m in &mut inst.methods {
        for p in &mut m.params {
            p.ty = substitute_type(&p.ty, &template_param_names(&template.type_params), args);
        }
        if let Some(r) = &mut m.ret {
            *r = substitute_type(r, &template_param_names(&template.type_params), args);
        }
        // A8 (PRODUCTION_READY_UPGRADE.md, fixes GAPS 3.11): substitute
        // METHOD BODIES too — the exact strategy generic *functions*
        // already use (instantiate_fn's substitute_stmts). Without this,
        // a generic blueprint's own T resolved to its default (int)
        // inside method bodies at declaration-check time, so a method
        // declaring `-> list<T>` mismatched and Set<T> could not exist.
        substitute_stmts(&mut m.body, &template_param_names(&template.type_params), args);
    }
    db.blueprints.insert(
        mono.clone(),
        BlueprintInfo {
            name: mono.clone(),
            type_params: vec![],
            parent: inst.parent.clone(),
            contracts: inst.contracts.clone(),
            fields: vec![],
            methods: inst.methods.iter().filter(|m| !m.is_static).map(|m| m.name.clone()).collect(),
            abstract_methods: vec![],
            concrete_methods: inst
                .methods
                .iter()
                .filter(|m| !m.is_static && !m.is_abstract)
                .map(|m| m.name.clone())
                .collect(),
            closed_methods: inst
                .methods
                .iter()
                .filter(|m| !m.is_static && m.access == Access::Closed)
                .map(|m| m.name.clone())
                .collect(),
            mono_base: Some(template.name.clone()),
            mono_args: args.iter().map(|a| resolve_type_ast(a, db)).collect(),
            variance: template
                .type_params
                .iter()
                .map(|tp| tp.variance)
                .collect(),
            size: 0,
            type_id: (crate::types::fnv1a64(mono.as_bytes()) as i64) | 1,
            is_generic: false,
            is_resource: template.is_resource,
        },
    );
    db.instantiated.insert(mono.clone(), inst.clone());
    layout_blueprint_from_item(db, &inst, diag);
    for m in &inst.methods {
        let mut sig = fn_sig(m, Some(mono.clone()), db, &NameCtx::Mono(&mono));
        sig.is_method = true;
        sig.blueprint = Some(mono.clone());
        db.funcs.insert(format!("{}::{}", mono, m.name), sig);
    }
}

pub(super) fn layout_blueprint_from_item(db: &mut CheckDb, b: &BlueprintItem, diag: &mut Diagnostics) {
    let name = &b.name;
    let parent = b.parent.clone();
    let mut fields = Vec::new();
    let mut offset: i64 = 24;
    if let Some(p) = parent.clone() {
        if let Some(pb) = db.blueprints.get(&p) {
            fields.extend(pb.fields.clone());
            offset = pb.size;
        }
    }
    for f in &b.fields {
        if fields.iter().any(|x: &FieldInfo| x.name == f.name) {
            diag.error(b.span, format!("duplicate field '{}'", f.name));
        }
        let ty = resolve_type_ast(&f.ty, db);
        validate_map_keys(&ty, b.span, diag);
        fields.push(FieldInfo {
            name: f.name.clone(),
            ty,
            access: f.access,
            offset,
            init: f.init.clone(),
        });
        offset += 8;
    }
    if let Some(info) = db.blueprints.get_mut(name) {
        info.fields = fields;
        info.size = offset;
    }
}

pub(super) fn walk_item_for_mono(item: &Item, db: &mut CheckDb, _programs: &[Program], diag: &mut Diagnostics) {
    match item {
        Item::Fn(f) => walk_stmts_for_mono(&f.body, db, diag),
        Item::Blueprint(b) => {
            for m in &b.methods {
                walk_stmts_for_mono(&m.body, db, diag);
            }
        }
        Item::Stmt(s) => walk_stmt_for_mono(s, db, diag),
        _ => {}
    }
}

pub(super) fn walk_stmts_for_mono(stmts: &[Stmt], db: &mut CheckDb, diag: &mut Diagnostics) {
    for s in stmts {
        walk_stmt_for_mono(s, db, diag);
    }
}

pub(super) fn walk_stmt_for_mono(s: &Stmt, db: &mut CheckDb, diag: &mut Diagnostics) {
    match s {
        Stmt::New { ty, type_args, span, .. } if !type_args.is_empty() => {
            if let Some(template) = db.blueprint_templates.get(ty).cloned() {
                if type_args.len() != template.type_params.len() {
                    diag.error(
                        *span,
                        format!(
                            "blueprint '{ty}' expects {} type arguments, got {}",
                            template.type_params.len(),
                            type_args.len()
                        ),
                    );
                } else {
                    check_type_arg_bounds(db, &template, type_args, *span, diag);
                    instantiate_blueprint(db, &template, type_args, diag);
                }
            }
        }
        Stmt::Decl { ty: Some(t), span, .. } => {
            // `Producer<Animal> x = ...` must monomorphize `Producer_Animal`.
            if let TypeAst::Generic(name, args) = t {
                if let Some(template) = db.blueprint_templates.get(name).cloned() {
                    if args.len() != template.type_params.len() {
                        diag.error(
                            *span,
                            format!(
                                "blueprint '{name}' expects {} type arguments, got {}",
                                template.type_params.len(),
                                args.len()
                            ),
                        );
                    } else {
                        check_type_arg_bounds(db, &template, args, *span, diag);
                        instantiate_blueprint(db, &template, args, diag);
                    }
                }
            }
        }
        Stmt::If { then_body, else_ifs, else_body, .. } => {
            walk_stmts_for_mono(then_body, db, diag);
            for (_, b) in else_ifs {
                walk_stmts_for_mono(b, db, diag);
            }
            if let Some(b) = else_body {
                walk_stmts_for_mono(b, db, diag);
            }
        }
        Stmt::While { body, .. }
        | Stmt::ForIn { body, .. }
        | Stmt::Defer { body, .. }
        | Stmt::ErrDefer { body, .. }
        | Stmt::Region { body, .. }
        | Stmt::NurseryBlock { body, .. }
        | Stmt::Frozen { body, .. } => {
            walk_stmts_for_mono(body, db, diag);
        }
        // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
        // mono walk recurses into the Unfrozen window body.
        Stmt::Unfrozen { body, .. } => {
            walk_stmts_for_mono(body, db, diag);
        }
        Stmt::Guard { else_body, .. } => {
            walk_stmts_for_mono(else_body, db, diag);
        }
        Stmt::ForCount { init, step, body, .. } => {
            walk_stmt_for_mono(init, db, diag);
            walk_stmt_for_mono(step, db, diag);
            walk_stmts_for_mono(body, db, diag);
        }
        Stmt::Match { arms, default, .. } => {
            for (_, b) in arms {
                walk_stmts_for_mono(b, db, diag);
            }
            if let Some(b) = default {
                walk_stmts_for_mono(b, db, diag);
            }
        }
        Stmt::SpawnBlock { body, .. } | Stmt::GoroutineBlock { body, .. } | Stmt::LockBlock { body, .. } => {
            walk_stmts_for_mono(body, db, diag);
        }
        _ => {}
    }
}

/// S4 (ARCH v4 §1/F17): a span for module-level diagnostics — the
/// program's first item (a program-level duplicate has no single
/// offending expression to point at).
fn program_span(p: &Program) -> Span {
    match p.items.first() {
        Some(Item::Use(u)) => u.span,
        Some(Item::Fn(f)) => f.span,
        Some(Item::Blueprint(b)) => b.span,
        Some(Item::Record(r)) => r.span,
        Some(Item::Enum(e)) => e.span,
        Some(Item::Extension(e)) => e.span,
        Some(Item::Contract(c)) => c.span,
        Some(Item::Extern(x)) => x.span,
        _ => Span::dummy(),
    }
}

pub(super) fn collect(db: &mut CheckDb, programs: &[Program], diag: &mut Diagnostics) {
    for p in programs {
        if !p.module_path.is_empty() {
            // S4 (ARCH v4 §1/F17): two files reachable under the same
            // dotted path collide on every canonical symbol
            // (`sn_f_{modpath}__{fn}`, `@sn_init_mod_{modpath}`) — a hard
            // error with the clear diagnostic beats a link-time surprise.
            if db.module_files.iter().any(|(_, mp)| *mp == p.module_path) {
                diag.error(
                    program_span(p),
                    format!(
                        "duplicate module path '{}': two files resolve under the same use path; their symbols would collide",
                        p.module_path.join(".")
                    ),
                );
                continue;
            }
            db.module_files.push((p.file, p.module_path.clone()));
        }
    }
    for p in programs {
        for item in &p.items {
            if let Item::Contract(c) = item {
                let methods = c
                    .methods
                    .iter()
                    .map(|m| FuncSig {
                        name: m.name.clone(),
                        llvm: format!("sn_ct_{}_{}", c.name, m.name),
                        params: m
                            .params
                            .iter()
                            .map(|p| (p.name.clone(), ast_to_type(&p.ty), p.default.is_some()))
                            .collect(),
                        inout_params: m.params.iter().map(|p| p.is_inout).collect(),
                        ret: m.ret.as_ref().map(ast_to_type).unwrap_or(Type::Void),
                        is_method: true,
                        blueprint: None,
                        is_async: false,
                        is_static: false,
                        is_verified: false,
                        is_extern: false,
                        defaults: vec![],
                    })
                    .collect();
                for m in &c.methods {
                    if !db.vtable_methods.contains(&m.name) {
                        db.method_slots.insert(m.name.clone(), db.vtable_methods.len());
                        db.vtable_methods.push(m.name.clone());
                    }
                }
                db.contracts.insert(
                    c.name.clone(),
                    ContractInfo {
                        name: c.name.clone(),
                        methods,
                    },
                );
            }
        }
    }
    for p in programs {
        for item in &p.items {
            if let Item::Record(r) = item {
                db.records.insert(
                    r.name.clone(),
                    RecordInfo {
                        name: r.name.clone(),
                        fields: vec![],
                        size: 0,
                        packed: r.packed,
                    },
                );
            }
            // A3: extern-declared structs are records (the extern block
            // is the binding; the record machinery is the type).
            if let Item::Extern(x) = item {
                for r in &x.structs {
                    db.records.insert(
                        r.name.clone(),
                        RecordInfo {
                            name: r.name.clone(),
                            fields: vec![],
                            size: 0,
                            packed: true,
                        },
                    );
                }
                for c in &x.consts {
                    if db.extern_consts.contains_key(&c.name) || db.globals.contains_key(&c.name) {
                        diag.error(c.span, format!("duplicate extern const '{}'", c.name));
                    }
                    db.extern_consts.insert(c.name.clone(), c.value);
                }
            }
            if let Item::Enum(e) = item {
                if db.enums.contains_key(&e.name) {
                    diag.error(e.span, format!("duplicate enum '{}'", e.name));
                }
                let mut seen = std::collections::HashSet::new();
                let mut v_names = Vec::new();
                for v in &e.variants {
                    if !seen.insert(&v.name) {
                        diag.error(v.span, format!("duplicate variant '{}' in enum '{}'", v.name, e.name));
                    }
                    v_names.push(v.name.clone());
                }
                db.enums.insert(e.name.clone(), v_names);
            }
        }
    }
    for p in programs {
        for item in &p.items {
            if let Item::Blueprint(b) = item {
                if !b.type_params.is_empty() {
                    db.blueprint_templates.insert(b.name.clone(), b.clone());
                    for tp in &b.type_params {
                        if tp.variance == Variance::Covariant {
                            for m in &b.methods {
                                for p in &m.params {
                                    if type_ast_contains_param(&p.ty, &tp.name) {
                                        diag.error(
                                            m.span,
                                            format!(
                                                "covariant type parameter '{}' cannot appear in method parameter position",
                                                tp.name
                                            ),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(parent) = &b.parent {
                    if !programs.iter().any(|pr| {
                        pr.items.iter().any(|it| matches!(it, Item::Blueprint(x) if x.name == *parent))
                    }) && !db.blueprints.contains_key(parent)
                    {
                        let _ = parent;
                    }
                }
                if b.type_params.is_empty() {
                    db.blueprints.insert(
                        b.name.clone(),
                        BlueprintInfo {
                            name: b.name.clone(),
                            type_params: b.type_params.iter().map(|p| p.name.clone()).collect(),
                            parent: b.parent.clone(),
                            contracts: b.contracts.clone(),
                            fields: vec![],
                            methods: b.methods.iter().filter(|m| !m.is_static).map(|m| m.name.clone()).collect(),
                            abstract_methods: b.methods.iter().filter(|m| m.is_abstract).map(|m| m.name.clone()).collect(),
                            concrete_methods: b.methods.iter().filter(|m| !m.is_static && !m.is_abstract).map(|m| m.name.clone()).collect(),
                            closed_methods: b.methods.iter().filter(|m| !m.is_static && m.access == Access::Closed).map(|m| m.name.clone()).collect(),
                            mono_base: None,
                            mono_args: vec![],
                            variance: vec![],
                            size: 0,
                            type_id: (crate::types::fnv1a64(b.name.as_bytes()) as i64) | 1,
                            is_generic: false,
                            is_resource: b.is_resource,
                        },
                    );
                } else {
                    db.blueprints.insert(
                        b.name.clone(),
                        BlueprintInfo {
                            name: b.name.clone(),
                            type_params: b.type_params.iter().map(|p| p.name.clone()).collect(),
                            parent: b.parent.clone(),
                            contracts: b.contracts.clone(),
                            fields: vec![],
                            methods: b.methods.iter().filter(|m| !m.is_static).map(|m| m.name.clone()).collect(),
                            abstract_methods: b.methods.iter().filter(|m| m.is_abstract).map(|m| m.name.clone()).collect(),
                            concrete_methods: b.methods.iter().filter(|m| !m.is_static && !m.is_abstract).map(|m| m.name.clone()).collect(),
                            closed_methods: b.methods.iter().filter(|m| !m.is_static && m.access == Access::Closed).map(|m| m.name.clone()).collect(),
                            mono_base: None,
                            mono_args: vec![],
                            variance: vec![],
                            size: 0,
                            type_id: 0,
                            is_generic: true,
                            is_resource: b.is_resource,
                        },
                    );
                }
                for m in b.methods.iter().filter(|m| !m.is_static) {
                    if !db.vtable_methods.contains(&m.name) {
                        db.method_slots.insert(m.name.clone(), db.vtable_methods.len());
                        db.vtable_methods.push(m.name.clone());
                    }
                }
            }
        }
    }
    for p in programs {
        for item in &p.items {
            walk_item_for_mono(item, db, programs, diag);
        }
    }
    let names: Vec<String> = db
        .blueprints
        .keys()
        .filter(|n| !db.blueprints[*n].is_generic)
        .cloned()
        .collect();
    for name in names {
        layout_blueprint(db, programs, &name, diag);
    }
    for p in programs {
        for item in &p.items {
            if let Item::Record(r) = item {
                layout_record(db, r, diag);
            }
            if let Item::Extern(x) = item {
                for r in &x.structs {
                    layout_record(db, r, diag);
                }
            }
        }
    }
    for p in programs {
        for item in &p.items {
            if let Item::Enum(e) = item {
                let mut v_infos = Vec::new();
                for v in &e.variants {
                    let mut f_infos = Vec::new();
                    for f in &v.fields {
                        let ty = resolve_type_ast(&f.ty, db);
                        validate_map_keys(&ty, e.span, diag);
                        f_infos.push((f.name.clone(), ty));
                    }
                    v_infos.push(EnumVariantInfo {
                        name: v.name.clone(),
                        fields: f_infos,
                    });
                }
                db.enum_variants.insert(e.name.clone(), v_infos);
            }
        }
    }
    for p in programs {
        for item in &p.items {
            if let Item::Extension(e) = item {
                let key = extension_key(&e.ty);
                for m in &e.methods {
                    // SWARM RABBIT HOLE — Wave 15 (Impl-T): the same
                    // slice-1 refusal at the extension surface.
                    if !m.requires.is_empty() || !m.ensures.is_empty() {
                        diag.error(
                            m.span,
                            format!(
                                "contract clauses on an extension method are not \
                                 supported in slice 1: '{name}'",
                                name = m.name
                            ),
                        );
                    }
                    let ext_name = format!("__ext_{}_{}", key, m.name);
                    let mut sig = fn_sig(m, None, db, &NameCtx::Module(&[]));
                    sig.name = ext_name.clone();
                    sig.llvm = format!("sn_ext_{}_{}", key, m.name);
                    sig.is_method = true;
                    sig.params.insert(0, ("self".into(), resolve_type_ast(&e.ty, db), false));
                    sig.inout_params.insert(0, false);
                    db.funcs.insert(format!("{key}::{mname}", key = key, mname = m.name), sig);
                    db.extensions
                        .entry(key.clone())
                        .or_default()
                        .push(m.name.clone());
                }
            }
        }
    }
    for p in programs {
        for item in &p.items {
            match item {
                Item::Extern(x) => {
                    for f in &x.funcs {
                        let mut sig = fn_sig(f, None, db, &NameCtx::Module(&p.module_path));
                        // B-port fix: honor @symbol("...") on extern decls —
                        // the attribute existed for regular fns but externs
                        // hardcoded the declared name, so a renamed binding
                        // (e.g. std.sys's sys_read to avoid a bare-name
                        // collision with std.file's `read`) linked against
                        // the wrong symbol.
                        sig.llvm = f
                            .symbol_name
                            .clone()
                            .unwrap_or_else(|| f.name.clone());
                        sig.is_extern = true;
                        if sig.params.iter().any(|p| p.2) {
                            diag.error(
                                f.span,
                                format!("extern '{}' cannot have default parameters", f.name),
                            );
                        }
                        for prm in &f.params {
                            if let crate::ast::TypeAst::TapeDelta(_) = &prm.ty {
                                diag.error(
                                    f.span,
                                    format!(
                                        "E-TAPE: tape_delta types annotate extern RESULTS \
                                         (E1: the delta type of what the extern produces) — \
                                         '{}' declares a delta-typed parameter, which the \
                                         slice-1 surface does not define; the E3 chain-rule \
                                         boundary is named, not claimed [E-TAPE]",
                                        f.name
                                    ),
                                );
                            }
                        }
                        if let Some(crate::ast::TypeAst::TapeDelta(tier)) = &f.ret {
                            db.extern_delta_tiers.insert(f.name.clone(), *tier);
                        }
                        if db.funcs.contains_key(&f.name) {
                            diag.error(f.span, format!("duplicate extern '{}'", f.name));
                        }
                        db.extern_libs.push(x.lib.clone());
                        db.module_funcs.insert((p.file, f.name.clone()), sig.clone());
                        db.funcs.insert(f.name.clone(), sig);
                    }
                }
                Item::Fn(f) => {
                    if !f.type_params.is_empty() {
                        // SWARM RABBIT HOLE — Wave 15 (Impl-T): Salt ε's
                        // slice-1 boundary — contract clauses on a
                        // generic function are rejected, not silently
                        // dropped (a monomorphized contract would
                        // multiply the per-site machinery per
                        // instantiation; the honest slice-1 refusal).
                        if !f.requires.is_empty() || !f.ensures.is_empty() {
                            diag.error(
                                f.span,
                                format!(
                                    "contract clauses on a generic function are not \
                                     supported in slice 1: '{name}' — the \
                                     monomorphized instances would each need their \
                                     own discharge walk; drop the type parameters \
                                     or the clauses",
                                    name = f.name
                                ),
                            );
                        }
                        db.fn_templates.insert(f.name.clone(), f.clone());
                    } else {
                        let sig = fn_sig(f, None, db, &NameCtx::Module(&p.module_path));
                        let mkey = format!("__mod_{}::{}", p.file, f.name);
                        let mod_label = if p.module_path.is_empty() {
                            format!("file#{}", p.file)
                        } else {
                            p.module_path.join(".")
                        };
                        if db.module_funcs.contains_key(&(p.file, f.name.clone())) {
                            diag.error(f.span, format!("duplicate function '{}'", f.name));
                        }
                        db.module_funcs.insert((p.file, f.name.clone()), sig.clone());
                        db.funcs.insert(mkey.clone(), sig.clone());
                        db.funcs.entry(f.name.clone()).or_insert(sig);
                        db.fn_defs
                            .entry(f.name.clone())
                            .or_default()
                            .push((p.file, mod_label, mkey));
                        // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort
                        // Delta): Salt ε — the clause collection at
                        // collect-time (the fn table): validate the
                        // clauses against the signature, split to
                        // atoms, stamp the tiers (A4 §4), fire E0701
                        // for Tier N in a verified fn, then build the
                        // per-fn context (the memoized entry zone +
                        // the local-facts pre-walk) and run the
                        // ensures exit pass.
                        if !f.requires.is_empty() || !f.ensures.is_empty() {
                            contract_collect_fn(f, p.file, db, diag);
                        }
                        contract_build_ctx(f, p.file, db);
                        let ckey = contract_key(p.file, None, &f.name);
                        if db.fn_contracts.contains_key(&ckey)
                            && db
                                .fn_contracts
                                .get(&ckey)
                                .map(|c| !c.ensures.is_empty())
                                .unwrap_or(false)
                        {
                            contract_ensures_pass(f, p.file, db, diag);
                        }
                    }
                }
                Item::Blueprint(b) if b.type_params.is_empty() => {
                    for m in &b.methods {
                        // SWARM RABBIT HOLE — Wave 15 (Impl-T): Salt
                        // ε's slice-1 boundary — contract clauses on
                        // blueprint methods are rejected (the method
                        // lowering carries the self param and the
                        // vtable dispatch; the honest slice-1
                        // refusal, never a silent drop).
                        if !m.requires.is_empty() || !m.ensures.is_empty() {
                            diag.error(
                                m.span,
                                format!(
                                    "contract clauses on a blueprint method are not \
                                     supported in slice 1: '{name}' — contracts live \
                                     on top-level functions in slice 1",
                                    name = m.name
                                ),
                            );
                        }
                        let mut sig = fn_sig(m, Some(b.name.clone()), db, &NameCtx::Module(&[]));
                        sig.is_method = true;
                        sig.blueprint = Some(b.name.clone());
                        db.funcs.insert(format!("{}::{}", b.name, m.name), sig);
                    }
                }
                Item::Stmt(Stmt::Decl { names, ty, mode, value, span, is_const, .. }) => {
                    if let Some(n) = names.first() {
                        let rt = if let Some(t) = ty {
                            resolve_type_ast(t, db)
                        } else if let Some(v) = value {
                            match &v.kind {
                                ExprKind::Int(_) => Type::Int,
                                ExprKind::Float(_) => Type::Float,
                                ExprKind::Bool(_) => Type::Bool,
                                ExprKind::Str(_) => Type::Str,
                                _ => Type::Int,
                            }
                        } else {
                            Type::Int
                        };
                        // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort
                        // Delta): the SFC layout types' discipline at
                        // the module-scope site (the same check the
                        // function-body declaration arm runs — the
                        // dims/elem rules are type facts, not
                        // expression facts).
                        check_sfc_type(&rt, *span, diag);
                        // SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort
                        // Delta): the tape types' discipline at the
                        // module-scope site — and the slice-1 SCOPE
                        // rule: tapes are function-local chronicles
                        // (a module-scope tape would want the DIFF-4
                        // slot pattern — the @sn_g_ global + the
                        // main-entry construction the seam cells use
                        // — which is the named slice-2 form; refuse
                        // rather than silently lower a dead slot).
                        check_tape_type(&rt, *span, diag);
                        validate_map_keys(&rt, *span, diag);
                        if matches!(rt, Type::Tape(_)) {
                            diag.error(
                                *span,
                                format!(
                                    "E-TAPE: slice-1 tapes are function-local chronicles — a \
                                     module-scope tape wants the DIFF-4 slot pattern (the \
                                     seam cells' @sn_g_ construction at main entry), the \
                                     named slice-2 form; declare the tape inside a \
                                     function [E-TAPE]"
                                ),
                            );
                        }
                        db.globals.insert(n.clone(), rt);
                        if *is_const {
                            db.global_consts.insert(n.clone());
                        }
                        // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O):
                        // the global-declaration arm records the pool's
                        // mode (the annotation parsed WITH the
                        // declaration: `pool<T>` bare = Frozen,
                        // `pool<T> thread_local` = ThreadConfined,
                        // `pool<T> synchronized` = Synchronized). This
                        // is the table E0803.1/.2/.3 consult at the
                        // spawn/chan capture seam and the mutation seam
                        // (kills G1 §1 A6c).
                        if let Some(t) = ty {
                            if matches!(t, crate::ast::TypeAst::Pool(_)) {
                                let gm = match *mode {
                                    crate::ast::PoolMode::Frozen => GlobalPoolMode::Frozen,
                                    crate::ast::PoolMode::ThreadConfined => {
                                        GlobalPoolMode::ThreadConfined
                                    }
                                    crate::ast::PoolMode::Synchronized => {
                                        GlobalPoolMode::Synchronized
                                    }
                                };
                                db.global_pools.insert(n.clone(), gm);
                            }
                        }
                        // SWARM RABBIT HOLE — Wave 13 (Impl-R): the
                        // SEAM-CELL declaration — a module-scope
                        // `ptr NAME = lcell_new(k)` (W2B §4.1: the
                        // wave region's seam cells ARE the Tier-L
                        // module-scope cells). The carrier literal k
                        // is recorded here (the module initializer
                        // never runs as code — ir.rs constructs the
                        // cell at main entry, the DIFF-4 global-pool
                        // pattern); a non-literal carrier is
                        // rejected: the seam's carrier must be a
                        // compile-time fact for the fold (J2) and
                        // the R1 analysis to be well-defined.
                        if matches!(ty, Some(crate::ast::TypeAst::Ptr)) {
                            if let Some(value) = &value {
                                if let ExprKind::Call { callee, args, .. } = &value.kind {
                                    if let ExprKind::Ident(cn) = &callee.kind {
                                        if cn == "lcell_new" {
                                            let carrier = match args.first() {
                                                Some(Arg::Pos(e)) => match &e.kind {
                                                    ExprKind::Int(k) => Some(*k),
                                                    _ => None,
                                                },
                                                _ => None,
                                            };
                                            match carrier {
                                                Some(k) => {
                                                    db.lcell_globals.insert(n.clone(), k);
                                                }
                                                None => {
                                                    diag.error(
                                                        value.span,
                                                        format!(
                                                            "E-R1: seam cell '{n}' must declare a \
                                                             literal carrier: lcell_new(0|max, \
                                                             1|gset, 2|lww) — the J(W) fold and \
                                                             the R1 capture analysis are \
                                                             defined over a compile-time \
                                                             carrier [E-R1]"
                                                        ),
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // SWARM RABBIT HOLE — Wave 13 (Impl-R): the wave tables' collect
    // pre-pass, run AFTER every program's declarations are recorded
    // (order-independent by construction — a merge checked before
    // the wave claiming its cell must still see the claim):
    // (a) the wave-claims pre-walk (every wave block's captured seam
    //     cells, per function), then (b) the wave-purity fixpoint
    //     (which functions are pure-for-waves).
    wave_collect_claims(db, programs);
    wave_purity_fixpoint(db, programs);
}

pub(super) fn layout_record(db: &mut CheckDb, r: &RecordItem, diag: &mut Diagnostics) {
    let mut max_align: i64 = 1;
    let mut fields = Vec::new();
    let mut offset: i64 = 0;
    for f in &r.fields {
        if fields.iter().any(|x: &FieldInfo| x.name == f.name) {
            diag.error(r.span, format!("duplicate field '{}'", f.name));
        }
        let ty = resolve_type_ast(&f.ty, db);
        validate_map_keys(&ty, r.span, diag);
        // field is a 2-byte delta — 2-align it in packed records so the
        // u16 load/store in the runtime (sn_link_*) is never unaligned.
        // (Non-packed records slot every field 8-aligned already.)
        if matches!(ty, Type::Link(_)) && r.packed && offset % 2 != 0 {
            offset += 1;
        }
        // A3 (PRODUCTION_READY_UPGRADE.md): #[repr(C)] alignment — a
        // packed record pads each field to its natural alignment, so an
        // extern `struct` matches the C ABI exactly (u32 after bytes
        // lands 4-aligned, pointers 8-aligned, ...). Non-packed records
        // keep the existing 8-slot discipline.
        if r.packed {
            let al = ty.abi_align();
            if al > 1 && offset % al != 0 {
                offset += al - (offset % al);
            }
            max_align = max_align.max(al);
        }
        fields.push(FieldInfo {
            name: f.name.clone(),
            ty: ty.clone(),
            access: f.access,
            offset,
            init: f.init.clone(),
        });
        let sz = match &ty {
            Type::Record(rn) => db.records.get(rn).map(|x| x.size).unwrap_or(8),
            _ if r.packed => ty.abi_size(),
            _ => 8,
        };
        offset += sz;
    }
    if let Some(info) = db.records.get_mut(&r.name) {
        // C rounds the struct size up to its widest member alignment.
        if r.packed && offset % max_align != 0 {
            offset += max_align - (offset % max_align);
        }
        info.fields = fields;
        info.size = offset.max(8);
        info.packed = r.packed;
    }
}

pub(super) fn tuple_slot_bytes(t: &Type) -> i64 {
    match t {
        Type::Tuple(ts) => ts.iter().map(tuple_slot_bytes).sum::<i64>().max(8),
        _ => 8,
    }
}

pub(super) fn layout_blueprint(
    db: &mut CheckDb,
    programs: &[Program],
    name: &str,
    diag: &mut Diagnostics,
) {
    if db.blueprints.get(name).map(|b| b.size > 0).unwrap_or(false) {
        return;
    }
    let parent = db.blueprints.get(name).and_then(|b| b.parent.clone());
    if let Some(p) = parent.clone() {
        layout_blueprint(db, programs, &p, diag);
    }
    let mut fields = Vec::new();
    let mut offset: i64 = 24; // rc + type_id + vptr
    if let Some(p) = parent {
        if let Some(pb) = db.blueprints.get(&p) {
            fields.extend(pb.fields.clone());
            offset = pb.size;
        }
    }
    let bp_item = programs.iter().find_map(|pr| {
        pr.items.iter().find_map(|it| match it {
            Item::Blueprint(b) if b.name == name => Some(b),
            _ => None,
        })
    });
    if let Some(b) = bp_item {
        for f in &b.fields {
            if fields.iter().any(|x: &FieldInfo| x.name == f.name) {
                diag.error(b.span, format!("duplicate field '{}'", f.name));
            }
            let ty = resolve_type_ast(&f.ty, db);
            validate_map_keys(&ty, b.span, diag);
            let slot_sz = tuple_slot_bytes(&ty);
            fields.push(FieldInfo {
                name: f.name.clone(),
                ty,
                access: f.access,
                offset,
                init: f.init.clone(),
            });
            offset += slot_sz;
        }
    }
    if let Some(info) = db.blueprints.get_mut(name) {
        info.fields = fields;
        info.size = offset;
    }
}

pub(super) fn fn_sig(f: &FnItem, bp: Option<String>, db: &CheckDb, ctx: &NameCtx) -> FuncSig {
    let llvm = llvm_fn_name(f, bp.as_deref(), ctx);
    FuncSig {
        name: f.name.clone(),
        llvm,
        params: f
            .params
            .iter()
            .map(|p| (p.name.clone(), resolve_type_ast(&p.ty, db), p.default.is_some()))
            .collect(),
        inout_params: f.params.iter().map(|p| p.is_inout).collect(),
        ret: f.ret.as_ref().map(|t| resolve_type_ast(t, db)).unwrap_or(Type::Void),
        is_method: bp.is_some(),
        blueprint: bp,
        is_async: f.is_async,
        is_static: f.is_static,
        is_verified: f.is_verified,
        is_extern: false,
        defaults: f.params.iter().map(|p| p.default.clone()).collect(),
    }
}
