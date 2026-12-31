//! Track #8: Chronicle / History & Purity Discipline Verifier
//! (`E1501`, `E1502`, `E1503`, `E1504`, `E1505`, `E1506`).
//!
//! Enforces SNlang's Chronicle & Purity effect lattice at compile time with
//! zero runtime overhead:
//!
//!   PurityGrade lattice (strongest -> weakest):
//!     Pure (0) ⊑ DeltaG (1) ⊑ DeltaL (2) ⊑ Unpure (3) ⊑ Opaque (4)
//!
//! Diagnostics:
//!   - `E1501` (Error): Ghost escape — a `@ghost` parameter or ghost-tainted
//!     value escapes into runtime output, runtime control flow, non-ghost call
//!     arguments, or non-ghost function return values.
//!   - `E1502` (Error): Tick discipline — advancing the logical chronicle tick
//!     inside a `@tick_frozen` / `@pure` function, inside an unbounded loop, or
//!     exceeding `@tick_budget(max_ticks = N)`.
//!   - `E1503` (Error): Observe cost — total interprocedural chronicle observe
//!     cost exceeds `@observe_budget(max_cost = B)`.
//!   - `E1504` (Error): OPAQUE refusal with fixit — calling an unannotated
//!     OPAQUE `extern` from a `@sealed` or graded chronicle function.
//!   - `E1505` (Error): Undeclared `unpure` — performing unpure I/O or calling
//!     an `@unpure` function inside a `@sealed` function (or `SN_SEALED_BUILD=1`)
//!     without declaring `@unpure`.
//!   - `E1506` (Error): Grade downgrade — a function declared at grade `G`
//!     transitively invokes a callee of strictly weaker grade `G' > G`.

use std::collections::{HashMap, HashSet};

use crate::ast::{
    Arg, ChronicleSpec, Expr, ExprKind, FnItem, InterpPart, Item, Program, PurityGrade, Stmt,
    TypeAst,
};
use crate::diag::Diagnostics;
use crate::span::Span;

impl PurityGrade {
    pub fn as_str(self) -> &'static str {
        match self {
            PurityGrade::Pure => "pure",
            PurityGrade::DeltaG => "delta_g",
            PurityGrade::DeltaL => "delta_l",
            PurityGrade::Unpure => "unpure",
            PurityGrade::Opaque => "opaque",
        }
    }

    pub fn join(self, other: Self) -> Self {
        if self >= other {
            self
        } else {
            other
        }
    }
}

fn arg_expr(a: &Arg) -> &Expr {
    match a {
        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
    }
}

fn is_builtin_unpure_io(name: &str) -> bool {
    crate::caps::builtin_is_unpure_io(name)
}

fn is_builtin_tick_advance(name: &str) -> bool {
    matches!(
        name,
        "tape_append" | "tape_append_delta" | "tape_checkpoint" | "tape_retract" | "tick_advance"
    )
}

fn builtin_observe_cost(name: &str) -> Option<u64> {
    match name {
        "tape_replay" => Some(10),
        "tape_query" | "tape_read" => Some(4),
        "tape_len" => Some(1),
        _ => None,
    }
}

fn default_spec() -> ChronicleSpec {
    ChronicleSpec::default()
}

fn fn_spec(f: &FnItem) -> ChronicleSpec {
    f.chronicle.clone().unwrap_or_default()
}

/// Infer the intrinsic purity grade of an `extern` declaration.
fn extern_grade(ef: &FnItem) -> PurityGrade {
    if let Some(ch) = &ef.chronicle {
        if let Some(g) = ch.grade {
            return g;
        }
    }
    if let Some(TypeAst::TapeDelta(tier)) = &ef.ret {
        return match *tier {
            1 => PurityGrade::DeltaG,
            _ => PurityGrade::DeltaL,
        };
    }
    PurityGrade::Opaque
}

// ---------------------------------------------------------------------------
// E1501: Ghost Escape Analysis
// ---------------------------------------------------------------------------

fn expr_uses_ghost(e: &Expr, ghost_vars: &HashSet<String>, ghost_fns: &HashSet<String>) -> Option<String> {
    match &e.kind {
        ExprKind::Ident(n) => {
            if ghost_vars.contains(n) {
                Some(n.clone())
            } else {
                None
            }
        }
        ExprKind::Unary { expr, .. } => expr_uses_ghost(expr, ghost_vars, ghost_fns),
        ExprKind::Binary { lhs, rhs, .. } => expr_uses_ghost(lhs, ghost_vars, ghost_fns)
            .or_else(|| expr_uses_ghost(rhs, ghost_vars, ghost_fns)),
        ExprKind::List(es) | ExprKind::Tuple(es) => {
            for x in es {
                if let Some(g) = expr_uses_ghost(x, ghost_vars, ghost_fns) {
                    return Some(g);
                }
            }
            None
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                if let Some(g) = expr_uses_ghost(k, ghost_vars, ghost_fns)
                    .or_else(|| expr_uses_ghost(v, ghost_vars, ghost_fns))
                {
                    return Some(g);
                }
            }
            None
        }
        ExprKind::Interpolate { parts } => {
            for p in parts {
                if let InterpPart::Expr(ex) = p {
                    if let Some(g) = expr_uses_ghost(ex, ghost_vars, ghost_fns) {
                        return Some(g);
                    }
                }
            }
            None
        }
        ExprKind::Index { base, index } => expr_uses_ghost(base, ghost_vars, ghost_fns)
            .or_else(|| expr_uses_ghost(index, ghost_vars, ghost_fns)),
        ExprKind::Member { base, .. } => expr_uses_ghost(base, ghost_vars, ghost_fns),
        ExprKind::Call { callee, args, .. } => {
            if let ExprKind::Ident(cname) = &callee.kind {
                if ghost_fns.contains(cname) {
                    return Some(format!("{cname}(...)"));
                }
            }
            for a in args {
                if let Some(g) = expr_uses_ghost(arg_expr(a), ghost_vars, ghost_fns) {
                    return Some(g);
                }
            }
            None
        }
        _ => None,
    }
}

fn check_ghost_stmts(
    f: &FnItem,
    stmts: &[Stmt],
    ghost_vars: &mut HashSet<String>,
    ghost_fns: &HashSet<String>,
    fn_ghost_params: &HashMap<String, HashSet<usize>>,
    diag: &mut Diagnostics,
) {
    let is_ghost_fn = f.chronicle.as_ref().is_some_and(|c| c.is_ghost_fn);
    for s in stmts {
        match s {
            Stmt::Decl { names, value, .. } => {
                if let Some(v) = value {
                    if expr_uses_ghost(v, ghost_vars, ghost_fns).is_some() {
                        for n in names {
                            ghost_vars.insert(n.clone());
                        }
                    }
                }
            }
            Stmt::Assign { target, value, span, .. } => {
                let rhs_ghost = expr_uses_ghost(value, ghost_vars, ghost_fns);
                if let ExprKind::Ident(n) = &target.kind {
                    if rhs_ghost.is_some() {
                        ghost_vars.insert(n.clone());
                    } else {
                        ghost_vars.remove(n);
                    }
                } else if let Some(g) = rhs_ghost {
                    if !is_ghost_fn {
                        diag.error(
                            *span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' stored into runtime field/index [E1501]",
                                f.name, g
                            ),
                        );
                    }
                }
            }
            Stmt::Return { value, span, .. } => {
                if !is_ghost_fn {
                    if let Some(v) = value {
                        if let Some(g) = expr_uses_ghost(v, ghost_vars, ghost_fns) {
                            diag.error(
                                *span,
                                format!(
                                    "E1501: ghost escape in '{}' — ghost value '{}' returned from non-ghost function [E1501]",
                                    f.name, g
                                ),
                            );
                        }
                    }
                }
            }
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                span,
            } => {
                if !is_ghost_fn {
                    if let Some(g) = expr_uses_ghost(cond, ghost_vars, ghost_fns) {
                        diag.error(
                            *span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' controls runtime 'if' branch [E1501]",
                                f.name, g
                            ),
                        );
                    }
                }
                let mut t_gv = ghost_vars.clone();
                check_ghost_stmts(f, then_body, &mut t_gv, ghost_fns, fn_ghost_params, diag);
                for (ec, eb) in else_ifs {
                    if !is_ghost_fn {
                        if let Some(g) = expr_uses_ghost(ec, ghost_vars, ghost_fns) {
                            diag.error(
                                ec.span,
                                format!(
                                    "E1501: ghost escape in '{}' — ghost value '{}' controls runtime 'else if' branch [E1501]",
                                    f.name, g
                                ),
                            );
                        }
                    }
                    let mut ei_gv = ghost_vars.clone();
                    check_ghost_stmts(f, eb, &mut ei_gv, ghost_fns, fn_ghost_params, diag);
                    ghost_vars.extend(ei_gv);
                }
                if let Some(eb) = else_body {
                    let mut e_gv = ghost_vars.clone();
                    check_ghost_stmts(f, eb, &mut e_gv, ghost_fns, fn_ghost_params, diag);
                    ghost_vars.extend(e_gv);
                }
                ghost_vars.extend(t_gv);
            }
            Stmt::ForCount { init, cond, step, body, span } => {
                check_ghost_stmts(f, std::slice::from_ref(init.as_ref()), ghost_vars, ghost_fns, fn_ghost_params, diag);
                if !is_ghost_fn {
                    if let Some(g) = expr_uses_ghost(cond, ghost_vars, ghost_fns) {
                        diag.error(
                            *span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' controls runtime 'for' loop [E1501]",
                                f.name, g
                            ),
                        );
                    }
                }
                check_ghost_stmts(f, std::slice::from_ref(step.as_ref()), ghost_vars, ghost_fns, fn_ghost_params, diag);
                check_ghost_stmts(f, body, ghost_vars, ghost_fns, fn_ghost_params, diag);
            }
            Stmt::Match { expr, arms, default, span } => {
                if !is_ghost_fn {
                    if let Some(g) = expr_uses_ghost(expr, ghost_vars, ghost_fns) {
                        diag.error(
                            *span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' controls runtime 'match' [E1501]",
                                f.name, g
                            ),
                        );
                    }
                }
                for (_, ab) in arms {
                    let mut a_gv = ghost_vars.clone();
                    check_ghost_stmts(f, ab, &mut a_gv, ghost_fns, fn_ghost_params, diag);
                }
                if let Some(def) = default {
                    let mut d_gv = ghost_vars.clone();
                    check_ghost_stmts(f, def, &mut d_gv, ghost_fns, fn_ghost_params, diag);
                }
            }
            Stmt::Guard { cond, else_body, span } => {
                if !is_ghost_fn {
                    if let Some(g) = expr_uses_ghost(cond, ghost_vars, ghost_fns) {
                        diag.error(
                            *span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' controls runtime 'guard' [E1501]",
                                f.name, g
                            ),
                        );
                    }
                }
                check_ghost_stmts(f, else_body, ghost_vars, ghost_fns, fn_ghost_params, diag);
            }
            Stmt::Region { body, .. }
            | Stmt::NurseryBlock { body, .. }
            | Stmt::Frozen { body, .. }
            | Stmt::Unfrozen { body, .. }
            | Stmt::SpawnBlock { body, .. }
            | Stmt::LockBlock { body, .. }
            | Stmt::GoroutineBlock { body, .. }
            | Stmt::Defer { body, .. }
            | Stmt::ErrDefer { body, .. }
            | Stmt::Wave { body, .. } => {
                check_ghost_stmts(f, body, ghost_vars, ghost_fns, fn_ghost_params, diag);
            }
            Stmt::SpawnExpr { expr, .. } => {
                check_ghost_call_expr(f, expr, ghost_vars, ghost_fns, fn_ghost_params, is_ghost_fn, diag);
            }
            Stmt::While { cond, body, span } => {
                if !is_ghost_fn {
                    if let Some(g) = expr_uses_ghost(cond, ghost_vars, ghost_fns) {
                        diag.error(
                            *span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' controls runtime 'while' loop [E1501]",
                                f.name, g
                            ),
                        );
                    }
                }
                check_ghost_stmts(f, body, ghost_vars, ghost_fns, fn_ghost_params, diag);
            }
            Stmt::ForIn { iter, body, span, .. } => {
                if !is_ghost_fn {
                    if let Some(g) = expr_uses_ghost(iter, ghost_vars, ghost_fns) {
                        diag.error(
                            *span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' drives runtime 'for' loop [E1501]",
                                f.name, g
                            ),
                        );
                    }
                }
                check_ghost_stmts(f, body, ghost_vars, ghost_fns, fn_ghost_params, diag);
            }
            Stmt::Expr(e) => {
                check_ghost_call_expr(f, e, ghost_vars, ghost_fns, fn_ghost_params, is_ghost_fn, diag);
            }
            _ => {}
        }
    }
}

fn check_ghost_call_expr(
    f: &FnItem,
    e: &Expr,
    ghost_vars: &HashSet<String>,
    ghost_fns: &HashSet<String>,
    fn_ghost_params: &HashMap<String, HashSet<usize>>,
    is_ghost_fn: bool,
    diag: &mut Diagnostics,
) {
    if is_ghost_fn {
        return;
    }
    if let ExprKind::Call { callee, args, .. } = &e.kind {
        if let ExprKind::Ident(cname) = &callee.kind {
            if ghost_fns.contains(cname) {
                // Calling a `@ghost` helper for side-effect-free proof/spec is fine;
                // escaping its return value is caught by expr_uses_ghost!
                return;
            }
            let allowed_ghost_idx = fn_ghost_params.get(cname);
            for (idx, a) in args.iter().enumerate() {
                let param_accepts_ghost = allowed_ghost_idx.is_some_and(|s| s.contains(&idx));
                if !param_accepts_ghost {
                    if let Some(g) = expr_uses_ghost(arg_expr(a), ghost_vars, ghost_fns) {
                        diag.error(
                            e.span,
                            format!(
                                "E1501: ghost escape in '{}' — ghost value '{}' passed to non-ghost parameter #{} of '{}' [E1501]",
                                f.name,
                                g,
                                idx + 1,
                                cname
                            ),
                        );
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Call collection helper
// ---------------------------------------------------------------------------

struct CallSite<'a> {
    callee: &'a str,
    span: Span,
    in_loop: bool,
    is_method: bool,
    member_base: Option<&'a str>,
}

fn collect_calls_stmts<'a>(stmts: &'a [Stmt], in_loop: bool, out: &mut Vec<CallSite<'a>>) {
    for s in stmts {
        match s {
            Stmt::Decl { value: Some(e), .. } | Stmt::Return { value: Some(e), .. } => {
                collect_calls_expr(e, in_loop, out);
            }
            Stmt::Assign { target, value, .. } => {
                collect_calls_expr(target, in_loop, out);
                collect_calls_expr(value, in_loop, out);
            }
            Stmt::Expr(e) => collect_calls_expr(e, in_loop, out),
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                collect_calls_expr(cond, in_loop, out);
                collect_calls_stmts(then_body, in_loop, out);
                for (ec, eb) in else_ifs {
                    collect_calls_expr(ec, in_loop, out);
                    collect_calls_stmts(eb, in_loop, out);
                }
                if let Some(eb) = else_body {
                    collect_calls_stmts(eb, in_loop, out);
                }
            }
            Stmt::While { cond, body, .. } => {
                collect_calls_expr(cond, true, out);
                collect_calls_stmts(body, true, out);
            }
            Stmt::ForCount { init, cond, step, body, .. } => {
                collect_calls_stmts(std::slice::from_ref(init.as_ref()), in_loop, out);
                collect_calls_expr(cond, true, out);
                collect_calls_stmts(std::slice::from_ref(step.as_ref()), true, out);
                collect_calls_stmts(body, true, out);
            }
            Stmt::ForIn { iter, body, .. } => {
                collect_calls_expr(iter, in_loop, out);
                collect_calls_stmts(body, true, out);
            }
            Stmt::Match { expr, arms, default, .. } => {
                collect_calls_expr(expr, in_loop, out);
                for (pat, ab) in arms {
                    collect_calls_expr(pat, in_loop, out);
                    collect_calls_stmts(ab, in_loop, out);
                }
                if let Some(def) = default {
                    collect_calls_stmts(def, in_loop, out);
                }
            }
            Stmt::Guard { cond, else_body, .. } => {
                collect_calls_expr(cond, in_loop, out);
                collect_calls_stmts(else_body, in_loop, out);
            }
            Stmt::Region { body, .. }
            | Stmt::NurseryBlock { body, .. }
            | Stmt::Frozen { body, .. }
            | Stmt::Unfrozen { body, .. }
            | Stmt::SpawnBlock { body, .. }
            | Stmt::LockBlock { body, .. }
            | Stmt::GoroutineBlock { body, .. }
            | Stmt::Defer { body, .. }
            | Stmt::ErrDefer { body, .. }
            | Stmt::Wave { body, .. } => {
                collect_calls_stmts(body, in_loop, out);
            }
            Stmt::SpawnExpr { expr, .. } => {
                collect_calls_expr(expr, in_loop, out);
            }
            Stmt::New { ty, args, span, .. } => {
                for a in args {
                    collect_calls_expr(arg_expr(a), in_loop, out);
                }
                out.push(CallSite {
                    callee: "create",
                    span: *span,
                    in_loop,
                    is_method: true,
                    member_base: Some(ty.as_str()),
                });
            }
            _ => {}
        }
    }
}

fn collect_calls_expr<'a>(e: &'a Expr, in_loop: bool, out: &mut Vec<CallSite<'a>>) {
    match &e.kind {
        ExprKind::Call { callee, args, .. } => {
            for a in args {
                collect_calls_expr(arg_expr(a), in_loop, out);
            }
            match &callee.kind {
                ExprKind::Ident(name) => {
                    out.push(CallSite {
                        callee: name.as_str(),
                        span: e.span,
                        in_loop,
                        is_method: false,
                        member_base: None,
                    });
                }
                ExprKind::Member { base, name } => {
                    collect_calls_expr(base, in_loop, out);
                    let member_base = match &base.kind {
                        ExprKind::Ident(b) => Some(b.as_str()),
                        _ => None,
                    };
                    out.push(CallSite {
                        callee: name.as_str(),
                        span: e.span,
                        in_loop,
                        is_method: true,
                        member_base,
                    });
                }
                _ => {
                    out.push(CallSite {
                        callee: "<indirect>",
                        span: e.span,
                        in_loop,
                        is_method: false,
                        member_base: None,
                    });
                    collect_calls_expr(callee, in_loop, out);
                }
            }
        }
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_calls_expr(lhs, in_loop, out);
            collect_calls_expr(rhs, in_loop, out);
        }
        ExprKind::Unary { expr, .. } => collect_calls_expr(expr, in_loop, out),
        ExprKind::List(es) | ExprKind::Tuple(es) => {
            for x in es {
                collect_calls_expr(x, in_loop, out);
            }
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                collect_calls_expr(k, in_loop, out);
                collect_calls_expr(v, in_loop, out);
            }
        }
        ExprKind::Interpolate { parts } => {
            for p in parts {
                if let InterpPart::Expr(ex) = p {
                    collect_calls_expr(ex, in_loop, out);
                }
            }
        }
        ExprKind::Index { base, index } => {
            collect_calls_expr(base, in_loop, out);
            collect_calls_expr(index, in_loop, out);
        }
        ExprKind::SuperCall { method, args } => {
            for a in args {
                collect_calls_expr(arg_expr(a), in_loop, out);
            }
            out.push(CallSite {
                callee: method.as_str(),
                span: e.span,
                in_loop,
                is_method: true,
                member_base: None,
            });
        }
        ExprKind::Cast { expr, .. }
        | ExprKind::Await(expr)
        | ExprKind::Try(expr)
        | ExprKind::OptionalChain(expr)
        | ExprKind::ForceUnwrap(expr) => collect_calls_expr(expr, in_loop, out),
        ExprKind::Member { base, .. } => collect_calls_expr(base, in_loop, out),
        ExprKind::Lambda { body, .. } => collect_calls_stmts(body, in_loop, out),
        _ => {}
    }
}

/// Main Track #8 verifier entry point (`E1501`–`E1506`).
pub fn verify_programs(programs: &[Program], sealed_build: bool, diag: &mut Diagnostics) {
    let mut fns: HashMap<String, &FnItem> = HashMap::new();
    let mut externs: HashMap<String, (&str, &FnItem, PurityGrade)> = HashMap::new();
    let mut ghost_fns: HashSet<String> = HashSet::new();
    let mut fn_ghost_params: HashMap<String, HashSet<usize>> = HashMap::new();

    // 1. Collect all functions and externs
    for p in programs {
        for item in &p.items {
            match item {
                Item::Fn(f) => {
                    let sp = fn_spec(f);
                    if sp.is_ghost_fn {
                        ghost_fns.insert(f.name.clone());
                    }
                    if !sp.ghost_params.is_empty() {
                        let mut idxs = HashSet::new();
                        for (i, param) in f.params.iter().enumerate() {
                            if sp.ghost_params.contains(&param.name) {
                                idxs.insert(i);
                            }
                        }
                        fn_ghost_params.insert(f.name.clone(), idxs);
                    }
                    fns.insert(f.name.clone(), f);
                }
                Item::Blueprint(bp) => {
                    for m in &bp.methods {
                        let key = format!("{}::{}", bp.name, m.name);
                        let sp = fn_spec(m);
                        if sp.is_ghost_fn {
                            ghost_fns.insert(key.clone());
                        }
                        fns.insert(key, m);
                    }
                }
                Item::Extension(ext) => {
                    let ext_name = format!("{:?}", ext.ty);
                    for m in &ext.methods {
                        let key = format!("{}::{}", ext_name, m.name);
                        let sp = fn_spec(m);
                        if sp.is_ghost_fn {
                            ghost_fns.insert(key.clone());
                        }
                        fns.insert(key, m);
                    }
                }
                Item::Extern(eb) => {
                    for ef in &eb.funcs {
                        let g = extern_grade(ef);
                        externs.insert(ef.name.clone(), (eb.lib.as_str(), ef, g));
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_locals_stmts(stmts: &[Stmt], out: &mut HashSet<String>) {
        for s in stmts {
            match s {
                Stmt::Decl { names, .. } => {
                    for n in names {
                        out.insert(n.clone());
                    }
                }
                Stmt::If { then_body, else_ifs, else_body, .. } => {
                    collect_locals_stmts(then_body, out);
                    for (_, b) in else_ifs {
                        collect_locals_stmts(b, out);
                    }
                    if let Some(eb) = else_body {
                        collect_locals_stmts(eb, out);
                    }
                }
                Stmt::While { body, .. }
                | Stmt::ForIn { body, .. }
                | Stmt::Region { body, .. }
                | Stmt::Defer { body, .. }
                | Stmt::ErrDefer { body, .. } => collect_locals_stmts(body, out),
                Stmt::ForCount { init, body, .. } => {
                    collect_locals_stmts(std::slice::from_ref(init), out);
                    collect_locals_stmts(body, out);
                }
                Stmt::Match { arms, default, .. } => {
                    for (_, b) in arms {
                        collect_locals_stmts(b, out);
                    }
                    if let Some(d) = default {
                        collect_locals_stmts(d, out);
                    }
                }
                Stmt::Guard { else_body, .. } => collect_locals_stmts(else_body, out),
                _ => {}
            }
        }
    }

    fn collect_local_types_stmts(stmts: &[Stmt], out: &mut HashMap<String, String>) {
        for s in stmts {
            match s {
                Stmt::New { ty, name, .. } => {
                    out.insert(name.clone(), ty.clone());
                }
                Stmt::Decl { ty: Some(TypeAst::Named(tn)), names, .. } => {
                    for n in names {
                        out.insert(n.clone(), tn.clone());
                    }
                }
                Stmt::If { then_body, else_ifs, else_body, .. } => {
                    collect_local_types_stmts(then_body, out);
                    for (_, b) in else_ifs {
                        collect_local_types_stmts(b, out);
                    }
                    if let Some(eb) = else_body {
                        collect_local_types_stmts(eb, out);
                    }
                }
                Stmt::While { body, .. }
                | Stmt::ForIn { body, .. }
                | Stmt::Region { body, .. }
                | Stmt::Defer { body, .. }
                | Stmt::ErrDefer { body, .. }
                | Stmt::SpawnBlock { body, .. } => collect_local_types_stmts(body, out),
                Stmt::ForCount { init, body, .. } => {
                    collect_local_types_stmts(std::slice::from_ref(init), out);
                    collect_local_types_stmts(body, out);
                }
                Stmt::Match { arms, default, .. } => {
                    for (_, b) in arms {
                        collect_local_types_stmts(b, out);
                    }
                    if let Some(d) = default {
                        collect_local_types_stmts(d, out);
                    }
                }
                Stmt::Guard { else_body, .. } => collect_local_types_stmts(else_body, out),
                _ => {}
            }
        }
    }

    // 2. Collect call sites, local/parameter names, and known receiver types per function
    let mut calls_by_fn: HashMap<String, Vec<CallSite>> = HashMap::new();
    let mut locals_by_fn: HashMap<String, HashSet<String>> = HashMap::new();
    let mut local_types_by_fn: HashMap<String, HashMap<String, String>> = HashMap::new();
    for (name, f) in &fns {
        let mut cs = Vec::new();
        collect_calls_stmts(&f.body, false, &mut cs);
        calls_by_fn.insert(name.clone(), cs);
        let mut locs: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
        collect_locals_stmts(&f.body, &mut locs);
        locals_by_fn.insert(name.clone(), locs);
        let mut ltypes: HashMap<String, String> = HashMap::new();
        for p in &f.params {
            if let TypeAst::Named(tn) = &p.ty {
                ltypes.insert(p.name.clone(), tn.clone());
            }
        }
        collect_local_types_stmts(&f.body, &mut ltypes);
        local_types_by_fn.insert(name.clone(), ltypes);
    }

    // 3. Interprocedural fixed-point computation for:
    //    - Effective PurityGrade (`eff_grade`)
    //    - Effective tick count (`eff_ticks`, `Option<u64>` where `None` = unbounded)
    //    - Effective observe cost (`eff_observe`, `Option<u64>` where `None` = unbounded)
    let mut eff_grade: HashMap<String, PurityGrade> = HashMap::new();
    let mut eff_ticks: HashMap<String, Option<u64>> = HashMap::new();
    let mut eff_observe: HashMap<String, Option<u64>> = HashMap::new();

    for (name, f) in &fns {
        let sp = fn_spec(f);
        eff_grade.insert(name.clone(), sp.grade.unwrap_or(PurityGrade::Pure));
        eff_ticks.insert(name.clone(), Some(if sp.tick_advance { 1 } else { 0 }));
        eff_observe.insert(name.clone(), Some(sp.observe_cost.unwrap_or(0)));
    }

    // Helper: aggregate bare method-name summaries across all Blueprint/Extension methods
    let build_method_maps = |eff_grade: &HashMap<String, PurityGrade>,
                             eff_ticks: &HashMap<String, Option<u64>>,
                             eff_observe: &HashMap<String, Option<u64>>| {
        let mut m_grade: HashMap<String, PurityGrade> = HashMap::new();
        let mut m_ticks: HashMap<String, Option<u64>> = HashMap::new();
        let mut m_obs: HashMap<String, Option<u64>> = HashMap::new();
        for (k, &g) in eff_grade {
            if let Some((_, bare)) = k.rsplit_once("::") {
                let entry = m_grade.entry(bare.to_string()).or_insert(PurityGrade::Pure);
                *entry = entry.join(g);
            }
        }
        for (k, &t) in eff_ticks {
            if let Some((_, bare)) = k.rsplit_once("::") {
                let entry = m_ticks.entry(bare.to_string()).or_insert(Some(0));
                *entry = match (*entry, t) {
                    (None, _) | (_, None) => None,
                    (Some(a), Some(b)) => Some(a.max(b)),
                };
            }
        }
        for (k, &o) in eff_observe {
            if let Some((_, bare)) = k.rsplit_once("::") {
                let entry = m_obs.entry(bare.to_string()).or_insert(Some(0));
                *entry = match (*entry, o) {
                    (None, _) | (_, None) => None,
                    (Some(a), Some(b)) => Some(a.max(b)),
                };
            }
        }
        (m_grade, m_ticks, m_obs)
    };

    // Fixed-point iteration (bounded to |fns| + 4 passes to guarantee termination on recursion)
    let max_iters = fns.len() + 4;
    for _ in 0..max_iters {
        let mut changed = false;
        let (method_grade, method_ticks, method_obs) =
            build_method_maps(&eff_grade, &eff_ticks, &eff_observe);
        for (name, f) in &fns {
            let sp = fn_spec(f);
            let mut g = sp.grade.unwrap_or(PurityGrade::Pure);
            let mut ticks: Option<u64> = Some(if sp.tick_advance { 1 } else { 0 });
            let mut obs: Option<u64> = Some(sp.observe_cost.unwrap_or(0));

            if let Some(cs) = calls_by_fn.get(name) {
                let fn_locals = locals_by_fn.get(name);
                let fn_ltypes = local_types_by_fn.get(name);
                for c in cs {
                    let is_indirect = c.callee == "<indirect>"
                        || (!c.is_method && fn_locals.is_some_and(|l| l.contains(c.callee)));
                    // Grade propagation
                    if is_indirect {
                        g = g.join(PurityGrade::Unpure);
                    } else if c.is_method {
                        let resolved = if let Some(mb) = c.member_base {
                            let qual = format!("{mb}::{}", c.callee);
                            if let Some(&cg) = eff_grade.get(&qual) {
                                Some(cg)
                            } else if let Some(rty) = fn_ltypes.and_then(|m| m.get(mb)) {
                                eff_grade
                                    .get(&format!("{rty}::{}", c.callee))
                                    .copied()
                                    .or_else(|| method_grade.get(c.callee).copied())
                            } else {
                                method_grade
                                    .get(c.callee)
                                    .copied()
                                    .or_else(|| eff_grade.get(c.callee).copied())
                                    .or_else(|| externs.get(c.callee).map(|(_, _, eg)| *eg))
                            }
                        } else {
                            method_grade.get(c.callee).copied()
                        };
                        if let Some(mg) = resolved {
                            g = g.join(mg);
                        }
                    } else if let Some((_, _, eg)) = externs.get(c.callee) {
                        g = g.join(*eg);
                    } else if is_builtin_unpure_io(c.callee) {
                        g = g.join(PurityGrade::Unpure);
                    } else if let Some(&cg) = eff_grade.get(c.callee) {
                        g = g.join(cg);
                    }

                    // Tick propagation
                    let call_ticks: Option<u64> = if c.is_method {
                        if let Some(mb) = c.member_base {
                            let qual = format!("{mb}::{}", c.callee);
                            if let Some(&ct) = eff_ticks.get(&qual) {
                                ct
                            } else {
                                method_ticks.get(c.callee).copied().unwrap_or(Some(0))
                            }
                        } else {
                            method_ticks.get(c.callee).copied().unwrap_or(Some(0))
                        }
                    } else if is_builtin_tick_advance(c.callee) {
                        Some(1)
                    } else if let Some(&ct) = eff_ticks.get(c.callee) {
                        ct
                    } else {
                        Some(0)
                    };
                    match (ticks, call_ticks) {
                        (Some(t), Some(ct)) if ct > 0 => {
                            if c.in_loop {
                                ticks = None; // unbounded ticks in loop
                            } else {
                                ticks = Some(t.saturating_add(ct));
                            }
                        }
                        (_, None) => ticks = None,
                        _ => {}
                    }

                    // Observe cost propagation
                    let call_obs: Option<u64> = if c.is_method {
                        if let Some(mb) = c.member_base {
                            let qual = format!("{mb}::{}", c.callee);
                            if let Some(&co) = eff_observe.get(&qual) {
                                co
                            } else {
                                method_obs.get(c.callee).copied().unwrap_or(Some(0))
                            }
                        } else {
                            method_obs.get(c.callee).copied().unwrap_or(Some(0))
                        }
                    } else if let Some(bc) = builtin_observe_cost(c.callee) {
                        Some(bc)
                    } else if let Some(&co) = eff_observe.get(c.callee) {
                        co
                    } else {
                        Some(0)
                    };
                    match (obs, call_obs) {
                        (Some(o), Some(co)) if co > 0 => {
                            if c.in_loop {
                                obs = None;
                            } else {
                                obs = Some(o.saturating_add(co));
                            }
                        }
                        (_, None) => obs = None,
                        _ => {}
                    }
                }
            }

            if eff_grade.get(name).copied() != Some(g) {
                eff_grade.insert(name.clone(), g);
                changed = true;
            }
            if eff_ticks.get(name).copied() != Some(ticks) {
                eff_ticks.insert(name.clone(), ticks);
                changed = true;
            }
            if eff_observe.get(name).copied() != Some(obs) {
                eff_observe.insert(name.clone(), obs);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let (method_grade, _, _) = build_method_maps(&eff_grade, &eff_ticks, &eff_observe);

    // 4. Emit diagnostics E1501..E1506 per function, blueprint method, and extension method
    let mut all_checked_fns: Vec<(String, &FnItem)> = Vec::new();
    for p in programs {
        for item in &p.items {
            match item {
                Item::Fn(f) => all_checked_fns.push((f.name.clone(), f)),
                Item::Blueprint(bp) => {
                    for m in &bp.methods {
                        all_checked_fns.push((format!("{}::{}", bp.name, m.name), m));
                    }
                }
                Item::Extension(ext) => {
                    let ext_name = format!("{:?}", ext.ty);
                    for m in &ext.methods {
                        all_checked_fns.push((format!("{}::{}", ext_name, m.name), m));
                    }
                }
                _ => {}
            }
        }
    }

    for (fn_key, f) in all_checked_fns {
        {
            let sp = f.chronicle.clone().unwrap_or_else(default_spec);

            // E1501: Ghost escape analysis
            let mut ghost_vars: HashSet<String> = sp.ghost_params.iter().cloned().collect();
            check_ghost_stmts(
                f,
                &f.body,
                &mut ghost_vars,
                &ghost_fns,
                &fn_ghost_params,
                diag,
            );

            let cs = calls_by_fn
                .get(&fn_key)
                .map(|v| v.as_slice())
                .unwrap_or(&[]);
            let fn_locals = locals_by_fn.get(&fn_key);

            let is_sealed = sp.sealed || sealed_build;
            let declared_grade = sp.grade;

            // E1504 (OPAQUE refusal with fixit) & E1505 (undeclared unpure in sealed) & E1506 (grade downgrade)
            for c in cs {
                // Check OPAQUE extern call (E1504)
                if let Some((lib, _, PurityGrade::Opaque)) = externs.get(c.callee) {
                    let caller_forbids_opaque = is_sealed
                        || matches!(
                            declared_grade,
                            Some(
                                PurityGrade::Pure
                                    | PurityGrade::DeltaG
                                    | PurityGrade::DeltaL
                            )
                        );
                    let caller_declared_unpure =
                        matches!(declared_grade, Some(PurityGrade::Unpure | PurityGrade::Opaque));
                    if caller_forbids_opaque && !caller_declared_unpure {
                        diag.error(
                            c.span,
                            format!(
                                "E1504: OPAQUE extern call '{}::{}' refused in '{}' — fixit: annotate extern '{}' with '-> tape_delta(G)' or '@pure', or mark '{}' with '@unpure' [E1504]",
                                lib, c.callee, f.name, c.callee, f.name
                            ),
                        );
                        continue;
                    }
                }

                let is_indirect = c.callee == "<indirect>"
                    || (!c.is_method && fn_locals.is_some_and(|l| l.contains(c.callee)));

                let fn_ltypes = local_types_by_fn.get(&fn_key);
                let resolved_method_grade = if c.is_method {
                    if let Some(mb) = c.member_base {
                        let qual = format!("{mb}::{}", c.callee);
                        if let Some(&cg) = eff_grade.get(&qual) {
                            Some(cg)
                        } else if let Some(rty) = fn_ltypes.and_then(|m| m.get(mb)) {
                            eff_grade
                                .get(&format!("{rty}::{}", c.callee))
                                .copied()
                                .or_else(|| method_grade.get(c.callee).copied())
                        } else {
                            method_grade
                                .get(c.callee)
                                .copied()
                                .or_else(|| eff_grade.get(c.callee).copied())
                                .or_else(|| externs.get(c.callee).map(|(_, _, eg)| *eg))
                        }
                    } else {
                        method_grade.get(c.callee).copied()
                    }
                } else {
                    None
                };

                // Check undeclared unpure in sealed build/fn (E1505)
                if is_sealed && !matches!(declared_grade, Some(PurityGrade::Unpure | PurityGrade::Opaque)) {
                    let callee_is_unpure = is_indirect
                        || resolved_method_grade.is_some_and(|g| g >= PurityGrade::Unpure)
                        || (!c.is_method && is_builtin_unpure_io(c.callee))
                        || (!c.is_method
                            && eff_grade
                                .get(c.callee)
                                .is_some_and(|&g| g >= PurityGrade::Unpure))
                        || (!c.is_method
                            && externs
                                .get(c.callee)
                                .is_some_and(|(_, _, g)| *g == PurityGrade::Unpure));
                    if callee_is_unpure && declared_grade.is_none() {
                        diag.error(
                            c.span,
                            format!(
                                "E1505: undeclared unpure call to '{}' in sealed function '{}' — annotate '{}' with '@unpure' or isolate I/O [E1505]",
                                c.callee, f.name, f.name
                            ),
                        );
                    }
                }

                // Check grade downgrade (E1506)
                if let Some(decl_g) = declared_grade {
                    let callee_g = if is_indirect {
                        PurityGrade::Unpure
                    } else if c.is_method {
                        resolved_method_grade.unwrap_or(PurityGrade::Pure)
                    } else if let Some((_, _, eg)) = externs.get(c.callee) {
                        *eg
                    } else if is_builtin_unpure_io(c.callee) {
                        PurityGrade::Unpure
                    } else if let Some(&cg) = eff_grade.get(c.callee) {
                        cg
                    } else {
                        PurityGrade::Pure
                    };
                    if callee_g > decl_g {
                        diag.error(
                            c.span,
                            format!(
                                "E1506: grade downgrade in '{}' — declared '@grade(\"{}\")' cannot call '{}' of weaker grade '{}' [E1506]",
                                f.name,
                                decl_g.as_str(),
                                c.callee,
                                callee_g.as_str()
                            ),
                        );
                    }
                }
            }

            // E1502: Tick discipline
            let fn_ticks = eff_ticks.get(&fn_key).copied().unwrap_or(Some(0));
            if sp.tick_frozen || declared_grade == Some(PurityGrade::Pure) {
                if fn_ticks != Some(0) {
                    diag.error(
                        f.span,
                        format!(
                            "E1502: tick discipline violation in '{}' — logical chronicle tick advanced inside {} function [E1502]",
                            f.name,
                            if sp.tick_frozen { "@tick_frozen" } else { "@pure" }
                        ),
                    );
                }
            }
            if let Some(budget) = sp.max_ticks {
                match fn_ticks {
                    None => {
                        diag.error(
                            f.span,
                            format!(
                                "E1502: tick discipline violation in '{}' — unbounded tick advancement inside loop exceeds @tick_budget(max_ticks = {}) [E1502]",
                                f.name, budget
                            ),
                        );
                    }
                    Some(actual) if actual > budget => {
                        diag.error(
                            f.span,
                            format!(
                                "E1502: tick discipline violation in '{}' — {} logical ticks exceed @tick_budget(max_ticks = {}) [E1502]",
                                f.name, actual, budget
                            ),
                        );
                    }
                    _ => {}
                }
            }

            // E1503: Observe cost budget
            if let Some(max_obs) = sp.max_observe_cost {
                let fn_obs = eff_observe.get(&fn_key).copied().unwrap_or(Some(0));
                match fn_obs {
                    None => {
                        diag.error(
                            f.span,
                            format!(
                                "E1503: observe cost violation in '{}' — unbounded chronicle observation inside loop exceeds @observe_budget(max_cost = {}) [E1503]",
                                f.name, max_obs
                            ),
                        );
                    }
                    Some(actual) if actual > max_obs => {
                        diag.error(
                            f.span,
                            format!(
                                "E1503: observe cost violation in '{}' — total observe cost {} exceeds @observe_budget(max_cost = {}) [E1503]",
                                f.name, actual, max_obs
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Entry point invoked from `check_programs_opts`.
/// Enables module-wide sealed mode when `SN_SEALED_BUILD=1`.
pub fn verify_programs_default(programs: &[Program], diag: &mut Diagnostics) {
    #[cfg(not(target_arch = "wasm32"))]
    let sealed_build = std::env::var("SN_SEALED_BUILD")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    #[cfg(target_arch = "wasm32")]
    let sealed_build = false;

    verify_programs(programs, sealed_build, diag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purity_grade_lattice_laws() {
        let all = [
            PurityGrade::Pure,
            PurityGrade::DeltaG,
            PurityGrade::DeltaL,
            PurityGrade::Unpure,
            PurityGrade::Opaque,
        ];
        for &a in &all {
            assert_eq!(a.join(a), a, "idempotence");
            assert_eq!(a.join(PurityGrade::Pure), a, "bottom identity");
            assert_eq!(a.join(PurityGrade::Opaque), PurityGrade::Opaque, "top absorption");
            for &b in &all {
                assert_eq!(a.join(b), b.join(a), "commutativity");
                for &c in &all {
                    assert_eq!(a.join(b).join(c), a.join(b.join(c)), "associativity");
                }
            }
        }
    }
}
