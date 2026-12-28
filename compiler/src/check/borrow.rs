use super::*;

impl Checker<'_> {
    /// Record `borrower` as holding a borrow of `owner`, enforcing that a
    /// location has at most one live borrow and that a mutable borrow is
    /// exclusive.
    pub(super) fn register_borrow(&mut self, borrower: &str, owner: &str, exclusive: bool, span: Span) {
        if exclusive {
            if let Some((_, is_const)) = self.lookup(owner) {
                if is_const {
                    self.diag.error(span, format!("cannot mutably borrow const '{owner}'"));
                    return;
                }
            }
            if let Some(&boundary) = self.closure_boundaries.last() {
                if let Some(depth) = self.declaring_scope_depth(owner) {
                    if depth < boundary {
                        self.diag.error(
                            span,
                            format!("cannot mutably borrow captured outer variable '{owner}': captured variables are immutable snapshots; use a reference cell or pass as parameter"),
                        );
                        return;
                    }
                }
            }
        }
        if let Some((holder, held_excl)) = self.borrowed.get(owner).cloned() {
            if exclusive && held_excl {
                self.diag.error(
                    span,
                    format!("'{owner}' is already mutably borrowed by '{holder}'"),
                );
            } else {
                self.diag.error(
                    span,
                    format!("'{owner}' is already borrowed by '{holder}'"),
                );
            }
            return;
        }
        self.borrowed.insert(owner.to_string(), (borrower.to_string(), exclusive));
        self.borrow_owner.insert(borrower.to_string(), owner.to_string());
        // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-2): the borrow's
        // provenance carries its target's region (RootOrigin.
        // region_instance) — the owner's home region, parallel to
        // borrow_epoch's target-epoch pairing.
        let rgn = self
            .region_instance
            .get(owner)
            .copied()
            .unwrap_or_else(|| self.current_rgn());
        self.region_instance.insert(borrower.to_string(), rgn);
    }

    /// Drop borrow state for everything a scope introduced: leaving a scope
    /// ends the borrows taken inside it, exactly like a real lifetime.
    pub(super) fn end_local_scope(&mut self, names: &[String]) {
        for n in names {
            if let Some(owner) = self.borrow_owner.remove(n) {
                if let Some((holder, _)) = self.borrowed.get(&owner).cloned() {
                    if holder == *n {
                        self.borrowed.remove(&owner);
                    }
                }
            }
            self.borrow_epoch.remove(n);
            self.list_epochs.remove(n);
            // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-2/DIFF-1): scope
            // exit drops the region stamps and lane assignments of the
            // scope's bindings, exactly like the borrow epochs.
            self.region_instance.remove(n);
            self.lane_of.remove(n);
            // Wave 8 (Impl-L): the GC-heap classification is as
            // scope-local as the lane stamp — a binding leaving scope
            // takes its memory category with it.
            self.gc_managed.remove(n);
            // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
            // handle-home provenance is as scope-local as the borrow
            // epochs — a binding leaving scope takes its pool tag
            // with it (a stale entry would misattribute a later
            // same-named binding's captures).
            self.handle_home.remove(n);
            self.clear_alias(n);
            // A moved binding becomes valid again in the enclosing scope only if
            // it was declared here; otherwise the move still stands.
            self.moved.remove(n);
            self.channel_moved.remove(n);
            self.freed.remove(n);
        }
    }

    pub(super) fn record_alias(&mut self, a: &str, b: &str) {
        let mut set = HashSet::new();
        if let Some(existing) = self.alias_sets.get(b) {
            set.extend(existing.clone());
        } else {
            set.insert(b.to_string());
        }
        if let Some(existing) = self.alias_sets.get(a) {
            set.extend(existing.clone());
        } else {
            set.insert(a.to_string());
        }
        for name in &set {
            self.alias_sets.insert(name.clone(), set.clone());
        }
    }

    pub(super) fn clear_alias(&mut self, a: &str) {
        if let Some(mut set) = self.alias_sets.remove(a) {
            set.remove(a);
            for name in &set {
                if let Some(peer_set) = self.alias_sets.get_mut(name) {
                    peer_set.remove(a);
                }
            }
        }
    }

    pub(super) fn declaring_scope_depth(&self, name: &str) -> Option<usize> {
        for (i, s) in self.scopes.iter().enumerate().rev() {
            if s.contains_key(name) {
                return Some(i);
            }
        }
        None
    }

    pub(super) fn root_var_of_expr(e: &Expr) -> Option<String> {
        match &e.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            ExprKind::Index { base, .. } | ExprKind::Member { base, .. } => Self::root_var_of_expr(base),
            _ => None,
        }
    }

    /* SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the lvalue-load
       half of the E0801 predicate (kills G1 §1 A2 → S4). E0801 fires
       iff `has_self_link(type_of(rhs)) ∧ rhs_is_lvalue_load(rhs)`: the
       RHS READS a HasSelfLink value from storage that survives the
       copy (Ident/Index/Member rooted at a storage location — the
       loaded bytes carry deltas encoded for the SOURCE field
       addresses), vs. CONSTRUCTS one fresh (constructor/literal/call —
       the DPS sret destination-projection semantics: the value is
       built in place at its final address, so the deltas encode
       correctly and the copy discipline does not apply). */
    pub(super) fn is_lvalue_load(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Ident(_) => true,
            ExprKind::Index { base, .. } | ExprKind::Member { base, .. } => {
                Self::is_lvalue_load(base)
            }
            _ => false,
        }
    }

    /// DIFF-5 (Impl-P): a compact source-shaped rendering of an
    /// expression for the E0801 diagnostics — the pushed/assigned
    /// expression appears in the message as the user wrote it
    /// (`src[0]`, `n.next`, `xs`).
    pub(super) fn expr_label(e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::None => "none".to_string(),
            ExprKind::Ident(n) => n.clone(),
            ExprKind::Self_ => "self".to_string(),
            ExprKind::Index { base, index } => {
                format!("{}[{}]", Self::expr_label(base), Self::expr_label(index))
            }
            ExprKind::Member { base, name } => {
                format!("{}.{}", Self::expr_label(base), name)
            }
            ExprKind::Call { .. } => "ctor(...)".to_string(),
            ExprKind::List(_) => "[...]".to_string(),
            ExprKind::Map(_) => "{...}".to_string(),
            ExprKind::Tuple(_) => "(...)".to_string(),
            _ => "expr".to_string(),
        }
    }

    /// SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the pool that
    /// minted the handle this expression evaluates to — the
    /// provenance the tree lacked (kills G1 §1 A6c). Recognized
    /// shapes: the method form `gp.insert(v)` (root of the base), the
    /// intrinsic form `pool_insert(gp, v)` (first arg's root), and a
    /// transitive copy through an already-tracked handle ident
    /// (`h2 = h1`). None = untracked (no mode check; the runtime
    /// generation check remains the use-after-free guard).
    pub(super) fn handle_pool_of(&self, e: &Expr) -> Option<String> {
        match &e.kind {
            ExprKind::Call { callee, args, .. } => {
                match &callee.kind {
                    ExprKind::Member { base, name } if name == "insert" => {
                        Self::root_var_of_expr(base)
                    }
                    ExprKind::Ident(f) if f == "pool_insert" => {
                        args.first().and_then(|a| match a {
                            Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => {
                                Self::root_var_of_expr(e)
                            }
                        })
                    }
                    _ => None,
                }
            }
            ExprKind::Ident(h) => self.handle_home.get(h).cloned(),
            _ => None,
        }
    }

    /// SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the mutability
    /// class of the pool a name refers to — the global mode table
    /// first (CheckDb.global_pools), then the local scopes (a local
    /// pool: single-thread by construction, mode irrelevant).
    pub(super) fn pool_mode_of(&self, name: &str) -> PoolModeCheck {
        if let Some(&mode) = self.db.global_pools.get(name) {
            return PoolModeCheck::Global(mode);
        }
        if self
            .lookup(name)
            .map(|(t, _)| matches!(t, Type::Pool(_)))
            .unwrap_or(false)
        {
            return PoolModeCheck::Local;
        }
        PoolModeCheck::NotAPool
    }

    /// DIFF-4, the E0803.3 gate (frozen-by-default enforcement):
    /// insert/set/remove on a Frozen GLOBAL pool outside an
    /// `unfrozen` window are rejected. ThreadConfined pools mutate on
    /// their declaring thread (E0803.1 handles capture; the runtime
    /// home-thread tag is the backstop); Synchronized pools mutate
    /// under their lock; local pools are single-thread by
    /// construction. The verbatim diagnostic names the op and both
    /// discharges (the window, the two mode declarations).
    pub(super) fn check_global_pool_mutation(&mut self, pool_expr: &Expr, op: &str, span: Span) {
        let Some(p) = Self::root_var_of_expr(pool_expr) else {
            return;
        };
        if self.db.global_pools.get(&p) == Some(&GlobalPoolMode::Frozen)
            && !self.unfrozen_stack.contains(&p)
        {
            self.diag.error(
                span,
                format!(
                    "E0803.3: cannot mutate global pool '{p}' ({op}): global pools are \
                     frozen by default. Wrap the mutation in 'unfrozen ({p}) {{ ... }}', \
                     or declare the pool 'thread_local' (single-thread) or \
                     'synchronized' (locked). [E0803]"
                ),
            );
        }
    }

    pub(super) fn local_address_source(&self, expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Call { callee, args, .. } => {
                if let ExprKind::Ident(f) = &callee.kind {
                    if f == "address" || f == "as_ptr" {
                        if let Some(arg) = args.first() {
                            let arg_expr = match arg {
                                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                            };
                            return Self::root_var_of_expr(arg_expr);
                        }
                    }
                }
                None
            }
            ExprKind::Ident(name) => {
                if let Some(owner) = self.borrow_owner.get(name) {
                    Some(owner.clone())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(super) fn check_borrow_epoch(&mut self, borrower: &str, span: Span) {
        if let Some((container, taken_epoch)) = self.borrow_epoch.get(borrower).cloned() {
            let cur_epoch = self.list_epochs.get(&container).copied().unwrap_or(0);
            if taken_epoch < cur_epoch {
                self.diag.error(
                    span,
                    format!(
                        "cannot use '{borrower}': container '{container}' was shrunk or cleared after borrow was taken (shrink-epoch violation)"
                    ),
                );
            }
        }
    }

    pub(super) fn is_borrow_type(t: &Type) -> bool {
        matches!(t, Type::Ref(_) | Type::Mut(_))
    }

    /// SWARM RABBIT HOLE — Wave 8 (Impl-J): W2A §1.5 T-PUSH/T-STORE —
    /// the escape rule (the E-ESCAPE diagnostic). A value containing
    /// references stored into a destination must have every
    /// reference's target region ⊑ₗ the destination's region:
    /// ∀ρᵢ ∈ refs(v): ρᵢ ⊑ₗ reg(dst) (§1.1 safety law; §4.1 P-I's RI
    /// invariant). Violation = the target's region is nested INSIDE the
    /// holder's region (dies first): when the target region exits, the
    /// holder would keep a dangling reference — the class the region
    /// poset was built to kill. `dst` is the destination's provenance
    /// root: the assigned binding for T-STORE, the container root for
    /// T-PUSH (`xs.push(v)` stores into a cell of `xs`), the record
    /// root for a field store. Bindings with no region_instance are
    /// exempt: function params live in region 0 (the caller's region —
    /// the existing return-escape machinery owns the interprocedural
    /// side), globals live in γ, which outlives everything (W2A §1.1).
    pub(super) fn escape_check_store(&mut self, value: &Expr, dst: &str, span: Span) {
        // Lane-backed pointer escape check:
        let lane_target = match &value.kind {
            ExprKind::Ident(n) if self.is_lane_backed(n) => {
                let rgn = self.region_instance.get(n).copied().unwrap_or(0);
                Some((n.clone(), rgn))
            }
            ExprKind::Call { callee, .. } => {
                if let ExprKind::Ident(f) = &callee.kind {
                    if f == "lane_alloc" {
                        Some(("lane_alloc".to_string(), self.current_rgn()))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((name, target_rgn)) = lane_target {
            if let Some(&holder_rgn) = self.region_instance.get(dst) {
                if !self.rgn_outlives(target_rgn, holder_rgn) {
                    let desc = if name == "lane_alloc" {
                        format!("pointer allocated on lane in region {target_rgn}")
                    } else {
                        format!("pointer '{name}' (allocated on lane in region {target_rgn})")
                    };
                    self.diag.error(
                        span,
                        format!(
                            "{desc} escapes into region {holder_rgn} which does not outlive it — \
                             the target region rewinds on exit [E-ESCAPE]"
                        ),
                    );
                    return;
                }
            }
        }

        let Some(target) = self.value_ref_target(value) else {
            return;
        };
        let (Some(&target_rgn), Some(&holder_rgn)) = (
            self.region_instance.get(&target),
            self.region_instance.get(dst),
        ) else {
            return;
        };
        if !self.rgn_outlives(target_rgn, holder_rgn) {
            self.diag.error(
                span,
                format!(
                    "reference to '{target}' (declared in region {target_rgn}) escapes into \
                     region {holder_rgn} which does not outlive it — the target dies before \
                     the holder; move the declaration of '{target}' to an enclosing scope, \
                     or copy the value instead of taking a reference [E-ESCAPE]"
                ),
            );
        }
    }

    /// SWARM RABBIT HOLE — Wave 8 (Impl-L): the W2A §1.4 memory-category
    /// classification predicates (D0 gap #6). A binding is lane-backed
    /// iff it was created by an explicit `lane_alloc` (the `lane_of`
    /// stamp, Impl-E/Impl-I); GC-managed iff its declaration routed
    /// through the GC-heap constructor path (`new` → sn_obj_new,
    /// list/map literals → sn_list_new/sn_map_new — all gc_track'd).
    /// Everything else (plain locals, params, globals) belongs to no
    /// collector-tracked category and stays under the lexical E-ESCAPE
    /// rule's sole jurisdiction.
    pub(super) fn is_lane_backed(&self, name: &str) -> bool {
        self.lane_of.contains_key(name)
    }

    pub(super) fn is_gc_managed(&self, name: &str) -> bool {
        self.gc_managed.contains(name)
    }

    /// SWARM RABBIT HOLE — Wave 8 (Impl-L): GC scoping — D0 gap #6's
    /// checked-error discharge ("a GC-managed pointer stored into lane
    /// memory is invisible and can be swept while live") over W2A
    /// §1.4's memory categories. The single-region ⊑ₗ poset cannot see
    /// this hazard: a lane_alloc'd binding and a `new`'d object sit in
    /// the SAME lexical region (region 0 here), yet they live in memory
    /// spaces with different lifetimes and collectors — lane bytes are
    /// untracked mmap the GC never scans (its roots are globals+stacks+
    /// compiler-pushed values only), and the GC heap survives lane
    /// rewinds. So the category confusion is a checked error in BOTH
    /// directions (E-GC-IN-LANE):
    ///   1. GC-managed ref → lane-backed dst: the GC cannot trace into
    ///      lanes, so the object can be swept while the lane cell still
    ///      references it.
    ///   2. lane-backed ref → GC-managed dst: the lane rewinds at its
    ///      extent, but the GC holder persists with a dangling lane
    ///      reference.
    /// Neither collector knows about the other — the checker is the
    /// only layer that can enforce the boundary, at the same T-STORE /
    /// T-PUSH sites the E-ESCAPE rule guards.
    pub(super) fn gc_scoping_check_store(&mut self, value: &Expr, dst: &str, span: Span) {
        let Some(target) = self.value_ref_target(value) else {
            return;
        };
        // Borrow indirection: the borrow binding carries its root's
        // category (register_borrow pairs borrower and owner, the same
        // pairing the region stamping uses) — classify the ROOT.
        let root = self
            .borrow_owner
            .get(&target)
            .cloned()
            .unwrap_or(target);
        let (src_cat, dst_cat) = if self.is_gc_managed(&root) && self.is_lane_backed(dst) {
            ("GC-managed", "lane-backed")
        } else if self.is_lane_backed(&root) && self.is_gc_managed(dst) {
            ("lane-backed", "GC-managed")
        } else {
            return;
        };
        self.diag.error(
            span,
            format!(
                "reference to '{root}' ({src_cat}) stored into '{dst}' ({dst_cat}) — \
                 GC-managed and lane-backed memory cannot reference each other: \
                 the GC cannot trace into lanes and lane rewinds don't \
                 respect the GC heap [E-GC-IN-LANE]"
            ),
        );
    }

    /// The provenance root of a ref-valued expression (W2A §1.2): the
    /// binding whose region_instance is the reference's target region.
    /// Borrow bindings carry the ROOT's region (register_borrow's and
    /// the reborrow path's DIFF-2 stamping); address()/as_ptr() name the
    /// root directly. Only ref/mut values are gated — the types whose
    /// target region Impl-E's stamping records. handle<T>/pool refs are
    /// Theorem-B (slot_gen) tier (T-POOLDEREF, W2A §1.5), not the
    /// lexical ⊑ₗ law's jurisdiction; call results are the callee's
    /// return-escape check's jurisdiction (no provenance here ⇒ exempt).
    pub(super) fn value_ref_target(&self, value: &Expr) -> Option<String> {
        match &value.kind {
            ExprKind::Ident(n) => {
                let is_ref = self
                    .lookup(n)
                    .map(|(t, _)| Self::is_borrow_type(&t))
                    .unwrap_or(false);
                if is_ref {
                    Some(n.clone())
                } else {
                    None
                }
            }
            ExprKind::Call { callee, args, .. } => {
                if let ExprKind::Ident(f) = &callee.kind {
                    if f == "address" || f == "as_ptr" {
                        if let Some(Arg::Pos(a)) = args.first() {
                            return Self::root_var_of_expr(a);
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }
}

impl Checker<'_> {
    pub(super) fn check_spawn_block(&mut self, body: &[Stmt]) {
        let mut local_decls = HashSet::new();
        self.check_spawn_stmts(body, &mut local_decls, false);
    }

    /// Stmt::SpawnExpr's capture discipline, shared by the arguments of
    /// a call-form spawn and by the RECEIVER of a method-call form
    /// (`spawn c.bump()`): the receiver is captured state exactly like
    /// an argument, and the same ref/ptr/blueprint/pool/handle rules
    /// apply. The diagnostics are the argument-form wording; the
    /// block-form spawn (check_spawn_stmts) walks the same categories
    /// with its own spelling.
    pub(super) fn check_spawn_call_capture(&mut self, e: &Expr) {
        let t = self.check_expr(e);
        if matches!(t, Type::Ref(_) | Type::Mut(_) | Type::Ptr) {
            self.diag.error(
                e.span,
                format!("cannot pass reference of type '{t}' to spawn: data race hazard"),
            );
        } else if let Type::Blueprint(bp) = &t {
            self.diag.error(
                e.span,
                format!("cannot pass blueprint '{bp}' to spawn without locking"),
            );
        } else if matches!(t, Type::Pool(_)) {
            // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the pool
            // object is not a Sendable argument (locals never; globals
            // per their mode).
            if let Some(n) = Self::root_var_of_expr(e) {
                self.check_pool_capture(&n, e.span);
            }
        } else if let Some(h) = Self::root_var_of_expr(e) {
            // DIFF-4 (Impl-O): a handle argument is checked against
            // its minting pool's mode + the capture site's window
            // (E0803.1/.2). Provenance keys on handle_home — handles
            // are held in int vars on this surface, so the declared
            // type does not identify them.
            if let Some(p) = self.handle_home.get(&h).cloned() {
                self.check_handle_capture(&h, &p, e.span);
            }
        }
    }

    pub(super) fn check_spawn_stmts(&mut self, stmts: &[Stmt], locals: &mut HashSet<String>, in_lock: bool) {
        for s in stmts {
            match s {
                Stmt::Decl { names, value, .. } => {
                    if let Some(v) = value {
                        self.check_spawn_expr_root(v, locals, in_lock);
                    }
                    for n in names {
                        locals.insert(n.clone());
                    }
                }
                Stmt::Assign { target, value, .. } => {
                    self.check_spawn_expr_root(target, locals, in_lock);
                    self.check_spawn_expr_root(value, locals, in_lock);
                }
                Stmt::Expr(e) => {
                    self.check_spawn_expr_root(e, locals, in_lock);
                }
                Stmt::LockBlock { body, .. } => {
                    self.check_spawn_stmts(body, locals, true);
                }
                Stmt::If { cond, then_body, else_ifs, else_body, .. } => {
                    self.check_spawn_expr_root(cond, locals, in_lock);
                    self.check_spawn_stmts(then_body, locals, in_lock);
                    for (c, b) in else_ifs {
                        self.check_spawn_expr_root(c, locals, in_lock);
                        self.check_spawn_stmts(b, locals, in_lock);
                    }
                    if let Some(eb) = else_body {
                        self.check_spawn_stmts(eb, locals, in_lock);
                    }
                }
                Stmt::While { cond, body, .. } => {
                    self.check_spawn_expr_root(cond, locals, in_lock);
                    self.check_spawn_stmts(body, locals, in_lock);
                }
                Stmt::ForCount { init, cond, step, body, .. } => {
                    self.check_spawn_stmts(std::slice::from_ref(init), locals, in_lock);
                    self.check_spawn_expr_root(cond, locals, in_lock);
                    self.check_spawn_stmts(std::slice::from_ref(step), locals, in_lock);
                    self.check_spawn_stmts(body, locals, in_lock);
                }
                Stmt::ForIn { name, iter, body, .. } => {
                    self.check_spawn_expr_root(iter, locals, in_lock);
                    locals.insert(name.clone());
                    self.check_spawn_stmts(body, locals, in_lock);
                }
                Stmt::Return { value, .. } => {
                    if let Some(v) = value {
                        self.check_spawn_expr_root(v, locals, in_lock);
                    }
                }
                Stmt::Defer { body, .. }
                | Stmt::ErrDefer { body, .. }
                | Stmt::Region { body, .. }
                | Stmt::NurseryBlock { body, .. }
                | Stmt::Frozen { body, .. } => {
                    self.check_spawn_stmts(body, locals, in_lock);
                }
                // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                // spawn walk recurses into the new Unfrozen stmt with
                // the window OPEN for the body — a handle captured
                // inside a task's own window is E0803.2 exactly like
                // the outer window (the task could hand it to yet
                // another thread while the pool is mutable), and the
                // window body's mutations hit the spawn-body
                // mutation seam.
                Stmt::Unfrozen { pool, body, .. } => {
                    self.unfrozen_stack.push(pool.clone());
                    self.check_spawn_stmts(body, locals, in_lock);
                    self.unfrozen_stack.pop();
                }
                _ => {}
            }
        }
    }

    /// SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the E0803.1/.2
    /// capture seam + the spawn-body mutation seam, walked over every
    /// expression an UNSCOPED spawn (or chan send) can see (kills
    /// G1 §1 A6c — the global-pool freelist race).
    ///
    /// Called ONCE per statement-root expression (check_spawn_expr_
    /// root below) — the walker recurses through the whole expression
    /// itself, so calling it at every check_spawn_expr recursion level
    /// would fire each diagnostic several times. Runs REGARDLESS of
    /// `in_lock`: a named user lock never covers a pool's freelist;
    /// pools carry their own mode (Frozen/ThreadConfined/Synchronized).
    ///
    ///   • POOL OBJECT capture (`Type::Pool`): a local pool is not
    ///     Sendable at all; a ThreadConfined pool never leaves its
    ///     declaring thread (E0803.1); a Frozen pool captured INSIDE
    ///     its `unfrozen` window is rejected (E0803.2 — the receiver
    ///     could race the freelist with the mutator); Frozen captured
    ///     outside any window and Synchronized pools are Sendable.
    ///   • HANDLE capture (provenance from `handle_home` — the minting
    ///     pool recorded at the binding site; handles are held in int
    ///     vars on this surface, so the declared type does not
    ///     identify them): the same mode+window rule keyed on the
    ///     minting pool — E0803.1 (ThreadConfined), E0803.2 (Frozen
    ///     in window). Frozen-outside-window handles are the
    ///     zero-copy shared read (no legal write path exists, so the
    ///     freelist cannot be raced); Synchronized handles are
    ///     Sendable everywhere.
    ///   • MUTATION inside a spawned task (insert/set/remove on a
    ///     pool): only Synchronized pools accept cross-thread
    ///     mutation — an `unfrozen` window is single-thread by
    ///     contract and the task runs on another thread.
    pub(super) fn check_spawn_pool_rules(&mut self, e: &Expr, locals: &HashSet<String>) {
        match &e.kind {
            ExprKind::Ident(n) => {
                if locals.contains(n) {
                    return;
                }
                if let Some((t, _)) = self.lookup(n) {
                    if matches!(t, Type::Pool(_)) {
                        self.check_pool_capture(n, e.span);
                    }
                }
                if let Some(p) = self.handle_home.get(n).cloned() {
                    self.check_handle_capture(n, &p, e.span);
                }
            }
            ExprKind::Call { callee, args, .. } => {
                // The mutation seam: a pool mutation executed inside a
                // spawned task runs on ANOTHER thread — the freelist
                // race the modes exist to prevent.
                match &callee.kind {
                    ExprKind::Member { base, name }
                        if matches!(name.as_str(), "insert" | "set" | "remove") =>
                    {
                        if let Some(root) = Self::root_var_of_expr(base) {
                            let is_pool = self
                                .lookup(&root)
                                .map(|(t, _)| matches!(t, Type::Pool(_)))
                                .unwrap_or(false);
                            if is_pool && !locals.contains(&root) {
                                self.check_spawn_body_mutation(&root, name, e.span);
                            }
                        }
                    }
                    ExprKind::Ident(f)
                        if matches!(f.as_str(), "pool_insert" | "pool_set" | "pool_remove") =>
                    {
                        if let Some(Arg::Pos(p_expr) | Arg::Inout(p_expr)) = args.first() {
                            if let Some(root) = Self::root_var_of_expr(p_expr) {
                                let is_pool = self
                                    .lookup(&root)
                                    .map(|(t, _)| matches!(t, Type::Pool(_)))
                                    .unwrap_or(false);
                                if is_pool && !locals.contains(&root) {
                                    let op = match f.as_str() {
                                        "pool_insert" => "insert",
                                        "pool_set" => "set",
                                        _ => "remove",
                                    };
                                    self.check_spawn_body_mutation(&root, op, e.span);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                self.check_spawn_pool_rules(callee, locals);
                for a in args {
                    let ae = match a {
                        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                    };
                    self.check_spawn_pool_rules(ae, locals);
                }
            }
            ExprKind::Binary { lhs, rhs, .. } => {
                self.check_spawn_pool_rules(lhs, locals);
                self.check_spawn_pool_rules(rhs, locals);
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Cast { expr, .. }
            | ExprKind::Await(expr)
            | ExprKind::Try(expr)
            | ExprKind::ForceUnwrap(expr)
            | ExprKind::OptionalChain(expr) => {
                self.check_spawn_pool_rules(expr, locals);
            }
            ExprKind::Member { base, .. } | ExprKind::Index { base, .. } => {
                self.check_spawn_pool_rules(base, locals);
            }
            _ => {}
        }
    }

    /// DIFF-4 (Impl-O): the pool OBJECT crossing an unscoped spawn/chan
    /// boundary. Locals are not Sendable (the owning frame can die
    /// while the task runs — and two threads on one freelist is
    /// exactly A6c); ThreadConfined never leaves its thread; Frozen is
    /// Sendable EXCEPT inside its own mutable window.
    pub(super) fn check_pool_capture(&mut self, n: &str, span: Span) {
        match self.pool_mode_of(n) {
            PoolModeCheck::Global(GlobalPoolMode::Frozen)
                if self.unfrozen_stack.iter().any(|p| p == n) =>
            {
                self.diag.error(
                    span,
                    format!(
                        "E0803.2: cannot access pool '{n}' in unscoped spawn/chan: '{n}' is \
                         unfrozen in this scope (mutable window) and the receiving thread could \
                         race its freelist. Move the capture outside the 'unfrozen ({n})' block, \
                         or declare '{n}' 'synchronized'. [E0803]"
                    ),
                );
            }
            PoolModeCheck::Global(GlobalPoolMode::Frozen) => {
                // The Sendable frozen read: no legal write path exists,
                // so no thread can corrupt or race the freelist.
            }
            PoolModeCheck::Global(GlobalPoolMode::Synchronized) => {
                // The locked vault: every op serialized behind the
                // pool's lock — Sendable everywhere.
            }
            PoolModeCheck::Global(GlobalPoolMode::ThreadConfined) => {
                self.diag.error(
                    span,
                    format!(
                        "E0803.1: cannot access pool '{n}' in unscoped spawn/chan: '{n}' is \
                         'thread_local' — its freelist belongs to the declaring thread. Declare \
                         '{n}' 'synchronized' for cross-thread access. [E0803]"
                    ),
                );
            }
            PoolModeCheck::Local => {
                self.diag.error(
                    span,
                    format!(
                        "cannot access local pool '{n}' in unscoped spawn/chan: a local pool's \
                         storage and freelist are not Sendable (the owning frame can die while \
                         the task runs, and two threads on one freelist is the freelist-\
                         corruption race). Send handles from a global pool, or hoist '{n}' to a \
                         global 'frozen'/'synchronized' pool. [E0803]"
                    ),
                );
            }
            PoolModeCheck::NotAPool => {}
        }
    }

    /// DIFF-4 (Impl-O): a HANDLE crossing an unscoped spawn/chan
    /// boundary, keyed on the minting pool's mode and the capture
    /// site's mutable-window depth. E0803.2 is the A6c kill: a handle
    /// into a Frozen pool captured while the pool is unfrozen would
    /// let the receiving thread race the freelist with the mutator.
    pub(super) fn check_handle_capture(&mut self, h: &str, pool: &str, span: Span) {
        match self.pool_mode_of(pool) {
            PoolModeCheck::Global(GlobalPoolMode::Frozen)
                if self.unfrozen_stack.iter().any(|p| p == pool) =>
            {
                self.diag.error(
                    span,
                    format!(
                        "E0803.2: cannot capture/send handle '{h}' from pool '{pool}' in \
                         unscoped spawn/chan: '{pool}' is unfrozen in this scope (mutable \
                         window) and the receiving thread could race its freelist. Move the \
                         capture outside the 'unfrozen ({pool})' block, or declare '{pool}' \
                         'synchronized'. [E0803]"
                    ),
                );
            }
            PoolModeCheck::Global(GlobalPoolMode::Frozen)
            | PoolModeCheck::Global(GlobalPoolMode::Synchronized) => {
                // Sendable: frozen-outside-window (no legal write path)
                // or synchronized (every op locked).
            }
            PoolModeCheck::Global(GlobalPoolMode::ThreadConfined) => {
                self.diag.error(
                    span,
                    format!(
                        "E0803.1: cannot capture/send handle '{h}' from pool '{pool}' in \
                         unscoped spawn/chan: '{pool}' is 'thread_local' — handles carry its \
                         home-thread tag and never leave the declaring thread. Declare '{pool}' \
                         'synchronized' for cross-thread access. [E0803]"
                    ),
                );
            }
            PoolModeCheck::Local => {
                self.diag.error(
                    span,
                    format!(
                        "cannot capture/send handle '{h}' from pool '{pool}' in unscoped \
                         spawn/chan: '{pool}' is local — its frame can die before the receiving \
                         thread runs. Send handles only from global pools. [E0803]"
                    ),
                );
            }
            PoolModeCheck::NotAPool => {}
        }
    }

    /// DIFF-4 (Impl-O): mutation executed inside a spawned task — the
    /// task body runs on ANOTHER thread, so only the Synchronized
    /// mode's per-op lock makes the mutation safe; a ThreadConfined
    /// freelist belongs to the declaring thread (E0803.1), and a
    /// Frozen pool's `unfrozen` window is single-thread by contract
    /// (the window itself cannot legalize cross-thread mutation).
    pub(super) fn check_spawn_body_mutation(&mut self, pool: &str, op: &str, span: Span) {
        match self.pool_mode_of(pool) {
            PoolModeCheck::Global(GlobalPoolMode::Synchronized) => {}
            PoolModeCheck::Global(GlobalPoolMode::ThreadConfined) => {
                self.diag.error(
                    span,
                    format!(
                        "E0803.1: cannot mutate pool '{pool}' ({op}) inside a spawned task: \
                         '{pool}' is 'thread_local' — its freelist belongs to the declaring \
                         thread. Declare '{pool}' 'synchronized' for cross-thread mutation. [E0803]"
                    ),
                );
            }
            PoolModeCheck::Global(GlobalPoolMode::Frozen) => {
                self.diag.error(
                    span,
                    format!(
                        "cannot mutate pool '{pool}' ({op}) inside a spawned task: only \
                         'synchronized' pools accept cross-thread mutation — an 'unfrozen' \
                         window is single-thread by contract and the task runs on another \
                         thread. [E0803]"
                    ),
                );
            }
            PoolModeCheck::Local | PoolModeCheck::NotAPool => {
                // A captured LOCAL pool's error fires at the pool-ident
                // capture site (check_pool_capture) — the root cause;
                // a task-local pool is single-thread by construction.
            }
        }
    }

    /// DIFF-4 (Impl-O): the statement-root entry of the spawn walk —
    /// the pool-rules walker runs ONCE over the whole root expression
    /// (it recurses itself; running it per recursion node would fire
    /// each diagnostic several times), then the per-node
    /// Ref/Mut/Ptr/Blueprint walk proceeds unchanged. Pool rules run
    /// regardless of `in_lock`: a named user lock never covers a
    /// pool's freelist.
    pub(super) fn check_spawn_expr_root(&mut self, e: &Expr, locals: &HashSet<String>, in_lock: bool) {
        self.check_spawn_pool_rules(e, locals);
        self.check_spawn_expr(e, locals, in_lock);
    }

    // --- SWARM RABBIT HOLE — Wave 13 (Impl-R): the wave region's
    // checker methods (W2B §3/§4; Thm WS's checked side conditions). ---

    /// The seam-cell argument check for read_W/contrib/read_J: the
    /// first argument must name a module-scope Tier-L seam cell (W2B
    /// §4.1 — the R1 analysis and the J(W) fold are defined over the
    /// module-scope seam; a function-local cell is wave-internal by
    /// construction, NI(ii)). Returns the seam name when it is one.
    pub(super) fn wave_seam_arg(&mut self, args: &[Arg], op: &str) -> Option<String> {
        let e = match args.first() {
            Some(Arg::Pos(e)) => e,
            _ => {
                self.diag.error(
                    Span::dummy(),
                    format!("E-R1: {op} expects a seam cell as its first argument [E-R1]"),
                );
                return None;
            }
        };
        let name = match &e.kind {
            ExprKind::Ident(n) => n.clone(),
            other => Self::expr_label(&Expr {
                span: e.span,
                kind: other.clone(),
            }),
        };
        if self.db.lcell_globals.contains_key(&name) {
            Some(name)
        } else {
            self.diag.error(
                e.span,
                format!(
                    "E-R1: '{name}' is not a seam cell — a seam cell is a \
                     module-scope 'ptr' declared with an lcell_new initializer; \
                     waves capture seam cells only [E-R1]"
                ),
            );
            None
        }
    }

    /// The E0812 PURITY GATE — the kill switch (W2B §4.6 case (d)):
    /// the wave body must be a pure function of the frozen capture κ
    /// (Lemma WD's premise — "u pure in τ's deterministic local
    /// state; a wall-clock read would inject schedule into 𝒰_W and
    /// destroy WS-1"). Every arm below is a compile-time error, never
    /// a warning: without the gate the determinism grade degrades
    /// UNDETECTED, and the whole point of a kill switch is that it
    /// fires. The banned-name list is wave_banned_call (shared with
    /// the fn-purity fixpoint — no drift); the transitive half is the
    /// wave_pure_fns fixpoint consulted at plain-fn calls.
    pub(super) fn wave_e0812_walk(&mut self, body: &[Stmt], captured: &[String]) {
        for s in body {
            self.wave_e0812_stmt(s, captured);
        }
    }

    pub(super) fn wave_e0812_stmt(&mut self, s: &Stmt, captured: &[String]) {
        match s {
            // The parallelism class: the wave IS the parallelism; a
            // spawn/nursery/goroutine/lock inside the body injects a
            // schedule the determinism kernel cannot see.
            Stmt::SpawnBlock { span, .. }
            | Stmt::GoroutineBlock { span, .. }
            | Stmt::NurseryBlock { span, .. }
            | Stmt::LockBlock { span, .. } => {
                self.diag.error(
                    *span,
                    "E0812: wave body spawns — the wave IS the parallelism; a \
                     spawn/nursery/lock inside the body injects a schedule the \
                     determinism kernel cannot see [E0812]",
                );
            }
            // The exit class: J(W) is structural (contrib→exit→J(W));
            // an early return would strand the staged multiset, and a
            // deferred fallback op runs at wave-internal timing the
            // join discipline does not define. Termination itself is
            // the runtime contract E0810·R — Rice, honestly relocated.
            Stmt::Return { span, .. } | Stmt::Stop(span) => {
                self.diag.error(
                    *span,
                    "E0812: a wave body may not return early — J(W) is structural \
                     (the exit edge contrib→exit→J(W)); termination is the runtime \
                     contract E0810·R, and the join must be reached [E0812]",
                );
            }
            Stmt::Defer { span, .. } | Stmt::ErrDefer { span, .. } => {
                self.diag.error(
                    *span,
                    "E0812: a wave body may not defer — deferred ops run at \
                     wave-internal timing the join discipline W3 does not define; \
                     the body's effects are contrib→exit→J(W), nothing else [E0812]",
                );
            }
            // The fallback-window class: the unfrozen pool window is
            // a fallback sync op (E0803's own machinery governs it);
            // asm can read cycle counters — schedule-adjacent by
            // construction.
            Stmt::Unfrozen { span, .. } | Stmt::Asm { span, .. } => {
                self.diag.error(
                    *span,
                    "E0812: wave body performs a fallback sync/extrinsic \
                     operation (an unfrozen window / inline asm) — wave bodies \
                     are pure functions of the frozen capture [E0812]",
                );
            }
            // The state-escape class: a global write from the wave
            // body is fallback state mutated by wave-internal flow —
            // NI(ii) requires wave-internal state unreachable from
            // fallback ("ports don't escape"); the seam's only write
            // path is contrib at J(W).
            Stmt::Assign { target, span, .. } => {
                if let Some(root) = Self::root_var_of_expr(target) {
                    if self.db.globals.contains_key(&root) {
                        self.diag.error(
                            *span,
                            format!(
                                "E0812: wave body assigns to global '{root}' — \
                                 wave-internal state must not escape (Lemma NI(ii): \
                                 'ports don't escape'); the seam's only write path is \
                                 contrib at J(W) [E0812]"
                            ),
                        );
                    }
                }
            }
            _ => {}
        }
        // The expression class: schedule injectors (verbatim), the
        // fallback sync ops (the J0/S1 forms), the read_S mode rule
        // on captured seam cells, method calls (outside the
        // wave-purity fragment — the receiver's mutators are
        // untracked through the call), awaits, and impure helper
        // calls (the interprocedural fixpoint — E0812's whole
        // purpose is that a wall-clock read one call away does not
        // slip through).
        wave_visit_stmt(s, &mut |e| {
            match &e.kind {
                ExprKind::Await(_) => {
                    self.diag.error(
                        e.span,
                        "E0812: wave body awaits — async IO is schedule-dependent \
                         state; wave bodies are pure functions of the frozen \
                         capture (Lemma WD's premise); this is the kill switch: \
                         the determinism grade degrades without it [E0812]",
                    );
                }
                ExprKind::Call { callee, .. } => match &callee.kind {
                    ExprKind::Ident(n) => {
                        if wave_banned_call(n) {
                            if n == "lcell_inflate" || n == "lcell_merge" {
                                self.diag.error(
                                    e.span,
                                    format!(
                                        "E0812: wave body performs the fallback \
                                         sync op '{n}' — in-wave payloads stage via \
                                         contrib and fold at J(W) (the J0 immediate \
                                         merge is not the default); the join discipline \
                                         W3 is what makes the fold canonical [E0812]"
                                    ),
                                );
                            } else {
                                self.diag.error(
                                    e.span,
                                    format!(
                                        "E0812: wave body reads schedule-dependent \
                                         state '{n}' — wave bodies must be pure \
                                         functions of the frozen capture (Lemma WD's \
                                         premise); this is the kill switch: the \
                                         determinism grade degrades without it [E0812]"
                                    ),
                                );
                            }
                        } else if matches!(n.as_str(), "read_W" | "contrib" | "read_J" | "wave_emit") {
                            // The wave's own surface — checked at the
                            // call arms (ident_call).
                        } else if self.db.funcs.contains_key(n) {
                            // A user/extern function: externs are
                            // unknown purity (refused); plain fns must
                            // carry the purity fixpoint's certificate.
                            let sig = &self.db.funcs[n];
                            let pure = !sig.is_extern && self.db.wave_pure_fns.contains(n);
                            if !pure {
                                self.diag.error(
                                    e.span,
                                    format!(
                                        "E0812: wave body calls '{n}' which reads \
                                         schedule-dependent state or performs \
                                         fallback sync ops — the purity gate is \
                                         interprocedural (the call-graph fixpoint); \
                                         inline the pure fragment or make the \
                                         function pure [E0812]"
                                    ),
                                );
                            }
                        } else if self.db.fn_templates.contains_key(n) {
                            // A generic fn: the fixpoint certified the
                            // template body under its "{name}<T>" key.
                            if !self
                                .db
                                .wave_pure_fns
                                .contains(&format!("{n}<T>"))
                            {
                                self.diag.error(
                                    e.span,
                                    format!(
                                        "E0812: wave body calls '{n}' which reads \
                                         schedule-dependent state or performs \
                                         fallback sync ops — the purity gate is \
                                         interprocedural (the call-graph fixpoint); \
                                         inline the pure fragment or make the \
                                         function pure [E0812]"
                                    ),
                                );
                            }
                        }
                        // The read_S mode rule: lcell_value/len/has on
                        // a CAPTURED seam cell in-wave (the fallback
                        // read mode on the wave's own seam).
                        if matches!(n.as_str(), "lcell_value" | "lcell_len" | "lcell_has") {
                            if let ExprKind::Call { args, .. } = &e.kind {
                                if let Some(Arg::Pos(a0)) = args.first() {
                                    if let ExprKind::Ident(an) = &a0.kind {
                                        if captured.contains(an) {
                                            self.diag.error(
                                                a0.span,
                                                format!(
                                                    "E0812: wave body reads seam cell \
                                                     '{an}' in fallback mode (read_S) — the \
                                                     in-wave read mode is read_W (the \
                                                     frozen capture); the S-mode read is \
                                                     schedule-dependent the moment the \
                                                     discipline relaxes (J0/concurrent \
                                                     waves) [E0812]"
                                                ),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ExprKind::Member { name, .. } => {
                        if wave_banned_method(name) {
                            // The chan class (receive/send/close) and
                            // the Tier-L syncop wrapper methods: the
                            // verbatim schedule/sync diagnostic, the
                            // same text the intrinsic arms use.
                            self.diag.error(
                                e.span,
                                format!(
                                    "E0812: wave body reads schedule-dependent \
                                     state '{name}' — wave bodies must be pure \
                                     functions of the frozen capture (Lemma WD's \
                                     premise); this is the kill switch: the \
                                     determinism grade degrades without it [E0812]"
                                ),
                            );
                        } else {
                            self.diag.error(
                                e.span,
                                format!(
                                    "E0812: wave body calls method '{name}' — method \
                                     calls are outside the wave-purity fragment (the \
                                     receiver's mutators are untracked through the call; \
                                     chan receives and the Tier-L syncop wrappers hide \
                                     behind innocent names); inline the pure fragment \
                                     [E0812]"
                                ),
                            );
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        });
        // Recurse into nested statements.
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
            _ => Vec::new(),
        };
        // (Match arms handled explicitly — the pattern above binds
        // only the arm vectors' bodies.)
        let mut all_kids = kids;
        match s {
            Stmt::Match { arms, default, .. } => {
                for (_, b) in arms {
                    all_kids.extend(b.clone());
                }
                if let Some(d) = default {
                    all_kids.extend(d.clone());
                }
            }
            Stmt::Guard { else_body, .. } => all_kids.extend(else_body.clone()),
            Stmt::ForCount { init, step, body, .. } => {
                all_kids.push(*init.clone());
                all_kids.push(*step.clone());
                all_kids.extend(body.clone());
            }
            Stmt::NestedFn(nf) => all_kids.extend(nf.body.clone()),
            _ => {}
        }
        for k in &all_kids {
            self.wave_e0812_stmt(k, captured);
        }
    }

    pub(super) fn check_spawn_expr(&mut self, e: &Expr, locals: &HashSet<String>, in_lock: bool) {
        if in_lock {
            return;
        }
        match &e.kind {
            ExprKind::Ident(n) => {
                if !locals.contains(n) {
                    if let Some((t, _)) = self.lookup(n) {
                        if matches!(t, Type::Ref(_) | Type::Mut(_) | Type::Ptr) {
                            self.diag.error(
                                e.span,
                                format!("cannot access reference '{n}' in spawn without synchronization: data race hazard"),
                            );
                        } else if let Type::Blueprint(bp) = &t {
                            self.diag.error(
                                e.span,
                                format!("cannot access blueprint '{bp}' in spawn without locking"),
                            );
                        }
                    }
                }
            }
            ExprKind::Binary { lhs, rhs, .. } => {
                self.check_spawn_expr(lhs, locals, in_lock);
                self.check_spawn_expr(rhs, locals, in_lock);
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Cast { expr, .. }
            | ExprKind::Await(expr)
            | ExprKind::Try(expr)
            | ExprKind::ForceUnwrap(expr)
            | ExprKind::OptionalChain(expr) => {
                self.check_spawn_expr(expr, locals, in_lock);
            }
            ExprKind::Call { callee, args, .. } => {
                self.check_spawn_expr(callee, locals, in_lock);
                for a in args {
                    let ae = match a {
                        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                    };
                    self.check_spawn_expr(ae, locals, in_lock);
                }
            }
            ExprKind::Member { base, .. } | ExprKind::Index { base, .. } => {
                self.check_spawn_expr(base, locals, in_lock);
            }
            _ => {}
        }
    }
}
