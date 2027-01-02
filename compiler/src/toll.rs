//! TOLL — Static Cost & Allocation Budget Verifier (`E1001`, `E1002`, `E1003`).
//!
//! Verifies compile-time `@budget(ops = N, alloc = M)` and `@noalloc`
//! annotations on SNlang functions using:
//!   1. Static loop-trip bound inference via monotonic induction variables
//!      combined with DBM and T1 Octagon `requires(...)` entry bounds.
//!   2. Zero-allocation (`@noalloc`) and bounded-allocation (`alloc = K`)
//!      enforcement across expressions, statements, branches, and loops.
//!   3. Call-graph cost closure with cycle detection (unpriced recursion),
//!      unpriced FFI (`extern`) refusal, banned blocking-op refusal, and
//!      unknown indirect-dispatch refusal (`E1001`).
//!   4. Worst-case cost aggregation (`ops`, `allocs`) checked against the
//!      declared budget (`E1002`), plus variant-budget selection (`E1003`).

use std::collections::{HashMap, HashSet};

use crate::ast::{Arg, BinOp, Expr, ExprKind, FnItem, InterpPart, Item, Program, Stmt, TollBudget, UnOp};
use crate::check::{contract_key, CheckDb, FnContractCtx};
use crate::dbm::INF;
use crate::diag::Diagnostics;
use crate::span::Span;

/// Computed static worst-case cost of a function or statement block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StaticCost {
    pub ops: u64,
    pub allocs: u64,
}

impl StaticCost {
    pub const ZERO: StaticCost = StaticCost { ops: 0, allocs: 0 };

    #[inline]
    pub fn add(self, other: StaticCost) -> StaticCost {
        StaticCost {
            ops: self.ops.saturating_add(other.ops),
            allocs: self.allocs.saturating_add(other.allocs),
        }
    }

    #[inline]
    pub fn max(self, other: StaticCost) -> StaticCost {
        StaticCost {
            ops: self.ops.max(other.ops),
            allocs: self.allocs.max(other.allocs),
        }
    }

    #[inline]
    pub fn scale(self, factor: u64) -> StaticCost {
        StaticCost {
            ops: self.ops.saturating_mul(factor),
            allocs: self.allocs.saturating_mul(factor),
        }
    }
}

/// Candidate implementation variant for `E1003` budget-aware dispatch selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CostVariant {
    pub name: String,
    pub cost: StaticCost,
}

/// Select the fastest (lowest `ops`, then lowest `allocs`) variant that fits
/// within `budget`, or return an `E1003` error if no variant fits.
pub fn select_variant_within_budget(
    site: &str,
    variants: &[CostVariant],
    budget: &TollBudget,
) -> Result<CostVariant, String> {
    let mut best: Option<&CostVariant> = None;
    for v in variants {
        let ops_ok = budget.max_ops.map(|m| v.cost.ops <= m).unwrap_or(true);
        let alloc_ok = budget.max_allocs.map(|m| v.cost.allocs <= m).unwrap_or(true);
        if ops_ok && alloc_ok {
            match best {
                None => best = Some(v),
                Some(cur)
                    if (v.cost.ops, v.cost.allocs) < (cur.cost.ops, cur.cost.allocs) =>
                {
                    best = Some(v);
                }
                _ => {}
            }
        }
    }
    best.cloned().ok_or_else(|| {
        format!(
            "E1003: no variant fits budget at '{site}' (budget ops={:?}, allocs={:?}; {} candidate(s) checked) [E1003]",
            budget.max_ops,
            budget.max_allocs,
            variants.len()
        )
    })
}


fn arg_expr(a: &Arg) -> &Expr {
    match a {
        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
    }
}

/// Builtins that perform blocking I/O or sleep (banned in TOLL-budgeted fns -> E1001).
fn is_blocking_builtin(name: &str) -> bool {
    matches!(
        name,
        "sleep_ms"
            | "time_sleep_ms"
            | "input"
            | "read_line"
            | "http_get"
            | "http_post"
            | "http_request"
            | "file_read"
            | "file_write"
            | "file_append"
            | "exec"
            | "tcp_connect"
            | "tcp_listen"
            | "tcp_accept"
            | "tcp_read"
            | "tcp_write"
    )
}

/// Builtins that allocate on the GC heap.
fn is_heap_alloc_builtin(name: &str) -> bool {
    matches!(
        name,
        "list_new"
            | "map_new"
            | "bytearray_new"
            | "str_concat"
            | "str_format"
            | "to_string"
            | "json_parse"
            | "json_stringify"
    )
}

/// Pure, O(1) non-allocating runtime/compiler builtins with known constant op cost.
fn pure_builtin_ops(name: &str) -> Option<u64> {
    match name {
        "abs" | "min" | "max" | "clamp" | "sign" | "morton_index" | "morton_x" | "morton_y"
        | "morton_get" | "morton_set" | "morton_len" | "morton_logical_len"
        | "morton_scan_get" | "hilbert_code" | "hilbert_dx" | "hilbert_dy" | "hilbert_len"
        | "hilbert_is_dirty" | "hilbert_epoch" | "lcell_value" | "lcell_len" | "read_W"
        | "read_J" | "contrib" | "sfc_path" | "time_now_ms" | "print" | "println" => Some(1),
        _ => None,
    }
}

/// Resolved integer interval `[lo, hi]` for a local variable or parameter.
#[derive(Clone, Copy, Debug)]
struct Interval {
    lo: Option<i64>,
    hi: Option<i64>,
}

impl Interval {
    fn exact(v: i64) -> Self {
        Interval {
            lo: Some(v),
            hi: Some(v),
        }
    }
    fn unknown() -> Self {
        Interval { lo: None, hi: None }
    }
}

/// Resolve an expression's static integer interval using constant folding,
/// immutable local bindings, and the function's DBM + T1 Octagon entry zone.
fn expr_interval(
    e: &Expr,
    locals: &HashMap<String, i64>,
    ctx: Option<&FnContractCtx>,
) -> Interval {
    match &e.kind {
        ExprKind::Int(v) => Interval::exact(*v),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => {
            let inner = expr_interval(expr, locals, ctx);
            Interval {
                lo: inner.hi.and_then(|h| h.checked_neg()),
                hi: inner.lo.and_then(|l| l.checked_neg()),
            }
        }
        ExprKind::Ident(name) => {
            if let Some(&v) = locals.get(name) {
                return Interval::exact(v);
            }
            if let Some(c) = ctx {
                let mut lo: Option<i64> = None;
                let mut hi: Option<i64> = None;
                if let (Some(zone), Some(&vi)) = (&c.entry_zone, c.vertices.get(&format!("p:{name}"))) {
                    let lb_neg = zone.d[zone.idx(0, vi)];
                    if lb_neg < INF {
                        lo = Some(lb_neg.saturating_neg());
                    }
                    let ub = zone.d[zone.idx(vi, 0)];
                    if ub < INF {
                        hi = Some(ub);
                    }
                }
                if let (Some(oct), Some(&vi)) = (&c.entry_octagon, c.oct_vars.get(name)) {
                    if let Some(ol) = oct.lb(vi) {
                        lo = Some(lo.map(|l| l.max(ol)).unwrap_or(ol));
                    }
                    if let Some(oh) = oct.ub(vi) {
                        hi = Some(hi.map(|h| h.min(oh)).unwrap_or(oh));
                    }
                }
                return Interval { lo, hi };
            }
            Interval::unknown()
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let a = expr_interval(lhs, locals, ctx);
            let b = expr_interval(rhs, locals, ctx);
            match op {
                BinOp::Add => Interval {
                    lo: a.lo.zip(b.lo).and_then(|(x, y)| x.checked_add(y)),
                    hi: a.hi.zip(b.hi).and_then(|(x, y)| x.checked_add(y)),
                },
                BinOp::Sub => Interval {
                    lo: a.lo.zip(b.hi).and_then(|(x, y)| x.checked_sub(y)),
                    hi: a.hi.zip(b.lo).and_then(|(x, y)| x.checked_sub(y)),
                },
                _ => Interval::unknown(),
            }
        }
        _ => Interval::unknown(),
    }
}

/// Find a constant monotonic step `var = var + step` (positive) or `var = var - step`
/// (negative) inside `body`, ensuring `var` is mutated ONLY by that unconditional step
/// at top level of `body` (no conflicting assignments or nested mutations).
fn find_loop_step(body: &[Stmt], var: &str) -> Option<i64> {
    let mut total_step: i64 = 0;
    let mut found = false;
    for s in body {
        match s {
            Stmt::Assign { target, value, .. } => {
                if let ExprKind::Ident(n) = &target.kind {
                    if n == var {
                        match &value.kind {
                            ExprKind::Binary {
                                op: BinOp::Add,
                                lhs,
                                rhs,
                            } => {
                                if matches!(&lhs.kind, ExprKind::Ident(ln) if ln == var) {
                                    if let ExprKind::Int(k) = rhs.kind {
                                        total_step = total_step.checked_add(k)?;
                                        found = true;
                                        continue;
                                    }
                                }
                                if matches!(&rhs.kind, ExprKind::Ident(rn) if rn == var) {
                                    if let ExprKind::Int(k) = lhs.kind {
                                        total_step = total_step.checked_add(k)?;
                                        found = true;
                                        continue;
                                    }
                                }
                                return None;
                            }
                            ExprKind::Binary {
                                op: BinOp::Sub,
                                lhs,
                                rhs,
                            } => {
                                if matches!(&lhs.kind, ExprKind::Ident(ln) if ln == var) {
                                    if let ExprKind::Int(k) = rhs.kind {
                                        total_step = total_step.checked_sub(k)?;
                                        found = true;
                                        continue;
                                    }
                                }
                                return None;
                            }
                            _ => return None,
                        }
                    }
                }
            }
            Stmt::If {
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                if stmts_mutate_var(then_body, var)
                    || else_ifs.iter().any(|(_, b)| stmts_mutate_var(b, var))
                    || else_body.as_ref().map(|eb| stmts_mutate_var(eb, var)).unwrap_or(false)
                {
                    return None;
                }
            }
            Stmt::While { body: inner, .. }
            | Stmt::ForCount { body: inner, .. }
            | Stmt::ForIn { body: inner, .. }
            | Stmt::Wave { body: inner, .. }
            | Stmt::NurseryBlock { body: inner, .. } => {
                if stmts_mutate_var(inner, var) {
                    return None;
                }
            }
            _ => {}
        }
    }
    if found && total_step != 0 {
        Some(total_step)
    } else {
        None
    }
}

fn stmts_mutate_var(stmts: &[Stmt], var: &str) -> bool {
    for s in stmts {
        match s {
            Stmt::Assign { target, .. } => {
                if matches!(&target.kind, ExprKind::Ident(n) if n == var) {
                    return true;
                }
            }
            Stmt::If {
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                if stmts_mutate_var(then_body, var)
                    || else_ifs.iter().any(|(_, b)| stmts_mutate_var(b, var))
                    || else_body.as_ref().map(|eb| stmts_mutate_var(eb, var)).unwrap_or(false)
                {
                    return true;
                }
            }
            Stmt::While { body, .. }
            | Stmt::ForCount { body, .. }
            | Stmt::ForIn { body, .. }
            | Stmt::Wave { body, .. }
            | Stmt::NurseryBlock { body, .. } => {
                if stmts_mutate_var(body, var) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Infer an upper bound on `while (cond) { body }` trip count using a linear
/// ranking function over an induction variable + DBM/Octagon entry bounds.
fn infer_while_trips(
    cond: &Expr,
    body: &[Stmt],
    locals: &HashMap<String, i64>,
    ctx: Option<&FnContractCtx>,
) -> Option<u64> {
    let ExprKind::Binary { op, lhs, rhs } = &cond.kind else {
        return None;
    };
    let ExprKind::Ident(var) = &lhs.kind else {
        return None;
    };
    let step = find_loop_step(body, var)?;
    let init = expr_interval(lhs, locals, ctx);
    let limit = expr_interval(rhs, locals, ctx);

    match op {
        BinOp::Lt if step > 0 => {
            let lo = init.lo?;
            let hi = limit.hi?;
            if hi <= lo {
                return Some(0);
            }
            let diff = hi.checked_sub(lo)? as u64;
            let s = step as u64;
            Some(diff.div_ceil(s))
        }
        BinOp::Le if step > 0 => {
            let lo = init.lo?;
            let hi = limit.hi?;
            if hi < lo {
                return Some(0);
            }
            let diff = hi.checked_sub(lo)? as u64;
            let s = step as u64;
            Some(diff / s + 1)
        }
        BinOp::Gt if step < 0 => {
            let hi = init.hi?;
            let lo = limit.lo?;
            if hi <= lo {
                return Some(0);
            }
            let diff = hi.checked_sub(lo)? as u64;
            let s = (-step) as u64;
            Some(diff.div_ceil(s))
        }
        BinOp::Ge if step < 0 => {
            let hi = init.hi?;
            let lo = limit.lo?;
            if hi < lo {
                return Some(0);
            }
            let diff = hi.checked_sub(lo)? as u64;
            let s = (-step) as u64;
            Some(diff / s + 1)
        }
        _ => None,
    }
}

/// Per-program TOLL verifier state.
struct TollVerifier<'a> {
    db: &'a CheckDb,
    fns: HashMap<String, (u32, &'a FnItem)>,
    externs: HashSet<String>,
    memo: HashMap<String, StaticCost>,
    visiting: HashSet<String>,
    diag: &'a mut Diagnostics,
}

impl<'a> TollVerifier<'a> {
    fn new(programs: &'a [Program], db: &'a CheckDb, diag: &'a mut Diagnostics) -> Self {
        let mut fns = HashMap::new();
        let mut externs = HashSet::new();
        for p in programs {
            for item in &p.items {
                match item {
                    Item::Fn(f) => {
                        fns.insert(f.name.clone(), (f.span.file, f));
                    }
                    Item::Extern(eb) => {
                        for ef in &eb.funcs {
                            externs.insert(ef.name.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        TollVerifier {
            db,
            fns,
            externs,
            memo: HashMap::new(),
            visiting: HashSet::new(),
            diag,
        }
    }

    fn verify_all(&mut self, programs: &'a [Program]) {
        let mut budgeted: Vec<(u32, &'a FnItem, TollBudget)> = Vec::new();
        for p in programs {
            for item in &p.items {
                if let Item::Fn(f) = item {
                    if let Some(b) = &f.budget {
                        budgeted.push((f.span.file, f, b.clone()));
                    }
                }
            }
        }
        for (file, f, budget) in budgeted {
            let zero_alloc = budget.max_allocs == Some(0);
            let cost = self.analyze_fn(&f.name, file, f, zero_alloc);
            if let Some(max_ops) = budget.max_ops {
                if cost.ops > max_ops {
                    self.diag.error(
                        f.span,
                        format!(
                            "E1002: budget overdraft in '{}' — computed {} ops exceeds declared @budget(ops = {}) [E1002]",
                            f.name, cost.ops, max_ops
                        ),
                    );
                }
            }
            if let Some(max_allocs) = budget.max_allocs {
                if max_allocs > 0 && cost.allocs > max_allocs {
                    self.diag.error(
                        f.span,
                        format!(
                            "E1002: allocation budget overdraft in '{}' — computed {} heap alloc(s) exceeds declared @budget(alloc = {}) [E1002]",
                            f.name, cost.allocs, max_allocs
                        ),
                    );
                }
            }
        }
    }

    fn analyze_fn(
        &mut self,
        name: &str,
        file: u32,
        f: &'a FnItem,
        zero_alloc: bool,
    ) -> StaticCost {
        if let Some(&cached) = self.memo.get(name) {
            if zero_alloc && cached.allocs > 0 {
                self.diag.error(
                    f.span,
                    format!(
                        "E1001: closure-breaker — call to '{}' performs {} heap allocation(s) inside a 0-alloc region [E1001]",
                        name, cached.allocs
                    ),
                );
            }
            return cached;
        }
        if !self.visiting.insert(name.to_string()) {
            self.diag.error(
                f.span,
                format!(
                    "E1001: closure-breaker — unpriced recursion cycle involving '{}' [E1001]",
                    name
                ),
            );
            return StaticCost::ZERO;
        }
        let ckey = contract_key(file, None, name);
        let ctx = self.db.fn_contract_ctx.get(&ckey);
        let mut locals: HashMap<String, i64> = HashMap::new();
        let cost = self.analyze_stmts(&f.body, &mut locals, ctx, zero_alloc);
        self.visiting.remove(name);
        self.memo.insert(name.to_string(), cost);
        cost
    }

    fn analyze_stmts(
        &mut self,
        stmts: &[Stmt],
        locals: &mut HashMap<String, i64>,
        ctx: Option<&FnContractCtx>,
        zero_alloc: bool,
    ) -> StaticCost {
        let mut total = StaticCost::ZERO;
        for s in stmts {
            let c = self.analyze_stmt(s, locals, ctx, zero_alloc);
            total = total.add(c);
        }
        total
    }

    fn analyze_stmt(
        &mut self,
        stmt: &Stmt,
        locals: &mut HashMap<String, i64>,
        ctx: Option<&FnContractCtx>,
        zero_alloc: bool,
    ) -> StaticCost {
        match stmt {
            Stmt::Decl { names, value, .. } => {
                let c = value
                    .as_ref()
                    .map(|e| self.analyze_expr(e, locals, ctx, zero_alloc))
                    .unwrap_or(StaticCost::ZERO);
                if names.len() == 1 {
                    let name = &names[0];
                    if let Some(e) = value {
                        let iv = expr_interval(e, locals, ctx);
                        if let (Some(lo), Some(hi)) = (iv.lo, iv.hi) {
                            if lo == hi {
                                locals.insert(name.clone(), lo);
                            } else {
                                locals.remove(name);
                            }
                        } else {
                            locals.remove(name);
                        }
                    }
                }
                c.add(StaticCost { ops: 1, allocs: 0 })
            }
            Stmt::Assign { target, value, .. } => {
                let c = self.analyze_expr(value, locals, ctx, zero_alloc);
                if let ExprKind::Ident(n) = &target.kind {
                    locals.remove(n);
                }
                c.add(StaticCost { ops: 1, allocs: 0 })
            }
            Stmt::Return { value, .. } => {
                let c = value
                    .as_ref()
                    .map(|e| self.analyze_expr(e, locals, ctx, zero_alloc))
                    .unwrap_or(StaticCost::ZERO);
                c.add(StaticCost { ops: 1, allocs: 0 })
            }
            Stmt::Expr(e) => self.analyze_expr(e, locals, ctx, zero_alloc),
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                let mut cond_cost = self.analyze_expr(cond, locals, ctx, zero_alloc);
                let mut l1 = locals.clone();
                let mut branch_max = self.analyze_stmts(then_body, &mut l1, ctx, zero_alloc);
                for (eic, eib) in else_ifs {
                    cond_cost = cond_cost.add(self.analyze_expr(eic, locals, ctx, zero_alloc));
                    let mut li = locals.clone();
                    let bc = self.analyze_stmts(eib, &mut li, ctx, zero_alloc);
                    branch_max = branch_max.max(bc);
                }
                if let Some(eb) = else_body {
                    let mut l2 = locals.clone();
                    let ec = self.analyze_stmts(eb, &mut l2, ctx, zero_alloc);
                    branch_max = branch_max.max(ec);
                }
                // Conservatively drop mutated locals across branches
                for k in locals.keys().cloned().collect::<Vec<_>>() {
                    if stmts_mutate_var(then_body, &k)
                        || else_ifs.iter().any(|(_, b)| stmts_mutate_var(b, &k))
                        || else_body.as_ref().map(|eb| stmts_mutate_var(eb, &k)).unwrap_or(false)
                    {
                        locals.remove(&k);
                    }
                }
                cond_cost.add(branch_max)
            }
            Stmt::While { cond, body, span } => {
                let trips = match infer_while_trips(cond, body, locals, ctx) {
                    Some(t) => t,
                    None => {
                        self.diag.error(
                            *span,
                            "E1001: closure-breaker — unproven loop trip bound in budgeted function (add a constant/contract-bounded monotonic induction variable) [E1001]",
                        );
                        0
                    }
                };
                let cc = self.analyze_expr(cond, locals, ctx, zero_alloc);
                let mut inner_locals = locals.clone();
                for k in inner_locals.keys().cloned().collect::<Vec<_>>() {
                    if stmts_mutate_var(body, &k) {
                        inner_locals.remove(&k);
                        locals.remove(&k);
                    }
                }
                let bc = self.analyze_stmts(body, &mut inner_locals, ctx, zero_alloc);
                cc.add(bc.add(cc).scale(trips))
            }
            Stmt::ForCount {
                init,
                cond,
                step,
                body,
                span,
            } => {
                let mut loop_locals = locals.clone();
                let ic = self.analyze_stmt(init, &mut loop_locals, ctx, zero_alloc);
                let mut combined = body.clone();
                combined.push((**step).clone());
                let trips = match infer_while_trips(cond, &combined, &loop_locals, ctx) {
                    Some(t) => t,
                    None => {
                        self.diag.error(
                            *span,
                            "E1001: closure-breaker — unproven for-loop trip bound in budgeted function [E1001]",
                        );
                        0
                    }
                };
                let cc = self.analyze_expr(cond, &loop_locals, ctx, zero_alloc);
                for k in loop_locals.keys().cloned().collect::<Vec<_>>() {
                    if stmts_mutate_var(&combined, &k) {
                        loop_locals.remove(&k);
                        locals.remove(&k);
                    }
                }
                let bc = self.analyze_stmts(body, &mut loop_locals, ctx, zero_alloc);
                let sc = self.analyze_stmt(step, &mut loop_locals, ctx, zero_alloc);
                ic.add(cc).add(bc.add(sc).add(cc).scale(trips))
            }
            Stmt::ForIn { iter, body, span, .. } => {
                let ic = self.analyze_expr(iter, locals, ctx, zero_alloc);
                let trips = match &iter.kind {
                    ExprKind::List(items) => items.len() as u64,
                    _ => {
                        self.diag.error(
                            *span,
                            "E1001: closure-breaker — unproven for-in loop trip bound in budgeted function [E1001]",
                        );
                        0
                    }
                };
                let mut inner_locals = locals.clone();
                for k in inner_locals.keys().cloned().collect::<Vec<_>>() {
                    if stmts_mutate_var(body, &k) {
                        inner_locals.remove(&k);
                        locals.remove(&k);
                    }
                }
                let bc = self.analyze_stmts(body, &mut inner_locals, ctx, zero_alloc);
                ic.add(bc.scale(trips))
            }
            Stmt::New {
                heap, args, span, ..
            } => {
                let mut c = if *heap {
                    self.record_heap_alloc(*span, "`new` heap allocation", zero_alloc)
                } else {
                    StaticCost { ops: 1, allocs: 0 }
                };
                for a in args {
                    c = c.add(self.analyze_expr(arg_expr(a), locals, ctx, zero_alloc));
                }
                c
            }
            Stmt::Wave { tile, body, span, .. } => {
                let trips = if let Some(tr) = tile {
                    let lo = expr_interval(&tr.lo, locals, ctx);
                    let hi = expr_interval(&tr.hi, locals, ctx);
                    match (lo.lo, hi.hi) {
                        (Some(l), Some(h)) if h >= l => (h - l) as u64,
                        (Some(l), Some(h)) if h < l => 0,
                        _ => {
                            self.diag.error(
                                *span,
                                "E1001: closure-breaker — unproven wave tile range bound in budgeted function [E1001]",
                            );
                            0
                        }
                    }
                } else {
                    1
                };
                let mut inner_locals = locals.clone();
                let bc = self.analyze_stmts(body, &mut inner_locals, ctx, zero_alloc);
                bc.scale(trips)
            }
            Stmt::Stop(_) | Stmt::Skip(_) => StaticCost { ops: 1, allocs: 0 },
            _ => StaticCost { ops: 1, allocs: 0 },
        }
    }

    fn record_heap_alloc(&mut self, span: Span, what: &str, zero_alloc: bool) -> StaticCost {
        if zero_alloc {
            self.diag.error(
                span,
                format!(
                    "E1001: closure-breaker — heap allocation ({what}) inside a 0-alloc region [E1001]"
                ),
            );
        }
        StaticCost { ops: 1, allocs: 1 }
    }

    fn analyze_expr(
        &mut self,
        expr: &Expr,
        locals: &HashMap<String, i64>,
        ctx: Option<&FnContractCtx>,
        zero_alloc: bool,
    ) -> StaticCost {
        match &expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Dec { .. }
            | ExprKind::Bool(_)
            | ExprKind::Str(_)
            | ExprKind::None
            | ExprKind::Ident(_)
            | ExprKind::Self_ => StaticCost::ZERO,
            ExprKind::Unary { expr: inner, .. } => self
                .analyze_expr(inner, locals, ctx, zero_alloc)
                .add(StaticCost { ops: 1, allocs: 0 }),
            ExprKind::Binary { lhs, rhs, .. } => {
                let lc = self.analyze_expr(lhs, locals, ctx, zero_alloc);
                let rc = self.analyze_expr(rhs, locals, ctx, zero_alloc);
                lc.add(rc).add(StaticCost { ops: 1, allocs: 0 })
            }
            ExprKind::List(items) => {
                let mut c = self.record_heap_alloc(expr.span, "list literal", zero_alloc);
                for it in items {
                    c = c.add(self.analyze_expr(it, locals, ctx, zero_alloc));
                }
                c
            }
            ExprKind::Map(pairs) => {
                let mut c = self.record_heap_alloc(expr.span, "map literal", zero_alloc);
                for (k, v) in pairs {
                    c = c.add(self.analyze_expr(k, locals, ctx, zero_alloc));
                    c = c.add(self.analyze_expr(v, locals, ctx, zero_alloc));
                }
                c
            }
            ExprKind::Interpolate { parts } => {
                let mut c = self.record_heap_alloc(expr.span, "string interpolation", zero_alloc);
                for part in parts {
                    if let InterpPart::Expr(e) = part {
                        c = c.add(self.analyze_expr(e, locals, ctx, zero_alloc));
                    }
                }
                c
            }
            ExprKind::Index { base, index } => {
                let tc = self.analyze_expr(base, locals, ctx, zero_alloc);
                let ic = self.analyze_expr(index, locals, ctx, zero_alloc);
                tc.add(ic).add(StaticCost { ops: 1, allocs: 0 })
            }
            ExprKind::Member { base, .. } => self
                .analyze_expr(base, locals, ctx, zero_alloc)
                .add(StaticCost { ops: 1, allocs: 0 }),
            ExprKind::Call { callee, args, .. } => {
                let mut arg_cost = StaticCost::ZERO;
                for a in args {
                    arg_cost = arg_cost.add(self.analyze_expr(arg_expr(a), locals, ctx, zero_alloc));
                }
                match &callee.kind {
                    ExprKind::Ident(name) => {
                        if is_blocking_builtin(name) {
                            self.diag.error(
                                expr.span,
                                format!(
                                    "E1001: closure-breaker — banned blocking operation '{name}' inside budgeted function [E1001]"
                                ),
                            );
                            return arg_cost.add(StaticCost { ops: 1, allocs: 0 });
                        }
                        if self.externs.contains(name) {
                            self.diag.error(
                                expr.span,
                                format!(
                                    "E1001: closure-breaker — unpriced FFI call to extern '{name}' inside budgeted function [E1001]"
                                ),
                            );
                            return arg_cost.add(StaticCost { ops: 1, allocs: 0 });
                        }
                        if is_heap_alloc_builtin(name) {
                            let ac = self.record_heap_alloc(expr.span, name, zero_alloc);
                            return arg_cost.add(ac);
                        }
                        if let Some(ops) = pure_builtin_ops(name) {
                            return arg_cost.add(StaticCost { ops, allocs: 0 });
                        }
                        if let Some(&(f_file, f_item)) = self.fns.get(name) {
                            let fc = self.analyze_fn(name, f_file, f_item, zero_alloc);
                            return arg_cost.add(fc).add(StaticCost { ops: 1, allocs: 0 });
                        }
                        if self.db.records.contains_key(name) {
                            return arg_cost.add(StaticCost { ops: 1, allocs: 0 });
                        }
                        if self.db.blueprints.contains_key(name) {
                            let ac = self.record_heap_alloc(expr.span, name, zero_alloc);
                            return arg_cost.add(ac);
                        }
                        // Calling a local variable / closure parameter => unknown indirect dispatch
                        self.diag.error(
                            expr.span,
                            format!(
                                "E1001: closure-breaker — unknown indirect dispatch to '{name}' inside budgeted function [E1001]"
                            ),
                        );
                        arg_cost.add(StaticCost { ops: 1, allocs: 0 })
                    }
                    ExprKind::Member { base, name } => {
                        let bc = self.analyze_expr(base, locals, ctx, zero_alloc);
                        let base_and_args = bc.add(arg_cost);
                        match name.as_str() {
                            // O(1) pure non-allocating built-in collection/string queries
                            "length" | "len" | "is_empty" | "get" | "first" | "last" | "pop"
                            | "clear" | "has" | "contains_key" | "byte_at" | "char_at" => {
                                base_and_args.add(StaticCost { ops: 1, allocs: 0 })
                            }
                            // Built-in methods that may allocate or grow heap buffers
                            "push" | "append" | "insert" | "put" | "clone" | "copy"
                            | "concat" | "slice" | "split" | "join" | "to_upper"
                            | "to_lower" | "trim" | "replace" | "substring" => {
                                let ac = self.record_heap_alloc(
                                    expr.span,
                                    &format!("method '.{name}()'"),
                                    zero_alloc,
                                );
                                base_and_args.add(ac)
                            }
                            _ => {
                                self.diag.error(
                                    expr.span,
                                    format!(
                                        "E1001: closure-breaker — unknown method dispatch '.{name}()' inside budgeted function [E1001]"
                                    ),
                                );
                                base_and_args.add(StaticCost { ops: 1, allocs: 0 })
                            }
                        }
                    }
                    _ => {
                        self.diag.error(
                            expr.span,
                            "E1001: closure-breaker — unknown indirect dispatch inside budgeted function [E1001]",
                        );
                        arg_cost.add(StaticCost { ops: 1, allocs: 0 })
                    }
                }
            }
            _ => StaticCost { ops: 1, allocs: 0 },
        }
    }
}

/// Entry point invoked from `check_programs_opts`: verifies every `@budget(...)`
/// and `@noalloc` function across `programs`.
pub fn verify_programs(programs: &[Program], db: &CheckDb, diag: &mut Diagnostics) {
    let mut verifier = TollVerifier::new(programs, db, diag);
    verifier.verify_all(programs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_selection_picks_cheapest_fitting_or_e1003() {
        let variants = vec![
            CostVariant {
                name: "dense_exact".into(),
                cost: StaticCost { ops: 500, allocs: 2 },
            },
            CostVariant {
                name: "fast_lane".into(),
                cost: StaticCost { ops: 120, allocs: 0 },
            },
            CostVariant {
                name: "bruteforce".into(),
                cost: StaticCost { ops: 9000, allocs: 0 },
            },
        ];
        let b_ok = TollBudget {
            max_ops: Some(200),
            max_allocs: Some(0),
        };
        let picked = select_variant_within_budget("sort_step", &variants, &b_ok).unwrap();
        assert_eq!(picked.name, "fast_lane");

        let b_tight = TollBudget {
            max_ops: Some(50),
            max_allocs: Some(0),
        };
        let err = select_variant_within_budget("sort_step", &variants, &b_tight).unwrap_err();
        assert!(err.contains("E1003"), "expected E1003, got: {err}");
    }
}
