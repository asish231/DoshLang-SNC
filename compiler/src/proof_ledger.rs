//! Track #6: Proof Ledger, Counterexample Synthesis & Hole-Budget Gate
//! (`E1202`, `E1203`, `E1204`, `E1205`).
//!
//! Integrates with the T1 Integer Octagon domain (`crate::octagon::Octagon`) and
//! the proof certificate ledger (`crate::cert::CertRecord` / `CheckDb`):
//!   - `E1202` (Error): Contract violation with captured concrete integer
//!     counterexample synthesized via Miné (2006) §4.3 `Octagon::extract_model()`
//!     and independently evaluated against all preconditions and the negated
//!     postcondition/precondition.
//!   - `E1203` (Error): Proof invalidated (demotion) — an obligation that was
//!     `discharged` in a baseline `ProofLedger` (`sn-proof-ledger-v1`) is now
//!     degraded (`fallback`/`hole`), `refuted`, or removed.
//!   - `E1204` (Warning): Unproven guard — degrades to a counted proof hole
//!     (either a degraded `fallback` contract atom or an explicit `@assume(...)`).
//!   - `E1205` (Error): Proof-gate failure — counted holes exceed
//!     `@proof_gate(max_holes = N)` budget, or a pinned backstop check
//!     (`@proof_gate(pin = "...")`) was dropped from the function's contracts.

use std::collections::{BTreeMap, HashMap};

use crate::ast::{BinOp, Expr, ExprKind, FnItem, Item, Program, Stmt, UnOp};
use crate::cert::{sha256_hex, CertRecord};
use crate::check::contracts::{contract_atom_text, contract_split_conjuncts};
use crate::check::CheckDb;
use crate::diag::Diagnostics;
use crate::octagon::Octagon;
use crate::span::Span;

pub const PROOF_LEDGER_HEADER: &str = "sn-proof-ledger-v1";

/// Linear octagonal term: `coeff * var + constant`, where `coeff ∈ {-1, 0, +1}`.
#[derive(Clone, Debug)]
struct OctTerm {
    var: Option<String>,
    sign: i64, // -1, 0, +1
    c: i64,
}

fn parse_oct_term(e: &Expr) -> Option<OctTerm> {
    match &e.kind {
        ExprKind::Int(v) => Some(OctTerm {
            var: None,
            sign: 0,
            c: *v,
        }),
        ExprKind::Ident(n) => Some(OctTerm {
            var: Some(n.clone()),
            sign: 1,
            c: 0,
        }),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => {
            let t = parse_oct_term(expr)?;
            Some(OctTerm {
                var: t.var,
                sign: -t.sign,
                c: t.c.checked_neg()?,
            })
        }
        ExprKind::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
        } => {
            let l = parse_oct_term(lhs)?;
            let r = parse_oct_term(rhs)?;
            match (l.var, r.var) {
                (None, None) => Some(OctTerm {
                    var: None,
                    sign: 0,
                    c: l.c.checked_add(r.c)?,
                }),
                (Some(v), None) => Some(OctTerm {
                    var: Some(v),
                    sign: l.sign,
                    c: l.c.checked_add(r.c)?,
                }),
                (None, Some(v)) => Some(OctTerm {
                    var: Some(v),
                    sign: r.sign,
                    c: l.c.checked_add(r.c)?,
                }),
                _ => None,
            }
        }
        ExprKind::Binary {
            op: BinOp::Sub,
            lhs,
            rhs,
        } => {
            let l = parse_oct_term(lhs)?;
            let r = parse_oct_term(rhs)?;
            match (l.var, r.var) {
                (None, None) => Some(OctTerm {
                    var: None,
                    sign: 0,
                    c: l.c.checked_sub(r.c)?,
                }),
                (Some(v), None) => Some(OctTerm {
                    var: Some(v),
                    sign: l.sign,
                    c: l.c.checked_sub(r.c)?,
                }),
                (None, Some(v)) => Some(OctTerm {
                    var: Some(v),
                    sign: -r.sign,
                    c: l.c.checked_sub(r.c)?,
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Environment mapping SNlang variable names to octagon variable indices `0..n`.
#[derive(Clone, Debug)]
struct OctEnv {
    idx: HashMap<String, usize>,
    names: Vec<String>,
    oct: Octagon,
}

impl OctEnv {
    fn new(vars: Vec<String>) -> Self {
        let mut idx = HashMap::new();
        let mut names = Vec::new();
        for v in vars {
            if !idx.contains_key(&v) {
                let i = names.len();
                idx.insert(v.clone(), i);
                names.push(v);
            }
        }
        let oct = Octagon::top(names.len());
        Self { idx, names, oct }
    }

    /// Seed `lhs - rhs <= bound` where `lhs` and `rhs` are `OctTerm`s.
    /// Returns `false` if the constraint is trivially unsatisfiable (constant contradiction).
    fn seed_le_terms(&mut self, lhs: &OctTerm, rhs: &OctTerm, bound: i64) -> bool {
        // (l.sign * l.var + l.c) - (r.sign * r.var + r.c) <= bound
        // => l.sign * l.var - r.sign * r.var <= bound - l.c + r.c
        let k = match bound.checked_sub(lhs.c).and_then(|x| x.checked_add(rhs.c)) {
            Some(v) => v,
            None => return true,
        };
        match (&lhs.var, &rhs.var) {
            (None, None) => 0 <= k,
            (Some(v), None) => {
                if let Some(&i) = self.idx.get(v) {
                    if lhs.sign > 0 {
                        self.oct.seed_ub(i, k);
                    } else if lhs.sign < 0 {
                        // -x_i <= k  <=>  x_i >= -k
                        self.oct.seed_lb(i, k.saturating_neg());
                    }
                }
                true
            }
            (None, Some(v)) => {
                if let Some(&j) = self.idx.get(v) {
                    // -r.sign * x_j <= k
                    if rhs.sign > 0 {
                        // -x_j <= k  <=>  x_j >= -k
                        self.oct.seed_lb(j, k.saturating_neg());
                    } else if rhs.sign < 0 {
                        // +x_j <= k
                        self.oct.seed_ub(j, k);
                    }
                }
                true
            }
            (Some(lv), Some(rv)) => {
                let (Some(&i), Some(&j)) = (self.idx.get(lv), self.idx.get(rv)) else {
                    return true;
                };
                if i == j {
                    let net = lhs.sign - rhs.sign;
                    match net {
                        0 => return 0 <= k,
                        2 => self.oct.seed_ub(i, crate::octagon::floor_div2(k)),
                        -2 => self.oct.seed_lb(i, crate::octagon::floor_div2(k).saturating_neg()),
                        _ => {}
                    }
                    return true;
                }
                // s1 * x_i + s2 * x_j <= k, where s1 = lhs.sign, s2 = -rhs.sign
                let s1 = lhs.sign;
                let s2 = -rhs.sign;
                match (s1, s2) {
                    (1, -1) => self.oct.seed_diff(i, j, k),
                    (-1, 1) => self.oct.seed_diff(j, i, k),
                    (1, 1) => self.oct.seed_sum_ub(i, j, k),
                    (-1, -1) => self.oct.seed_sum_lb(i, j, k.saturating_neg()),
                    _ => {}
                }
                true
            }
        }
    }

    /// Seed a positive predicate expression into the octagon.
    /// Returns `false` if a constant contradiction is immediately detected.
    fn seed_pred(&mut self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Binary { op: BinOp::And, lhs, rhs } => {
                self.seed_pred(lhs) && self.seed_pred(rhs)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                // Support `x + y <= c`, `x - y <= c`, etc. by splitting `a ± b op c`
                if let Some((lt, rt)) = split_oct_cmp(lhs, rhs) {
                    match op {
                        BinOp::Le => self.seed_le_terms(&lt, &rt, 0),
                        BinOp::Lt => self.seed_le_terms(&lt, &rt, -1),
                        BinOp::Ge => self.seed_le_terms(&rt, &lt, 0),
                        BinOp::Gt => self.seed_le_terms(&rt, &lt, -1),
                        BinOp::Eq => {
                            self.seed_le_terms(&lt, &rt, 0) && self.seed_le_terms(&rt, &lt, 0)
                        }
                        _ => true,
                    }
                } else {
                    true
                }
            }
            _ => true,
        }
    }

    /// Produce 1 or 2 cloned octagons representing the exact integer negation `¬e`.
    /// Returns `None` if `e` is not an octagonal comparison.
    fn negate_pred(&self, e: &Expr) -> Option<Vec<OctEnv>> {
        match &e.kind {
            ExprKind::Binary { op, lhs, rhs } => {
                let (lt, rt) = split_oct_cmp(lhs, rhs)?;
                match op {
                    BinOp::Le => {
                        // ¬(lt <= rt)  <=>  rt - lt <= -1
                        let mut c = self.clone();
                        if c.seed_le_terms(&rt, &lt, -1) {
                            Some(vec![c])
                        } else {
                            Some(vec![])
                        }
                    }
                    BinOp::Lt => {
                        // ¬(lt < rt)  <=>  rt - lt <= 0
                        let mut c = self.clone();
                        if c.seed_le_terms(&rt, &lt, 0) {
                            Some(vec![c])
                        } else {
                            Some(vec![])
                        }
                    }
                    BinOp::Ge => {
                        // ¬(lt >= rt)  <=>  lt - rt <= -1
                        let mut c = self.clone();
                        if c.seed_le_terms(&lt, &rt, -1) {
                            Some(vec![c])
                        } else {
                            Some(vec![])
                        }
                    }
                    BinOp::Gt => {
                        // ¬(lt > rt)  <=>  lt - rt <= 0
                        let mut c = self.clone();
                        if c.seed_le_terms(&lt, &rt, 0) {
                            Some(vec![c])
                        } else {
                            Some(vec![])
                        }
                    }
                    BinOp::Eq => {
                        // ¬(lt == rt)  <=>  (lt <= rt - 1) ∨ (rt <= lt - 1)
                        let mut out = Vec::new();
                        let mut c1 = self.clone();
                        if c1.seed_le_terms(&lt, &rt, -1) {
                            out.push(c1);
                        }
                        let mut c2 = self.clone();
                        if c2.seed_le_terms(&rt, &lt, -1) {
                            out.push(c2);
                        }
                        Some(out)
                    }
                    BinOp::Ne => {
                        // ¬(lt != rt)  <=>  lt == rt
                        let mut c = self.clone();
                        if c.seed_le_terms(&lt, &rt, 0) && c.seed_le_terms(&rt, &lt, 0) {
                            Some(vec![c])
                        } else {
                            Some(vec![])
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Bind `target_var == rhs_expr` when `rhs_expr` is octagonal.
    fn seed_binding(&mut self, target: &str, rhs: &Expr) {
        if let Some(rt) = parse_oct_term(rhs) {
            let lt = OctTerm {
                var: Some(target.to_string()),
                sign: 1,
                c: 0,
            };
            self.seed_le_terms(&lt, &rt, 0);
            self.seed_le_terms(&rt, &lt, 0);
        }
    }

    fn extract_named_model(&self) -> Option<BTreeMap<String, i64>> {
        let vals = self.oct.extract_model()?;
        let mut map = BTreeMap::new();
        for (i, name) in self.names.iter().enumerate() {
            if let Some(&v) = vals.get(i) {
                map.insert(name.clone(), v);
            }
        }
        Some(map)
    }
}

/// Normalize `lhs op rhs` into two `OctTerm`s `(L, R)` representing `L op R`.
/// Handles both `x <= y + c` AND `(x + y) <= c` / `(x - y) <= c`!
fn split_oct_cmp(lhs: &Expr, rhs: &Expr) -> Option<(OctTerm, OctTerm)> {
    if let (Some(l), Some(r)) = (parse_oct_term(lhs), parse_oct_term(rhs)) {
        return Some((l, r));
    }
    // Handle `(a + b) op c` or `(a - b) op c` where `a, b` are single variables and `c` is a constant
    if let (
        ExprKind::Binary {
            op: bop @ (BinOp::Add | BinOp::Sub),
            lhs: a,
            rhs: b,
        },
        Some(r),
    ) = (&lhs.kind, parse_oct_term(rhs))
    {
        if r.var.is_none() {
            if let (Some(ta), Some(tb)) = (parse_oct_term(a), parse_oct_term(b)) {
                if ta.var.is_some() && tb.var.is_some() {
                    // ta + tb op r.c  <=>  ta op (-tb + r.c)
                    // ta - tb op r.c  <=>  ta op (tb + r.c)
                    let r_term = match bop {
                        BinOp::Add => OctTerm {
                            var: tb.var,
                            sign: -tb.sign,
                            c: r.c.checked_sub(tb.c)?,
                        },
                        BinOp::Sub => OctTerm {
                            var: tb.var,
                            sign: tb.sign,
                            c: r.c.checked_add(tb.c)?,
                        },
                        _ => return None,
                    };
                    return Some((ta, r_term));
                }
            }
        }
    }
    None
}

/// Evaluate an integer expression concretely under `model`.
fn eval_int_expr(e: &Expr, model: &BTreeMap<String, i64>) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(v) => Some(*v),
        ExprKind::Ident(n) => model.get(n).copied(),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => eval_int_expr(expr, model)?.checked_neg(),
        ExprKind::Binary { op, lhs, rhs } => {
            let l = eval_int_expr(lhs, model)?;
            let r = eval_int_expr(rhs, model)?;
            match op {
                BinOp::Add => l.checked_add(r),
                BinOp::Sub => l.checked_sub(r),
                BinOp::Mul => l.checked_mul(r),
                BinOp::Div if r != 0 => l.checked_div(r),
                BinOp::Mod if r != 0 => l.checked_rem(r),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Evaluate a boolean predicate concretely under `model`.
fn eval_bool_expr(e: &Expr, model: &BTreeMap<String, i64>) -> Option<bool> {
    match &e.kind {
        ExprKind::Bool(b) => Some(*b),
        ExprKind::Unary {
            op: UnOp::Not,
            expr,
        } => Some(!eval_bool_expr(expr, model)?),
        ExprKind::Binary {
            op: BinOp::And,
            lhs,
            rhs,
        } => Some(eval_bool_expr(lhs, model)? && eval_bool_expr(rhs, model)?),
        ExprKind::Binary {
            op: BinOp::Or,
            lhs,
            rhs,
        } => Some(eval_bool_expr(lhs, model)? || eval_bool_expr(rhs, model)?),
        ExprKind::Binary { op, lhs, rhs } => {
            let l = eval_int_expr(lhs, model)?;
            let r = eval_int_expr(rhs, model)?;
            Some(match op {
                BinOp::Le => l <= r,
                BinOp::Lt => l < r,
                BinOp::Ge => l >= r,
                BinOp::Gt => l > r,
                BinOp::Eq => l == r,
                BinOp::Ne => l != r,
                _ => return None,
            })
        }
        _ => None,
    }
}

/// Collect all variable names referenced in `f` (params + locals + `result`).
fn collect_fn_vars(f: &FnItem) -> Vec<String> {
    let mut vars: Vec<String> = f.params.iter().map(|p| p.name.clone()).collect();
    vars.push("result".to_string());
    collect_stmt_vars(&f.body, &mut vars);
    vars
}

fn collect_stmt_vars(stmts: &[Stmt], vars: &mut Vec<String>) {
    for s in stmts {
        match s {
            Stmt::Decl { names, .. } => {
                for n in names {
                    vars.push(n.clone());
                }
            }
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_stmt_vars(then_body, vars);
                if let Some(eb) = else_body {
                    collect_stmt_vars(eb, vars);
                }
            }
            Stmt::While { body, .. } | Stmt::ForIn { body, .. } => {
                collect_stmt_vars(body, vars);
            }
            _ => {}
        }
    }
}

/// Abstractly execute a straight-line / branching function body to collect
/// `(exit_env, return_span)` pairs for every reachable `return` statement.
fn collect_exit_envs(
    stmts: &[Stmt],
    env: OctEnv,
    exits: &mut Vec<(OctEnv, Span, Option<Expr>)>,
) {
    let mut cur = env;
    for s in stmts {
        match s {
            Stmt::Decl { names, value, .. } => {
                if names.len() == 1 {
                    if let Some(v) = value {
                        cur.seed_binding(&names[0], v);
                    }
                }
            }
            Stmt::Return { value, span, .. } => {
                let mut exit_env = cur.clone();
                if let Some(v) = value {
                    exit_env.seed_binding("result", v);
                }
                exits.push((exit_env, *span, value.clone()));
                return;
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                let mut t_env = cur.clone();
                if t_env.seed_pred(cond) && t_env.oct.tight_close() {
                    collect_exit_envs(then_body, t_env, exits);
                }
                if let Some(eb) = else_body {
                    if let Some(neg_envs) = cur.negate_pred(cond) {
                        for mut e_env in neg_envs {
                            if e_env.oct.tight_close() {
                                collect_exit_envs(eb, e_env, exits);
                            }
                        }
                    } else {
                        collect_exit_envs(eb, cur.clone(), exits);
                    }
                    // If both branches return, stop fallthrough
                    let then_returns = then_body.iter().any(|st| matches!(st, Stmt::Return { .. }));
                    let else_returns = eb.iter().any(|st| matches!(st, Stmt::Return { .. }));
                    if then_returns && else_returns {
                        return;
                    }
                } else {
                    // Fallthrough after `if (cond) { return ... }` knows `¬cond`
                    let then_returns = then_body.iter().any(|st| matches!(st, Stmt::Return { .. }));
                    if then_returns {
                        if let Some(neg_envs) = cur.negate_pred(cond) {
                            if let Some(first) = neg_envs.into_iter().next() {
                                cur = first;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Format a counterexample model deterministically, prioritizing parameters + `result`.
fn format_counterexample(f: &FnItem, model: &BTreeMap<String, i64>) -> String {
    let mut parts = Vec::new();
    for p in &f.params {
        if let Some(v) = model.get(&p.name) {
            parts.push(format!("{} = {}", p.name, v));
        }
    }
    if let Some(v) = model.get("result") {
        parts.push(format!("result = {}", v));
    }
    parts.join(", ")
}

/// Normalize whitespace for pinned backstop comparison.
fn normalize_pred(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Analyze `ensures` obligations of `f` over the T1 Integer Octagon domain.
/// - If `emit_counterexamples` is true, emits `E1202` with a concretely verified
///   integer witness for any falsifiable `ensures` atom.
/// - Returns the set of `ensures` atom formulas mathematically DISCHARGED by the
///   T1 Octagon across all reachable return paths (all negated exit octagons UNSAT).
fn analyze_fn_octagon_obligations(
    f: &FnItem,
    emit_counterexamples: bool,
    diag: &mut Diagnostics,
) -> std::collections::HashSet<String> {
    let mut discharged = std::collections::HashSet::new();
    if f.ensures.is_empty() {
        return discharged;
    }
    let vars = collect_fn_vars(f);
    let mut entry = OctEnv::new(vars);

    let mut req_atoms = Vec::new();
    for r in &f.requires {
        contract_split_conjuncts(r, &mut req_atoms);
    }
    for atom in &req_atoms {
        if !entry.seed_pred(atom) {
            return discharged;
        }
    }
    if !entry.oct.tight_close() {
        return discharged;
    }

    let mut exits = Vec::new();
    collect_exit_envs(&f.body, entry, &mut exits);
    if exits.is_empty() {
        return discharged;
    }

    let mut ens_atoms = Vec::new();
    for e in &f.ensures {
        contract_split_conjuncts(e, &mut ens_atoms);
    }

    for atom in &ens_atoms {
        let atom_text = contract_atom_text(atom);
        let mut all_unsat = true;
        'exit_loop: for (exit_env, ret_span, ret_expr) in &exits {
            let Some(neg_envs) = exit_env.negate_pred(atom) else {
                all_unsat = false;
                continue;
            };
            for mut neg_env in neg_envs {
                if !neg_env.oct.tight_close() {
                    continue;
                }
                all_unsat = false;
                if emit_counterexamples {
                    if let Some(mut model) = neg_env.extract_named_model() {
                        if let Some(re) = ret_expr {
                            if let Some(rv) = eval_int_expr(re, &model) {
                                model.insert("result".to_string(), rv);
                            }
                        }
                        let reqs_ok = req_atoms
                            .iter()
                            .all(|ra| eval_bool_expr(ra, &model).unwrap_or(false));
                        let ens_violated = eval_bool_expr(atom, &model) == Some(false);
                        if reqs_ok && ens_violated {
                            let witness = format_counterexample(f, &model);
                            diag.error(
                                *ret_span,
                                format!(
                                    "E1202: contract violation in '{}' — ensures '{}' falsified by concrete counterexample ({}) [E1202]",
                                    f.name, atom_text, witness
                                ),
                            );
                            break 'exit_loop;
                        }
                    }
                }
            }
        }
        if all_unsat {
            discharged.insert(atom_text);
        }
    }
    discharged
}

/// One entry in a canonical `ProofLedger` (`sn-proof-ledger-v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProofLedgerEntry {
    pub fn_key: String,
    pub site: String,
    pub atom_ordinal: u32,
    pub verdict: String,
    pub formula: String,
    pub entry_sha256: String,
}

/// Deterministic, tamper-evident Proof Ledger snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProofLedger {
    /// Keyed by `(fn_key, site, atom_ordinal, formula)` for deterministic ordering.
    pub entries: BTreeMap<(String, String, u32, String), ProofLedgerEntry>,
}

impl ProofLedger {
    /// Build a live `ProofLedger` from `CheckDb::certificates`.
    pub fn from_certs(certs: &[CertRecord]) -> Self {
        let mut entries = BTreeMap::new();
        for c in certs {
            let site_key = if c.site == "call" && !c.caller.is_empty() {
                format!("call:{}", c.caller)
            } else {
                c.site.clone()
            };
            let canonical = format!(
                "sn-proof-entry-v1|fn={}|site={}|ord={}|verdict={}|formula={}",
                c.fn_key, site_key, c.atom_ordinal, c.verdict, c.atom.formula
            );
            let dig = sha256_hex(canonical.as_bytes());
            let hex = dig.strip_prefix("sha256:").unwrap_or(&dig).to_string();
            let key = (
                c.fn_key.clone(),
                site_key.clone(),
                c.atom_ordinal,
                c.atom.formula.clone(),
            );
            entries.insert(
                key,
                ProofLedgerEntry {
                    fn_key: c.fn_key.clone(),
                    site: site_key,
                    atom_ordinal: c.atom_ordinal,
                    verdict: c.verdict.clone(),
                    formula: c.atom.formula.clone(),
                    entry_sha256: hex,
                },
            );
        }
        Self { entries }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(PROOF_LEDGER_HEADER);
        out.push('\n');
        for e in self.entries.values() {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                e.fn_key, e.site, e.atom_ordinal, e.verdict, e.formula, e.entry_sha256
            ));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header = lines
            .next()
            .ok_or_else(|| "E1203: empty proof ledger baseline [E1203]".to_string())?;
        if header.trim() != PROOF_LEDGER_HEADER {
            return Err(format!(
                "E1203: invalid proof ledger header '{}' (expected '{}') [E1203]",
                header.trim(),
                PROOF_LEDGER_HEADER
            ));
        }
        let mut entries = BTreeMap::new();
        for (idx, line) in lines.enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split('\t').collect();
            if parts.len() != 6 {
                return Err(format!(
                    "E1203: malformed proof ledger line {} (expected 6 tab-separated fields) [E1203]",
                    idx + 2
                ));
            }
            let fn_key = parts[0].to_string();
            let site = parts[1].to_string();
            let atom_ordinal: u32 = parts[2].parse().map_err(|_| {
                format!(
                    "E1203: invalid atom_ordinal '{}' on proof ledger line {} [E1203]",
                    parts[2],
                    idx + 2
                )
            })?;
            let verdict = parts[3].to_string();
            let formula = parts[4].to_string();
            let entry_sha256 = parts[5].to_ascii_lowercase();
            let canonical = format!(
                "sn-proof-entry-v1|fn={}|site={}|ord={}|verdict={}|formula={}",
                fn_key, site, atom_ordinal, verdict, formula
            );
            let expected_full = sha256_hex(canonical.as_bytes());
            let expected = expected_full
                .strip_prefix("sha256:")
                .unwrap_or(&expected_full);
            if entry_sha256 != expected {
                return Err(format!(
                    "E1203: tampered proof ledger entry for '{}::{}#{}' (hash mismatch) [E1203]",
                    fn_key, site, atom_ordinal
                ));
            }
            let key = (fn_key.clone(), site.clone(), atom_ordinal, formula.clone());
            entries.insert(
                key,
                ProofLedgerEntry {
                    fn_key,
                    site,
                    atom_ordinal,
                    verdict,
                    formula,
                    entry_sha256,
                },
            );
        }
        Ok(Self { entries })
    }

    /// Compare `baseline` against `current` and emit `E1203` for every
    /// previously `discharged` obligation that was demoted or removed.
    pub fn check_demotions(&self, current: &ProofLedger, diag: &mut Diagnostics) {
        for (key, base_entry) in &self.entries {
            if base_entry.verdict != "discharged" {
                continue;
            }
            match current.entries.get(key) {
                Some(curr_entry) if curr_entry.verdict == "discharged" => {}
                Some(curr_entry) => {
                    diag.error(
                        Span::dummy(),
                        format!(
                            "E1203: proof invalidated (demotion) — '{}' ({} atom #{}: '{}') was 'discharged' in baseline ledger but is now '{}' [E1203]",
                            base_entry.fn_key,
                            base_entry.site,
                            base_entry.atom_ordinal,
                            base_entry.formula,
                            curr_entry.verdict
                        ),
                    );
                }
                None => {
                    diag.error(
                        Span::dummy(),
                        format!(
                            "E1203: proof invalidated (demotion) — '{}' ({} atom #{}: '{}') was 'discharged' in baseline ledger but is now missing [E1203]",
                            base_entry.fn_key,
                            base_entry.site,
                            base_entry.atom_ordinal,
                            base_entry.formula
                        ),
                    );
                }
            }
        }
    }
}

/// Main Track #6 verifier entry point:
///   - `E1202`: Octagon counterexample synthesis on `@proof_gate(strict | counterexample = true)`
///   - `E1203`: Baseline `ProofLedger` demotion detection
///   - `E1204`: Counted proof holes (`fallback` degraded guards + `@assume(...)`)
///   - `E1205`: Hole-budget overflow (`max_holes`) & dropped pinned backstop checks (`pin = "..."`)
pub fn verify_programs(
    programs: &[Program],
    db: &CheckDb,
    baseline: Option<&ProofLedger>,
    diag: &mut Diagnostics,
) {
    // 1. Index degraded (unproven) contract obligations from `db.goal_report`
    let mut degraded_by_fn: HashMap<String, Vec<(&str, &str, Span)>> = HashMap::new();
    for g in &db.goal_report {
        if g.verdict == "DEGRADED" {
            let owner = if let Some(rest) = g.site.strip_prefix("call in '") {
                rest.trim_end_matches('\'').to_string()
            } else {
                g.name.split("::").next().unwrap_or(&g.name).to_string()
            };
            degraded_by_fn
                .entry(owner)
                .or_default()
                .push((g.name.as_str(), g.atom_text.as_str(), g.span));
        }
    }

    // 2. Per-function proof gate verification (E1202, E1204, E1205)
    for p in programs {
        for item in &p.items {
            if let Item::Fn(f) = item {
                // Explicit `@assume("reason")` always records a counted hole (E1204)
                let assume_count = f.assumes.len() as u32;
                for reason in &f.assumes {
                    diag.warn(
                        f.span,
                        format!(
                            "E1204: unproven guard in '{}' — explicit @assume(\"{}\") degrades to a counted proof hole [E1204]",
                            f.name, reason
                        ),
                    );
                }

                let Some(gate) = &f.proof_gate else {
                    continue;
                };

                // 2a. T1 Octagon obligation check + E1202 counterexample synthesis
                let oct_discharged =
                    analyze_fn_octagon_obligations(f, gate.fail_on_counterexample, diag);

                // 2b. E1204 counted holes from degraded contract goals not discharged by T1 Octagon
                let degraded_raw = degraded_by_fn
                    .get(&f.name)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[]);
                let mut degraded_hole_count: u32 = 0;
                for (gname, formula, gspan) in degraded_raw {
                    if oct_discharged.contains(*formula) {
                        continue;
                    }
                    degraded_hole_count += 1;
                    diag.warn(
                        *gspan,
                        format!(
                            "E1204: unproven guard in '{}' — {} ('{}') degraded to runtime fallback (counted proof hole) [E1204]",
                            f.name, gname, formula
                        ),
                    );
                }

                let total_holes = assume_count + degraded_hole_count;
                if let Some(budget) = gate.max_holes {
                    if total_holes > budget {
                        diag.error(
                            f.span,
                            format!(
                                "E1205: proof-gate failure in '{}' — {} counted proof hole(s) exceed @proof_gate(max_holes = {}) budget [E1205]",
                                f.name, total_holes, budget
                            ),
                        );
                    }
                }

                // 2c. E1205 pinned backstop check enforcement
                if !gate.pinned_backstops.is_empty() {
                    let mut present: Vec<String> = Vec::new();
                    let mut atoms = Vec::new();
                    for r in &f.requires {
                        contract_split_conjuncts(r, &mut atoms);
                    }
                    for e in &f.ensures {
                        contract_split_conjuncts(e, &mut atoms);
                    }
                    for a in &atoms {
                        present.push(normalize_pred(&contract_atom_text(a)));
                    }
                    for pin in &gate.pinned_backstops {
                        let norm_pin = normalize_pred(pin);
                        if !present.iter().any(|p| p == &norm_pin) {
                            diag.error(
                                f.span,
                                format!(
                                    "E1205: proof-gate failure in '{}' — pinned backstop check '{}' was dropped from requires/ensures [E1205]",
                                    f.name, pin
                                ),
                            );
                        }
                    }
                }
            }
        }
    }

    // 3. Baseline ProofLedger demotion check (E1203)
    if let Some(base) = baseline {
        let live = ProofLedger::from_certs(&db.certificates);
        base.check_demotions(&live, diag);
    }
}

/// Entry point invoked from `check_programs_opts`.
/// Loads `SN_PROOF_LEDGER_BASELINE` if set in the environment.
pub fn verify_programs_default(programs: &[Program], db: &CheckDb, diag: &mut Diagnostics) {
    #[cfg(not(target_arch = "wasm32"))]
    let env_baseline: Option<ProofLedger> = std::env::var("SN_PROOF_LEDGER_BASELINE")
        .ok()
        .and_then(|path| {
            if path.is_empty() {
                return None;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => match ProofLedger::parse(&text) {
                    Ok(ledger) => Some(ledger),
                    Err(msg) => {
                        diag.error(Span::dummy(), msg);
                        None
                    }
                },
                Err(e) => {
                    diag.error(
                        Span::dummy(),
                        format!(
                            "E1203: failed to read proof ledger baseline '{}': {} [E1203]",
                            path, e
                        ),
                    );
                    None
                }
            }
        });
    #[cfg(target_arch = "wasm32")]
    let env_baseline: Option<ProofLedger> = None;

    verify_programs(programs, db, env_baseline.as_ref(), diag);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert::{Atom, AtomOp, CertRecord};

    #[test]
    fn proof_ledger_render_parse_tamper_and_demotion() {
        let certs = vec![CertRecord {
            oid: "sha256:0000".into(),
            site: "exit".into(),
            verdict: "discharged".into(),
            fn_key: "safe_inc".into(),
            atom_ordinal: 1,
            caller: String::new(),
            span: String::new(),
            names: vec!["0".into(), "x".into()],
            atom: Atom {
                op: AtomOp::Ge,
                i: 1,
                j: 0,
                c: 0,
                fold_val: 0,
                formula: "result >= 1".into(),
            },
            assumptions: vec![],
            witnesses: vec![],
            refutation: vec![],
            missing_witness: false,
        }];
        let base = ProofLedger::from_certs(&certs);
        let rendered = base.render();
        let parsed = ProofLedger::parse(&rendered).expect("valid ledger");
        assert_eq!(parsed, base);

        // Tamper verdict from discharged -> fallback without updating hash => E1203
        let tampered = rendered.replace("\tdischarged\t", "\tfallback\t");
        assert!(ProofLedger::parse(&tampered).unwrap_err().contains("E1203"));

        // Genuine demotion in live build => E1203
        let mut demoted_certs = certs;
        demoted_certs[0].verdict = "fallback".into();
        let live = ProofLedger::from_certs(&demoted_certs);
        let mut diag = Diagnostics::default();
        base.check_demotions(&live, &mut diag);
        assert_eq!(diag.errors.len(), 1);
        assert!(diag.errors[0].message.contains("E1203"));
    }
}
