//! WARRANT — Static Origin, Taint, Exfiltration, Grant & Implicit-Flow Verifier
//! (`E0901`, `E0902`, `E0903`, `E0904`).
//!
//! Implements a finite-height Denning / Sabelfeld-Myers product lattice:
//!   L = OriginBitset x Confidentiality
//! with:
//!   - Intraprocedural fixed-point iteration over branches and loops
//!   - Interprocedural call-graph propagation for return labels & transitive grants
//!   - Explicit endorsement (`@sanitize`) and declassification (`@declassify`)
//!   - Capability grant checking (`@grant(...)`, `@sandbox`) -> E0903
//!   - Integrity sink checking (taint -> exec / @sink) -> E0901
//!   - Confidentiality exfiltration checking (secret -> print/net/fs/exec/@sink) -> E0902
//!   - Implicit-flow PC-taint advisory (secret branch -> public write/sink) -> E0904

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::{Arg, Expr, ExprKind, FnItem, InterpPart, Item, Program, Stmt};
use crate::diag::Diagnostics;
use crate::span::Span;

// ---- Origin bitmask (integrity / taint lattice) ----
pub const ORIGIN_TRUSTED: u8 = 0;
pub const ORIGIN_USER: u8 = 1 << 0;
pub const ORIGIN_NET: u8 = 1 << 1;
pub const ORIGIN_FILE: u8 = 1 << 2;
pub const ORIGIN_ENV: u8 = 1 << 3;
pub const ORIGIN_ANY_UNTRUSTED: u8 = ORIGIN_USER | ORIGIN_NET | ORIGIN_FILE | ORIGIN_ENV;

// ---- Confidentiality level (secrecy lattice) ----
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Conf {
    #[default]
    Public = 0,
    Internal = 1,
    Secret = 2,
}

impl Conf {
    #[inline]
    pub fn join(self, other: Conf) -> Conf {
        if self >= other { self } else { other }
    }
}

/// Product security label: untrusted origin bits + confidentiality level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SecLabel {
    pub origins: u8,
    pub conf: Conf,
}

impl SecLabel {
    pub const CLEAN: SecLabel = SecLabel {
        origins: ORIGIN_TRUSTED,
        conf: Conf::Public,
    };

    pub const SECRET: SecLabel = SecLabel {
        origins: ORIGIN_TRUSTED,
        conf: Conf::Secret,
    };

    #[inline]
    pub fn join(self, other: SecLabel) -> SecLabel {
        SecLabel {
            origins: self.origins | other.origins,
            conf: self.conf.join(other.conf),
        }
    }

    #[inline]
    pub fn is_tainted(self) -> bool {
        (self.origins & ORIGIN_ANY_UNTRUSTED) != 0
    }

    #[inline]
    pub fn is_secret(self) -> bool {
        self.conf == Conf::Secret
    }

    pub fn format_origins(self) -> String {
        let mut parts = Vec::new();
        if (self.origins & ORIGIN_USER) != 0 { parts.push("user"); }
        if (self.origins & ORIGIN_NET) != 0 { parts.push("net"); }
        if (self.origins & ORIGIN_FILE) != 0 { parts.push("file"); }
        if (self.origins & ORIGIN_ENV) != 0 { parts.push("env"); }
        if parts.is_empty() {
            "trusted".to_string()
        } else {
            parts.join("|")
        }
    }
}

pub fn parse_origin_tag(tag: &str) -> Option<SecLabel> {
    match tag {
        "trusted" | "clean" => Some(SecLabel::CLEAN),
        "user" => Some(SecLabel { origins: ORIGIN_USER, conf: Conf::Public }),
        "net" => Some(SecLabel { origins: ORIGIN_NET, conf: Conf::Public }),
        "file" | "fs" => Some(SecLabel { origins: ORIGIN_FILE, conf: Conf::Public }),
        "env" => Some(SecLabel { origins: ORIGIN_ENV, conf: Conf::Public }),
        "internal" => Some(SecLabel { origins: ORIGIN_TRUSTED, conf: Conf::Internal }),
        "secret" | "confidential" => Some(SecLabel::SECRET),
        _ => None,
    }
}

fn builtin_source_label(name: &str) -> Option<SecLabel> {
    match name {
        "input" | "read_line" => Some(SecLabel { origins: ORIGIN_USER, conf: Conf::Public }),
        "http_get" | "http_post" | "http_request" | "tcp_read" => {
            Some(SecLabel { origins: ORIGIN_NET, conf: Conf::Public })
        }
        "file_read" => Some(SecLabel { origins: ORIGIN_FILE, conf: Conf::Public }),
        "env_get" => Some(SecLabel { origins: ORIGIN_ENV, conf: Conf::Public }),
        _ => None,
    }
}

fn builtin_required_grant(name: &str) -> Option<&'static str> {
    match name {
        "exec" => Some("exec"),
        "http_get" | "http_post" | "http_request" | "tcp_connect" | "tcp_listen"
        | "tcp_accept" | "tcp_read" | "tcp_write" => Some("net"),
        "file_read" | "file_write" | "file_append" => Some("fs"),
        "env_get" => Some("env"),
        _ => None,
    }
}

/// Returns `(checks_taint, checks_secret)` for built-in sinks.
fn builtin_sink_policy(name: &str) -> Option<(bool, bool)> {
    match name {
        // exec: both command-injection (taint) and secret exfiltration
        "exec" => Some((true, true)),
        // file_write / file_append: path/data taint + secret exfiltration
        "file_write" | "file_append" => Some((false, true)),
        // network & stdout exfiltration sinks
        "print" | "http_get" | "http_post" | "http_request" | "tcp_write" => Some((false, true)),
        _ => None,
    }
}

/// Returns `(checks_taint, checks_secret)` for user-declared `@sink("...")`.
fn custom_sink_policy(kind: &str) -> (bool, bool) {
    match kind {
        "exec" | "sql" | "trusted" => (true, true),
        "fs" => (true, true),
        "net" | "log" | "exfil" => (false, true),
        _ => (true, true),
    }
}

fn arg_expr(a: &Arg) -> &Expr {
    match a {
        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
    }
}

/// Interprocedural summary for each function.
#[derive(Clone, Debug, Default)]
struct FnSummary {
    /// Intrinsic return label (from sources / @origin inside the function).
    intrinsic_ret: SecLabel,
    /// Whether parameter `i` flows to the return value.
    param_to_ret: Vec<bool>,
    /// All capability grants transitively required by this function.
    required_grants: BTreeSet<String>,
    /// Direct callees (user function names).
    callees: BTreeSet<String>,
}

struct WarrantVerifier<'a> {
    fns: HashMap<String, &'a FnItem>,
    externs: HashSet<String>,
    summaries: HashMap<String, FnSummary>,
    diag: &'a mut Diagnostics,
}

impl<'a> WarrantVerifier<'a> {
    fn new(programs: &'a [Program], diag: &'a mut Diagnostics) -> Self {
        let mut fns = HashMap::new();
        let mut externs = HashSet::new();
        for p in programs {
            for item in &p.items {
                match item {
                    Item::Fn(f) => {
                        fns.insert(f.name.clone(), f);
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
        WarrantVerifier {
            fns,
            externs,
            summaries: HashMap::new(),
            diag,
        }
    }

    fn verify_all(&mut self, programs: &'a [Program]) {
        // Phase 1: Collect direct grants, callees, and intrinsic return labels.
        for (&ref name, &f) in &self.fns {
            let mut sum = FnSummary {
                intrinsic_ret: SecLabel::CLEAN,
                param_to_ret: vec![false; f.params.len()],
                required_grants: BTreeSet::new(),
                callees: BTreeSet::new(),
            };
            if let Some(w) = &f.warrant {
                if let Some(tag) = &w.return_origin {
                    if let Some(lbl) = parse_origin_tag(tag) {
                        sum.intrinsic_ret = sum.intrinsic_ret.join(lbl);
                    }
                }
            }
            self.collect_direct_effects(&f.body, &mut sum);
            self.summaries.insert(name.clone(), sum);
        }

        // Phase 2: Fixed-point propagation of transitive required_grants across call graph.
        loop {
            let mut changed = false;
            let names: Vec<String> = self.summaries.keys().cloned().collect();
            for name in &names {
                let callees: Vec<String> = self.summaries[name].callees.iter().cloned().collect();
                let mut added: Vec<String> = Vec::new();
                for callee in &callees {
                    if let Some(csum) = self.summaries.get(callee) {
                        for g in &csum.required_grants {
                            if !self.summaries[name].required_grants.contains(g) {
                                added.push(g.clone());
                            }
                        }
                    }
                }
                if !added.is_empty() {
                    let s = self.summaries.get_mut(name).unwrap();
                    for g in added {
                        s.required_grants.insert(g);
                    }
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // Phase 3: Compute return label summaries (one pass after grant closure, plus fixed point).
        for _ in 0..4 {
            let mut changed = false;
            let fns_list: Vec<(String, &'a FnItem)> =
                self.fns.iter().map(|(k, &v)| (k.clone(), v)).collect();
            for (name, f) in fns_list {
                let (ret_lbl, p2r) = self.compute_return_summary(f);
                let sum = self.summaries.get_mut(&name).unwrap();
                let new_ret = sum.intrinsic_ret.join(ret_lbl);
                if new_ret != sum.intrinsic_ret || p2r != sum.param_to_ret {
                    sum.intrinsic_ret = new_ret;
                    sum.param_to_ret = p2r;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // Phase 4: Check every function for E0901, E0902, E0903, E0904.
        for p in programs {
            for item in &p.items {
                if let Item::Fn(f) = item {
                    self.check_fn(f);
                }
            }
        }
    }

    fn collect_direct_effects(&self, stmts: &[Stmt], sum: &mut FnSummary) {
        for s in stmts {
            match s {
                Stmt::Decl { value, .. } => {
                    if let Some(e) = value {
                        self.collect_expr_effects(e, sum);
                    }
                }
                Stmt::Assign { target, value, .. } => {
                    self.collect_expr_effects(target, sum);
                    self.collect_expr_effects(value, sum);
                }
                Stmt::Return { value, .. } => {
                    if let Some(e) = value {
                        self.collect_expr_effects(e, sum);
                    }
                }
                Stmt::Expr(e) => self.collect_expr_effects(e, sum),
                Stmt::If {
                    cond,
                    then_body,
                    else_ifs,
                    else_body,
                    ..
                } => {
                    self.collect_expr_effects(cond, sum);
                    self.collect_direct_effects(then_body, sum);
                    for (c, b) in else_ifs {
                        self.collect_expr_effects(c, sum);
                        self.collect_direct_effects(b, sum);
                    }
                    if let Some(eb) = else_body {
                        self.collect_direct_effects(eb, sum);
                    }
                }
                Stmt::While { cond, body, .. } => {
                    self.collect_expr_effects(cond, sum);
                    self.collect_direct_effects(body, sum);
                }
                Stmt::ForCount {
                    init,
                    cond,
                    step,
                    body,
                    ..
                } => {
                    self.collect_direct_effects(&[(**init).clone()], sum);
                    self.collect_expr_effects(cond, sum);
                    self.collect_direct_effects(&[(**step).clone()], sum);
                    self.collect_direct_effects(body, sum);
                }
                Stmt::ForIn { iter, body, .. } => {
                    self.collect_expr_effects(iter, sum);
                    self.collect_direct_effects(body, sum);
                }
                Stmt::Wave { body, .. }
                | Stmt::NurseryBlock { body, .. }
                | Stmt::Region { body, .. }
                | Stmt::Defer { body, .. }
                | Stmt::ErrDefer { body, .. } => {
                    self.collect_direct_effects(body, sum);
                }
                Stmt::New { args, .. } => {
                    for a in args {
                        self.collect_expr_effects(arg_expr(a), sum);
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_expr_effects(&self, expr: &Expr, sum: &mut FnSummary) {
        match &expr.kind {
            ExprKind::Unary { expr: inner, .. } => self.collect_expr_effects(inner, sum),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.collect_expr_effects(lhs, sum);
                self.collect_expr_effects(rhs, sum);
            }
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                for it in items {
                    self.collect_expr_effects(it, sum);
                }
            }
            ExprKind::Map(pairs) => {
                for (k, v) in pairs {
                    self.collect_expr_effects(k, sum);
                    self.collect_expr_effects(v, sum);
                }
            }
            ExprKind::Interpolate { parts } => {
                for part in parts {
                    if let InterpPart::Expr(e) = part {
                        self.collect_expr_effects(e, sum);
                    }
                }
            }
            ExprKind::Index { base, index } => {
                self.collect_expr_effects(base, sum);
                self.collect_expr_effects(index, sum);
            }
            ExprKind::Member { base, .. } => self.collect_expr_effects(base, sum),
            ExprKind::Call { callee, args, .. } => {
                for a in args {
                    self.collect_expr_effects(arg_expr(a), sum);
                }
                if let ExprKind::Ident(name) = &callee.kind {
                    if let Some(g) = builtin_required_grant(name) {
                        sum.required_grants.insert(g.to_string());
                    }
                    if self.externs.contains(name) {
                        sum.required_grants.insert("ffi".to_string());
                    }
                    if self.fns.contains_key(name) {
                        sum.callees.insert(name.clone());
                    }
                } else {
                    self.collect_expr_effects(callee, sum);
                }
            }
            _ => {}
        }
    }

    /// Lightweight dry-run to determine return label and param-to-return flow.
    fn compute_return_summary(&self, f: &FnItem) -> (SecLabel, Vec<bool>) {
        let mut env: HashMap<String, (SecLabel, u64)> = HashMap::new();
        for (idx, p) in f.params.iter().enumerate() {
            let mut lbl = SecLabel::CLEAN;
            if let Some(w) = &f.warrant {
                if let Some(tag) = w.param_origins.get(&p.name) {
                    if let Some(pl) = parse_origin_tag(tag) {
                        lbl = lbl.join(pl);
                    }
                }
            }
            let mask = if idx < 64 { 1u64 << idx } else { 0 };
            env.insert(p.name.clone(), (lbl, mask));
        }
        let mut ret_lbl = SecLabel::CLEAN;
        let mut ret_mask = 0u64;
        self.dry_stmts(&f.body, &mut env, &mut ret_lbl, &mut ret_mask);

        if let Some(w) = &f.warrant {
            if let Some(tag) = &w.return_origin {
                if let Some(ol) = parse_origin_tag(tag) {
                    ret_lbl = ret_lbl.join(ol);
                }
            }
            if w.is_sanitize {
                ret_lbl.origins = ORIGIN_TRUSTED;
                // Endorsement stops taint propagation from params, though confidentiality remains
            }
            if w.is_declassify {
                ret_lbl.conf = Conf::Public;
            }
        }
        let mut p2r = vec![false; f.params.len()];
        for (idx, slot) in p2r.iter_mut().enumerate() {
            if idx < 64 && (ret_mask & (1u64 << idx)) != 0 {
                *slot = true;
            }
        }
        (ret_lbl, p2r)
    }

    fn dry_stmts(
        &self,
        stmts: &[Stmt],
        env: &mut HashMap<String, (SecLabel, u64)>,
        ret_lbl: &mut SecLabel,
        ret_mask: &mut u64,
    ) {
        for s in stmts {
            match s {
                Stmt::Decl { names, value, .. } => {
                    let v = value
                        .as_ref()
                        .map(|e| self.dry_expr(e, env))
                        .unwrap_or((SecLabel::CLEAN, 0));
                    for n in names {
                        env.insert(n.clone(), v);
                    }
                }
                Stmt::Assign { target, value, .. } => {
                    let v = self.dry_expr(value, env);
                    if let ExprKind::Ident(n) = &target.kind {
                        let cur = env.get(n).copied().unwrap_or((SecLabel::CLEAN, 0));
                        env.insert(n.clone(), (cur.0.join(v.0), cur.1 | v.1));
                    }
                }
                Stmt::Return { value, .. } => {
                    if let Some(e) = value {
                        let v = self.dry_expr(e, env);
                        *ret_lbl = ret_lbl.join(v.0);
                        *ret_mask |= v.1;
                    }
                }
                Stmt::If {
                    then_body,
                    else_ifs,
                    else_body,
                    ..
                } => {
                    self.dry_stmts(then_body, env, ret_lbl, ret_mask);
                    for (_, b) in else_ifs {
                        self.dry_stmts(b, env, ret_lbl, ret_mask);
                    }
                    if let Some(eb) = else_body {
                        self.dry_stmts(eb, env, ret_lbl, ret_mask);
                    }
                }
                Stmt::While { body, .. }
                | Stmt::ForCount { body, .. }
                | Stmt::ForIn { body, .. }
                | Stmt::Wave { body, .. } => {
                    self.dry_stmts(body, env, ret_lbl, ret_mask);
                }
                _ => {}
            }
        }
    }

    fn dry_expr(&self, expr: &Expr, env: &HashMap<String, (SecLabel, u64)>) -> (SecLabel, u64) {
        match &expr.kind {
            ExprKind::Ident(n) => env.get(n).copied().unwrap_or((SecLabel::CLEAN, 0)),
            ExprKind::Unary { expr: inner, .. } => self.dry_expr(inner, env),
            ExprKind::Binary { lhs, rhs, .. } => {
                let a = self.dry_expr(lhs, env);
                let b = self.dry_expr(rhs, env);
                (a.0.join(b.0), a.1 | b.1)
            }
            ExprKind::Interpolate { parts } => {
                let mut acc = (SecLabel::CLEAN, 0u64);
                for part in parts {
                    if let InterpPart::Expr(e) = part {
                        let v = self.dry_expr(e, env);
                        acc = (acc.0.join(v.0), acc.1 | v.1);
                    }
                }
                acc
            }
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                let mut acc = (SecLabel::CLEAN, 0u64);
                for it in items {
                    let v = self.dry_expr(it, env);
                    acc = (acc.0.join(v.0), acc.1 | v.1);
                }
                acc
            }
            ExprKind::Index { base, index } => {
                let a = self.dry_expr(base, env);
                let b = self.dry_expr(index, env);
                (a.0.join(b.0), a.1 | b.1)
            }
            ExprKind::Member { base, .. } => self.dry_expr(base, env),
            ExprKind::Call { callee, args, .. } => {
                let arg_vals: Vec<(SecLabel, u64)> =
                    args.iter().map(|a| self.dry_expr(arg_expr(a), env)).collect();
                if let ExprKind::Ident(name) = &callee.kind {
                    if let Some(src) = builtin_source_label(name) {
                        return (src, 0);
                    }
                    if let Some(csum) = self.summaries.get(name) {
                        let mut out_lbl = csum.intrinsic_ret;
                        let mut out_mask = 0u64;
                        let callee_w = self.fns.get(name).and_then(|cf| cf.warrant.as_ref());
                        for (i, &(al, am)) in arg_vals.iter().enumerate() {
                            if csum.param_to_ret.get(i).copied().unwrap_or(false) {
                                out_lbl = out_lbl.join(al);
                                out_mask |= am;
                            }
                        }
                        if let Some(w) = callee_w {
                            if w.is_sanitize {
                                out_lbl.origins = ORIGIN_TRUSTED;
                            }
                            if w.is_declassify {
                                out_lbl.conf = Conf::Public;
                            }
                        }
                        return (out_lbl, out_mask);
                    }
                }
                let mut acc = (SecLabel::CLEAN, 0u64);
                for v in arg_vals {
                    acc = (acc.0.join(v.0), acc.1 | v.1);
                }
                acc
            }
            _ => (SecLabel::CLEAN, 0),
        }
    }

    fn check_fn(&mut self, f: &FnItem) {
        // 1. Check @grant / @sandbox capability policy (E0903)
        if let Some(w) = &f.warrant {
            if let Some(allowed) = &w.grants {
                if let Some(sum) = self.summaries.get(&f.name) {
                    let missing: Vec<String> = sum
                        .required_grants
                        .iter()
                        .filter(|g| !allowed.contains(*g))
                        .cloned()
                        .collect();
                    for cap in missing {
                        self.diag.error(
                            f.span,
                            format!(
                                "E0903: grant violation in '{}' — requires capability '{}' not permitted by @grant({:?}) [E0903]",
                                f.name, cap, allowed
                            ),
                        );
                    }
                }
            }
        }

        // 2. Initialize parameter labels
        let mut env: HashMap<String, SecLabel> = HashMap::new();
        for p in &f.params {
            let mut lbl = SecLabel::CLEAN;
            if let Some(w) = &f.warrant {
                if let Some(tag) = w.param_origins.get(&p.name) {
                    if let Some(pl) = parse_origin_tag(tag) {
                        lbl = lbl.join(pl);
                    }
                }
            }
            env.insert(p.name.clone(), lbl);
        }

        let allowed_grants = f.warrant.as_ref().and_then(|w| w.grants.clone());
        let mut emitted_e0904: HashSet<(u32, u32)> = HashSet::new();
        self.check_stmts(
            &f.name,
            &f.body,
            &mut env,
            SecLabel::CLEAN,
            allowed_grants.as_deref(),
            &mut emitted_e0904,
            true,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn check_stmts(
        &mut self,
        fn_name: &str,
        stmts: &[Stmt],
        env: &mut HashMap<String, SecLabel>,
        pc: SecLabel,
        allowed_grants: Option<&[String]>,
        emitted_e0904: &mut HashSet<(u32, u32)>,
        emit_diags: bool,
    ) {
        for s in stmts {
            self.check_stmt(fn_name, s, env, pc, allowed_grants, emitted_e0904, emit_diags);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_stmt(
        &mut self,
        fn_name: &str,
        stmt: &Stmt,
        env: &mut HashMap<String, SecLabel>,
        pc: SecLabel,
        allowed_grants: Option<&[String]>,
        emitted_e0904: &mut HashSet<(u32, u32)>,
        emit_diags: bool,
    ) {
        match stmt {
            Stmt::Decl {
                names, value, span, ..
            } => {
                let val_lbl = value
                    .as_ref()
                    .map(|e| {
                        self.check_expr(fn_name, e, env, pc, allowed_grants, emitted_e0904, emit_diags)
                    })
                    .unwrap_or(SecLabel::CLEAN);
                let combined = val_lbl.join(pc);
                if emit_diags && pc.is_secret() && !val_lbl.is_secret() {
                    let key = (span.start, span.end);
                    if emitted_e0904.insert(key) {
                        self.diag.warn(
                            *span,
                            format!(
                                "E0904: implicit-flow advisory in '{}' — secret branch condition influences local declaration [E0904]",
                                fn_name
                            ),
                        );
                    }
                }
                for n in names {
                    env.insert(n.clone(), combined);
                }
            }
            Stmt::Assign {
                target,
                value,
                span,
                ..
            } => {
                let val_lbl = self.check_expr(
                    fn_name,
                    value,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                if let ExprKind::Ident(n) = &target.kind {
                    let prev = env.get(n).copied().unwrap_or(SecLabel::CLEAN);
                    if emit_diags && pc.is_secret() && !prev.is_secret() && !val_lbl.is_secret() {
                        let key = (span.start, span.end);
                        if emitted_e0904.insert(key) {
                            self.diag.warn(
                                *span,
                                format!(
                                    "E0904: implicit-flow advisory in '{}' — assignment to public variable '{}' depends on secret branch condition [E0904]",
                                    fn_name, n
                                ),
                            );
                        }
                    }
                    env.insert(n.clone(), prev.join(val_lbl).join(pc));
                }
            }
            Stmt::Return { value, .. } => {
                if let Some(e) = value {
                    let _ = self.check_expr(
                        fn_name,
                        e,
                        env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    );
                }
            }
            Stmt::Expr(e) => {
                let _ = self.check_expr(
                    fn_name,
                    e,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
            }
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                let cl = self.check_expr(
                    fn_name,
                    cond,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                let branch_pc = pc.join(cl);
                let mut e_then = env.clone();
                self.check_stmts(
                    fn_name,
                    then_body,
                    &mut e_then,
                    branch_pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                let mut joined = e_then;
                for (eic, eib) in else_ifs {
                    let ecl = self.check_expr(
                        fn_name,
                        eic,
                        env,
                        branch_pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    );
                    let mut e_ei = env.clone();
                    self.check_stmts(
                        fn_name,
                        eib,
                        &mut e_ei,
                        branch_pc.join(ecl),
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    );
                    join_envs(&mut joined, &e_ei);
                }
                if let Some(eb) = else_body {
                    let mut e_else = env.clone();
                    self.check_stmts(
                        fn_name,
                        eb,
                        &mut e_else,
                        branch_pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    );
                    join_envs(&mut joined, &e_else);
                } else {
                    join_envs(&mut joined, env);
                }
                *env = joined;
            }
            Stmt::While { cond, body, .. } => {
                // Finite-height lattice fixed-point iteration (<= 8 passes)
                let mut loop_env = env.clone();
                for _ in 0..8 {
                    let cl = self.check_expr(
                        fn_name,
                        cond,
                        &loop_env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        false,
                    );
                    let mut next = loop_env.clone();
                    self.check_stmts(
                        fn_name,
                        body,
                        &mut next,
                        pc.join(cl),
                        allowed_grants,
                        emitted_e0904,
                        false,
                    );
                    let prev = loop_env.clone();
                    join_envs(&mut loop_env, &next);
                    if loop_env == prev {
                        break;
                    }
                }
                // Emit diagnostics once at the converged fixed point
                let cl = self.check_expr(
                    fn_name,
                    cond,
                    &loop_env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                self.check_stmts(
                    fn_name,
                    body,
                    &mut loop_env,
                    pc.join(cl),
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                *env = loop_env;
            }
            Stmt::ForCount {
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.check_stmt(fn_name, init, env, pc, allowed_grants, emitted_e0904, emit_diags);
                let mut loop_env = env.clone();
                for _ in 0..8 {
                    let cl = self.check_expr(
                        fn_name,
                        cond,
                        &loop_env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        false,
                    );
                    let mut next = loop_env.clone();
                    self.check_stmts(
                        fn_name,
                        body,
                        &mut next,
                        pc.join(cl),
                        allowed_grants,
                        emitted_e0904,
                        false,
                    );
                    self.check_stmt(
                        fn_name,
                        step,
                        &mut next,
                        pc.join(cl),
                        allowed_grants,
                        emitted_e0904,
                        false,
                    );
                    let prev = loop_env.clone();
                    join_envs(&mut loop_env, &next);
                    if loop_env == prev {
                        break;
                    }
                }
                let cl = self.check_expr(
                    fn_name,
                    cond,
                    &loop_env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                self.check_stmts(
                    fn_name,
                    body,
                    &mut loop_env,
                    pc.join(cl),
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                self.check_stmt(
                    fn_name,
                    step,
                    &mut loop_env,
                    pc.join(cl),
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                *env = loop_env;
            }
            Stmt::ForIn {
                name, iter, body, ..
            } => {
                let il = self.check_expr(
                    fn_name,
                    iter,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                env.insert(name.clone(), il.join(pc));
                self.check_stmts(
                    fn_name,
                    body,
                    env,
                    pc.join(il),
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
            }
            Stmt::Wave { body, .. }
            | Stmt::NurseryBlock { body, .. }
            | Stmt::Region { body, .. }
            | Stmt::Defer { body, .. }
            | Stmt::ErrDefer { body, .. } => {
                self.check_stmts(
                    fn_name,
                    body,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
            }
            Stmt::New { args, .. } => {
                for a in args {
                    let _ = self.check_expr(
                        fn_name,
                        arg_expr(a),
                        env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    );
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_expr(
        &mut self,
        fn_name: &str,
        expr: &Expr,
        env: &HashMap<String, SecLabel>,
        pc: SecLabel,
        allowed_grants: Option<&[String]>,
        emitted_e0904: &mut HashSet<(u32, u32)>,
        emit_diags: bool,
    ) -> SecLabel {
        match &expr.kind {
            ExprKind::Ident(n) => env.get(n).copied().unwrap_or(SecLabel::CLEAN),
            ExprKind::Unary { expr: inner, .. } => self.check_expr(
                fn_name,
                inner,
                env,
                pc,
                allowed_grants,
                emitted_e0904,
                emit_diags,
            ),
            ExprKind::Binary { lhs, rhs, .. } => {
                let a = self.check_expr(
                    fn_name,
                    lhs,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                let b = self.check_expr(
                    fn_name,
                    rhs,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                a.join(b)
            }
            ExprKind::Interpolate { parts } => {
                let mut acc = SecLabel::CLEAN;
                for part in parts {
                    if let InterpPart::Expr(e) = part {
                        acc = acc.join(self.check_expr(
                            fn_name,
                            e,
                            env,
                            pc,
                            allowed_grants,
                            emitted_e0904,
                            emit_diags,
                        ));
                    }
                }
                acc
            }
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                let mut acc = SecLabel::CLEAN;
                for it in items {
                    acc = acc.join(self.check_expr(
                        fn_name,
                        it,
                        env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    ));
                }
                acc
            }
            ExprKind::Map(pairs) => {
                let mut acc = SecLabel::CLEAN;
                for (k, v) in pairs {
                    acc = acc.join(self.check_expr(
                        fn_name,
                        k,
                        env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    ));
                    acc = acc.join(self.check_expr(
                        fn_name,
                        v,
                        env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    ));
                }
                acc
            }
            ExprKind::Index { base, index } => {
                let a = self.check_expr(
                    fn_name,
                    base,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                let b = self.check_expr(
                    fn_name,
                    index,
                    env,
                    pc,
                    allowed_grants,
                    emitted_e0904,
                    emit_diags,
                );
                a.join(b)
            }
            ExprKind::Member { base, .. } => self.check_expr(
                fn_name,
                base,
                env,
                pc,
                allowed_grants,
                emitted_e0904,
                emit_diags,
            ),
            ExprKind::Call { callee, args, .. } => {
                let arg_lbls: Vec<SecLabel> = args
                    .iter()
                    .map(|a| {
                        self.check_expr(
                            fn_name,
                            arg_expr(a),
                            env,
                            pc,
                            allowed_grants,
                            emitted_e0904,
                            emit_diags,
                        )
                    })
                    .collect();
                let all_args = arg_lbls
                    .iter()
                    .copied()
                    .fold(SecLabel::CLEAN, |acc, l| acc.join(l));

                if let ExprKind::Ident(callee_name) = &callee.kind {
                    // Check built-in sinks (E0901 / E0902 / E0904)
                    if let Some((chk_taint, chk_secret)) = builtin_sink_policy(callee_name) {
                        if emit_diags {
                            self.check_sink_flow(
                                fn_name,
                                callee_name,
                                expr.span,
                                all_args,
                                pc,
                                chk_taint,
                                chk_secret,
                                emitted_e0904,
                            );
                        }
                    }

                    // Check user-declared @sink("...") callee
                    if let Some(cf) = self.fns.get(callee_name).copied() {
                        if let Some(w) = &cf.warrant {
                            if let Some(sink_kind) = &w.sink_kind {
                                let (chk_taint, chk_secret) = custom_sink_policy(sink_kind);
                                if emit_diags {
                                    self.check_sink_flow(
                                        fn_name,
                                        callee_name,
                                        expr.span,
                                        all_args,
                                        pc,
                                        chk_taint,
                                        chk_secret,
                                        emitted_e0904,
                                    );
                                }
                            }
                        }
                        // Compute return label from callee summary + @sanitize/@declassify
                        let mut out = self
                            .summaries
                            .get(callee_name)
                            .map(|s| s.intrinsic_ret)
                            .unwrap_or(SecLabel::CLEAN);
                        if let Some(csum) = self.summaries.get(callee_name) {
                            for (i, &al) in arg_lbls.iter().enumerate() {
                                if csum.param_to_ret.get(i).copied().unwrap_or(false) {
                                    out = out.join(al);
                                }
                            }
                        }
                        if let Some(w) = &cf.warrant {
                            if w.is_sanitize {
                                out.origins = ORIGIN_TRUSTED;
                            }
                            if w.is_declassify {
                                out.conf = Conf::Public;
                            }
                        }
                        return out;
                    }

                    if let Some(src) = builtin_source_label(callee_name) {
                        return src;
                    }
                } else if let ExprKind::Member { base, .. } = &callee.kind {
                    let bl = self.check_expr(
                        fn_name,
                        base,
                        env,
                        pc,
                        allowed_grants,
                        emitted_e0904,
                        emit_diags,
                    );
                    return bl.join(all_args);
                }

                all_args
            }
            _ => SecLabel::CLEAN,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_sink_flow(
        &mut self,
        fn_name: &str,
        sink_name: &str,
        span: Span,
        arg_lbl: SecLabel,
        pc: SecLabel,
        chk_taint: bool,
        chk_secret: bool,
        emitted_e0904: &mut HashSet<(u32, u32)>,
    ) {
        if chk_taint && arg_lbl.is_tainted() {
            self.diag.error(
                span,
                format!(
                    "E0901: origin flow violation in '{}' — untrusted origin ({}) reaches integrity sink '{}' without @sanitize [E0901]",
                    fn_name,
                    arg_lbl.format_origins(),
                    sink_name
                ),
            );
        }
        if chk_secret && arg_lbl.is_secret() {
            self.diag.error(
                span,
                format!(
                    "E0902: exfiltration violation in '{}' — secret value flows to external sink '{}' without @declassify [E0902]",
                    fn_name, sink_name
                ),
            );
        } else if chk_secret && pc.is_secret() {
            let key = (span.start, span.end);
            if emitted_e0904.insert(key) {
                self.diag.warn(
                    span,
                    format!(
                        "E0904: implicit-flow advisory in '{}' — external sink '{}' executed inside secret-dependent branch [E0904]",
                        fn_name, sink_name
                    ),
                );
            }
        }
    }
}

fn join_envs(dst: &mut HashMap<String, SecLabel>, src: &HashMap<String, SecLabel>) {
    for (k, &v) in src {
        dst.entry(k.clone())
            .and_modify(|cur| *cur = cur.join(v))
            .or_insert(v);
    }
}

/// Entry point invoked from `check_programs_opts`.
pub fn verify_programs(programs: &[Program], diag: &mut Diagnostics) {
    let mut verifier = WarrantVerifier::new(programs, diag);
    verifier.verify_all(programs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_label_lattice_laws_hold() {
        let user = SecLabel { origins: ORIGIN_USER, conf: Conf::Public };
        let net = SecLabel { origins: ORIGIN_NET, conf: Conf::Internal };
        let sec = SecLabel::SECRET;
        // Commutativity & associativity & idempotence
        assert_eq!(user.join(net), net.join(user));
        assert_eq!(user.join(net).join(sec), user.join(net.join(sec)));
        assert_eq!(user.join(user), user);
        assert_eq!(SecLabel::CLEAN.join(sec), sec);
        assert!(user.join(net).is_tainted());
        assert!(user.join(sec).is_secret());
    }
}
