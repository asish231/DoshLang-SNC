use super::*;

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1 Rule 1a: Tarjan's
/// strongly-connected components over the module call graph. Iterative,
/// so deep call chains cannot overflow the checker stack.
pub(super) fn tarjan_sccs(nodes: &[String], edges: &HashMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    let mut idx: HashMap<&String, usize> = HashMap::new();
    let mut low: HashMap<&String, usize> = HashMap::new();
    let mut on_stack: HashSet<&String> = HashSet::new();
    let mut stack: Vec<&String> = Vec::new();
    let mut sccs: Vec<Vec<String>> = Vec::new();
    let mut counter = 0usize;
    for root in nodes {
        if idx.contains_key(root) {
            continue;
        }
        let mut work: Vec<(&String, usize)> = vec![(root, 0)];
        while let Some((v, pi)) = work.pop() {
            if pi == 0 {
                idx.insert(v, counter);
                low.insert(v, counter);
                counter += 1;
                stack.push(v);
                on_stack.insert(v);
            }
            let succs: Vec<&String> = edges.get(v).map(|s| s.iter().collect()).unwrap_or_default();
            let mut new_low = *low.get(v).unwrap();
            if pi > 0 {
                // Returned from succs[pi-1]: fold the child's low link.
                let child = succs[pi - 1];
                new_low = new_low.min(*low.get(child).unwrap());
            }
            let mut recursed = false;
            for i in pi..succs.len() {
                let w = succs[i];
                if !idx.contains_key(w) {
                    low.insert(v, new_low);
                    work.push((v, i + 1));
                    work.push((w, 0));
                    recursed = true;
                    break;
                } else if on_stack.contains(w) {
                    new_low = new_low.min(*idx.get(w).unwrap());
                }
            }
            if recursed {
                continue;
            }
            low.insert(v, new_low);
            if low.get(v).unwrap() == idx.get(v).unwrap() {
                let mut comp: Vec<String> = Vec::new();
                while let Some(w) = stack.pop() {
                    on_stack.remove(w);
                    comp.push((*w).clone());
                    if w == v {
                        break;
                    }
                }
                sccs.push(comp);
            }
        }
    }
    sccs
}

/// SWARM RABBIT HOLE — Wave 8 (Impl-I), DIFF-1 Rule 1b: union-find over
/// (function, inout-param) accumulator keys. Two params joined by an
/// inout edge are the same underlying growable (the accumulator flowing
/// caller-ward along the Rule-1a propagation path), so they must share
/// ONE pinned lane — W2A §1.7 K1: each pinned lane hosts exactly one
/// growable for its SCC lifetime. Iterative path-compressed find (the
/// call graph can be deep; nothing here may recurse).
pub(super) fn uf_find(
    parent: &mut HashMap<(String, usize), (String, usize)>,
    k: (String, usize),
) -> (String, usize) {
    let mut root = k.clone();
    while let Some(p) = parent.get(&root) {
        if *p == root {
            break;
        }
        root = p.clone();
    }
    let mut cur = k;
    while cur != root {
        let next = parent[&cur].clone();
        parent.insert(cur.clone(), root.clone());
        cur = next;
    }
    root
}

pub(super) fn uf_union(
    parent: &mut HashMap<(String, usize), (String, usize)>,
    a: (String, usize),
    b: (String, usize),
) {
    let ra = uf_find(parent, a);
    let rb = uf_find(parent, b);
    if ra != rb {
        parent.insert(ra, rb);
    }
}

/// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1 Rule 1a — the SCC
/// fixed-point propagation rule (W2A §1.3 S6, the refutation-killing
/// field), plus Rule 1b's deferred allocation-site checks:
///
/// 1. **Seed** (Rule 1a step 1+2): pushes(f, i) — an inout param grown
///    directly by f — lands in scc_accum(f) only when f sits in a
///    NONTRIVIAL SCC (a self-loop or |C| ≥ 2, i.e. some activation of f
///    can be suspended at an SCC call edge while a deeper activation
///    grows the same accumulator). Growth outside any recursion SCC is
///    single-episode and carries no cross-activation hazard.
/// 2. **Propagation** (Rule 1a steps 2/3 — one uniform edge rule):
///    i ∈ scc_accum(g) ∧ the caller passes its own inout param j into
///    g's param i ⇒ j ∈ scc_accum(caller). Monotone union iterated to
///    the Knaster–Tarski least fixpoint (W2A §1.3 S5: the "≤ 3 passes"
///    figure is an empirical remark, not a lattice-height bound).
/// 3. **Coloring** (Rule 1b pre-coloring / Rule 1d budget, Impl-I Wave 8):
///    pinned lanes L2..L6 are assigned to the SCC's accumulators — one
///    lane per underlying growable (W2A §1.7 K1), first-come-first-served
///    at the SCC level from the module-wide pool (distinct
///    simultaneously-live accumulators always interfere — the budget
///    lemma: 2 ping-pong + 5 pinned + DPS = 8 lanes; never silent reuse).
/// 4. **Rule 1b** (deferred, now conditional): every recorded call site
///    that passed a LOCAL inout into a colored param is resolved against
///    its allocation site: a lane-free local (the default) is PRE-COLORED
///    onto the pinned lane (no error — the discharge that makes E0802
///    conditional; the ir.rs lowering reads the coloring and constructs
///    the growable on the lane); an explicit `lane_alloc` pin matching
///    the coloring is the user-declared pin; an explicit scratch
///    `lane_alloc` still fires E0802 (DIFF-1's buried-top hazard); a
///    lane-less accumulator (the L2..L6 budget exhausted) fires E0802c.
pub(super) fn scc_accum_fixpoint(db: &mut CheckDb, diag: &mut Diagnostics) {
    // 1. SCCs over the call graph.
    let mut node_set: BTreeSet<String> = db.call_edges.keys().cloned().collect();
    for tos in db.call_edges.values() {
        node_set.extend(tos.iter().cloned());
    }
    let nodes: Vec<String> = node_set.into_iter().collect();
    let sccs = tarjan_sccs(&nodes, &db.call_edges);

    // 2. Seed from growth, gated on nontrivial SCC membership.
    let mut acc: HashMap<String, BTreeSet<usize>> = HashMap::new();
    for c in &sccs {
        let nontrivial = c.len() > 1
            || db
                .call_edges
                .get(&c[0])
                .map(|s| s.contains(&c[0]))
                .unwrap_or(false);
        if !nontrivial {
            continue;
        }
        for f in c {
            if let Some(seeds) = db.fn_growth_seeds.get(f) {
                acc.entry(f.clone()).or_default().extend(seeds.iter().copied());
            }
        }
    }

    // 3. Knaster–Tarski fixpoint over the inout edges.
    loop {
        let mut changed = false;
        for e in &db.inout_call_edges {
            let Some(callee_acc) = acc.get(&e.callee) else { continue };
            if !callee_acc.contains(&e.callee_param) {
                continue;
            }
            if let Some(j) = e.caller_param {
                if acc.entry(e.caller.clone()).or_default().insert(j) {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // 4. The coloring pass (Impl-I, Wave 8): DIFF-1 Rule 1b pre-coloring +
    //    Rule 1d lane budget (W2A §1.3 S6 + §1.7 K1 + the budget lemma).
    //    K1 — each pinned lane hosts exactly one growable for its SCC
    //    lifetime — so the same underlying growable gets ONE lane: a
    //    union-find over (function, param) pairs joins every pair an
    //    inout edge connects (the accumulator flowing caller-ward, Rule 1a
    //    steps 2/3). Lanes are assigned first-come-first-served at the
    //    SCC level (deterministic SCC/function/param order) from the
    //    module-wide pool {2..6} — distinct simultaneously-live
    //    accumulators always interfere, so lanes are never silently
    //    reused across SCCs either. An explicit `lane_alloc` pin (L2..L6)
    //    at a call site touching the accumulator is the coloring's
    //    preference when that lane is still free. The sixth distinct
    //    accumulator leaves its root lane-less → E0802c at its sites
    //    (Rule 1d: never silent reuse).
    let mut parent: HashMap<(String, usize), (String, usize)> = HashMap::new();
    for (f, params) in &acc {
        for i in params {
            parent.insert((f.clone(), *i), (f.clone(), *i));
        }
    }
    for e in &db.inout_call_edges {
        let Some(j) = e.caller_param else { continue };
        let (Some(callee_acc), Some(caller_acc)) = (acc.get(&e.callee), acc.get(&e.caller))
        else {
            continue;
        };
        if !callee_acc.contains(&e.callee_param) || !caller_acc.contains(&j) {
            continue;
        }
        uf_union(&mut parent, (e.caller.clone(), j), (e.callee.clone(), e.callee_param));
    }
    let mut sites = std::mem::take(&mut db.scc_accum_sites);
    let mut lane_of_root: HashMap<(String, usize), u8> = HashMap::new();
    // (lane - 2) -> owning accumulator label, for the E0802c diagnostic.
    let mut owner_of_lane: [Option<String>; 5] = [None, None, None, None, None];
    for c in &sccs {
        let nontrivial = c.len() > 1
            || db
                .call_edges
                .get(&c[0])
                .map(|s| s.contains(&c[0]))
                .unwrap_or(false);
        if !nontrivial {
            continue;
        }
        for f in c {
            let Some(params) = acc.get(f) else { continue };
            for i in params {
                let root = uf_find(&mut parent, (f.clone(), *i));
                if lane_of_root.contains_key(&root) {
                    continue;
                }
                // preference: a call site that already pinned its local
                // onto a still-free L2..L6 keeps that lane (the
                // user-declared pin)
                let mut picked: Option<u8> = None;
                for s in sites.iter() {
                    let in_acc = acc
                        .get(&s.callee)
                        .map(|x| x.contains(&s.callee_param))
                        .unwrap_or(false);
                    if !in_acc {
                        continue;
                    }
                    if uf_find(&mut parent, (s.callee.clone(), s.callee_param)) != root {
                        continue;
                    }
                    if let Some(LaneAssignment {
                        lane: k,
                        class: LaneClass::PinnedAccumulator,
                    }) = &s.lane
                    {
                        if (2..=6).contains(k) && owner_of_lane[(*k - 2) as usize].is_none() {
                            picked = Some(*k);
                            break;
                        }
                    }
                }
                let lane =
                    picked.or_else(|| (2u8..=6).find(|&j| owner_of_lane[(j - 2) as usize].is_none()));
                if let Some(l) = lane {
                    owner_of_lane[(l - 2) as usize] = Some(format!("{}:param{}", root.0, root.1));
                    lane_of_root.insert(root, l);
                }
                // None → the L2..L6 budget is exhausted: the root stays
                // lane-less and every site into it fires E0802c below.
            }
        }
    }

    // 5. Commit the summaries (scc_accum_params is the one computed field;
    //    the other three stay spec-carried — see FnBorrowSummary).
    //    pinned_lane_req (W2A §1.3 S6): the lowest pinned lane the
    //    coloring assigned to this function's accumulators.
    let mut keys: BTreeSet<String> = db.fn_growth_seeds.keys().cloned().collect();
    keys.extend(acc.keys().cloned());
    for k in keys {
        let mut s = db.fn_summaries.remove(&k).unwrap_or_default();
        s.scc_accum_params = acc
            .remove(&k)
            .map(|x| x.into_iter().collect())
            .unwrap_or_default();
        s.pinned_lane_req = s
            .scc_accum_params
            .iter()
            .filter_map(|i| lane_of_root.get(&uf_find(&mut parent, (k.clone(), *i))))
            .min()
            .copied();
        db.fn_summaries.insert(k, s);
    }

    // 6. Part A step 2 (Impl-I, Wave 8): the SCC accumulator params' own
    //    provenance — each colored inout param's lane is recorded into
    //    db.lane_assignment (function → param name → lane), overriding
    //    the default scratch 0. (Index-space note: seeds live in the
    //    FnItem param space — self excluded — so a method's sig.params,
    //    which holds self at 0, is indexed with the offset.)
    let mut param_lanes: Vec<(String, String, u8)> = Vec::new();
    for (f, s) in &db.fn_summaries {
        for i in &s.scc_accum_params {
            let Some(lane) = lane_of_root.get(&uf_find(&mut parent, (f.clone(), *i))) else {
                continue;
            };
            let Some(sig) = db.funcs.get(f) else { continue };
            let adj = usize::from(
                sig.is_method
                    && !sig.is_static
                    && sig.params.first().map(|p| p.0 == "self").unwrap_or(false),
            );
            let Some((pname, ..)) = sig.params.get(i + adj) else {
                continue;
            };
            param_lanes.push((f.clone(), pname.clone(), *lane));
        }
    }
    for (f, pname, lane) in param_lanes {
        db.lane_assignment.entry(f).or_default().insert(pname, lane);
    }

    // 7. Rule 1b (deferred, Wave 8 — now conditional): resolve every
    //    recorded allocation site against the coloring. Before the
    //    coloring, a scratch lane was always wrong; now it is wrong only
    //    when the coloring failed to assign.
    for site in sites.iter_mut() {
        let grows = db
            .fn_summaries
            .get(&site.callee)
            .map(|s| s.scc_accum_params.contains(&site.callee_param))
            .unwrap_or(false);
        if !grows {
            continue;
        }
        let root = uf_find(&mut parent, (site.callee.clone(), site.callee_param));
        let Some(lane) = lane_of_root.get(&root).copied() else {
            // Rule 1d (DIFF-1): the L2..L6 budget is exhausted — the
            // budget lemma's sixth distinct simultaneously-live
            // accumulator. Never silent reuse.
            let owners: Vec<String> = owner_of_lane
                .iter()
                .map(|o| o.clone().unwrap_or_default())
                .collect();
            diag.error(
                site.span,
                format!(
                    "SCC accumulator '{}' needs a pinned lane but L2..L6 are all live ('{}'); at most five distinct simultaneously-live pinned accumulators per thread (the budget lemma: 2 ping-pong + 5 pinned + DPS = 8 lanes); make '{}' pool-backed. [E0802]",
                    site.local,
                    owners.join("', '"),
                    site.local
                ),
            );
            continue;
        };
        site.pinned_lane = Some(lane);
        match &site.lane {
            // PRE-COLORING (DIFF-1 Rule 1b): a lane-free allocation site
            // is upgraded onto the pinned lane — the discharge path that
            // makes E0802 conditional. db.lane_assignment carries the
            // coloring to the ir.rs lowering, which constructs the
            // growable ON the lane (W2A §1.3: allocation sites flowing
            // into scc_accum_params positions are colored onto pinned π_j
            // at compile time).
            None => {
                let entry = db
                    .lane_assignment
                    .entry(site.caller.clone())
                    .or_default();
                if let Some(&prev) = entry.get(&site.local) {
                    if prev != lane {
                        diag.error(
                            site.span,
                            format!(
                                "SCC accumulator '{}' is pre-colored onto pinned lane L{lane} here but onto L{prev} by another 'inout' call: one growable lives on exactly one pinned lane (W2A §1.7 K1). [E0802]",
                                site.local
                            ),
                        );
                    }
                } else {
                    entry.insert(site.local.clone(), lane);
                }
            }
            // the user-declared pin matches the coloring — discharged
            Some(LaneAssignment { lane: k, class: LaneClass::PinnedAccumulator }) if *k == lane => {}
            Some(LaneAssignment { lane: k, class: LaneClass::PinnedAccumulator }) => {
                diag.error(
                    site.span,
                    format!(
                        "SCC accumulator '{}' is declared on pinned lane L{k} but its recursion SCC is colored onto pinned lane L{lane} (each pinned lane hosts exactly one growable for its SCC lifetime, W2A §1.7 K1); declare it on L{lane} or leave it lane-free so the pre-coloring assigns it. [E0802]",
                        site.local
                    ),
                );
            }
            // explicit ping-pong scratch (or DPS-out): the buried-top
            // hazard, unchanged from the Wave-6 wiring — the coloring
            // does not rescue a user-declared scratch pin
            Some(a) => {
                diag.error(
                    site.span,
                    format!(
                        "SCC accumulator '{}' is allocated on ping-pong scratch (lane L{}) but is passed 'inout' to '{}', whose summary grows it across recursive SCC re-entries while caller frames are suspended; intervening scope exits would truncate its tail while its length still counts the truncated bytes (type-confused reads). Declare it 'pinned' (allocate on L2..L6) or make it pool-backed. [E0802]",
                        site.local, a.lane, site.callee
                    ),
                );
            }
        }
    }
    db.scc_accum_sites = sites;
}

// region's shared walkers and collect pre-passes (W2B §3/§4 — Thm WS
// made executable). One ban list, one expression visitor, two
// consumers (the wave-body E0812 gate and the fn-purity fixpoint) —
// no drift between what the body gate checks and what the
// interprocedural gate certifies.
// ---------------------------------------------------------------------

/// The E0812 ban list, CALL-NAME class: the schedule injectors (wall
/// clock, env, argv, file/OS IO, the select/chan recv surface, the GC
/// knobs — a collection mid-wave is schedule-adjacent and the tracked
/// engine's mid-bracket story is not this slice's to promise) plus the
/// FALLBACK SYNC OPS (lcell_inflate — the S1 payload application;
/// lcell_merge — the J0 immediate merge; neither is the wave's join
/// discipline W3, and in-wave payloads stage via contrib ONLY).
pub(super) fn wave_banned_call(n: &str) -> bool {
    matches!(
        n,
        "time_now_ms"
            | "os_getenv"
            | "input"
            | "os_args"
            | "os_exec"
            | "os_system"
            | "select_read"
            | "file_read"
            | "file_read_ex"
            | "file_write"
            | "file_write_ex"
            | "file_append"
            | "file_delete"
            | "file_copy"
            | "file_move"
            | "file_mkdir"
            | "file_rmdir"
            | "file_exists"
            | "file_list"
            | "gc_collect"
            | "gc_set_threshold"
            | "lcell_inflate"
            | "lcell_merge"
    )
}

/// The banned METHOD names (the chan class: receive/send/close; the
/// Tier-L syncop wrappers: merge/inflate/retract — the std.lattice
/// surface's mutators). Method calls on other receivers are handled
/// by the callers' conservatism policy (see the walk).
pub(super) fn wave_banned_method(n: &str) -> bool {
    matches!(n, "receive" | "send" | "close" | "merge" | "inflate" | "retract")
}

/// Visit every sub-expression of `e` (including `e` itself).
pub(super) fn wave_visit_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    match &e.kind {
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Index { base: lhs, index: rhs } => {
            wave_visit_expr(lhs, f);
            wave_visit_expr(rhs, f);
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Cast { expr, .. }
        | ExprKind::Await(expr)
        | ExprKind::Try(expr)
        | ExprKind::OptionalChain(expr)
        | ExprKind::ForceUnwrap(expr) => wave_visit_expr(expr, f),
        ExprKind::Call { callee, args, .. } => {
            wave_visit_expr(callee, f);
            for a in args {
                match a {
                    Arg::Pos(x) | Arg::Inout(x) | Arg::Named { value: x, .. } => {
                        wave_visit_expr(x, f)
                    }
                }
            }
        }
        ExprKind::SuperCall { args, .. } => {
            for a in args {
                match a {
                    Arg::Pos(x) | Arg::Inout(x) | Arg::Named { value: x, .. } => {
                        wave_visit_expr(x, f)
                    }
                }
            }
        }
        ExprKind::Member { base, .. } => wave_visit_expr(base, f),
        ExprKind::Interpolate { parts } => {
            for p in parts {
                if let InterpPart::Expr(x) = p {
                    wave_visit_expr(x, f);
                }
            }
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                wave_visit_expr(x, f);
            }
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                wave_visit_expr(k, f);
                wave_visit_expr(v, f);
            }
        }
        ExprKind::Lambda { body, .. } => {
            for s in body {
                wave_visit_stmt(s, f);
            }
        }
        _ => {}
    }
}

/// Visit every statement of `s` (including `s`), descending into all
/// nested statements and their expressions.
pub(super) fn wave_visit_stmt(s: &Stmt, f: &mut dyn FnMut(&Expr)) {
    fn walk(bs: &[Stmt], f: &mut dyn FnMut(&Expr)) {
        for b in bs {
            wave_visit_stmt(b, f);
        }
    }
    match s {
        Stmt::Expr(e) => wave_visit_expr(e, f),
        Stmt::Decl { value, .. } => {
            if let Some(v) = value {
                wave_visit_expr(v, f);
            }
        }
        Stmt::Assign { target, value, .. } => {
            wave_visit_expr(target, f);
            wave_visit_expr(value, f);
        }
        Stmt::If { cond, then_body, else_ifs, else_body, .. } => {
            wave_visit_expr(cond, f);
            walk(then_body, f);
            for (c, b) in else_ifs {
                wave_visit_expr(c, f);
                walk(b, f);
            }
            if let Some(b) = else_body {
                walk(b, f);
            }
        }
        Stmt::While { cond, body, .. } => {
            wave_visit_expr(cond, f);
            walk(body, f);
        }
        Stmt::ForCount { init, cond, step, body, .. } => {
            wave_visit_stmt(init, f);
            wave_visit_expr(cond, f);
            wave_visit_stmt(step, f);
            walk(body, f);
        }
        Stmt::ForIn { iter, body, .. } => {
            wave_visit_expr(iter, f);
            walk(body, f);
        }
        Stmt::Match { expr, arms, default, .. } => {
            wave_visit_expr(expr, f);
            for (a, b) in arms {
                wave_visit_expr(a, f);
                walk(b, f);
            }
            if let Some(d) = default {
                walk(d, f);
            }
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                wave_visit_expr(v, f);
            }
        }
        Stmt::Guard { cond, else_body, .. } => {
            wave_visit_expr(cond, f);
            walk(else_body, f);
        }
        Stmt::ErrDefer { body, .. }
        | Stmt::Region { body, .. }
        | Stmt::NurseryBlock { body, .. }
        | Stmt::Frozen { body, .. }
        | Stmt::Unfrozen { body, .. }
        | Stmt::SpawnBlock { body, .. }
        | Stmt::LockBlock { body, .. }
        | Stmt::GoroutineBlock { body, .. }
        | Stmt::Defer { body, .. }
        | Stmt::Wave { body, .. } => walk(body, f),
        Stmt::SpawnExpr { expr, .. } => wave_visit_expr(expr, f),
        Stmt::Asm { .. } | Stmt::Stop(_) | Stmt::Skip(_) | Stmt::New { .. } => {
            // Asm carries no AST exprs; New's args are walked by the
            // checker's own machinery — the wave gate bans Asm
            // wholesale below (a template can read cycle counters).
            if let Stmt::New { args, .. } = s {
                for a in args {
                    let x = match a {
                        Arg::Pos(x) | Arg::Inout(x) | Arg::Named { value: x, .. } => x,
                    };
                    wave_visit_expr(x, f);
                }
            }
        }
        Stmt::NestedFn(nf) => {
            for st in &nf.body {
                wave_visit_stmt(st, f);
            }
        }
    }
}

/// The capture set of a wave body: every module-scope Tier-L seam cell
/// NAMED in the body (W2B §4.1) — the conservative over-approximation:
/// an alias `ptr p = seam` names the cell too, so the registered set
/// is a superset of the read_W/contrib uses (freezing more is safe —
/// R1 constrains captures, and the constraint only tightens). Sorted
/// for deterministic slot assignment in the ir.rs lowering.
pub(super) fn wave_seam_cells_of(db: &CheckDb, body: &[Stmt]) -> Vec<String> {
    let mut cells = BTreeSet::new();
    for s in body {
        wave_visit_stmt(s, &mut |e| {
            if let ExprKind::Ident(n) = &e.kind {
                if db.lcell_globals.contains_key(n) {
                    cells.insert(n.clone());
                }
            }
        });
    }
    cells.into_iter().collect()
}

/// Does this function body contain an E0812-banned operation DIRECTLY
/// (schedule call, banned method call, await, spawn-family statement,
/// unfrozen window, asm)? The transitive half is the call-graph
/// fixpoint in wave_purity_fixpoint. Also returns the called
/// user-function names (the edges).
pub(super) fn wave_body_purity_scan(body: &[Stmt]) -> (bool, Vec<String>) {
    let mut impure = false;
    let mut edges = Vec::new();
    for s in body {
        wave_purity_scan_stmt(s, &mut impure, &mut edges);
    }
    (impure, edges)
}

pub(super) fn wave_purity_scan_stmt(s: &Stmt, impure: &mut bool, edges: &mut Vec<String>) {
    // Statement-class bans.
    match s {
        Stmt::SpawnBlock { .. }
        | Stmt::GoroutineBlock { .. }
        | Stmt::NurseryBlock { .. }
        | Stmt::Unfrozen { .. }
        | Stmt::Asm { .. } => *impure = true,
        Stmt::Return { .. } | Stmt::Stop(_) => {} // legal in helpers
        _ => {}
    }
    let body_of = |s: &Stmt| -> Option<Vec<Stmt>> {
        match s {
            Stmt::If { then_body, else_ifs, else_body, .. } => {
                let mut all = then_body.clone();
                for (_, b) in else_ifs {
                    all.extend(b.clone());
                }
                if let Some(b) = else_body {
                    all.extend(b.clone());
                }
                Some(all)
            }
            Stmt::While { body, .. }
            | Stmt::ErrDefer { body, .. }
            | Stmt::Region { body, .. }
            | Stmt::Frozen { body, .. }
            | Stmt::SpawnBlock { body, .. }
            | Stmt::GoroutineBlock { body, .. }
            | Stmt::LockBlock { body, .. }
            | Stmt::Defer { body, .. }
            | Stmt::Wave { body, .. } => Some(body.clone()),
            _ => None,
        }
    };
    if let Some(bs) = body_of(s) {
        for b in &bs {
            wave_purity_scan_stmt(b, impure, edges);
        }
    }
    // Match arms / guard bodies / for bodies.
    match s {
        Stmt::Match { arms, default, .. } => {
            for (_, b) in arms {
                for x in b {
                    wave_purity_scan_stmt(x, impure, edges);
                }
            }
            if let Some(d) = default {
                for x in d {
                    wave_purity_scan_stmt(x, impure, edges);
                }
            }
        }
        Stmt::Guard { else_body, .. } => {
            for x in else_body {
                wave_purity_scan_stmt(x, impure, edges);
            }
        }
        Stmt::ForCount { init, step, body, .. } => {
            wave_purity_scan_stmt(init, impure, edges);
            wave_purity_scan_stmt(step, impure, edges);
            for x in body {
                wave_purity_scan_stmt(x, impure, edges);
            }
        }
        Stmt::ForIn { body, .. } => {
            for x in body {
                wave_purity_scan_stmt(x, impure, edges);
            }
        }
        Stmt::NestedFn(nf) => {
            for x in &nf.body {
                wave_purity_scan_stmt(x, impure, edges);
            }
        }
        _ => {}
    }
    // Expression-class bans: banned builtin calls, banned method
    // names, awaits, extern calls, plain-fn call edges, and —
    // conservatively — ANY other method call (the receiver's mutators
    // are untracked through the call; the wave-purity fragment is
    // plain functions).
    wave_visit_stmt(s, &mut |e| match &e.kind {
        ExprKind::Await(_) => *impure = true,
        ExprKind::Call { callee, args, .. } => match &callee.kind {
            ExprKind::Ident(n) => {
                if wave_banned_call(n) {
                    *impure = true;
                } else {
                    edges.push(n.clone());
                }
            }
            ExprKind::Member { name, .. } => {
                if wave_banned_method(name) || !args.is_empty() || true {
                    // ANY method call is outside the wave-purity
                    // fragment: the receiver's method set is untracked
                    // through the call (receive/merge hide behind
                    // innocent names on other receivers).
                    *impure = true;
                }
            }
            _ => {}
        },
        _ => {}
    });
}

/// The collect-time pre-walk: every wave block's claim on its captured
/// seam cells, keyed by the enclosing function's summary key
/// (program-wide, so the checking-time R1 rules are order-independent
/// — a merge checked before the wave claiming its cell must still see
/// the claim).
pub(super) fn wave_collect_claims(db: &mut CheckDb, programs: &[Program]) {
    let mut claims: HashMap<String, Vec<(String, Span)>> = HashMap::new();
    for p in programs {
        for item in &p.items {
            let fns: Vec<(String, &FnItem)> = match item {
                Item::Fn(f) => vec![(fn_summary_key(None, &f.name), f)],
                Item::Blueprint(b) => b
                    .methods
                    .iter()
                    .map(|m| (fn_summary_key(Some(&b.name), &m.name), m))
                    .collect(),
                _ => continue,
            };
            for (key, f) in fns {
                for s in &f.body {
                    wave_collect_claims_stmt(db, &key, s, &mut claims);
                }
            }
        }
    }
    db.wave_claims = claims;
}

pub(super) fn wave_collect_claims_stmt(
    db: &CheckDb,
    key: &str,
    s: &Stmt,
    claims: &mut HashMap<String, Vec<(String, Span)>>,
) {
    if let Stmt::Wave { body, span } = s {
        for c in wave_seam_cells_of(db, body) {
            claims.entry(c).or_default().push((key.to_string(), *span));
        }
    }
    // Descend into every nested statement (the bodies of ifs/loops/
    // matches/guards/spawn blocks may host wave blocks too).
    let kids: Vec<Stmt> = match s {
        Stmt::If { then_body, else_ifs, else_body, .. } => {
            let mut all = then_body.clone();
            for (_, b) in else_ifs {
                all.extend(b.clone());
            }
            if let Some(b) = else_body {
                all.extend(b.clone());
            }
            all
        }
        Stmt::While { body, .. }
        | Stmt::ForIn { body, .. }
        | Stmt::ErrDefer { body, .. }
        | Stmt::Region { body, .. }
        | Stmt::NurseryBlock { body, .. }
        | Stmt::Frozen { body, .. }
        | Stmt::Unfrozen { body, .. }
        | Stmt::SpawnBlock { body, .. }
        | Stmt::LockBlock { body, .. }
        | Stmt::GoroutineBlock { body, .. }
        | Stmt::Defer { body, .. }
        | Stmt::Wave { body, .. } => body.clone(),
        Stmt::ForCount { init, step, body, .. } => {
            let mut all = vec![*init.clone(), *step.clone()];
            all.extend(body.clone());
            all
        }
        Stmt::Match { arms, default, .. } => {
            let mut all = Vec::new();
            for (_, b) in arms {
                all.extend(b.clone());
            }
            if let Some(d) = default {
                all.extend(d.clone());
            }
            all
        }
        Stmt::Guard { else_body, .. } => else_body.clone(),
        Stmt::NestedFn(nf) => nf.body.clone(),
        _ => Vec::new(),
    };
    for k in &kids {
        wave_collect_claims_stmt(db, key, k, claims);
    }
}

/// The wave-purity fixpoint: fn key → pure-for-waves. A function is
/// pure-for-waves iff its body contains no banned operation DIRECTLY
/// and every plain function it calls is pure-for-waves (least
/// fixpoint — cycles of banned-op-free functions are pure; one banned
/// op anywhere in a cycle poisons it, which is the conservative and
/// correct direction for a kill switch). The wave body's E0812 gate
/// consults this set at every plain-fn call: a wall-clock read one
/// call away would otherwise inject the schedule into 𝒰_W undetected
/// (Lemma WD's premise — E0812's whole purpose).
pub(super) fn wave_purity_fixpoint(db: &mut CheckDb, programs: &[Program]) {
    // Direct scans + edges, keyed by fn summary key (plain fns,
    // blueprint methods, nested fns walked within their hosts).
    let mut direct: HashMap<String, bool> = HashMap::new(); // key → impure-directly
    let mut edges: HashMap<String, Vec<String>> = HashMap::new();
    let mut record = |key: String, body: &[Stmt]| {
        let (imp, es) = wave_body_purity_scan(body);
        direct.insert(key.clone(), imp);
        edges.entry(key).or_default().extend(es);
    };
    for p in programs {
        for item in &p.items {
            match item {
                Item::Fn(f) => {
                    if f.type_params.is_empty() {
                        record(fn_summary_key(None, &f.name), &f.body);
                    } else {
                        record(format!("{}<T>", f.name), &f.body);
                    }
                }
                Item::Blueprint(b) => {
                    for m in &b.methods {
                        record(fn_summary_key(Some(&b.name), &m.name), &m.body);
                    }
                }
                _ => {}
            }
        }
    }
    // Least fixpoint: pure(k) = !direct[k] ∧ ∀callee pure(callee).
    // Unknown callees (builtins, externs, unresolved) don't create
    // edges — the banned-call check already covered them by name, and
    // extern fns are banned at the wave-body gate by their sig.
    let mut pure: HashMap<String, bool> = direct
        .keys()
        .map(|k| (k.clone(), !direct[k]))
        .collect();
    loop {
        let mut changed = false;
        for (k, es) in edges.iter() {
            if !*pure.get(k).unwrap_or(&false) {
                continue;
            }
            for callee in es {
                let callee_pure = match pure.get(callee) {
                    Some(v) => *v,
                    // A callee whose body the fixpoint never scanned
                    // (a template instantiated later): conservative —
                    // impure until its instance is scanned. Templates
                    // are re-scanned at instantiation via check_fn's
                    // walk of the instantiated body... the wave-body
                    // gate re-checks the call site against the
                    // instantiated body's own scan there.
                    None => false,
                };
                if !callee_pure {
                    pure.insert(k.clone(), false);
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    db.wave_pure_fns = pure.into_iter().filter(|(_, v)| *v).map(|(k, _)| k).collect();
}
