use super::*;

// ---------------------------------------------------------------------
// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε — the
// numeric contract layer (A4's Presburger decidable ladder, the
// final report §7.3's boundary rule, slice 1). The engine is the
// FACTS TABLE (a per-function table of known facts: declared bounds,
// the requires clauses propagated from call chains, literal-folded
// values) over the DBM ZONE LAYER (compiler/src/dbm.rs — rung
// (i)/(ii): x−y ≤ c edges, Floyd–Warshall closure, emptiness ⟺ a
// negative diagonal cycle). THE BOUNDARY RULE, executable:
//   - an atom the engine proves is DISCHARGED (compile-time OK,
//     nothing lowered);
//   - an atom the engine cannot prove but that is Tier L/D DEGRADES
//     to a typed runtime assertion at the boundary — the call site
//     (or the fn entry, for atoms over defaulted params) for
//     requires, the fn exit for ensures — lowered through the
//     fail-fast convention, never silently dropped, priced per atom;
//   - a Tier N atom is E0701 inside a verified fn (all-or-nothing by
//     design, A4 §4 rule 1) and a typed runtime assertion in a
//     plain fn (rule 2).
// The QF-PA solver (rung iii) and the EPAD/Z3 oracle tiers are LATER
// RUNGS — named, not claimed; the classifier and the discharge walk
// below are the slice-1 surface of the ladder.
// ---------------------------------------------------------------------

/// The atom text renderer (the diagnostics and the runtime messages
/// name the identical atom — captured once at extraction).
pub(crate) fn contract_atom_text(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(v) => v.to_string(),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Ident(n) => n.clone(),
        ExprKind::Self_ => "self".into(),
        ExprKind::Unary { op, expr } => match op {
            UnOp::Neg => format!("-{}", contract_atom_text(expr)),
            UnOp::Not => format!("not {}", contract_atom_text(expr)),
            UnOp::BitNot => format!("~{}", contract_atom_text(expr)),
        },
        ExprKind::Binary { op, lhs, rhs } => {
            let sop = match op {
                BinOp::Add => " + ",
                BinOp::Sub => " - ",
                BinOp::Mul => " * ",
                BinOp::Div => " / ",
                BinOp::Mod => " % ",
                BinOp::Pow => " ** ",
                BinOp::Eq => " == ",
                BinOp::Ne => " != ",
                BinOp::Lt => " < ",
                BinOp::Gt => " > ",
                BinOp::Le => " <= ",
                BinOp::Ge => " >= ",
                BinOp::And => " and ",
                BinOp::Or => " or ",
                _ => " ? ",
            };
            format!(
                "{}{}{}",
                contract_atom_text(lhs),
                sop,
                contract_atom_text(rhs)
            )
        }
        ExprKind::Call { callee, .. } => {
            if let ExprKind::Member { base, name } = &callee.kind {
                if name == "length" {
                    return format!("{}.length()", contract_atom_text(base));
                }
            }
            "?".into()
        }
        _ => "?".into(),
    }
}

/// Split a clause into conjunctive ATOMS (the top-level `and`s,
/// including the comparison chains the parser already desugared into
/// `and` trees). Each atom is classified and discharged/priced
/// independently — the boundary rule's "priced per atom".
pub(crate) fn contract_split_conjuncts(e: &Expr, out: &mut Vec<Expr>) {
    match &e.kind {
        ExprKind::Binary { op: BinOp::And, lhs, rhs } => {
            contract_split_conjuncts(lhs, out);
            contract_split_conjuncts(rhs, out);
        }
        _ => out.push(e.clone()),
    }
}

/// THE CLASSIFIER (A4 §4: a total function of atom shape × known
/// bounds — the tier stamp recorded at extraction). Pure walk over
/// the atom's expression:
/// - mod by a non-literal divisor → Tier D (the divisibility ledge);
/// - div by a non-literal divisor → Tier N QuotientByVariable
///   (q = x / y binds q·y = x — division, not mod, is the
///   undecidability vector, the final report §7.2);
/// - a product of two non-literal terms → Tier N Product (MRDP);
/// - everything else in the clause grammar (literals, params, ±,
///   literal-scaled products, mod/div by literals, len() symbols,
///   comparisons, and/or/not) → Tier L.
pub fn contract_classify(e: &Expr) -> ContractTier {
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Ident(_) | ExprKind::Self_ | ExprKind::Bool(_) => {
            ContractTier::Linear
        }
        ExprKind::Unary { op: _, expr } => contract_classify(expr),
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Mod => {
                if int_lit_of(rhs).is_some() {
                    contract_classify(lhs).max_tier(ContractTier::Linear)
                } else {
                    // mod by a variable: the divisibility ledge (A4 §2)
                    ContractTier::Divisibility
                }
            }
            BinOp::Div => {
                if int_lit_of(rhs).is_some() {
                    contract_classify(lhs).max_tier(ContractTier::Linear)
                } else {
                    ContractTier::Nonlinear(NonlinearKind::QuotientByVariable)
                }
            }
            BinOp::Mul => {
                let l_const = is_const_foldable(lhs);
                let r_const = is_const_foldable(rhs);
                if l_const || r_const {
                    // a literal-scaled product is linear (a·x)
                    let other = if l_const { rhs } else { lhs };
                    contract_classify(other).max_tier(ContractTier::Linear)
                } else {
                    ContractTier::Nonlinear(NonlinearKind::Product)
                }
            }
            _ => contract_classify(lhs).max_tier(contract_classify(rhs)),
        },
        ExprKind::Call { callee, .. } => {
            if let ExprKind::Member { base, name } = &callee.kind {
                if name == "length" {
                    // len()/capacity()-style opaque symbols: Tier L as
                    // graph vertices (A4 §2's expressiveness map)
                    return contract_classify(base).max_tier(ContractTier::Linear);
                }
            }
            // an unclassified call shape is not in the slice-1 clause
            // grammar (the validator rejects it first)
            ContractTier::Linear
        }
        _ => ContractTier::Linear,
    }
}

impl ContractTier {
    /// The lattice the classifier composes over: L ⊑ D ⊔ N.
    pub(super) fn max_tier(self, other: ContractTier) -> ContractTier {
        use ContractTier as C;
        match (self, other) {
            (a, b) if a == b => a,
            (C::Nonlinear(k), _) => C::Nonlinear(k),
            (_, C::Nonlinear(k)) => C::Nonlinear(k),
            (C::Divisibility, _) | (_, C::Divisibility) => C::Divisibility,
            _ => C::Linear,
        }
    }
}

pub(super) fn int_lit_of(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(v) => Some(*v),
        ExprKind::Unary { op: UnOp::Neg, expr } => int_lit_of(expr).map(|v| -v),
        _ => None,
    }
}

/// Constant-foldable for the classifier's literal test (the operand
/// side of a product/div/mod): int literals (and their negations).
pub(super) fn is_const_foldable(e: &Expr) -> bool {
    int_lit_of(e).is_some()
}

/// The clause-grammar validator: the condition must be a boolean
/// expression over int-valued terms — literals, the function's int
/// parameters, arithmetic (+, −, literal-scaled *), % and / (by any
/// int-valued divisor — the tier decides discharge), comparisons,
/// and/or/not, and `param.length()` on list parameters. `result` is
/// the ensures-only return-value name. Anything else (strings,
/// calls, member loads, shifts, pow) is rejected — the slice-1
/// boundary, stated in the diagnostic.
pub(super) fn contract_validate_atom(
    e: &Expr,
    int_params: &HashSet<String>,
    list_params: &HashSet<String>,
    allow_result: bool,
    fn_name: &str,
    clause: &str,
) -> Result<(), String> {
    let bad = |what: &str| {
        format!(
            "the {clause} clause of '{fn_name}' must be an int-valued boolean \
             expression over the function's int parameters (and 'result', in \
             ensures): {what} is outside the slice-1 clause grammar — \
             arithmetic (+, -, literal-scaled *), %, /, comparisons, \
             and/or/not, and param.length() on list parameters"
        )
    };
    match &e.kind {
        ExprKind::Int(_) => Ok(()),
        ExprKind::Ident(n) => {
            if n == "result" {
                if allow_result {
                    Ok(())
                } else {
                    Err(format!(
                        "the {clause} clause of '{fn_name}' references \
                         'result' — the return-value name is allowed in \
                         ensures clauses only"
                    ))
                }
            } else if int_params.contains(n) || list_params.contains(n) {
                Ok(())
            } else {
                Err(format!(
                    "the {clause} clause of '{fn_name}' references unknown \
                     name '{n}' — clause conditions are int-valued boolean \
                     expressions over the function's parameters (and \
                     'result', in ensures)"
                ))
            }
        }
        ExprKind::Bool(_) => Ok(()),
        ExprKind::Unary { op, expr } => match op {
            UnOp::Neg | UnOp::Not => {
                contract_validate_atom(expr, int_params, list_params, allow_result, fn_name, clause)
            }
            UnOp::BitNot => Err(bad("bitwise ~")),
        },
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Mod
            | BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::Le
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or => {
                contract_validate_atom(lhs, int_params, list_params, allow_result, fn_name, clause)?;
                contract_validate_atom(rhs, int_params, list_params, allow_result, fn_name, clause)
            }
            _ => Err(bad(&format!("the {op:?} operator"))),
        },
        ExprKind::Call { callee, args, .. } => {
            if let ExprKind::Member { base, name } = &callee.kind {
                if name == "length" && args.is_empty() {
                    return match &base.kind {
                        ExprKind::Ident(n) if list_params.contains(n) => Ok(()),
                        _ => Err(bad("a .length() term not on a list parameter")),
                    };
                }
            }
            Err(bad("a call"))
        }
        _ => Err(bad("the term")),
    }
}

/// The E0701 diagnostic (A4 §4 rule 1: the verified tier is
/// all-or-nothing — a Tier N atom inside a verified fn is a hard
/// error, never a silent degradation; the text names the atom, the
/// rule, and the bounded-degree redemption clause: degrade is a
/// total function of (atom shape × known bounds), not a blanket
/// rule).
pub(super) fn contract_e0701(atom: &ContractAtom, fn_name: &str) -> String {
    let kind = match atom.tier {
        ContractTier::Nonlinear(NonlinearKind::Product) => {
            "Tier N (nonlinear: a variable\u{d7}variable product) — the \
             verified tier is all-or-nothing: every atom must be \
             dischargeable by a terminating decision procedure, and a \
             product is off the decidable ladder (MRDP). Degrade is a \
             total function of (atom shape \u{d7} known bounds), not a \
             blanket rule: DBM-bounded variables redeem by enumeration and \
             univariate atoms by root bounds (A4 \u{a7}4 rule 3) — a \
             two-variable product has no bounded-degree redemption here. \
             Drop 'verified' from '"
        }
        ContractTier::Nonlinear(NonlinearKind::QuotientByVariable) => {
            "Tier N (nonlinear: quotient by a variable — q = x / y binds the \
             product q\u{b7}y = x, and division, not mod, is the \
             undecidability vector) — the verified tier is all-or-nothing: \
             every atom must be dischargeable by a terminating decision \
             procedure. Degrade is a total function of (atom shape \u{d7} \
             known bounds), not a blanket rule: DBM-bounded variables \
             redeem by enumeration and univariate atoms by root bounds (A4 \
             \u{a7}4 rule 3). Drop 'verified' from '"
        }
        _ => unreachable!("E0701 is the Tier N arm"),
    };
    format!(
        "E0701: the contract atom '{text}' in verified fn '{fn_name}' is {kind}\
         {fn_name}' and the atom becomes a typed runtime assertion. [E0701]",
        text = atom.text,
    )
}

/// Collect one function's contract: validate the clauses against the
/// fn's signature, split to atoms, stamp the tiers, fire E0701 for
/// Tier N in a verified fn, and record the fn table entry.
pub(crate) fn contract_collect_fn(f: &FnItem, file: u32, db: &mut CheckDb, diag: &mut Diagnostics) {
    let ckey = contract_key(file, None, &f.name);
    if f.is_abstract {
        diag.error(
            f.span,
            format!(
                "contract clauses on an abstract function are not supported \
                 in slice 1: '{name}' declares no body, so an ensures \
                 obligation has nothing to discharge against and a requires \
                 entry assertion has no prologue to lower into",
                name = f.name
            ),
        );
        return;
    }
    let mut int_params = HashSet::new();
    let mut list_params = HashSet::new();
    for p in &f.params {
        let t = resolve_type_ast(&p.ty, db);
        match &t {
            Type::Int | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32
            | Type::U64 => {
                int_params.insert(p.name.clone());
            }
            Type::List(_) => {
                list_params.insert(p.name.clone());
            }
            _ => {}
        }
    }
    // ensures over 'result' requires an int return.
    if !f.ensures.is_empty() {
        let rt = f.ret.as_ref().map(|t| resolve_type_ast(t, db)).unwrap_or(Type::Void);
        let ret_int = matches!(
            rt,
            Type::Int | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32
                | Type::U64
        );
        if !ret_int {
            diag.error(
                f.span,
                format!(
                    "the ensures clause of '{name}' references 'result' but \
                     the function does not return an int — ensures \
                     conditions are int-valued boolean expressions over the \
                     parameters and the return value",
                    name = f.name
                ),
            );
            return;
        }
    }
    let mut contract = FnContract::default();
    let mut collect_clause = |exprs: &[Expr], clause: &str, out: &mut Vec<ContractAtom>| {
        for clause_expr in exprs {
            let mut atoms = Vec::new();
            contract_split_conjuncts(clause_expr, &mut atoms);
            for a in atoms {
                let text = contract_atom_text(&a);
                if let Err(msg) = contract_validate_atom(
                    &a,
                    &int_params,
                    &list_params,
                    clause == "ensures",
                    &f.name,
                    clause,
                ) {
                    diag.error(a.span, msg);
                    continue;
                }
                let tier = contract_classify(&a);
                out.push(ContractAtom {
                    expr: a,
                    span: clause_expr.span,
                    tier,
                    text,
                });
            }
        }
    };
    collect_clause(&f.requires, "requires", &mut contract.requires);
    collect_clause(&f.ensures, "ensures", &mut contract.ensures);
    // A4 §4 rule 1: Tier N inside a verified fn is E0701, all-or-nothing
    // by design — the stamp fires once per contract, not per call site.
    if f.is_verified {
        for atom in contract.requires.iter().chain(contract.ensures.iter()) {
            if matches!(atom.tier, ContractTier::Nonlinear(_)) {
                diag.error(atom.span, contract_e0701(atom, &f.name));
            }
        }
    }
    contract.verified = f.is_verified;
    db.fn_contracts.insert(ckey, contract);
}

/// The per-fn context build: the local-facts pre-walk, the return set,
/// the fall-through flag, and (for contracted fns) the entry zone —
/// the caller-side fast path every call site inside the fn reads.

/// Parse a linear octagonal term into `(var_a, sign_a, opt_var_b, sign_b, konst)`:
/// handles `x`, `-x`, `x + y`, `x - y`, `x + c`, `x - c`, `c + x`, etc.
fn parse_oct_linear(
    e: &Expr,
    int_params: &HashSet<String>,
) -> Option<(Vec<(String, i64)>, i64)> {
    match &e.kind {
        ExprKind::Int(v) => Some((Vec::new(), *v)),
        ExprKind::Ident(n) if int_params.contains(n) => Some((vec![(n.clone(), 1)], 0)),
        ExprKind::Unary { op: crate::ast::UnOp::Neg, expr: inner } => {
            let (mut terms, k) = parse_oct_linear(inner, int_params)?;
            for (_, s) in &mut terms {
                *s = s.checked_neg()?;
            }
            Some((terms, k.checked_neg()?))
        }
        ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
            let (mut lt, lk) = parse_oct_linear(lhs, int_params)?;
            let (rt, rk) = parse_oct_linear(rhs, int_params)?;
            for (n, s) in rt {
                if let Some(ex) = lt.iter_mut().find(|(en, _)| en == &n) {
                    ex.1 = ex.1.checked_add(s)?;
                } else {
                    lt.push((n, s));
                }
            }
            lt.retain(|(_, s)| *s != 0);
            Some((lt, lk.checked_add(rk)?))
        }
        ExprKind::Binary { op: BinOp::Sub, lhs, rhs } => {
            let (mut lt, lk) = parse_oct_linear(lhs, int_params)?;
            let (rt, rk) = parse_oct_linear(rhs, int_params)?;
            for (n, s) in rt {
                let ns = s.checked_neg()?;
                if let Some(ex) = lt.iter_mut().find(|(en, _)| en == &n) {
                    ex.1 = ex.1.checked_add(ns)?;
                } else {
                    lt.push((n, ns));
                }
            }
            lt.retain(|(_, s)| *s != 0);
            Some((lt, lk.checked_sub(rk)?))
        }
        _ => None,
    }
}

/// Seed a single octagonal comparison `lhs op rhs` into `oct` if it has
/// octagonal shape (±x ± y <= c, ±x <= c, etc.).
fn seed_oct_atom(
    oct: &mut crate::octagon::Octagon,
    oct_vars: &HashMap<String, usize>,
    int_params: &HashSet<String>,
    expr: &Expr,
) {
    let ExprKind::Binary { op, lhs, rhs } = &expr.kind else { return };
    if matches!(op, BinOp::And) {
        seed_oct_atom(oct, oct_vars, int_params, lhs);
        seed_oct_atom(oct, oct_vars, int_params, rhs);
        return;
    }
    let Some((lt, lk)) = parse_oct_linear(lhs, int_params) else { return };
    let Some((rt, rk)) = parse_oct_linear(rhs, int_params) else { return };
    // Compute diff = lhs - rhs: terms + konst
    let mut terms = lt;
    for (n, s) in rt {
        let Some(ns) = s.checked_neg() else { return };
        if let Some(ex) = terms.iter_mut().find(|(en, _)| en == &n) {
            let Some(sum) = ex.1.checked_add(ns) else { return };
            ex.1 = sum;
        } else {
            terms.push((n, ns));
        }
    }
    terms.retain(|(_, s)| *s != 0);
    let Some(konst) = lk.checked_sub(rk) else { return };

    // Helper: seed `sum(terms) <= bound`
    let seed_le = |oct: &mut crate::octagon::Octagon, ts: &[(String, i64)], bound: i64| {
        match ts {
            [(a, 1)] => {
                if let Some(&i) = oct_vars.get(a) { oct.seed_ub(i, bound); }
            }
            [(a, -1)] => {
                if let Some(&i) = oct_vars.get(a) { oct.seed_lb(i, bound.saturating_neg()); }
            }
            [(a, 1), (b, -1)] => {
                if let (Some(&i), Some(&j)) = (oct_vars.get(a), oct_vars.get(b)) {
                    oct.seed_diff(i, j, bound);
                }
            }
            [(a, -1), (b, 1)] => {
                if let (Some(&i), Some(&j)) = (oct_vars.get(a), oct_vars.get(b)) {
                    oct.seed_diff(j, i, bound);
                }
            }
            [(a, 1), (b, 1)] => {
                if let (Some(&i), Some(&j)) = (oct_vars.get(a), oct_vars.get(b)) {
                    oct.seed_sum_ub(i, j, bound);
                }
            }
            [(a, -1), (b, -1)] => {
                if let (Some(&i), Some(&j)) = (oct_vars.get(a), oct_vars.get(b)) {
                    oct.seed_sum_lb(i, j, bound.saturating_neg());
                }
            }
            _ => {}
        }
    };

    let neg_terms: Vec<(String, i64)> = terms.iter().map(|(n, s)| (n.clone(), -*s)).collect();
    // terms + konst <= 0  <=>  terms <= -konst
    match op {
        BinOp::Le => seed_le(oct, &terms, konst.saturating_neg()),
        BinOp::Lt => seed_le(oct, &terms, konst.saturating_neg().saturating_sub(1)),
        BinOp::Ge => seed_le(oct, &neg_terms, konst),
        BinOp::Gt => seed_le(oct, &neg_terms, konst.saturating_sub(1)),
        BinOp::Eq => {
            seed_le(oct, &terms, konst.saturating_neg());
            seed_le(oct, &neg_terms, konst);
        }
        _ => {}
    }
}

pub(crate) fn contract_build_ctx(f: &FnItem, file: u32, db: &mut CheckDb) {
    let ckey = contract_key(file, None, &f.name);
    let mut int_params = HashSet::new();
    let mut list_params = HashSet::new();
    for p in &f.params {
        let t = resolve_type_ast(&p.ty, db);
        match &t {
            Type::Int | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32
            | Type::U64 => {
                int_params.insert(p.name.clone());
            }
            Type::List(_) => {
                list_params.insert(p.name.clone());
            }
            _ => {}
        }
    }
    let mut facts: HashMap<String, LocalFact> = HashMap::new();
    let mut assigned: HashSet<String> = HashSet::new();
    let mut returns: Vec<Expr> = Vec::new();
    contract_walk_stmts(&f.body, &int_params, &mut facts, &mut assigned, &mut returns, true);
    for name in assigned.iter() {
        facts.remove(name);
    }
    let has_fallthrough = !matches!(f.body.last(), Some(Stmt::Return { .. }));
    // The entry zone: the fn's own requires atoms conjoined over its
    // int params + len terms, closed ONCE (the memoized fast path —
    // §7.3: the O(V³) closure is the floor, paid once per function,
    // not per atom per call site).
    let mut entry_zone = None;
    let mut vertices: HashMap<String, usize> = HashMap::new();
    if let Some(contract) = db.fn_contracts.get(&ckey).cloned() {
        if !contract.requires.is_empty() {
            let mut sv = SiteSolver::new(None, &HashMap::new(), &int_params, &list_params, false);
            for atom in &contract.requires {
                sv.seed_atom_edges(&atom.expr);
            }
            let mut zone = sv.finish();
            zone = db.contract_zone_memo.close(zone);
            vertices = sv.vmap.clone();
            entry_zone = Some(zone);
        }
    }
    // T1 Octagon entry zone + proof-guided safe divisor set (DBM ∪ Octagon)
    let mut oct_vars: HashMap<String, usize> = HashMap::new();
    let mut sorted_params: Vec<String> = int_params.iter().cloned().collect();
    sorted_params.sort();
    for (idx, p) in sorted_params.iter().enumerate() {
        oct_vars.insert(p.clone(), idx);
    }
    let mut entry_octagon: Option<crate::octagon::Octagon> = None;
    if !sorted_params.is_empty() {
        if let Some(contract) = db.fn_contracts.get(&ckey).cloned() {
            if !contract.requires.is_empty() {
                let mut oct = crate::octagon::Octagon::top(sorted_params.len());
                for atom in &contract.requires {
                    seed_oct_atom(&mut oct, &oct_vars, &int_params, &atom.expr);
                }
                if oct.tight_close() {
                    entry_octagon = Some(oct);
                }
            }
        }
    }
    let mut proven_safe_divisors: HashSet<String> = HashSet::new();
    for p in &int_params {
        if assigned.contains(p) {
            continue;
        }
        let mut safe = false;
        if let (Some(zone), Some(&vi)) = (&entry_zone, vertices.get(&format!("p:{p}"))) {
            let lb_neg = zone.d[zone.idx(0, vi)];
            if lb_neg < INF && lb_neg.saturating_neg() >= 1 {
                safe = true;
            }
            let ub = zone.d[zone.idx(vi, 0)];
            if ub < INF && ub <= -2 {
                safe = true;
            }
        }
        if !safe {
            if let (Some(oct), Some(&vi)) = (&entry_octagon, oct_vars.get(p)) {
                if oct.lb(vi).map(|l| l >= 1).unwrap_or(false)
                    || oct.ub(vi).map(|u| u <= -2).unwrap_or(false)
                {
                    safe = true;
                }
            }
        }
        if safe {
            proven_safe_divisors.insert(p.clone());
        }
    }
    db.fn_contract_ctx.insert(
        ckey,
        FnContractCtx {
            entry_zone,
            vertices,
            int_params,
            list_params,
            facts,
            returns,
            has_fallthrough,
            entry_octagon,
            oct_vars,
            proven_safe_divisors,
        },
    );
}

/// The syntactic per-fn pre-walk (the "declared bounds" facts-table
/// rows + the return set for the ensures pass). A fact is recorded
/// only at a declaration whose binding is never re-assigned anywhere
/// in the fn — flow-insensitive but conservative (an assignment
/// anywhere kills the fact; loop-carried variables therefore carry no
/// facts — loop-entry facts are a later rung, named, not claimed).
pub(super) fn contract_walk_stmts(
    stmts: &[Stmt],
    int_params: &HashSet<String>,
    facts: &mut HashMap<String, LocalFact>,
    assigned: &mut HashSet<String>,
    returns: &mut Vec<Expr>,
    top: bool,
) {
    for s in stmts {
        contract_walk_stmt(s, int_params, facts, assigned, returns, top);
    }
}

pub(super) fn contract_walk_stmt(
    s: &Stmt,
    int_params: &HashSet<String>,
    facts: &mut HashMap<String, LocalFact>,
    assigned: &mut HashSet<String>,
    returns: &mut Vec<Expr>,
    _top: bool,
) {
    match s {
        Stmt::Decl { names, value, .. } => {
            if let (Some(name), Some(v)) = (names.first(), value) {
                if let Some(fact) = local_fact_of(v, facts, int_params) {
                    facts.insert(name.clone(), fact);
                }
            }
        }
        Stmt::Assign { target, .. } => {
            if let Some(root) = root_ident_of(target) {
                assigned.insert(root);
            }
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                returns.push(v.clone());
            }
        }
        Stmt::If { cond, then_body, else_ifs, else_body, .. } => {
            contract_walk_expr(cond, assigned);
            contract_walk_stmts(then_body, int_params, facts, assigned, returns, false);
            for (c, b) in else_ifs {
                contract_walk_expr(c, assigned);
                contract_walk_stmts(b, int_params, facts, assigned, returns, false);
            }
            if let Some(b) = else_body {
                contract_walk_stmts(b, int_params, facts, assigned, returns, false);
            }
        }
        Stmt::While { cond, body, .. } => {
            contract_walk_expr(cond, assigned);
            contract_walk_stmts(body, int_params, facts, assigned, returns, false);
        }
        Stmt::ForCount { init, cond, step, body, .. } => {
            contract_walk_stmt(init, int_params, facts, assigned, returns, false);
            contract_walk_expr(cond, assigned);
            contract_walk_stmt(step, int_params, facts, assigned, returns, false);
            contract_walk_stmts(body, int_params, facts, assigned, returns, false);
        }
        Stmt::ForIn { name, iter, body, .. } => {
            assigned.insert(name.clone());
            contract_walk_expr(iter, assigned);
            contract_walk_stmts(body, int_params, facts, assigned, returns, false);
        }
        Stmt::Match { expr, arms, default, .. } => {
            contract_walk_expr(expr, assigned);
            for (_, b) in arms {
                contract_walk_stmts(b, int_params, facts, assigned, returns, false);
            }
            if let Some(d) = default {
                contract_walk_stmts(d, int_params, facts, assigned, returns, false);
            }
        }
        Stmt::Guard { cond, else_body, .. } => {
            contract_walk_expr(cond, assigned);
            contract_walk_stmts(else_body, int_params, facts, assigned, returns, false);
        }
        Stmt::Expr(e) => contract_walk_expr(e, assigned),
        // The remaining block statements are walked for RETURNS (an
        // exit inside a region/nursery/frozen/wave/lock/defer block is
        // a real fn exit — the ensures exit zone must model it or a
        // discharge could rest on an unmodeled path = UNSOUND) and for
        // assignments (a fact killed inside a block is killed).
        Stmt::Region { body, .. }
        | Stmt::NurseryBlock { body, .. }
        | Stmt::Frozen { body, .. }
        | Stmt::Unfrozen { body, .. }
        | Stmt::SpawnBlock { body, .. }
        | Stmt::GoroutineBlock { body, .. }
        | Stmt::Defer { body, .. }
        | Stmt::ErrDefer { body, .. }
        | Stmt::Wave { body, .. }
        | Stmt::LockBlock { body, .. } => {
            contract_walk_stmts(body, int_params, facts, assigned, returns, false);
        }
        _ => {}
    }
}

/// Any assignment target root inside an expression context (compound
/// assignment, calls taking inout) invalidates the fact; also collects
/// nested returns inside closures.
pub(super) fn contract_walk_expr(e: &Expr, assigned: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Ident(_) => {}
        ExprKind::Binary { lhs, rhs, .. } => {
            contract_walk_expr(lhs, assigned);
            contract_walk_expr(rhs, assigned);
        }
        ExprKind::Unary { expr, .. } => contract_walk_expr(expr, assigned),
        ExprKind::Call { callee, args, .. } => {
            contract_walk_expr(callee, assigned);
            for a in args {
                match a {
                    Arg::Pos(e) | Arg::Named { value: e, .. } => contract_walk_expr(e, assigned),
                    Arg::Inout(e) => {
                        if let Some(root) = root_ident_of(e) {
                            assigned.insert(root);
                        }
                    }
                }
            }
        }
        ExprKind::Index { base, index } => {
            contract_walk_expr(base, assigned);
            contract_walk_expr(index, assigned);
        }
        ExprKind::Member { base, .. } => contract_walk_expr(base, assigned),
        ExprKind::Lambda { body, .. } => {
            // a closure's body is its own function: assignments inside
            // it may capture, so be conservative for captured names —
            // the fact machinery is slice-1-local.
            let mut dummy_facts: HashMap<String, LocalFact> = HashMap::new();
            let mut inner_assigned: HashSet<String> = HashSet::new();
            let mut dummy_returns = Vec::new();
            contract_walk_stmts(
                body,
                &HashSet::new(),
                &mut dummy_facts,
                &mut inner_assigned,
                &mut dummy_returns,
                false,
            );
            for n in inner_assigned {
                assigned.insert(n);
            }
        }
        _ => {}
    }
}

pub(super) fn root_ident_of(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Ident(n) => Some(n.clone()),
        ExprKind::Index { base, .. } | ExprKind::Member { base, .. } => root_ident_of(base),
        _ => None,
    }
}

/// The declared-bound fact of one initializer (None when the value is
/// not slice-1 fact-shaped).
pub(super) fn local_fact_of(v: &Expr, facts: &HashMap<String, LocalFact>, int_params: &HashSet<String>) -> Option<LocalFact> {
    match &v.kind {
        ExprKind::Int(c) => Some(LocalFact::Known(*c)),
        ExprKind::Unary { op: UnOp::Neg, expr } => match &expr.kind {
            ExprKind::Int(c) => Some(LocalFact::Known(-*c)),
            _ => None,
        },
        ExprKind::Ident(n) => {
            if int_params.contains(n) {
                // an alias of a param resolves through the param's vertex
                Some(LocalFact::Alias(n.clone()))
            } else if let Some(f) = facts.get(n) {
                match f {
                    LocalFact::Known(c) => Some(LocalFact::Known(*c)),
                    LocalFact::Len(n) => Some(LocalFact::Len(*n)),
                    LocalFact::Alias(a) => Some(LocalFact::Alias(a.clone())),
                    LocalFact::Mod(_, _) => None,
                }
            } else {
                None
            }
        }
        ExprKind::List(items) => Some(LocalFact::Len(items.len())),
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                let l = local_fact_of(lhs, facts, int_params)?;
                let r = local_fact_of(rhs, facts, int_params)?;
                match (l, r) {
                    (LocalFact::Known(a), LocalFact::Known(b)) => {
                        // Z0.2 (FINAL_BRIEF_V2.md P0, the wrapping-vs-ℤ hole):
                        // the DBM models saturating ℤ (dbm.rs), so a constant
                        // folded with wrapping arithmetic is a FALSE fact —
                        // `i64::MAX * 2` wrapped to -2 can discharge an atom
                        // the ℤ semantics refute (or refute one ℤ discharges).
                        // Fold with checked_* and DROP the fact on overflow:
                        // the fact carries the no-overflow premise, and when
                        // it cannot be established, every discharge that
                        // would have used the fact degrades to the honest
                        // runtime assertion instead. Division by zero and
                        // i64::MIN / -1 drop the fact for the same reason.
                        let v = match op {
                            BinOp::Add => a.checked_add(b)?,
                            BinOp::Sub => a.checked_sub(b)?,
                            BinOp::Mul => a.checked_mul(b)?,
                            BinOp::Div => a.checked_div(b)?,
                            _ => unreachable!(),
                        };
                        Some(LocalFact::Known(v))
                    }
                    _ => None,
                }
            }
            // r = a % m: keep the operand exprs — the remainder range
            // axiom's subject (the modulus interval gates the axiom at
            // query time).
            BinOp::Mod => Some(LocalFact::Mod(
                    Box::new(lhs.as_ref().clone()),
                    Box::new(rhs.as_ref().clone()),
                )),
            _ => None,
        },
        _ => None,
    }
}

// ---------------------------------------------------------------------
// Wave 15 (Impl-T): the discharge engine. One solver serves the three
// discharge contexts — the fn-entry zone build (the callee's own
// requires atoms seeded as facts), the call-site test (the callee's
// atoms substituted with the caller's argument terms, read against
// the caller's projected entry zone + local facts), and the ensures
// exit test (the entry zone + per-return-site result bindings,
// joined per Miné Thm 4.2 — the over-approximating lattice join,
// sound not exact). Discharge-what-you-can, watch-the-rest.
// ---------------------------------------------------------------------

/// A normalized linear form over site vertices. The DBM-testable
/// shapes are: no vertex (a constant — folded), or exactly one vertex
/// with coefficient ±1 (a difference/interval bound). Multi-vertex
/// sums and |coeff| ≠ 1 are the octagon/Presburger rungs — named, not
/// claimed; opaque terms (calls, unknown locals) are never
/// discharged, only degraded — sound but not complete, priced per
/// atom.
#[derive(Clone, Debug)]
pub(crate) struct NormForm {
    pub(crate) terms: Vec<(String, i64)>,
    pub(crate) konst: i64,
    pub(crate) opaque: bool,
}

impl NormForm {
    pub(crate) fn konst(c: i64) -> Self {
        NormForm { terms: Vec::new(), konst: c, opaque: false }
    }
    pub(crate) fn vert(name: &str, coeff: i64) -> Self {
        NormForm { terms: vec![(name.to_string(), coeff)], konst: 0, opaque: false }
    }
    pub(crate) fn opaque() -> Self {
        NormForm { terms: Vec::new(), konst: 0, opaque: true }
    }
    pub(crate) fn add(self, other: NormForm, sign: i64) -> NormForm {
        let mut terms = self.terms;
        for (v, c) in other.terms {
            if let Some(slot) = terms.iter_mut().find(|(t, _)| t == &v) {
                slot.1 += sign * c;
            } else {
                terms.push((v, sign * c));
            }
        }
        terms.retain(|(_, c)| *c != 0);
        NormForm {
            terms,
            konst: self.konst + sign * other.konst,
            opaque: self.opaque || other.opaque,
        }
    }
}

pub(super) enum AtomVerdict {
    Discharged,
    /// The engine proved the negation (the conjoined atom closed to a
    /// negative diagonal cycle): the assertion will always fail.
    Refuted,
    /// The engine could not prove it: the typed runtime assertion
    /// carries the atom (the boundary rule's degradation).
    Degraded,
}

/// The per-site solver: resolves terms to vertices, seeds the zone
/// (caller-zone projection + len seeds + the mod range axiom), and
/// tests atoms against the closed matrix.
pub(crate) struct SiteSolver {
    /// The context zone (closed): the caller's entry zone at a call
    /// site, the fn's own entry zone at the ensures pass, None at the
    /// entry-zone build itself.
    context: Option<(Dbm, HashMap<String, usize>)>,
    facts: HashMap<String, LocalFact>,
    int_params: HashSet<String>,
    list_params: HashSet<String>,
    allow_result: bool,
    pub(crate) vmap: HashMap<String, usize>,
    pub(crate) names: Vec<String>,
    edges: Vec<(usize, usize, i64)>,
    /// P2 (CERT-KERNEL, ARCH v3 ruling B3): the COMPLETE edge capture
    /// with provenance — every seed site tags here (EdgeKind);
    /// `edges` is still drained by `finish()` exactly as before, so
    /// the zone path is byte-identical, while this list is what the
    /// certificate emitters snapshot as the site's assumption record
    /// (and what the kernel independently re-derives). Never drained.
    pub(crate) retained_edges: Vec<(usize, usize, i64, EdgeKind)>,
}

impl SiteSolver {
    pub(crate) fn new(
        context: Option<(Dbm, HashMap<String, usize>)>,
        facts: &HashMap<String, LocalFact>,
        int_params: &HashSet<String>,
        list_params: &HashSet<String>,
        allow_result: bool,
    ) -> Self {
        // vertex 0 is the zero constant (dbm.rs's convention) — it is
        // in the vmap so the context projection copies the interval
        // edges (x ≤ c bounds live on the 0-column/row)
        let mut vmap = HashMap::new();
        vmap.insert("0".to_string(), 0usize);
        SiteSolver {
            context,
            facts: facts.clone(),
            int_params: int_params.clone(),
            list_params: list_params.clone(),
            allow_result,
            vmap,
            names: vec!["0".into()],
            edges: Vec::new(),
            retained_edges: Vec::new(),
        }
    }

    pub(crate) fn vert(&mut self, name: &str) -> usize {
        if let Some(i) = self.vmap.get(name) {
            return *i;
        }
        let i = self.names.len();
        self.names.push(name.to_string());
        self.vmap.insert(name.to_string(), i);
        i
    }

    /// Seed one edge, tagged with its provenance (ruling B3): the
    /// live `edges` list (drained by finish, unchanged) AND the
    /// retained capture (never drained — the emitters' record).
    pub(crate) fn seed(&mut self, i: usize, j: usize, c: i64, kind: EdgeKind) {
        self.edges.push((i, j, c));
        self.retained_edges.push((i, j, c, kind));
    }

    /// x ≥ lo ⟺ 0 − x ≤ −lo (a zero-var difference edge).
    pub(crate) fn seed_lb(&mut self, x: usize, lo: i64, kind: EdgeKind) {
        self.seed(0, x, -lo, kind);
    }

    /// x ≤ hi ⟺ x − 0 ≤ hi.
    pub(crate) fn seed_ub(&mut self, x: usize, hi: i64, kind: EdgeKind) {
        self.seed(x, 0, hi, kind);
    }

    /// The context zone's closed bound on a context vertex name
    /// (the mod range axiom's gate reads the modulus's interval).
    pub(crate) fn ctx_lb(&self, name: &str) -> Option<i64> {
        let (z, vmap) = self.context.as_ref()?;
        let i = vmap.get(name)?;
        z.lb(*i)
    }
    pub(crate) fn ctx_ub(&self, name: &str) -> Option<i64> {
        let (z, vmap) = self.context.as_ref()?;
        let i = vmap.get(name)?;
        z.ub(*i)
    }

    /// THE REMAINDER RANGE AXIOM (A4 §2's Tier D discharge, Strata's
    /// Euclidean-% rule adapted to THIS runtime's truncating %): for
    /// r = a % m with m's interval known positive, r ∈ [−(m−1), m−1] —
    /// two DBM edges given m's interval: r − m ≤ −1 (r < m against
    /// the modulus VERTEX) plus the interval edges from m's upper
    /// bound. A RANGE FACT, never a divisibility solve. NOTE the
    /// honest deviation: Strata's rule is stated for EUCLIDEAN mod
    /// (0 ≤ r < m); this language's runtime % is C-truncating
    /// (r has the dividend's sign), and discharging 0 ≤ r under the
    /// Euclidean constants would be UNSOUND against the semantics
    /// that actually run — the axiom is stated for the truncating
    /// semantics, and `0 <= x % m` correctly does NOT follow (it
    /// degrades unless the dividend's non-negativity is itself a
    /// fact, which the DBM cannot combine here — the octagon/QF-PA
    /// rungs).
    pub(crate) fn axiom_mod_edges(&mut self, mod_name: &str, dividend_form: &NormForm, modulus_form: &NormForm) -> bool {
        let r = self.vert(mod_name);
        if modulus_form.opaque {
            return false;
        }
        match modulus_form.terms.first() {
            Some((m, c)) if *c == 1 && modulus_form.terms.len() == 1 => {
                // the modulus is a vertex: gate on its interval, then
                // seed r − m ≤ −1 (r < m) + r's interval from m's ub.
                let (lb, ub) = (self.ctx_lb(m), self.ctx_ub(m));
                if lb.map(|l| l >= 1).unwrap_or(false) {
                    let mi = self.vert(m);
                    self.seed(r, mi, -1, EdgeKind::Axiom);
                    if let Some(hi) = ub {
                        // r ≤ m−1 ≤ hi−1 and r ≥ 1−m ≥ 1−hi
                        self.seed_ub(r, hi - 1, EdgeKind::Axiom);
                        self.seed_lb(r, 1 - hi, EdgeKind::Axiom);
                    }
                    // T2: non-negative dividend sign axiom: a >= 0 && m >= 1 => a % m >= 0
                    let div_nonneg = !dividend_form.opaque && (
                        (dividend_form.terms.is_empty() && dividend_form.konst >= 0) ||
                        (dividend_form.terms.len() == 1 && dividend_form.terms[0].1 == 1 && dividend_form.konst >= 0
                            && self.ctx_lb(&dividend_form.terms[0].0).map(|l| l >= 0).unwrap_or(false))
                    );
                    if div_nonneg {
                        self.seed_lb(r, 0, EdgeKind::Axiom);
                    }
                    true
                } else {
                    false
                }
            }
            None => {
                // the modulus folded to a positive constant: the
                // interval edges directly.
                let k = modulus_form.konst;
                if k >= 1 {
                    self.seed_ub(r, k - 1, EdgeKind::Axiom);
                    self.seed_lb(r, 1 - k, EdgeKind::Axiom);
                    // T2: non-negative dividend sign axiom: a >= 0 && k >= 1 => a % k >= 0
                    let div_nonneg = !dividend_form.opaque && (
                        (dividend_form.terms.is_empty() && dividend_form.konst >= 0) ||
                        (dividend_form.terms.len() == 1 && dividend_form.terms[0].1 == 1 && dividend_form.konst >= 0
                            && self.ctx_lb(&dividend_form.terms[0].0).map(|l| l >= 0).unwrap_or(false))
                    );
                    if div_nonneg {
                        self.seed_lb(r, 0, EdgeKind::Axiom);
                    }
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Resolve one term to a normalized form, allocating vertices and
    /// seeding derivable edges (the mod axiom) as it goes. Idempotent:
    /// re-resolving the same term allocates nothing new.
    pub(crate) fn resolve(&mut self, e: &Expr) -> NormForm {
        match &e.kind {
            ExprKind::Int(v) => NormForm::konst(*v),
            ExprKind::Bool(_) => NormForm::opaque(),
            ExprKind::Ident(n) => {
                if n == "result" && self.allow_result {
                    let i = self.vert("result");
                    let _ = i;
                    return NormForm::vert("result", 1);
                }
                if self.int_params.contains(n) {
                    // the param vertex is allocated HERE — the form
                    // names it and the zone must carry it (the
                    // context projection copies its bounds)
                    let v = format!("p:{n}");
                    let i = self.vert(&v);
                    let _ = i;
                    return NormForm::vert(&v, 1);
                }
                match self.facts.get(n) {
                    Some(LocalFact::Known(c)) => NormForm::konst(*c),
                    Some(LocalFact::Len(k)) => NormForm::konst(*k as i64),
                    Some(LocalFact::Alias(a)) => {
                        let a = a.clone();
                        // an alias of a param (or of another known
                        // local) resolves through the target
                        let sub = Expr {
                            kind: ExprKind::Ident(a),
                            span: e.span,
                        };
                        self.resolve(&sub)
                    }
                    Some(LocalFact::Mod(a, m)) => {
                        // the local's value IS the mod term — resolve
                        // the term itself (fresh vertex keyed by text)
                        let term = Expr {
                            kind: ExprKind::Binary {
                                op: BinOp::Mod,
                                lhs: a.clone(),
                                rhs: m.clone(),
                            },
                            span: e.span,
                        };
                        self.resolve(&term)
                    }
                    None => NormForm::opaque(),
                }
            }
            ExprKind::Unary { op: UnOp::Neg, expr } => {
                let inner = self.resolve(expr);
                let zero = NormForm::konst(0);
                zero.add(inner, -1)
            }
            ExprKind::Unary { op: UnOp::Not, expr } => {
                // `not` at term position only wraps comparisons; the
                // atom test handles it — a bare `not` term is opaque
                // here.
                let _ = expr;
                NormForm::opaque()
            }
            ExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::Add => {
                    let l = self.resolve(lhs);
                    let r = self.resolve(rhs);
                    l.add(r, 1)
                }
                BinOp::Sub => {
                    let l = self.resolve(lhs);
                    let r = self.resolve(rhs);
                    l.add(r, -1)
                }
                BinOp::Mul => {
                    // a literal-scaled product: scale the other side
                    let l = self.resolve(lhs);
                    let r = self.resolve(rhs);
                    let scale = |k: i64, f: NormForm| NormForm {
                        terms: f
                            .terms
                            .iter()
                            .map(|(v, c)| (v.clone(), c * k))
                            .collect(),
                        konst: f.konst * k,
                        opaque: f.opaque,
                    };
                    if l.terms.is_empty() && !l.opaque && l.konst != 0 {
                        scale(l.konst, r)
                    } else if r.terms.is_empty() && !r.opaque && r.konst != 0 {
                        scale(r.konst, l)
                    } else if l.terms.is_empty() && !l.opaque && l.konst == 0 {
                        NormForm::konst(0)
                    } else if r.terms.is_empty() && !r.opaque && r.konst == 0 {
                        NormForm::konst(0)
                    } else {
                        NormForm::opaque()
                    }
                }
                BinOp::Mod => {
                    let l = self.resolve(lhs);
                    let m = self.resolve(rhs);
                    // constant mod folds outright (the discharge of
                    // mod-by-literal atoms with known operands) —
                    // Rust's % is C-truncating, exactly the runtime's
                    // semantics (sn_mod_i64).
                    if l.terms.is_empty() && !l.opaque && m.terms.is_empty() && !m.opaque && m.konst != 0 {
                        return NormForm::konst(l.konst % m.konst);
                    }
                    // the mod vertex: keyed by the term's canonical
                    // text (stable across the atoms of one site)
                    let name = format!("mod:{}", contract_atom_text(e));
                    let applied = self.axiom_mod_edges(&name, &l, &m);
                    if applied {
                        NormForm::vert(&name, 1)
                    } else {
                        // no axiom (the modulus's interval unknown or
                        // non-positive): an unusable vertex — the atom
                        // degrades, never silently passes
                        let _ = self.vert(&name);
                        NormForm::opaque()
                    }
                }
                BinOp::Div => {
                    // T3: constant integer division fold (checked_div avoids i64::MIN / -1 overflow)
                    let l = self.resolve(lhs);
                    let r = self.resolve(rhs);
                    if !l.opaque && l.terms.is_empty() && !r.opaque && r.terms.is_empty() && r.konst != 0 {
                        if let Some(q) = l.konst.checked_div(r.konst) {
                            return NormForm::konst(q);
                        }
                    }
                    NormForm::opaque()
                }
                _ => NormForm::opaque(),
            },
            ExprKind::Call { callee, args, .. } => {
                if let ExprKind::Member { base, name } = &callee.kind {
                    if name == "length" && args.is_empty() {
                        if let ExprKind::Ident(n) = &base.kind {
                            if self.list_params.contains(n) {
                                // len()/capacity as an opaque vertex
                                // with the DBM-seeded relation len ≥ 0
                                // (A4 §2: "graph vertices with
                                // DBM-seeded relations")
                                let v = format!("len:p:{n}");
                                let i = self.vert(&v);
                                let _ = i;
                                self.seed_lb(i, 0, EdgeKind::Fact);
                                return NormForm::vert(&v, 1);
                            }
                            if let Some(LocalFact::Len(k)) = self.facts.get(n) {
                                return NormForm::konst(*k as i64);
                            }
                        }
                    }
                }
                NormForm::opaque()
            }
            _ => NormForm::opaque(),
        }
    }

    /// Seed one atom's own edge into the zone (the entry-zone build:
    /// the fn's requires atoms are FACTS, assumed at entry — recorded
    /// as edges, not tested).
    pub(crate) fn seed_atom_edges(&mut self, atom: &Expr) {
        let Some((lhs, rhs, op)) = cmp_shape_of(atom) else {
            return; // or/other shapes: the entry build records only
                    // comparison facts (sound — fewer facts, never more)
        };
        let l = self.resolve(&lhs);
        let r = self.resolve(&rhs);
        let f = l.clone().add(r.clone(), -1);
        if f.opaque {
            return;
        }
        if f.terms.is_empty() {
            // a constant fact: TRUE adds nothing; FALSE empties the
            // zone (the function is vacuous — every call site will
            // refute against the caller's own propagated zone).
            let holds = match op {
                BinOp::Le => f.konst <= 0,
                BinOp::Lt => f.konst < 0,
                BinOp::Ge => f.konst >= 0,
                BinOp::Gt => f.konst > 0,
                BinOp::Eq => f.konst == 0,
                BinOp::Ne => f.konst != 0,
                _ => true,
            };
            if !holds {
                self.seed(0, 0, -1, EdgeKind::Seed);
            }
            return;
        }
        let Some((i, j, c)) = form_edge(&f, op) else { return };
        let (i, j) = (self.vert_index(&i), self.vert_index(&j));
        if let (Some(i), Some(j)) = (i, j) {
            self.seed(i, j, c, EdgeKind::Seed);
        }
    }

    pub(crate) fn vert_index(&self, name: &str) -> Option<usize> {
        if name == "0" {
            return Some(0);
        }
        self.vmap.get(name).copied()
    }

    /// Build the zone: the context projection (the caller's closed
    /// entry zone restricted to this site's vertices — the submatrix
    /// of a closed DBM is the closed projection, so no re-closure is
    /// lost) + every seeded edge. NOT closed — the caller closes
    /// (through the memo when it has one).
    pub(crate) fn finish(&mut self) -> Dbm {
        let n = self.names.len();
        let mut z = Dbm::top(n);
        // the context projection — cloned off self first: the loop
        // below reads the pair while tagging `retained_edges` (P2,
        // ruling B3: every projected cell is captured as an EdgeKind::Ctx
        // assumption — this HashMap-iteration site is exactly the
        // nondeterministic ordering the record's canonical sort fixes,
        // ruling B6). Trivial identity projections (x_i − x_i ≤ c with
        // c ≥ 0) carry no information and are not captured; a projected
        // negative self-loop IS captured — it is a real bound.
        if let Some((cz, cvmap)) = self.context.clone() {
            for (an, ai) in &self.vmap {
                let Some(&cai) = cvmap.get(an) else { continue };
                for (bn, bi) in &self.vmap {
                    if let Some(&cbi) = cvmap.get(bn) {
                        let c = cz.d[cz.idx(cai, cbi)];
                        if c < INF {
                            z.seed(*ai, *bi, c);
                            if !(*ai == *bi && c >= 0) {
                                self.retained_edges.push((*ai, *bi, c, EdgeKind::Ctx));
                            }
                        }
                    }
                }
            }
        }
        for (i, j, c) in self.edges.drain(..) {
            if i < n && j < n {
                z.seed(i, j, c);
            }
        }
        z
    }
}

/// The comparison shape of an atom: (lhs, rhs, op) with `not`
/// negations pushed in (not (a < b) ⟹ a >= b). None for non-
/// comparison atoms (or/eq handled by their own arms).
pub(crate) fn cmp_shape_of(e: &Expr) -> Option<(Expr, Expr, BinOp)> {
    match &e.kind {
        ExprKind::Binary { op, lhs, rhs }
            if matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge) =>
        {
            Some((lhs.as_ref().clone(), rhs.as_ref().clone(), *op))
        }
        ExprKind::Unary { op: UnOp::Not, expr } => {
            let (l, r, o) = cmp_shape_of(expr)?;
            let flipped = match o {
                BinOp::Lt => BinOp::Ge,
                BinOp::Gt => BinOp::Le,
                BinOp::Le => BinOp::Gt,
                BinOp::Ge => BinOp::Lt,
                BinOp::Eq => BinOp::Ne,
                BinOp::Ne => BinOp::Eq,
                _ => return None,
            };
            Some((l, r, flipped))
        }
        _ => None,
    }
}

/// Does the atom reference a callee parameter the caller did NOT
/// bind (a defaulted-out param)? Those atoms degrade to the FN ENTRY
/// — the call site has no value for the param.
pub(super) fn atom_refs_unbound_param(e: &Expr, bound: &HashSet<String>) -> bool {
    match &e.kind {
        ExprKind::Ident(n) => !bound.contains(n),
        ExprKind::Binary { lhs, rhs, .. } => {
            atom_refs_unbound_param(lhs, bound) || atom_refs_unbound_param(rhs, bound)
        }
        ExprKind::Unary { expr, .. } => atom_refs_unbound_param(expr, bound),
        ExprKind::Call { callee, args, .. } => {
            atom_refs_unbound_param(callee, bound)
                || args.iter().any(|a| match a {
                    Arg::Pos(x) | Arg::Inout(x) => atom_refs_unbound_param(x, bound),
                    Arg::Named { value, .. } => atom_refs_unbound_param(value, bound),
                })
        }
        ExprKind::Member { base, .. } => atom_refs_unbound_param(base, bound),
        _ => false,
    }
}

/// Substitute the callee's parameter names with the caller's argument
/// terms (the site discharge runs on the caller's side of the edge;
/// the stored site check keeps the ORIGINAL atom — the IR binds the
/// callee's params to the evaluated argument values).
pub(crate) fn contract_subst(e: &Expr, map: &HashMap<String, Expr>) -> Expr {
    match &e.kind {
        ExprKind::Ident(n) => map.get(n).cloned().unwrap_or_else(|| e.clone()),
        ExprKind::Binary { op, lhs, rhs } => Expr {
            kind: ExprKind::Binary {
                op: *op,
                lhs: Box::new(contract_subst(lhs, map)),
                rhs: Box::new(contract_subst(rhs, map)),
            },
            span: e.span,
        },
        ExprKind::Unary { op, expr } => Expr {
            kind: ExprKind::Unary {
                op: *op,
                expr: Box::new(contract_subst(expr, map)),
            },
            span: e.span,
        },
        ExprKind::Call { callee, type_args, args } => Expr {
            kind: ExprKind::Call {
                callee: Box::new(contract_subst(callee, map)),
                type_args: type_args.clone(),
                args: args
                    .iter()
                    .map(|a| match a {
                        Arg::Pos(x) => Arg::Pos(contract_subst(x, map)),
                        Arg::Inout(x) => Arg::Inout(contract_subst(x, map)),
                        Arg::Named { name, value } => Arg::Named {
                            name: name.clone(),
                            value: contract_subst(value, map),
                        },
                    })
                    .collect(),
            },
            span: e.span,
        },
        ExprKind::Member { base, name } => Expr {
            kind: ExprKind::Member {
                base: Box::new(contract_subst(base, map)),
                name: name.clone(),
            },
            span: e.span,
        },
        _ => e.clone(),
    }
}

/// One atom's resolved shape at a site (phase A's output; the closed
/// zone is phase B; the verdict is phase C — resolution allocates
/// vertices so it must complete before the zone is built).
pub(crate) enum SiteAtom {
    Cmp { l: NormForm, r: NormForm, op: BinOp },
    /// A non-comparison shape (an `or`, a bare term): folded when
    /// constant, degraded otherwise.
    Fold(Option<bool>),
}

/// Phase C: the verdict for one atom against the CLOSED site zone.
pub(super) fn contract_verdict(zone: &Dbm, sv: &SiteSolver, sa: &SiteAtom) -> AtomVerdict {
    match sa {
        SiteAtom::Fold(Some(true)) => AtomVerdict::Discharged,
        SiteAtom::Fold(Some(false)) => AtomVerdict::Refuted,
        SiteAtom::Fold(None) => AtomVerdict::Degraded,
        SiteAtom::Cmp { l, r, op } => {
            let f = l.clone().add(r.clone(), -1);
            if f.opaque {
                return AtomVerdict::Degraded;
            }
            if f.terms.is_empty() {
                // the pure-constant atom folds: proven or refuted
                let k = f.konst;
                return match op {
                    BinOp::Le if k <= 0 => AtomVerdict::Discharged,
                    BinOp::Lt if k < 0 => AtomVerdict::Discharged,
                    BinOp::Ge if k >= 0 => AtomVerdict::Discharged,
                    BinOp::Gt if k > 0 => AtomVerdict::Discharged,
                    BinOp::Eq if k == 0 => AtomVerdict::Discharged,
                    BinOp::Ne if k != 0 => AtomVerdict::Discharged,
                    BinOp::Le | BinOp::Lt | BinOp::Ge | BinOp::Gt | BinOp::Eq | BinOp::Ne => {
                        AtomVerdict::Refuted
                    }
                    _ => AtomVerdict::Degraded,
                };
            }
            match op {
                BinOp::Eq => {
                    // x = y ⟺ two edges; both implied → discharged;
                    // either conjoin empty → refuted
                    let (le, ge) = (
                        sv.edge_index(&f, BinOp::Le),
                        sv.edge_index(&f, BinOp::Ge),
                    );
                    match (le, ge) {
                        (Some((i, j, c)), Some((i2, j2, c2))) => {
                            if zone.implies(i, j, c) && zone.implies(i2, j2, c2) {
                                AtomVerdict::Discharged
                            } else if zone.conjoined(i, j, c).is_empty()
                                || zone.conjoined(i2, j2, c2).is_empty()
                            {
                                AtomVerdict::Refuted
                            } else {
                                AtomVerdict::Degraded
                            }
                        }
                        _ => AtomVerdict::Degraded,
                    }
                }
                BinOp::Ne => AtomVerdict::Degraded, // non-convex (A4 §2: parity is not a zone)
                _ => {
                    // the interval shape (one vertex ± const) and THE
                    // DIFFERENCE BOUND (two vertices, +1/−1) both
                    // reduce through form_edge; the shapes the zone
                    // layer cannot carry (same-sign sums, |coeff| ≠
                    // 1, 3+ variables) return None — the honest
                    // degrade, never a false discharge
                    match sv.edge_index(&f, *op) {
                        Some((i, j, c)) => {
                            if zone.implies(i, j, c) {
                                AtomVerdict::Discharged
                            } else if zone.conjoined(i, j, c).is_empty() {
                                AtomVerdict::Refuted
                            } else {
                                AtomVerdict::Degraded
                            }
                        }
                        None => AtomVerdict::Degraded,
                    }
                }
            }
        }
    }
}

impl SiteSolver {
    /// The (vertex-name, vertex-name, bound) edge of a resolved form
    /// under a comparison op — THE DBM EDGE SHAPES (A4 rung (i)): the
    /// interval bound (one vertex ± const, the other side the zero
    /// vertex) and THE DIFFERENCE BOUND x − y ≤ c (two vertices with
    /// coefficients +1/−1 — the classic index-vs-len shape).
    /// Returns None for the shapes the zone layer cannot carry:
    /// sums of same-sign variables (the octagon rung ±x±y ≤ c),
    /// |coeff| ≠ 1, opaque terms, and != (non-convex — A4 §2: parity
    /// is not a zone).
    pub(crate) fn edge_index(&self, f: &NormForm, op: BinOp) -> Option<(usize, usize, i64)> {
        let (i, j, c) = form_edge(f, op)?;
        let i = self.vert_index(&i)?;
        let j = self.vert_index(&j)?;
        Some((i, j, c))
    }
}

/// The canonical edge reduction of a resolved form F under op:
/// "zone ⟹ x_i − x_j ≤ bound" is exactly "zone ⟹ F ⊲ 0".
pub(crate) fn form_edge(f: &NormForm, op: BinOp) -> Option<(String, String, i64)> {
    if f.opaque {
        return None;
    }
    match f.terms.len() {
        0 => None, // constant atoms fold before the edge test
        1 => {
            let (v, a) = &f.terms[0];
            let b = f.konst;
            if *a != 1 && *a != -1 {
                return None;
            }
            Some(match (*a, op) {
                (1, BinOp::Le) => (v.clone(), "0".into(), -b),
                (1, BinOp::Lt) => (v.clone(), "0".into(), -b - 1),
                (1, BinOp::Ge) => ("0".into(), v.clone(), b),
                (1, BinOp::Gt) => ("0".into(), v.clone(), b - 1),
                (-1, BinOp::Le) => ("0".into(), v.clone(), -b),
                (-1, BinOp::Lt) => ("0".into(), v.clone(), -b - 1),
                (-1, BinOp::Ge) => (v.clone(), "0".into(), b),
                (-1, BinOp::Gt) => (v.clone(), "0".into(), b - 1),
                _ => return None,
            })
        }
        2 => {
            // THE DIFFERENCE BOUND: F = v − w + c (coefficients +1/−1
            // after normalization) — the shape the whole rung is
            // named for. Same-sign sums (x + y ≤ c) are the octagon
            // rung, not a zone.
            let (v, av) = &f.terms[0];
            let (w, aw) = &f.terms[1];
            if !((*av == 1 && *aw == -1) || (*av == -1 && *aw == 1)) {
                return None;
            }
            let (big, small, c) = if *av == 1 {
                (v.clone(), w.clone(), f.konst)
            } else {
                (w.clone(), v.clone(), f.konst)
            };
            // F = big − small + c ⊲ 0
            Some(match op {
                BinOp::Le => (big, small, -c),
                BinOp::Lt => (big, small, -c - 1),
                BinOp::Ge => (small, big, c),
                BinOp::Gt => (small, big, c - 1),
                _ => return None,
            })
        }
        _ => None, // 3+ variables: the Presburger rungs
    }
}

/// The ensures pass: the fn's exit zone over (entry vertices ∪ result
/// ∪ the atoms'/bindings' terms — ONE shared vertex space), built per
/// return site (the entry zone + that site's result binding) and
/// JOINED (Miné Thm 4.2 — the over-approximating lattice join: sound,
/// not exact; the join is where the convexity price is paid, in
/// discharged atoms). Each ensures atom then discharges, refutes, or
/// degrades against the joined zone — the degraded atoms lower to the
/// typed runtime assertion at every return.
/// Z0.1/GOALBOARD: render "what the engine had" at a verdict site — the
/// flow-insensitive facts table plus the zone's per-vertex interval
/// readout. The caveat travels with the text: these are the facts the
/// engine KNEW (a fact is recorded only at a declaration that is never
/// re-assigned — killed on any assignment), not a claim about what is
/// true at every point of the function.
pub(super) fn goal_facts_line(
    facts: &HashMap<String, LocalFact>,
    zone: Option<&Dbm>,
    vertices: Option<&HashMap<String, usize>>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut names: Vec<&String> = facts.keys().collect();
    names.sort();
    for n in names {
        match &facts[n] {
            LocalFact::Known(k) => parts.push(format!("{n} = {k}")),
            LocalFact::Len(l) => parts.push(format!("{n}.length() = {l}")),
            LocalFact::Mod(_, _) => parts.push(format!("{n} = a % m (mod fact)")),
            LocalFact::Alias(a) => parts.push(format!("{n} = {a} (alias)")),
        }
    }
    if let (Some(z), Some(vmap)) = (zone, vertices) {
        let mut vnames: Vec<(&String, &usize)> = vmap.iter().collect();
        vnames.sort();
        for (n, i) in vnames {
            let lb = z.lb(*i).map(|v| v.to_string()).unwrap_or_else(|| "-inf".into());
            let ub = z.ub(*i).map(|v| v.to_string()).unwrap_or_else(|| "+inf".into());
            parts.push(format!("{n} ∈ [{lb}, {ub}]"));
        }
    }
    if parts.is_empty() {
        "facts the engine had: (none)".to_string()
    } else {
        format!("facts the engine had: {}", parts.join(", "))
    }
}

pub(super) fn contract_ensures_pass(f: &FnItem, file: u32, db: &mut CheckDb, diag: &mut Diagnostics) {
    let ckey = contract_key(file, None, &f.name);
    let Some(contract) = db.fn_contracts.get(&ckey).cloned() else { return };
    if contract.ensures.is_empty() {
        return;
    }
    let Some(ctx) = db.fn_contract_ctx.get(&ckey).cloned() else { return };
    let entry = ctx.entry_zone.clone().unwrap_or_else(|| Dbm::top(1));
    let entry_vmap = ctx.vertices.clone();
    // ONE solver for the whole pass: every ensures atom and every
    // return binding resolves once, so the vertex space is shared and
    // the per-site zones (and their join) are over the same indices.
    let mut sv = SiteSolver::new(
        Some((entry.clone(), entry_vmap)),
        &ctx.facts,
        &ctx.int_params,
        &ctx.list_params,
        true,
    );
    // resolve the ensures atoms (vertices + axiom edges allocated)
    let mut shapes = Vec::new();
    for atom in &contract.ensures {
        shapes.push(site_atom_shape(&mut sv, &atom.expr));
    }
    // resolve the return bindings
    let ret_int = f
        .ret
        .as_ref()
        .map(|t| {
            matches!(
                resolve_type_ast(t, db),
                Type::Int | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32
                    | Type::U64
            )
        })
        .unwrap_or(false);
    let mut sites: Vec<NormForm> = Vec::new();
    for ret in &ctx.returns {
        sites.push(sv.resolve(ret));
    }
    if ctx.has_fallthrough && ret_int {
        // the IR's default exit binds result := 0 — the zone models
        // the path the lowered assertion actually guards
        sites.push(NormForm::konst(0));
    }
    let ridx = sv.vert("result");
    // The base zone: the context projection (the entry zone's bounds
    // restricted to this pass's vertices — the submatrix of a closed
    // DBM is the closed projection) + the axiom edges. Unclosed; each
    // site's zone is a clone plus that site's binding edges, closed,
    // then joined.
    let base = sv.finish();
    let vmap = sv.vmap.clone();
    let _ = &vmap;
    // per-site zones: the base + the site's binding edges, closed,
    // then the over-approximating join across sites (Miné Thm 4.2).
    // P2 (CERT-KERNEL, ruling B3(b)): each site's PRE-closure seeded
    // matrix is retained alongside the join loop — the certificate's
    // operand zone (the exit cert carries one witness per site: each
    // site's path through its own traced zone, never a mixed-site
    // walk over the joined matrix).
    let mut joined: Option<Dbm> = None;
    let mut site_seeded: Vec<Dbm> = Vec::with_capacity(sites.len());
    for binding in &sites {
        let mut z = base.clone();
        match binding.terms.first() {
            Some((v, c)) if binding.terms.len() == 1 && *c == 1 && !binding.opaque => {
                // result := v + k: two offset-equality edges
                if let Some(&vi) = vmap.get(v) {
                    let k = binding.konst;
                    z.seed(ridx, vi, k);
                    z.seed(vi, ridx, -k);
                    // P2 (CERT-KERNEL, ARCH v3 ruling B3/S13): the
                    // per-return-site result binding — BOTH the
                    // variable-binding offset pair and the constant-
                    // binding interval pair are captured as
                    // EdgeKind::Binding assumptions (the certificate's
                    // exit-zone construction record; the kernel
                    // re-derives the same union from its own replay).
                    sv.retained_edges.push((ridx, vi, k, EdgeKind::Binding));
                    sv.retained_edges.push((vi, ridx, -k, EdgeKind::Binding));
                }
            }
            None if !binding.opaque => {
                // result := the constant k
                z.seed(ridx, 0, binding.konst);
                z.seed(0, ridx, -binding.konst);
                sv.retained_edges.push((ridx, 0, binding.konst, EdgeKind::Binding));
                sv.retained_edges.push((0, ridx, -binding.konst, EdgeKind::Binding));
            }
            _ => {
                // result := a term with no DBM-expressible binding
                // (a coefficient-2 product, an opaque call, ...): the
                // result vertex stays unbounded — the honest degrade
            }
        }
        site_seeded.push(z.clone());
        z = db.contract_zone_memo.close(z);
        joined = Some(match joined {
            Some(j) => j.join(&z),
            None => z,
        });
    }
    let Some(zone) = joined else { return };
    // the per-atom verdict against the joined exit zone.
    let facts_line = goal_facts_line(&ctx.facts, ctx.entry_zone.as_ref(), Some(&ctx.vertices));
    let mut degraded: Vec<ContractCheck> = Vec::new();
    for (aidx, (atom, shape)) in contract.ensures.iter().zip(shapes.iter()).enumerate() {
        let v = contract_verdict(&zone, &sv, shape);
        // P2 (CERT-KERNEL, ARCH v3 rulings B1/B7): the exit cert
        // emitter + the verdict ledger — every Discharged/Refuted
        // verdict counts and emits exactly one certificate (Degraded
        // gets none: its exact current runtime path is unchanged,
        // nothing to certify). Native only: the wasm32 build carries
        // an empty ledger (the emitters + the store are gated).
        #[cfg(not(target_arch = "wasm32"))]
        {
            if matches!(v, AtomVerdict::Discharged | AtomVerdict::Refuted) {
                db.verdict_count += 1;
                crate::proof_corpus::emit_exit(
                    db,
                    &ckey,
                    aidx as u32 + 1,
                    &atom.text,
                    &sv,
                    shape,
                    &site_seeded,
                    matches!(v, AtomVerdict::Discharged),
                );
            }
        }
        // Z0.1/GOALBOARD: every atom's verdict is recorded — including
        // the silent Discharged arm the old walk discarded, so the board
        // shows the whole obligation set, not just the failures.
        db.goal_report.push(GoalRecord {
            name: format!("{}::ensures#{}", f.name, aidx + 1),
            atom_text: atom.text.clone(),
            tier: atom.tier.label().to_string(),
            verdict: match v {
                AtomVerdict::Discharged => "DISCHARGED",
                AtomVerdict::Refuted => "REFUTED",
                AtomVerdict::Degraded => "DEGRADED",
            },
            site: "exit".to_string(),
            span: atom.span,
            verified: contract.verified,
            facts: if matches!(v, AtomVerdict::Discharged) {
                String::new()
            } else {
                facts_line.clone()
            },
        });
        match v {
            AtomVerdict::Discharged => {}
            AtomVerdict::Refuted => {
                diag.warn(
                    atom.span,
                    format!(
                        "W-CONTRACT: ensures atom '{text}' of '{name}' is REFUTED at \
                         the fn exit — the engine proved the negation from the \
                         function's own facts; the runtime assertion will always \
                         fail here. [W-CONTRACT]",
                        text = atom.text,
                        name = f.name
                    ),
                );
                degraded.push(ContractCheck {
                    expr: atom.expr.clone(),
                    message: format!(
                        "contract ensures '{text}' of '{name}' violated at the exit \
                         of '{name}' (a typed runtime assertion — the compile-time \
                         engine proved the negation) [E-0702]",
                        text = atom.text,
                        name = f.name
                    ),
                });
            }
            AtomVerdict::Degraded => {
                diag.warn(
                    atom.span,
                    format!(
                        "W-CONTRACT: ensures atom '{text}' of '{name}' was not \
                         discharged at the fn exit ({tier}) — a typed runtime \
                         assertion now sits at every return of '{name}'. [W-CONTRACT]",
                        text = atom.text,
                        name = f.name,
                        tier = atom.tier.label()
                    ),
                );
                degraded.push(ContractCheck {
                    expr: atom.expr.clone(),
                    message: format!(
                        "contract ensures '{text}' of '{name}' violated at the exit \
                         of '{name}' (a typed runtime assertion — the compile-time \
                         engine could not discharge this atom) [E-0702]",
                        text = atom.text,
                        name = f.name
                    ),
                });
            }
        }
    }
    if !degraded.is_empty() {
        db.contract_exit_checks.insert(ckey, degraded);
    }
}

/// Resolve one atom into its site shape (phase A).
pub(crate) fn site_atom_shape(sv: &mut SiteSolver, atom: &Expr) -> SiteAtom {
    if let ExprKind::Bool(b) = &atom.kind {
        return SiteAtom::Fold(Some(*b));
    }
    match cmp_shape_of(atom) {
        Some((l, r, op)) => {
            let lf = sv.resolve(&l);
            let rf = sv.resolve(&r);
            SiteAtom::Cmp { l: lf, r: rf, op }
        }
        None => SiteAtom::Fold(None),
    }
}

pub(super) fn check_contracts(db: &mut CheckDb, diag: &mut Diagnostics) {
    let bps: Vec<BlueprintInfo> = db.blueprints.values().cloned().collect();
    for bp in bps {
        for cname in &bp.contracts {
            let Some(ct) = db.contracts.get(cname).cloned() else {
                diag.error(Span::dummy(), format!("unknown contract '{cname}'"));
                continue;
            };
            for m in &ct.methods {
                let key = format!("{}::{}", bp.name, m.name);
                let Some(got) = db.funcs.get(&key) else {
                    diag.error(
                        Span::dummy(),
                        format!("blueprint '{}' does not implement contract method '{}'", bp.name, m.name),
                    );
                    continue;
                };
                if got.ret != m.ret || got.params.len() != m.params.len() {
                    diag.error(
                        Span::dummy(),
                        format!("method '{}' does not match contract '{cname}'", m.name),
                    );
                    continue;
                }
                for (a, b) in got.params.iter().zip(m.params.iter()) {
                    if a.1 != b.1 {
                        diag.error(
                            Span::dummy(),
                            format!("method '{}' parameter types do not match contract '{cname}'", m.name),
                        );
                    }
                }
            }
        }
    }
}

impl Checker<'_> {
    /// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε —
    /// the CALL-SITE discharge walk (the boundary rule's caller
    /// side). Per requires atom of the callee: substitute the
    /// callee's params with the caller's argument terms, build the
    /// site zone (the caller's projected entry zone — the call-chain
    /// propagation — plus the local facts and the len/mod seeds),
    /// close it through the memo (the fast path), and test.
    ///   discharged  ⟹ silent (compile-time OK, nothing lowered);
    ///   refuted     ⟹ the W-CONTRACT refutation warning + the
    ///                 runtime assertion (it will always fail);
    ///   degraded   ⟹ the W-CONTRACT degrade warning naming the tier
    ///                 and where the assertion sits + the lowered
    ///                 assertion at the call site (or the fn entry,
    ///                 for atoms over defaulted-out params).
    /// Never silently dropped — priced per atom.
    pub(super) fn contract_check_call_site(&mut self, callee_key: &str, sig: &FuncSig, args: &[Arg], span: Span) {
        let callee: &str = &sig.name;
        let Some(contract) = self.db.fn_contracts.get(callee_key).cloned() else { return };
        if contract.requires.is_empty() {
            return;
        }
        // the caller context (None outside a known fn — module-level
        // statements, methods, generic bodies: no facts, so every
        // atom degrades — sound).
        let ctx = self
            .current_contract_key
            .as_ref()
            .and_then(|k| self.db.fn_contract_ctx.get(k).cloned());
        let (context, facts, int_params, list_params) = match ctx {
            Some(c) => (
                c.entry_zone.map(|z| (z, c.vertices.clone())),
                c.facts.clone(),
                c.int_params.clone(),
                c.list_params.clone(),
            ),
            None => (None, HashMap::new(), HashSet::new(), HashSet::new()),
        };
        // the substitution map: callee param → the caller's argument
        // term (positional by index, the call_user_fn discipline;
        // named args by name).
        let mut subst: HashMap<String, Expr> = HashMap::new();
        let mut bound: HashSet<String> = HashSet::new();
        for (i, a) in args.iter().enumerate() {
            let (pname, expr) = match a {
                Arg::Pos(e) => match sig.params.get(i) {
                    Some(p) => (p.0.clone(), e),
                    None => continue,
                },
                Arg::Named { name, value } => (name.clone(), value),
                Arg::Inout(e) => match sig.params.get(i) {
                    Some(p) => (p.0.clone(), e),
                    None => continue,
                },
            };
            subst.insert(pname.clone(), expr.clone());
            bound.insert(pname);
        }
        // defaulted-out params substitute with their default
        // expression (an expr over the OTHER substituted params —
        // resolvable); atoms over them degrade to the FN ENTRY (the
        // call site cannot cheaply evaluate the default).
        for (i, p) in sig.params.iter().enumerate() {
            if !bound.contains(&p.0) {
                if let Some(Some(d)) = sig.defaults.get(i) {
                    subst.insert(p.0.clone(), d.clone());
                }
            }
        }
        // Z0.1/GOALBOARD: the caller's facts line is pre-rendered before
        // `context` moves into the solver (the goal rows below replay it).
        let caller_facts_line = {
            let (z, v) = match &context {
                Some((z, v)) => (Some(z), Some(v)),
                None => (None, None),
            };
            goal_facts_line(&facts, z, v)
        };
        let mut sv = SiteSolver::new(context, &facts, &int_params, &list_params, false);
        let mut shapes = Vec::new();
        let mut atoms_ordered = Vec::new();
        for atom in &contract.requires {
            let substituted = contract_subst(&atom.expr, &subst);
            shapes.push(site_atom_shape(&mut sv, &substituted));
            atoms_ordered.push(atom);
        }
        let mut zone = sv.finish();
        // P2 (CERT-KERNEL): the call's operand zone, PRE-closure —
        // the certificate's zone (the emitter traces it with
        // `close_traced` for the witness/cycle extraction; the kernel
        // re-derives the same matrix from its own replay and compares
        // zone OIDs). Native only (the emitters are gated).
        #[cfg(not(target_arch = "wasm32"))]
        let seeded = zone.clone();
        // the signature-keyed zone memo (§7.3's memoized fast path,
        // second layer): two call sites with identical fact
        // signatures share one closure
        zone = self.db.contract_zone_memo.close(zone);
        let mut site_checks: Vec<ContractCheck> = Vec::new();
        let mut entry_checks: Vec<ContractCheck> = Vec::new();
        let caller_name = self
            .current_fn_key
            .clone()
            .unwrap_or_else(|| "<module>".to_string());
        for (raidx, (atom, shape)) in atoms_ordered.iter().zip(shapes.iter()).enumerate() {
            // Tier N atoms never discharge (the stamp governs — A4
            // §4: the classification is part of the obligation
            // record); the refutation/conjoin test is a zone query
            // the Tier N shape cannot answer either. An atom over a
            // defaulted-out parameter degrades to the FN ENTRY (the
            // call site has no value for it); the location text of
            // both the warning and the runtime message follows the
            // destination.
            let over_defaulted = atom_refs_unbound_param(&atom.expr, &bound);
            let (at_text, in_text) = if over_defaulted {
                (
                    "the fn entry (the atom references a defaulted parameter)",
                    format!("at the entry of '{callee}'"),
                )
            } else {
                ("the call site", format!("at the call in '{caller_name}'"))
            };
            let verdict = contract_verdict(&zone, &sv, shape);
            // P2 (CERT-KERNEL, ARCH v3 rulings B1/B7): the call cert
            // emitter + the verdict ledger — every Discharged/Refuted
            // requires verdict counts and emits exactly one
            // certificate, identified by (callee key, caller key, call
            // span, atom ordinal) — ruling B2's identity fields (the
            // kernel's replay needs exactly these to rebuild the
            // substitution and re-seed its own solver). Native only.
            #[cfg(not(target_arch = "wasm32"))]
            {
                if matches!(verdict, AtomVerdict::Discharged | AtomVerdict::Refuted) {
                    self.db.verdict_count += 1;
                    crate::proof_corpus::emit_call(
                        self.db,
                        callee_key,
                        &self
                            .current_contract_key
                            .clone()
                            .unwrap_or_default(),
                        span,
                        raidx as u32 + 1,
                        &atom.text,
                        &sv,
                        shape,
                        &seeded,
                        matches!(verdict, AtomVerdict::Discharged),
                    );
                }
            }
            // Z0.1/GOALBOARD: record every verdict, deduped per
            // (goal, verdict) — N call sites of one atom produce at
            // most one row per verdict class, and the first site that
            // produced each verdict is the recorded one (the board
            // stays greppable; a same-named goal with different
            // verdicts at different callers honestly shows both).
            let gname = format!("{}::requires#{}", callee, raidx + 1);
            let gverdict = match verdict {
                AtomVerdict::Discharged => "DISCHARGED",
                AtomVerdict::Refuted => "REFUTED",
                AtomVerdict::Degraded => "DEGRADED",
            };
            if !self
                .db
                .goal_report
                .iter()
                .any(|g| g.name == gname && g.verdict == gverdict)
            {
                self.db.goal_report.push(GoalRecord {
                    name: gname,
                    atom_text: atom.text.clone(),
                    tier: atom.tier.label().to_string(),
                    verdict: gverdict,
                    site: format!("call in '{caller_name}'"),
                    span: atom.span,
                    verified: contract.verified,
                    facts: if gverdict == "DISCHARGED" {
                        String::new()
                    } else {
                        caller_facts_line.clone()
                    },
                });
            }
            match verdict {
                AtomVerdict::Discharged => {}
                AtomVerdict::Refuted => {
                    self.diag.warn(
                        span,
                        format!(
                            "W-CONTRACT: requires atom '{text}' of '{callee}' is \
                             REFUTED at the call in '{caller}' — the engine proved \
                             the negation from the caller's facts; the runtime \
                             assertion will always fail here. [W-CONTRACT]",
                            text = atom.text,
                            caller = caller_name
                        ),
                    );
                    let ck = ContractCheck {
                        expr: atom.expr.clone(),
                        message: format!(
                            "contract requires '{text}' of '{callee}' violated \
                             {in_text} (a typed runtime assertion — the \
                             compile-time engine proved the negation) [E-0702]",
                            text = atom.text,
                        ),
                    };
                    if over_defaulted {
                        entry_checks.push(ck);
                    } else {
                        site_checks.push(ck);
                    }
                }
                AtomVerdict::Degraded => {
                    let nonlinear = matches!(atom.tier, ContractTier::Nonlinear(_));
                    self.diag.warn(
                        span,
                        format!(
                            "W-CONTRACT: requires atom '{text}' of '{callee}' was \
                             not discharged at the call in '{caller}' ({tier}) — a \
                             typed runtime assertion now sits at {at_text}{tail} \
                             [W-CONTRACT]",
                            text = atom.text,
                            caller = caller_name,
                            tier = atom.tier.label(),
                            tail = if nonlinear {
                                ".".to_string()
                            } else {
                                "; the facts table + DBM zones are sound, not \
                                 complete."
                                    .to_string()
                            }
                        ),
                    );
                    let detail = if nonlinear {
                        let kind = match atom.tier {
                            ContractTier::Nonlinear(NonlinearKind::Product) => {
                                "the atom is Tier N: nonlinear product, never dischargeable"
                            }
                            ContractTier::Nonlinear(NonlinearKind::QuotientByVariable) => {
                                "the atom is Tier N: quotient by a variable, never dischargeable"
                            }
                            _ => unreachable!("the nonlinear label is set"),
                        };
                        kind.to_string()
                    } else {
                        "the compile-time engine could not discharge this atom".to_string()
                    };
                    let ck = ContractCheck {
                        expr: atom.expr.clone(),
                        message: format!(
                            "contract requires '{text}' of '{callee}' violated \
                             {in_text} (a typed runtime assertion — {detail}) \
                             [E-0702]",
                            text = atom.text,
                        ),
                    };
                    if over_defaulted {
                        entry_checks.push(ck);
                    } else {
                        site_checks.push(ck);
                    }
                }
            }
        }
        if !site_checks.is_empty() {
            self.db
                .contract_site_checks
                .insert((span.file, span.start, span.end), site_checks);
        }
        if !entry_checks.is_empty() {
            let list = self.db.contract_entry_checks.entry(callee_key.to_string()).or_default();
            for ck in entry_checks {
                if !list.iter().any(|c| c.message == ck.message) {
                    list.push(ck);
                }
            }
        }
    }
}
