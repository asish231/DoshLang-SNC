use super::*;

impl Checker<'_> {
    pub(super) fn check_stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Expr(e) => {
                self.check_expr(e);
            }
            Stmt::Decl {
                is_const,
                ty,
                names,
                value,
                mode: _,
                span,
            } => {
                if names.len() == 1 {
                    let name = &names[0];
                    let val_ty = value.as_ref().map(|v| self.check_expr(v));
                    let decl_ty = if let Some(t) = ty {
                        let t = resolve_type_ast(t, self.db);
                        // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort
                        // Delta): the SFC layout types' discipline at
                        // the declaration site — fixed-size int
                        // elements, power-of-two dims (the grid maps
                        // onto the code space exactly), hilbert
                        // map<int, int> (the verbatim E-SFC arms the
                        // golden suite pins).
                        check_sfc_type(&t, *span, &mut self.diag);
                        // SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort
                        // Delta): the tape type's discipline at the
                        // declaration site (slice 1: tape<int> — the
                        // same rule the module-scope arm runs).
                        check_tape_type(&t, *span, &mut self.diag);
                        validate_map_keys(&t, *span, &mut self.diag);
                        // The dims-are-in-the-type rule: a morton
                        // constructor's literal dims must agree with
                        // the declared type — the annotation must not
                        // lie about the bounds the runtime checks.
                        if let Type::Morton(_, ddims) = &t {
                            if let Some((ctor, cdims)) = sfc_ctor_dims_of(value.as_ref()) {
                                if &cdims != ddims {
                                    self.diag.error(
                                        *span,
                                        format!(
                                            "E-SFC: {ctor}'s dims [{}] do not match the \
                                             declared morton list type's {} — the dims \
                                             are in the type; the constructor must agree \
                                             [E-SFC]",
                                            cdims
                                                .iter()
                                                .map(|d| d.to_string())
                                                .collect::<Vec<_>>()
                                                .join(", "),
                                            morton_dims_label(ddims)
                                        ),
                                    );
                                }
                            }
                        }
                        if let Some(vt) = &val_ty {
                            let is_address = value.as_ref().map(|v| match &v.kind {
                                ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Ident(f) if f == "address" || f == "as_ptr"),
                                _ => false,
                            }).unwrap_or(false);
                            let mut_address = if let (Type::Mut(inner), Type::Ref(val_inner)) = (&t, vt) {
                                is_address && inner == val_inner
                            } else {
                                false
                            };
                            let array_lit_ok = match (&t, value.as_ref().map(|v| &v.kind)) {
                                (Type::Array(el, n), Some(ExprKind::List(els))) => {
                                    if els.len() as i64 != *n {
                                        self.diag.error(*span, format!(
                                            "array literal has {} elements but the declared type is {}",
                                            els.len(),
                                            t
                                        ));
                                    }
                                    for e2 in els {
                                        let et2 = self.check_expr(e2);
                                        if !el.assignable_from(&et2, &self.db.blueprints) && et2 != **el {
                                            if Self::int_lit_value(e2).is_none() || !el.is_fixed_int() {
                                                self.diag.error(e2.span, format!(
                                                    "cannot store {et2} in {}", t
                                                ));
                                            }
                                        }
                                    }
                                    true
                                }
                                _ => false,
                            };
                            let ok = array_lit_ok
                                || t.assignable_from(vt, &self.db.blueprints)
                                || mut_address
                                || *vt == Type::None
                                || (value.as_ref().map(|v| Self::int_lit_value(v).is_some()).unwrap_or(false)
                                    && matches!(t, Type::I8|Type::I16|Type::I32|Type::U8|Type::U16|Type::U32|Type::U64|Type::Float|Type::Enum(_)))
                                || (matches!(value.as_ref().map(|v| &v.kind), Some(ExprKind::Float(_))) && t == Type::Float);
                            if !ok {
                                self.diag.error(*span, format!("cannot assign {vt} to {t}"));
                            }
                        }
                        t
                    } else {
                        val_ty.clone().unwrap_or(Type::Int)
                    };
                    let decl_ty = if matches!(decl_ty, Type::Named(_)) {
                        val_ty.clone().unwrap_or(decl_ty)
                    } else {
                        decl_ty
                    };
                    // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the
                    // value's type, kept for the E0801 declaration-site
                    // check below (val_ty is consumed by the Named
                    // resolution above).
                    let val_ty_kept = val_ty.clone();
                    Self::check_int_literal_range(&decl_ty, value.as_ref(), *span, self.diag);
                    if let Type::List(elem) = &decl_ty {
                        if let Some(Expr { kind: ExprKind::List(els), span: list_span }) = value.as_ref() {
                            if els.is_empty() {
                                self.set_ty(*list_span, decl_ty.clone());
                            }
                            for el in els {
                                Self::check_int_literal_range(elem, Some(el), el.span, self.diag);
                            }
                        }
                    }
                    if let Type::Map(k_ty, v_ty) = &decl_ty {
                        if let Some(Expr { kind: ExprKind::Map(entries), span }) = value.as_ref() {
                            if entries.is_empty() {
                                self.set_ty(*span, decl_ty.clone());
                            }
                            for (k_el, v_el) in entries {
                                Self::check_int_literal_range(k_ty, Some(k_el), k_el.span, self.diag);
                                Self::check_int_literal_range(v_ty, Some(v_el), v_el.span, self.diag);
                            }
                        }
                    }
                    let decl_ty_clone = decl_ty.clone();
                    self.declare(name, decl_ty, *is_const, *span);
                    // A4 (PRODUCTION_READY_UPGRADE.md): declaring a new
                    // binding from an own<T> identifier MOVES the source
                    // (`own<ptr> h2 = h` leaves h unusable) — the Ident
                    // read path errors on any later use until it is
                    // re-assigned.
                    if let Some(ExprKind::Ident(src)) = value.as_ref().map(|v| &v.kind) {
                        if let Some((t, _)) = self.lookup(src) {
                            if matches!(t, Type::Own(_)) {
                                self.moved.insert(src.clone(), *span);
                            }
                        }
                    }
                    // A11: a decl of own<Blueprint> whose blueprint has
                    // a `fn drop()` synthesizes a scope-exit release —
                    // the IR needs the function's defer machinery
                    // armed even without a literal `defer` statement.
                    if let Type::Own(inner) = &decl_ty_clone {
                        if let Type::Blueprint(bp) = inner.as_ref() {
                            if self.db.funcs.contains_key(&format!("{bp}::drop")) {
                                if let Some(k) = self.current_fn_key.clone() {
                                    self.db.fns_with_owndrop.insert(k);
                                }
                            }
                        }
                    }
                    if self.scopes.len() == 1 {
                        self.db.globals.insert(name.clone(), decl_ty_clone.clone());
                        if *is_const {
                            self.db.global_consts.insert(name.clone());
                        }
                    }
                    // SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort
                    // Delta): the tape's DELTA-ORIGIN record — a
                    // local whose initializer is a tier-classified
                    // producer (a zset_*/lcell_* constructor, or an
                    // E1 delta-typed extern call) carries its tier
                    // for the tape_record arms' classification
                    // (W2C §38 E2's embeddability table's input).
                    // The declared ORIGIN only: a later assignment
                    // does not update the entry, and the
                    // classification applies to Ptr-typed bindings —
                    // the runtime's kind guard is the backstop.
                    if let Some(v) = value {
                        if let Some(tier) = self.tape_delta_tier_of_expr(v) {
                            self.tape_local_tiers.insert(name.clone(), tier);
                        }
                        if let Some(rhs_name) = Self::root_var_of_expr(v) {
                            if matches!(decl_ty_clone, Type::Blueprint(_) | Type::List(_) | Type::Map(_, _) | Type::Ref(_) | Type::Mut(_)) {
                                self.record_alias(name, &rhs_name);
                            }
                        }
                    }
                    // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the
                    // E0801 by-value-copy rejection, DECLARATION-
                    // INITIALIZATION form (kills G1 §1 A2 → S4).
                    // `Node d = s` copies the HasSelfLink value's bytes
                    // (sn_record_copy in the lowering) to d's address:
                    // every 2-byte delta in the copy would decode
                    // against d's address, not the link's target. The
                    // spec's rule-2 copy — the closure extends it from
                    // plain assignment to the declaration initializer.
                    // Fires iff has_self_link(type_of(rhs)) ∧ the RHS is
                    // an lvalue-load (a call/literal RHS materializes
                    // fresh — sret builds it in place — and stays
                    // legal; the fresh-construction discharge is
                    // link_push_fresh_ok.sn).
                    if let Some(v) = value {
                        if let Some(vt) = &val_ty_kept {
                            if self.db.has_self_link(vt) && Self::is_lvalue_load(v) {
                                let src = Self::expr_label(v);
                                let t = vt.to_string();
                                self.diag.error(
                                    v.span,
                                    format!(
                                        "E0801 (assign): cannot assign '{src}' to '{name}' by \
                                         value because '{t}' contains a self-relative \
                                         'link<{t}, u16>' (the copied delta would decode \
                                         against '{name}''s address, not the link's target); \
                                         assign a freshly constructed value (built in place \
                                         via sret), pass 'ref<{t}>', or use \
                                         'relocate_node(src, dst)'. [E0801]"
                                    ),
                                );
                            }
                        }
                    }
                    // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                    // handle-home provenance side table (kills G1 §1 A6c).
                    // The pool method calls produce handles, so the
                    // binding site records which pool minted the handle
                    // — `int h = gp.insert(v)`, the intrinsic twin
                    // `pool_insert(gp, v)`, and transitive copies
                    // `h2 = h1` (INCLUDING int-typed copies: handles are
                    // held in int vars on this surface, so the declared
                    // type does not identify them — the copy of a
                    // handle into pool P is a handle into pool P, and
                    // E0803.2 must fire on the copy exactly as on the
                    // original). E0803.1/.2 consult this table at the
                    // spawn/chan capture seam; untracked handles
                    // (parameters, fabricated ints, arithmetic results
                    // — handle_pool_of returns None for anything but
                    // the minting call or an already-tracked ident)
                    // carry no mode check — the runtime generation
                    // check remains the use-after-free guard.
                    if let Some(pool) = value.as_ref().and_then(|v| self.handle_pool_of(v)) {
                        self.handle_home.insert(name.clone(), pool);
                    }
                    // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                    // alias hole's closure — a `pool<T>` binding whose
                    // value is another pool binding (`pool<int> q = p`)
                    // would rebind the pool object under a LOCAL name:
                    // locals accept unguarded mutation (single-thread by
                    // construction is the LIE once the local aliases a
                    // global), and the mode cannot follow the alias.
                    // Pool objects are therefore not copyable values —
                    // only the Synchronized mode's safety follows the
                    // runtime object, and even that would desync the
                    // checker's mode table. Reject the copy outright.
                    if matches!(decl_ty_clone, Type::Pool(_)) {
                        if let Some(v) = value {
                            if let Some(src) = Self::root_var_of_expr(v) {
                                let src_is_pool = self
                                    .lookup(&src)
                                    .map(|(t, _)| matches!(t, Type::Pool(_)))
                                    .unwrap_or(false);
                                if src_is_pool {
                                    self.diag.error(
                                        *span,
                                        format!(
                                            "cannot alias pool '{src}' into '{name}': pool \
                                             objects are not copyable values — the declared \
                                             mode (frozen/thread_local/synchronized) cannot \
                                             follow an alias, and a local binding accepts \
                                             unguarded mutation (the freelist race E0803 \
                                             exists to prevent). Use '{src}' by name, or send \
                                             its handles. [E0803]"
                                        ),
                                    );
                                }
                            }
                        }
                    }
                    // SWARM RABBIT HOLE — Wave 8 (Impl-L): D0 gap #6 /
                    // W2A §1.4 — list/map literals are the GC-managed
                    // holders (sn_list_new/sn_map_new → gc_track): the
                    // literal half of the GC-heap classification, next
                    // to the lane_alloc stamping below.
                    if matches!(
                        value.as_ref().map(|v| &v.kind),
                        Some(ExprKind::List(_)) | Some(ExprKind::Map(_))
                    ) {
                        self.gc_managed.insert(name.clone());
                    }
                    // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-1
                    // insertion point 6): allocation-site lane recording.
                    // Wave 8 (Impl-I): the class follows the STRATA lane
                    // classes — `lane_alloc` names its lane; L0/L1 are
                    // ScratchPingPong, L2..L6 are PinnedAccumulator (the
                    // user-declared pin — the "declare it 'pinned'
                    // (allocate on L2..L6)" discharge of E0802, which the
                    // coloring pass prefers when it colors the SCC's
                    // accumulator), L7 is CallerSretOut (DPS). Growable
                    // locals without an explicit `lane_alloc` stay
                    // lane-free here — the coloring pass pre-colors them.
                    if let Some(Expr { kind: ExprKind::Call { callee, args, .. }, .. }) =
                        value.as_ref()
                    {
                        if let ExprKind::Ident(f) = &callee.kind {
                            if f == "lane_alloc" {
                                let lane = match args.first() {
                                    Some(Arg::Pos(e)) => match e.kind {
                                        ExprKind::Int(n) => n.clamp(0, 255) as u8,
                                        _ => 0,
                                    },
                                    _ => 0,
                                };
                                let class = match lane {
                                    2..=6 => LaneClass::PinnedAccumulator,
                                    7 => LaneClass::CallerSretOut,
                                    _ => LaneClass::ScratchPingPong,
                                };
                                self.lane_of.insert(
                                    name.to_string(),
                                    LaneAssignment { lane, class },
                                );
                            }
                        }
                    }
                    if let Some(Expr { kind: ExprKind::Ident(src), .. }) = value.as_ref() {
                        if let Some(la) = self.lane_of.get(src).cloned() {
                            self.lane_of.insert(name.to_string(), la);
                        }
                    }
                    // Borrow creation and move-out.
                    let exclusive = matches!(decl_ty_clone, Type::Mut(_));
                    if Self::is_borrow_type(&decl_ty_clone) {
                        if let Some(val) = value {
                            match &val.kind {
                                // ref<T> r = address(x)  /  mut<T> m = address(x)  /  xs.push_ref(v)
                                ExprKind::Call { callee, args, .. } => {
                                    let is_address = matches!(&callee.kind,
                                        ExprKind::Ident(f) if f == "address" || f == "as_ptr");
                                    if is_address {
                                        if let Some(Arg::Pos(a)) = args.first() {
                                            match &a.kind {
                                                ExprKind::Ident(owner) => {
                                                    self.register_borrow(
                                                        name, owner, exclusive, *span,
                                                    );
                                                }
                                                ExprKind::Index { base, .. } | ExprKind::Member { base, .. } => {
                                                    if let Some(root) = Self::root_var_of_expr(base) {
                                                        if exclusive {
                                                            if let Some((_, is_const)) = self.lookup(&root) {
                                                                if is_const {
                                                                    self.diag.error(*span, format!("cannot mutably borrow const '{root}'"));
                                                                    return;
                                                                }
                                                            }
                                                            if let Some(&boundary) = self.closure_boundaries.last() {
                                                                if let Some(depth) = self.declaring_scope_depth(&root) {
                                                                    if depth < boundary {
                                                                        self.diag.error(
                                                                            *span,
                                                                            format!("cannot mutably borrow captured outer variable '{root}': captured variables are immutable snapshots; use a reference cell or pass as parameter"),
                                                                        );
                                                                        return;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        self.borrow_owner.insert(name.to_string(), root.clone());
                                                        let ep = self.list_epochs.get(&root).copied().unwrap_or(0);
                                                        self.borrow_epoch.insert(name.to_string(), (root.clone(), ep));
                                                        // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-2):
                                                        // the borrow's provenance carries its target's
                                                        // region (RootOrigin.region_instance).
                                                        let rgn = self
                                                            .region_instance
                                                            .get(&root)
                                                            .copied()
                                                            .unwrap_or_else(|| self.current_rgn());
                                                        self.region_instance.insert(name.to_string(), rgn);
                                                        self.borrowed.insert(root, (name.to_string(), exclusive));
                                                    }
                                                }
                                                _ => {}
                                            }
                                        }
                                    } else if let ExprKind::Member { base, name: mname } = &callee.kind {
                                        if mname == "push_ref" {
                                            if let Some(root) = Self::root_var_of_expr(base) {
                                                self.borrow_owner.insert(name.to_string(), root.clone());
                                                let ep = self.list_epochs.get(&root).copied().unwrap_or(0);
                                                self.borrow_epoch.insert(name.to_string(), (root.clone(), ep));
                                                // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-2):
                                                // the borrow's provenance carries its target's
                                                // region (RootOrigin.region_instance).
                                                let rgn = self
                                                    .region_instance
                                                    .get(&root)
                                                    .copied()
                                                    .unwrap_or_else(|| self.current_rgn());
                                                self.region_instance.insert(name.to_string(), rgn);
                                                self.borrowed.insert(root, (name.to_string(), exclusive));
                                            }
                                        }
                                    }
                                }
                                // ref<T> r = other  -> reborrow, owner moves
                                ExprKind::Ident(src) => {
                                    let src_is_borrow = self
                                        .lookup(src)
                                        .map(|(t, _)| Self::is_borrow_type(&t))
                                        .unwrap_or(false);
                                    if src_is_borrow {
                                        if let Some(owner) =
                                            self.borrow_owner.get(src).cloned()
                                        {
                                            if self.borrowed.contains_key(&owner) {
                                                self.borrowed.remove(&owner);
                                                self.borrowed.insert(
                                                    owner.clone(),
                                                    (name.to_string(), exclusive),
                                                );
                                            }
                                            self.borrow_owner
                                                .insert(name.to_string(), owner);
                                        }
                                        if let Some(ep) = self.borrow_epoch.get(src).cloned() {
                                            self.borrow_epoch.insert(name.to_string(), ep);
                                        }
                                        // SWARM RABBIT HOLE — Wave 6 (Impl-E,
                                        // DIFF-2): a reborrow aliases the same
                                        // storage — carry the original borrow's
                                        // region forward in the provenance.
                                        if let Some(rgn) = self.region_instance.get(src).cloned() {
                                            self.region_instance.insert(name.to_string(), rgn);
                                        }
                                        self.moved.insert(src.clone(), *span);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                } else {
                    let mut vt = None;
                    if names.len() == 2 {
                        if let Some(v) = value {
                            if let Some(elem) = self.chan_recv_elem_ty(v) {
                                let tuple_t = Type::Tuple(vec![elem, Type::Bool]);
                                self.set_ty(v.span, tuple_t.clone());
                                vt = Some(tuple_t);
                            }
                        }
                    }
                    let vt = vt.or_else(|| value.as_ref().map(|v| self.check_expr(v)));
                    let expected_types: Option<Vec<Type>> = ty.as_ref().map(|ta| {
                        let resolved = resolve_type_ast(ta, self.db);
                        match resolved {
                            Type::Tuple(ts) if ts.len() == names.len() => ts,
                            other => vec![other; names.len()],
                        }
                    });
                    match vt {
                        Some(Type::Tuple(ts)) if ts.len() == names.len() => {
                            for (i, (n, val_t)) in names.iter().zip(ts.into_iter()).enumerate() {
                                let decl_t = if let Some(ref ets) = expected_types {
                                    let dt = ets[i].clone();
                                    let ok = dt.assignable_from(&val_t, &self.db.blueprints)
                                        || val_t == Type::None && matches!(dt, Type::Optional(_) | Type::Error)
                                        || dt == val_t;
                                    if !ok {
                                        self.diag.error(*span, format!("cannot assign {val_t} to {dt}"));
                                    }
                                    dt
                                } else {
                                    val_t
                                };
                                self.declare(n, decl_t, *is_const, *span);
                            }
                        }
                        Some(t) => self.diag.error(*span, format!("expected tuple, got {t}")),
                        None => self.diag.error(*span, "tuple declaration needs a value"),
                    }
                }
            }
            Stmt::Assign {
                target,
                op,
                value,
                span,
            } => {
                // A4 (PRODUCTION_READY_UPGRADE.md): assigning TO a name
                // revives it — a moved own<T> binding becomes usable
                // again the moment it is re-assigned. This runs before
                // the target's read-check so `a = fresh` is legal after
                // `b = a` moved it.
                if let ExprKind::Ident(tn) = &target.kind {
                    self.moved.remove(tn);
                    self.channel_moved.remove(tn);
                }
                if let ExprKind::Tuple(els) = &target.kind {
                    if els.len() == 2 {
                        if let Some(elem) = self.chan_recv_elem_ty(value) {
                            let tuple_t = Type::Tuple(vec![elem.clone(), Type::Bool]);
                            self.set_ty(value.span, tuple_t);
                            for (i, el) in els.iter().enumerate() {
                                if let ExprKind::Ident(n) = &el.kind {
                                    if self.lookup(n).is_none() {
                                        let ty = if i == 0 { elem.clone() } else { Type::Bool };
                                        self.declare(n, ty, false, el.span);
                                    }
                                }
                            }
                        }
                    }
                }
                let tt = self.check_expr(target);
                let vt = self.check_expr(value);
                if !matches!(&target.kind, ExprKind::Ident(_) | ExprKind::Member { .. } | ExprKind::Index { .. } | ExprKind::Tuple(_)) {
                    self.diag.error(*span, "invalid assignment target: expected variable, field, index, or tuple");
                    return;
                }
                // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                // handle-home table's assignment half — `h2 = h1` and
                // `h2 = gp.insert(v)` keep the provenance (a copy of a
                // handle into pool P is a handle into pool P; E0803.2
                // fires on the copy exactly as on the original). The
                // key is handle_pool_of (provenance), not the declared
                // type: handles are held in int vars on this surface.
                // A re-assignment of a non-handle value CLEARS a stale
                // entry (x = 1 after x = h: x is no longer that
                // handle — keeping the entry would misattribute a
                // later capture).
                if let ExprKind::Ident(n) = &target.kind {
                    match self.handle_pool_of(value) {
                        Some(pool) => {
                            self.handle_home.insert(n.clone(), pool);
                        }
                        None => {
                            self.handle_home.remove(n);
                        }
                    }
                    if let ExprKind::Ident(src) = &value.kind {
                        if let Some(la) = self.lane_of.get(src).cloned() {
                            self.lane_of.insert(n.clone(), la);
                        }
                    } else if let ExprKind::Call { callee, args, .. } = &value.kind {
                        if let ExprKind::Ident(f) = &callee.kind {
                            if f == "lane_alloc" {
                                let lane = match args.first() {
                                    Some(Arg::Pos(e)) => match e.kind {
                                        ExprKind::Int(k) => k.clamp(0, 255) as u8,
                                        _ => 0,
                                    },
                                    _ => 0,
                                };
                                let class = match lane {
                                    2..=6 => LaneClass::PinnedAccumulator,
                                    7 => LaneClass::CallerSretOut,
                                    _ => LaneClass::ScratchPingPong,
                                };
                                self.lane_of.insert(n.clone(), LaneAssignment { lane, class });
                            }
                        }
                    }
                }
                if let ExprKind::Ident(n) = &target.kind {
                    if self.lookup(n).is_none() {
                        if self.db.funcs.contains_key(n) {
                            self.diag.error(*span, format!("cannot assign to function '{n}'"));
                            return;
                        } else if self.db.blueprints.contains_key(n) {
                            self.diag.error(*span, format!("cannot assign to blueprint '{n}'"));
                            return;
                        } else if self.db.contracts.contains_key(n) {
                            self.diag.error(*span, format!("cannot assign to contract '{n}'"));
                            return;
                        } else {
                            self.diag.error(*span, format!("cannot assign to unknown variable '{n}'"));
                            return;
                        }
                    }
                    if self.lookup(n).map(|(_, c)| c).unwrap_or(false) {
                        self.diag.error(*span, format!("cannot assign to const '{n}'"));
                    }
                    if let Some(&boundary) = self.closure_boundaries.last() {
                        if let Some(depth) = self.declaring_scope_depth(n) {
                            if depth < boundary {
                                self.diag.error(
                                    *span,
                                    format!("cannot assign to captured outer variable '{n}': captured variables are immutable snapshots; use a reference cell or pass as parameter"),
                                );
                                return;
                            }
                        }
                    }
                    self.clear_alias(n);
                    if let Some(rhs_name) = Self::root_var_of_expr(value) {
                        if matches!(tt, Type::Blueprint(_) | Type::List(_) | Type::Map(_, _) | Type::Ref(_) | Type::Mut(_)) {
                            self.record_alias(n, &rhs_name);
                        }
                    }
                    // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O):
                    // the Assign twin of the Decl alias gate —
                    // re-aliasing a pool object through any pool-typed
                    // target rebinds the runtime object under a new
                    // name whose mode bookkeeping cannot follow.
                    if matches!(tt, Type::Pool(_)) {
                        if let Some(src) = Self::root_var_of_expr(value) {
                            let src_is_pool = self
                                .lookup(&src)
                                .map(|(t, _)| matches!(t, Type::Pool(_)))
                                .unwrap_or(false);
                            if src_is_pool && src != *n {
                                self.diag.error(
                                    *span,
                                    format!(
                                        "cannot alias pool '{src}' into '{n}': pool objects \
                                         are not copyable values — the declared mode cannot \
                                         follow an alias, and the receiving binding accepts \
                                         unguarded mutation. Use '{src}' by name. [E0803]"
                                    ),
                                );
                            }
                        }
                    }
                }
                // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the
                // E0801 by-value-copy rejection, ASSIGNMENT form (the
                // spec's rule 2, kills G1 §1 A2 → S4). `d = s` where s
                // is an lvalue-load of a HasSelfLink type copies the
                // stored bytes to d's address — the copied deltas
                // would decode against d's address, not the link's
                // target. Fires iff has_self_link(type_of(rhs)) ∧
                // rhs_is_lvalue_load(rhs); a freshly materializing RHS
                // (call/literal — sret) stays legal.
                if *op == AssignOp::Eq
                    && self.db.has_self_link(&vt)
                    && Self::is_lvalue_load(value)
                {
                    let src = Self::expr_label(value);
                    let dst = Self::expr_label(target);
                    let t = vt.to_string();
                    self.diag.error(
                        value.span,
                        format!(
                            "E0801 (assign): cannot assign '{src}' to '{dst}' by value \
                             because '{t}' contains a self-relative 'link<{t}, u16>' (the \
                             copied delta would decode against '{dst}''s address, not the \
                             link's target); assign a freshly constructed value (built in \
                             place via sret), pass 'ref<{t}>', or use \
                             'relocate_node(src, dst)'. [E0801]"
                        ),
                    );
                }
                if *op == AssignOp::Eq {
                    if !tt.assignable_from(&vt, &self.db.blueprints) {
                        // allow Int literal -> fixed int / float, checked for range below
                        let int_lit_ok = Self::int_lit_value(value).is_some()
                            && matches!(tt, Type::I8|Type::I16|Type::I32|Type::U8|Type::U16|Type::U32|Type::U64|Type::Float);
                        let float_lit_ok = matches!(&value.kind, ExprKind::Float(_)) && tt == Type::Float;
                        let enum_ok = matches!(&tt, Type::Enum(_)) && matches!(&vt, Type::Enum(_)|Type::Int);
                        if !(int_lit_ok || float_lit_ok || enum_ok) {
                            self.diag.error(*span, format!("cannot assign {vt} to {tt}"));
                        }
                    }
                    Self::check_int_literal_range(&tt, Some(value), *span, self.diag);
                    if let Type::List(elem) = &tt {
                        if let ExprKind::List(els) = &value.kind {
                            if els.is_empty() {
                                self.set_ty(value.span, tt.clone());
                            }
                            for el in els {
                                Self::check_int_literal_range(elem, Some(el), el.span, self.diag);
                            }
                        }
                    }
                    if let Type::Map(k_ty, v_ty) = &tt {
                        if let ExprKind::Map(entries) = &value.kind {
                            if entries.is_empty() {
                                self.set_ty(value.span, tt.clone());
                            }
                            for (k_el, v_el) in entries {
                                Self::check_int_literal_range(k_ty, Some(k_el), k_el.span, self.diag);
                                Self::check_int_literal_range(v_ty, Some(v_el), v_el.span, self.diag);
                            }
                        }
                    }
                    // SWARM RABBIT HOLE — Wave 8 (Impl-J): W2A §1.5
                    // T-STORE — the escape rule, after the type check
                    // and before the borrow check. A ref-valued value
                    // stored into a binding (`x = r`), a container
                    // element (`xs[i] = r`), or a record field
                    // (`rec.f = r`) must have its target region ⊑ₗ the
                    // destination's region (§4.1 P-I's RI invariant).
                    // Wave 8 (Impl-L): the GC-scoping companion check
                    // runs alongside — the memory-CATEGORY rule
                    // (E-GC-IN-LANE), which the single-region ⊑ₗ poset
                    // cannot express (D0 gap #6).
                    if let Some(dst_root) = match &target.kind {
                        ExprKind::Ident(n) => Some(n.clone()),
                        ExprKind::Member { base, .. } | ExprKind::Index { base, .. } => {
                            Self::root_var_of_expr(base)
                        }
                        _ => None,
                    } {
                        self.escape_check_store(value, &dst_root, *span);
                        self.gc_scoping_check_store(value, &dst_root, *span);
                    }
                    if let Some(root) = Self::root_var_of_expr(target) {
                        let borrower = self.borrowed.get(&root).map(|(b, _)| b.clone()).or_else(|| {
                            self.borrow_owner.iter().find(|(_, o)| *o == &root).map(|(b, _)| b.clone())
                        });
                        if let Some(borrower) = borrower {
                            self.diag.error(*span, format!("cannot mutate '{root}' while borrowed by '{borrower}'"));
                        }
                    }
                    if let Some(local_name) = self.local_address_source(value) {
                        if let Some(local_depth) = self.scope_depth_of(&local_name) {
                            let mut outlives = false;
                            match &target.kind {
                                ExprKind::Member { base, .. } => {
                                    let bt = self.check_expr(base);
                                    if matches!(bt, Type::Blueprint(_)) {
                                        outlives = true;
                                    } else if let Some(base_root) = Self::root_var_of_expr(base) {
                                        let base_depth = self.scope_depth_of(&base_root);
                                        if base_depth.map(|d| d < local_depth).unwrap_or(true) {
                                            outlives = true;
                                        }
                                    }
                                }
                                ExprKind::Ident(target_name) => {
                                    let target_depth = self.scope_depth_of(target_name);
                                    if target_depth.map(|d| d < local_depth).unwrap_or(true) {
                                        outlives = true;
                                    }
                                }
                                ExprKind::Index { base, .. } => {
                                    if let Some(base_root) = Self::root_var_of_expr(base) {
                                        let base_depth = self.scope_depth_of(&base_root);
                                        if base_depth.map(|d| d < local_depth).unwrap_or(true) {
                                            outlives = true;
                                        }
                                    }
                                }
                                _ => {}
                            }
                            if outlives {
                                self.diag.error(
                                    *span,
                                    format!("cannot assign address of local '{local_name}': target outlives declaring scope"),
                                );
                            }
                        }
                    }
                    if let ExprKind::Ident(n) = &target.kind {
                        self.freed.remove(n);
                        self.moved.remove(n);
                        self.channel_moved.remove(n);
                        if let Some((t, _)) = self.lookup(n) {
                            if matches!(t, Type::List(_)) {
                                let ep = self.list_epochs.entry(n.clone()).or_insert(0);
                                *ep += 1;
                            }
                        }
                    } else if let ExprKind::Tuple(els) = &target.kind {
                        for el in els {
                            if let ExprKind::Ident(n) = &el.kind {
                                self.freed.remove(n);
                                self.moved.remove(n);
                                self.channel_moved.remove(n);
                            }
                        }
                    }
                    if let ExprKind::Ident(n) = &value.kind {
                        if let Some((t, _)) = self.lookup(n) {
                            if Self::is_borrow_type(&t) {
                                self.moved.insert(n.clone(), *span);
                            }
                            // A4 (PRODUCTION_READY_UPGRADE.md): an
                            // own<T> binding MOVES on assignment — the
                            // source is unusable until re-assigned
                            // (the Ident read path already errors).
                            if matches!(t, Type::Own(_)) {
                                self.moved.insert(n.clone(), *span);
                            }
                        }
                    }
                } else {
                    let mut ok = tt == vt
                        || matches!((&tt, &vt), (Type::Int, Type::Byte) | (Type::Byte, Type::Int))
                        || vt.int_fits_in(&tt)
                        || (tt == Type::Float && (vt.int_min_max().is_some() || vt == Type::Int));
                    if !ok && tt.is_fixed_int() && vt.is_fixed_int() && matches!(op, AssignOp::ShlEq | AssignOp::ShrEq) {
                        ok = true;
                    }
                    if !ok && tt.is_fixed_int() && Self::int_lit_value(value).is_some() {
                        ok = true;
                        // Skip range check for bitwise compound ops — masks work at bit level
                        if !matches!(op, AssignOp::AmpEq | AssignOp::PipeEq | AssignOp::CaretEq | AssignOp::ShlEq | AssignOp::ShrEq) {
                            Self::check_int_literal_range(&tt, Some(value), *span, self.diag);
                        }
                    }
                    if !ok && tt == Type::Float && Self::int_lit_value(value).is_some() {
                        ok = true;
                    }
                    if !ok {
                        self.diag.error(*span, "compound assignment type mismatch");
                    }
                }
            }
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                let ct = self.check_expr(cond);
                if ct != Type::Bool {
                    self.diag.error(cond.span, "if condition must be bool");
                }
                let narrow = none_narrow(cond);
                self.push();
                if let Some((n, true)) = &narrow {
                    self.rebind_unwrap(n);
                }
                for s in then_body {
                    self.check_stmt(s);
                }
                self.pop();
                for (c, b) in else_ifs {
                    if self.check_expr(c) != Type::Bool {
                        self.diag.error(c.span, "else-if condition must be bool");
                    }
                    let n2 = none_narrow(c);
                    self.push();
                    if let Some((n, true)) = &n2 {
                        self.rebind_unwrap(n);
                    }
                    for s in b {
                        self.check_stmt(s);
                    }
                    self.pop();
                }
                if let Some(b) = else_body {
                    self.push();
                    if let Some((n, false)) = &narrow {
                        self.rebind_unwrap(n);
                    }
                    for s in b {
                        self.check_stmt(s);
                    }
                    self.pop();
                }
            }
            Stmt::While { cond, body, .. } => {
                if self.check_expr(cond) != Type::Bool {
                    self.diag.error(cond.span, "while condition must be bool");
                }
                self.in_loop += 1;
                self.push();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
                self.in_loop -= 1;
            }
            Stmt::ForCount {
                init,
                cond,
                step,
                body,
                span: for_span,
            } => {
                self.push();
                self.check_stmt(init);
                if self.check_expr(cond) != Type::Bool {
                    self.diag.error(cond.span, "for condition must be bool");
                }
                self.check_stmt(step);
                self.in_loop += 1;
                // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta):
                // the T5b shape detector (A2 §3/T5(b): wrong-order
                // iteration over SFC storage = Θ(N) misses, a factor
                // B/w over the stride-1 curve scan — "the language
                // must bind iteration order to storage order"). The
                // PROVABLE shape: this counted for's variable is the
                // INNER axis of a lexicographic pair — an enclosing
                // counted for's variable is the OUTER — and the body
                // indexes a morton list directly as
                // morton_get/set(m, outer, inner). A WARNING, never
                // an error: the program is legal, the layout is
                // wasted. Curve-ordered iteration (morton_scan_get
                // over the code) is shapeless here and stays silent.
                if let Some(mv) = sfc_loop_var_of(init) {
                    if !self.lex_loop_vars.is_empty() {
                        let outers = self.lex_loop_vars.clone();
                        let mut hit: Option<(String, String)> = None;
                        for s in body {
                            wave_visit_stmt(s, &mut |e| {
                                if hit.is_some() {
                                    return;
                                }
                                if let ExprKind::Call { callee, args, .. } = &e.kind {
                                    if let ExprKind::Ident(f) = &callee.kind {
                                        if f == "morton_get" || f == "morton_set" {
                                            let a1 = sfc_pos_ident(args, 1);
                                            let a2 = sfc_pos_ident(args, 2);
                                            if let (Some(o), Some(w)) = (a1, a2) {
                                                if w == mv && outers.contains(&o) {
                                                    let coll = args
                                                        .first()
                                                        .and_then(|a| match a {
                                                            Arg::Pos(x) => {
                                                                Some(Self::expr_label(x))
                                                            }
                                                            _ => None,
                                                        })
                                                        .unwrap_or_else(|| "m".into());
                                                    hit = Some((o, coll));
                                                }
                                            }
                                        }
                                    }
                                }
                            });
                        }
                        if let Some((ov, coll)) = hit {
                            self.diag.warn(
                                *for_span,
                                format!(
                                    "W-SFC-T5B: lexicographic iteration ('{ov}' then \
                                     '{mv}') over morton list '{coll}' wastes the \
                                     space-filling layout — iterate the curve order \
                                     (morton_scan_get over the code) or use soa for \
                                     axis-committed access [W-SFC-T5B]"
                                ),
                            );
                        }
                    }
                    self.lex_loop_vars.push(mv);
                }
                for s in body {
                    self.check_stmt(s);
                }
                if sfc_loop_var_of(init).is_some() {
                    self.lex_loop_vars.pop();
                }
                self.in_loop -= 1;
                self.pop();
            }
            Stmt::ForIn { name, iter, body, span } => {
                let it = self.check_expr(iter);
                let elem = match &it {
                    Type::List(e) => *e.clone(),
                    Type::Optional(inner) => match inner.as_ref() {
                        Type::List(e) => *e.clone(),
                        _ => {
                            self.diag.error(iter.span, "for-in expects a list");
                            Type::Int
                        }
                    },
                    Type::Map(_, v) => *v.clone(),
                    Type::Str => Type::Str,
                    _ => {
                        self.diag.error(iter.span, format!("cannot iterate {it}"));
                        Type::Int
                    }
                };
                self.push();
                self.declare(name, elem, false, *span);
                self.in_loop += 1;
                for s in body {
                    self.check_stmt(s);
                }
                self.in_loop -= 1;
                self.pop();
            }
            Stmt::Match {
                expr,
                arms,
                default,
                span,
            } => {
                let et = self.check_expr(expr);
                let mut has_none = false;
                let mut has_other = false;
                for (pat, body) in arms {
                    if let Type::Enum(en) = &et {
                        if self.db.is_algebraic_enum(en) {
                            has_other = true;
                            self.push();
                            match &pat.kind {
                                ExprKind::Call { callee, args, .. } => {
                                    if let ExprKind::Member { base, name } = &callee.kind {
                                        if let ExprKind::Ident(ref pen) = &base.kind {
                                            if pen == en {
                                                if let Some(v_info) = self.db.enum_variants.get(en).and_then(|vs| vs.iter().find(|v| &v.name == name)).cloned() {
                                                    if v_info.fields.len() != args.len() {
                                                        self.diag.error(
                                                            pat.span,
                                                            format!(
                                                                "pattern '{en}.{name}' expects {} arguments, got {}",
                                                                v_info.fields.len(),
                                                                args.len()
                                                            ),
                                                        );
                                                    } else {
                                                        for (i, a) in args.iter().enumerate() {
                                                            let arg_e = match a {
                                                                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                                                            };
                                                            if let ExprKind::Ident(var_name) = &arg_e.kind {
                                                                // SWARM RABBIT HOLE — Wave 11
                                                                // / DIFF-5 (Impl-P): the E0801
                                                                // by-value-copy rejection,
                                                                // MATCH-BINDING form (the spec's
                                                                // verbatim diagnostic, kills G1
                                                                // §1 A2 → S4). The spec-as-written
                                                                // rule 2 was silent on match arms:
                                                                // binding a HasSelfLink payload to
                                                                // a by-value pattern variable
                                                                // copies the payload bytes into
                                                                // the binding's address — the
                                                                // copied delta would decode against
                                                                // the binding's address, not the
                                                                // link's target. Fires iff
                                                                // has_self_link(payload) ∧ the
                                                                // pattern arg is a positional
                                                                // (by-value) binding; an `inout`
                                                                // (ref) pattern binding and `_`
                                                                // (no binding) stay legal.
                                                                if var_name != "_"
                                                                    && matches!(a, Arg::Pos(_))
                                                                    && self.db.has_self_link(
                                                                        &v_info.fields[i].1,
                                                                    )
                                                                {
                                                                    self.diag.error(
                                                                        arg_e.span,
                                                                        format!(
                                                                            "E0801 (match): cannot \
                                                                             bind '{var_name}' by \
                                                                             value from the match \
                                                                             arm on '{en}': '{en}' \
                                                                             contains a self-relative \
                                                                             'link<{en}, u16>'; bind \
                                                                             'ref<{en}>' in the pattern, \
                                                                             or 'relocate_node' into a \
                                                                             fresh destination. [E0801]"
                                                                        ),
                                                                    );
                                                                }
                                                                if var_name != "_" {
                                                                    self.scopes.last_mut().unwrap().insert(
                                                                        var_name.clone(),
                                                                        (v_info.fields[i].1.clone(), false),
                                                                    );
                                                                }
                                                            }
                                                        }
                                                    }
                                                } else {
                                                    self.diag.error(pat.span, format!("unknown variant '{name}' for enum '{en}'"));
                                                }
                                            } else {
                                                self.diag.error(pat.span, format!("expected variant of '{en}', got '{pen}'"));
                                            }
                                        }
                                    }
                                }
                                ExprKind::Member { base, name } => {
                                    if let ExprKind::Ident(ref pen) = &base.kind {
                                        if pen == en {
                                            if let Some(v_info) = self.db.enum_variants.get(en).and_then(|vs| vs.iter().find(|v| &v.name == name)) {
                                                if !v_info.fields.is_empty() {
                                                    self.diag.error(
                                                        pat.span,
                                                        format!("variant '{en}.{name}' has fields, pattern must bind them"),
                                                    );
                                                }
                                            } else {
                                                self.diag.error(pat.span, format!("unknown variant '{name}' for enum '{en}'"));
                                            }
                                        } else {
                                            self.diag.error(pat.span, format!("expected variant of '{en}', got '{pen}'"));
                                        }
                                    }
                                }
                                _ => {
                                    self.diag.error(pat.span, format!("invalid pattern for enum '{en}'"));
                                }
                            }
                            for s in body {
                                self.check_stmt(s);
                            }
                            self.pop();
                            continue;
                        }
                    }
                    let pt = self.check_expr(pat);
                    if matches!(pat.kind, ExprKind::None) {
                        has_none = true;
                    } else {
                        has_other = true;
                    }
                    let int_compat = et.is_fixed_int() && pt.is_fixed_int();
                    if !int_compat && pt != et && !et.assignable_from(&pt, &self.db.blueprints) && !matches!(et, Type::Optional(_)) {
                        self.diag.error(pat.span, "match arm type mismatch");
                    }
                    if int_compat {
                        Self::check_int_literal_range(&et, Some(pat), pat.span, self.diag);
                    }
                    self.push();
                    for s in body {
                        self.check_stmt(s);
                    }
                    self.pop();
                }
                if let Some(b) = default {
                    self.push();
                    for s in b {
                        self.check_stmt(s);
                    }
                    self.pop();
                }
                if matches!(et, Type::Optional(_) | Type::Error)
                    && default.is_none()
                    && !(has_none && has_other)
                {
                    self.diag.error(
                        *span,
                        "match on T? / error is not exhaustive; cover none and a value, or add default",
                    );
                }
            }
            Stmt::Return { value, span, .. } => {
                let vt = value.as_ref().map(|v| self.check_expr(v)).unwrap_or(Type::Void);
                if let (Type::List(_), Some(val)) = (&self.current_fn_ret, value.as_ref()) {
                    if let ExprKind::List(els) = &val.kind {
                        if els.is_empty() {
                            self.set_ty(val.span, self.current_fn_ret.clone());
                        }
                    }
                }
                if let (Type::Map(_, _), Some(val)) = (&self.current_fn_ret, value.as_ref()) {
                    if let ExprKind::Map(entries) = &val.kind {
                        if entries.is_empty() {
                            self.set_ty(val.span, self.current_fn_ret.clone());
                        }
                    }
                }
                if !self.current_fn_ret.assignable_from(&vt, &self.db.blueprints) && self.current_fn_ret != vt {
                    self.diag.error(
                        *span,
                        format!("return type {vt} does not match {}", self.current_fn_ret),
                    );
                }
                // A borrow of a local cannot outlive the function.
                if Self::is_borrow_type(&self.current_fn_ret) || Self::is_borrow_type(&vt) {
                    if let Some(val) = value {
                        match &val.kind {
                            ExprKind::Ident(n) => {
                                if let Some(owner) = self.borrow_owner.get(n).cloned() {
                                    if self.scopes.iter().any(|s| s.contains_key(&owner)) {
                                        self.diag.error(
                                            *span,
                                            format!(
                                                "cannot return '{n}': it borrows '{owner}', \
                                                 which is local to this function"
                                            ),
                                        );
                                    }
                                }
                            }
                            ExprKind::Call { callee, args, .. } => {
                                let is_address = matches!(&callee.kind,
                                    ExprKind::Ident(f) if f == "address" || f == "as_ptr");
                                if is_address {
                                    if let Some(Arg::Pos(a)) = args.first() {
                                        if let Some(owner) = Self::root_var_of_expr(a) {
                                            if self.scopes.iter().any(|s| s.contains_key(&owner)) {
                                                self.diag.error(
                                                    *span,
                                                    format!(
                                                        "cannot assign address of local '{owner}': target outlives declaring scope"
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(val) = value {
                    let lane_target = match &val.kind {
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
                    if let Some((name, rgn)) = lane_target {
                        if rgn > 0 {
                            let desc = if name == "lane_alloc" {
                                "lane pointer".to_string()
                            } else {
                                format!("'{name}'")
                            };
                            self.diag.error(
                                *span,
                                format!(
                                    "cannot return {desc}: it points to lane memory allocated in region {rgn}, \
                                     which rewinds on return [E-ESCAPE]"
                                ),
                            );
                        }
                    }
                }
            }
            Stmt::Stop(span) | Stmt::Skip(span) => {
                if self.in_loop == 0 {
                    self.diag.error(*span, "stop/skip outside loop");
                }
            }
            Stmt::SpawnBlock { body, .. } => {
                self.check_spawn_block(body);
                // Wave 13 (Impl-R): the spawn-depth counter — a wave
                // inside a spawned task would fold J(W) into module-
                // scope seam cells from a non-joining thread (the
                // torn-read class S2 exists to kill). See the Wave arm.
                self.spawn_depth += 1;
                for s in body {
                    self.check_stmt(s);
                }
                self.spawn_depth -= 1;
            }
            Stmt::GoroutineBlock { body, .. } => {
                self.spawn_depth += 1;
                for s in body {
                    self.check_stmt(s);
                }
                self.spawn_depth -= 1;
            }
            Stmt::SpawnExpr { expr, .. } => {
                if let ExprKind::Call { callee, args, .. } = &expr.kind {
                    // The method-call form captures its RECEIVER too:
                    // `spawn c.bump()` hands `c` to the spawned task
                    // exactly like `spawn f(c)` does. Before this arm
                    // only the arguments were checked, so an unlocked
                    // blueprint raced freely through the call form
                    // while the block form was refused — the same
                    // capture rule, one spelling apart.
                    if let ExprKind::Member { base, .. } = &callee.kind {
                        self.check_spawn_call_capture(base);
                    }
                    for a in args {
                        let arg_expr = match a {
                            Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                        };
                        self.check_spawn_call_capture(arg_expr);
                    }
                } else {
                    self.check_expr(expr);
                }
            }
            Stmt::LockBlock { name, body, span } => {
                match self.lookup(name) {
                    Some((Type::Lock, _)) => {}
                    Some((t, _)) => self.diag.error(*span, format!("'{name}' is {t}, not lock")),
                    None => self.diag.error(*span, format!("unknown lock '{name}'")),
                }
                for s in body {
                    self.check_stmt(s);
                }
            }
            Stmt::New {
                ty,
                type_args,
                name,
                args,
                span,
                ..
            } => {
                if self.freestanding {
                    self.diag.error(
                        *span,
                        "E-NO-GC-IN-FREESTANDING: dynamic GC heap allocation 'new T()' is forbidden in --freestanding mode. Use stack allocation, 'region { }' elastic arenas, pinned lanes, or 'std.pool'."
                    );
                    return;
                }
                let resolved = if !type_args.is_empty() {
                    if let Some(template) = self.db.blueprint_templates.get(ty).cloned() {
                        instantiate_blueprint(self.db, &template, type_args, self.diag);
                        mono_name(ty, type_args)
                    } else {
                        self.diag.error(*span, format!("unknown generic blueprint '{ty}'"));
                        ty.clone()
                    }
                } else {
                    ty.clone()
                };
                let Some(bp) = self.db.blueprints.get(&resolved).cloned() else {
                    self.diag.error(*span, format!("unknown blueprint '{ty}'"));
                    return;
                };
                if bp.is_generic {
                    self.diag.error(*span, format!("blueprint '{ty}' needs type arguments"));
                    return;
                }
                let unimplemented = self.unimplemented_abstracts(&resolved);
                if !unimplemented.is_empty() {
                    self.diag.error(
                        *span,
                        format!(
                            "cannot instantiate abstract blueprint '{ty}': not implemented {}",
                            unimplemented
                                .iter()
                                .map(|m| format!("'{m}'"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                }
                self.check_ctor_args(&bp, &resolved, args, *span);
                self.declare(name, Type::Blueprint(resolved.clone()), false, *span);
                // SWARM RABBIT HOLE — Wave 8 (Impl-L): D0 gap #6 / W2A
                // §1.4 — `new` is the GC-heap constructor path
                // (sn_obj_new → gc_track, runtime.c): the binding is
                // GC-managed, the category the lane store rule guards.
                self.gc_managed.insert(name.clone());
            }
            Stmt::Defer { body, .. } => {
                self.push();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
            }
            Stmt::ErrDefer { body, span } => {
                let has_error_ret = matches!(&self.current_fn_ret, Type::Error)
                    || matches!(&self.current_fn_ret, Type::Tuple(ts) if ts.iter().any(|t| *t == Type::Error));
                if !has_error_ret {
                    self.diag.error(
                        *span,
                        "errdefer is only valid inside a function whose return type includes 'error'",
                    );
                }
                self.push();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
            }
            // Wave 13 (Impl-R): the nursery is the spawn family's
            // structured form — same wave prohibition as spawn/go
            // (a wave's J(W) fold must never run on a non-joining
            // thread; see the Wave arm).
            Stmt::NurseryBlock { body, .. } => {
                self.spawn_depth += 1;
                self.push();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
                self.spawn_depth -= 1;
            }
            // SWARM RABBIT HOLE — Wave 6 (Impl-E, D0 gap #4 first slice):
            // `region {}` is a node of the region poset (W2A §1.1) —
            // enter/exit the RgnId stack in lockstep with the existing
            // scope machinery. The lexical nesting IS the ⊑ₙ order; the
            // exit pop is SR1's innermost-first (the existing LIFO,
            // verified). No semantics change: the ids are bookkeeping
            // until the escape-checker slice consumes them.
            Stmt::Region { body, .. } => {
                self.rgn_enter();
                self.push();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
                self.rgn_exit();
            }
            Stmt::Frozen { names, body, span } => {
                // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                // mode-conflict rule — `frozen (P) {...}` refuses to
                // list a Synchronized pool (the vault's lock IS its
                // discipline; lane-freezing language around it would be
                // a lie about what is protected).
                for n in names {
                    if self.db.global_pools.get(n) == Some(&GlobalPoolMode::Synchronized) {
                        self.diag.error(
                            *span,
                            format!(
                                "E0803.3: cannot freeze synchronized pool '{n}': a \
                                 'synchronized' pool is already protected by its own lock — \
                                 'frozen ({n})' would claim a protection it does not provide. [E0803]"
                            ),
                        );
                    }
                }
                self.frozen_names_stack.push(names.clone());
                self.push();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
                self.frozen_names_stack.pop();
            }            // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
            // `unfrozen (P) { ... }` window — the structured
            // single-thread mutation window on a Frozen global pool
            // (kills G1 §1 A6c). Enter = unfreeze (P's frozen_depth++
            // at runtime, thread-exclusively), exit = re-freeze; inside
            // the window insert/set/remove are legal on the declaring
            // thread and capture of P's handles by spawn/chan is
            // E0803.2 (the receiver could race the freelist with the
            // mutator). Mode conflicts: a window on a ThreadConfined
            // or Synchronized pool refuses to open (those modes have
            // their own mutation discipline), and a window refuses to
            // nest inside a `frozen (P)` block.
            Stmt::Unfrozen { pool, body, span } => {
                let mode = self.pool_mode_of(pool);
                match mode {
                    PoolModeCheck::Local => {
                        // A local pool is single-thread by construction
                        // (capture is rejected below); the window is a
                        // harmless no-op that keeps the surface total.
                    }
                    PoolModeCheck::Global(GlobalPoolMode::Frozen) => {}
                    PoolModeCheck::Global(GlobalPoolMode::ThreadConfined) => {
                        self.diag.error(
                            *span,
                            format!(
                                "E0803.3: cannot open 'unfrozen ({pool})': '{pool}' is \
                                 'thread_local' — mutations are already legal on its declaring \
                                 thread, and the window would only widen them. [E0803]"
                            ),
                        );
                    }
                    PoolModeCheck::Global(GlobalPoolMode::Synchronized) => {
                        self.diag.error(
                            *span,
                            format!(
                                "E0803.3: cannot open 'unfrozen ({pool})': '{pool}' is \
                                 'synchronized' — every mutation is already legal under the \
                                 pool's lock, and the window would bypass it. [E0803]"
                            ),
                        );
                    }
                    PoolModeCheck::NotAPool => {
                        self.diag.error(
                            *span,
                            format!("unknown pool '{pool}' in 'unfrozen' window"),
                        );
                    }
                }
                if self
                    .frozen_names_stack
                    .iter()
                    .any(|names| names.contains(pool))
                {
                    self.diag.error(
                        *span,
                        format!(
                            "E0803.3: cannot open 'unfrozen ({pool})' inside a \
                             'frozen ({pool})' block: the pool cannot be simultaneously \
                             mutable and frozen in the same scope. [E0803]"
                        ),
                    );
                }
                self.unfrozen_stack.push(pool.clone());
                self.push();
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
                self.unfrozen_stack.pop();
            }
            // SWARM RABBIT HOLE — Wave 13 (Impl-R, Cohort Delta): the
            // WAVE REGION — Thm WS made executable (W2B §4; the typed
            // read-mode surface §3). The block is the composed
            // syntax's wave phase; its checking realizes the
            // theorem's hypotheses as compile-time side conditions:
            //   C1  Rule R1 (quiescent capture) — W2B §4.3 — here;
            //   C2  compiler-enforced wave determinism — the E0812
            //       purity gate (the kill switch), here;
            //   W2  the seam typing — read_W/contrib only in the
            //       body (read_S and the fallback sync ops refused);
            //   W3  the join discipline — J(W) is the block exit
            //       (ir.rs lowers the J2 batched fold).
            // C3/C4 (the fallback side) live at the merge sites (the
            // E-R1 merge rule in check_call) and the read modes.
            Stmt::Wave { tile, body, span } => {
                if let Some(tr) = tile {
                    let lt = self.check_expr(&tr.lo);
                    if lt != Type::Int {
                        self.diag.error(tr.lo.span, "wave tile range start must be int");
                    }
                    let ht = self.check_expr(&tr.hi);
                    if ht != Type::Int {
                        self.diag.error(tr.hi.span, "wave tile range end must be int");
                    }
                }
                // (0) Structural prohibitions. A wave inside a spawn
                // family would fold J(W) into module-scope seam cells
                // from a non-joining thread — concurrent with
                // fallback reads, the torn-read class S2 exists to
                // kill; waves are fallback-tier statements. A nested
                // wave is case (b) by construction: neither capture
                // can be quiescent w.r.t. the other.
                if self.spawn_depth > 0 {
                    self.diag.error(
                        *span,
                        "E0812: a wave may not run inside a spawn/nursery body — \
                         J(W) would fold into seam cells from a non-joining thread \
                         (the torn-read class S2 exists to kill); waves are \
                         fallback-tier statements [E0812]",
                    );
                }
                if self.wave_depth > 0 {
                    self.diag.error(
                        *span,
                        "E0812: a wave body may not nest a wave — the wave IS the \
                         parallelism; nest phases by sequencing wave blocks \
                         (J(Wᵢ) → capture(W_{i+1}), WS case (c)) [E0812]",
                    );
                }
                // (1) The capture set: every module-scope Tier-L seam
                // cell named in the body (the conservative
                // over-approximation — an alias `ptr p = seam` names
                // the cell too, so the capture is a superset of the
                // read_W/contrib uses; freezing more is safe: R1
                // constrains captures, and a capture that provably
                // never races is the only thing the rule demands).
                let captured = wave_seam_cells_of(self.db, body);
                // (2) Rule R1, the two-waves arm (W2B §4.6 case (b) —
                // a theorem, not a defect): for every PRIOR claim on a
                // captured cell (claims are collected program-wide at
                // collect, so this is order-independent), the claim
                // must be the SAME function's earlier wave — provably
                // joined, the sequential-composition case (c) — or it
                // imposes nothing on this capture (a later wave in
                // the same function runs after J(W) of this one).
                // Anything else (cross-function, unordered) is the
                // checked refusal: Part 3 is unavailable by
                // construction, and the checker says so.
                let cur_fn = self.current_fn_key.clone();
                for c in &captured {
                    if let Some(claims) = self.db.wave_claims.get(c) {
                        for (fnk, wspan) in claims {
                            if wspan == span {
                                continue; // this block's own claim
                            }
                            let same_fn = Some(fnk.as_str()) == cur_fn.as_deref();
                            if same_fn && wspan.start < span.start {
                                // Same function, textually earlier:
                                // J(W_prev) provably happened (the
                                // sequential walk closed it) — case
                                // (c)'s induction step, LEGAL.
                                continue;
                            }
                            if same_fn && wspan.start > span.start {
                                // Same function, textually later:
                                // imposes nothing on THIS capture.
                                continue;
                            }
                            self.diag.error(
                                *span,
                                format!(
                                    "E-R1: two waves share seam cell '{c}' — \
                                     neither capture can be R1-quiescent w.r.t. the \
                                     other; compose them sequentially [E-R1]"
                                ),
                            );
                            break;
                        }
                    }
                }
                // (3) Record the capture set for the ir.rs lowering
                // (one sn_wave_capture per cell at wave entry).
                self.db
                    .wave_captures
                    .insert((span.file, span.start, span.end), captured.clone());
                // (4) The E0812 purity gate — the kill switch (W2B
                // §4.6 case (d)): the body must be a pure function of
                // the frozen capture κ (Lemma WD's premise; without it
                // the determinism grade degrades UNDETECTED — so it
                // is a compile error, never a warning).
                self.wave_e0812_walk(body, &captured);
                // (5) Check the body as an ordinary scope, with the
                // wave depth open (read_W/contrib legal; the seam
                // typing enforced at their check sites).
                if let Some(tr) = tile {
                    // Parallel multi-tile wave: outer locals are captured by value
                    // into the read-only tile ctx struct, so mutating any outer
                    // local inside the tile body is rejected with E0812.
                    let outer_names: std::collections::HashSet<String> = self
                        .scopes
                        .iter()
                        .flat_map(|sc| sc.keys().cloned())
                        .collect();
                    let mut tile_locals: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    tile_locals.insert(tr.var.clone());
                    fn check_par_assigns(
                        stmts: &[Stmt],
                        outer: &std::collections::HashSet<String>,
                        inner: &mut std::collections::HashSet<String>,
                        tid_name: &str,
                        diag: &mut crate::diag::Diagnostics,
                    ) {
                        for st in stmts {
                            match st {
                                Stmt::Decl { names, .. } => {
                                    for nm in names {
                                        inner.insert(nm.clone());
                                    }
                                }
                                Stmt::Assign { target, span, .. } => {
                                    if let ExprKind::Ident(name) = &target.kind {
                                        if name == tid_name {
                                            diag.error(
                                                *span,
                                                format!("E0812: cannot assign to wave tile index '{name}' [E0812]"),
                                            );
                                        } else if outer.contains(name) && !inner.contains(name) {
                                            diag.error(
                                                *span,
                                                format!(
                                                    "E0812: parallel wave tile cannot mutate outer local '{name}' —                                                      outer locals are captured read-only; fold results through a seam cell with contrib() [E0812]"
                                                ),
                                            );
                                        }
                                    }
                                }
                                Stmt::If { then_body, else_ifs, else_body, .. } => {
                                    let mut t_in = inner.clone();
                                    check_par_assigns(then_body, outer, &mut t_in, tid_name, diag);
                                    for (_, eib) in else_ifs {
                                        let mut ei_in = inner.clone();
                                        check_par_assigns(eib, outer, &mut ei_in, tid_name, diag);
                                    }
                                    if let Some(eb) = else_body {
                                        let mut e_in = inner.clone();
                                        check_par_assigns(eb, outer, &mut e_in, tid_name, diag);
                                    }
                                }
                                Stmt::While { body: wb, .. } => {
                                    let mut w_in = inner.clone();
                                    check_par_assigns(wb, outer, &mut w_in, tid_name, diag);
                                }
                                Stmt::ForCount { init, step, body: fb, .. } => {
                                    let mut f_in = inner.clone();
                                    check_par_assigns(std::slice::from_ref(init.as_ref()), outer, &mut f_in, tid_name, diag);
                                    check_par_assigns(std::slice::from_ref(step.as_ref()), outer, &mut f_in, tid_name, diag);
                                    check_par_assigns(fb, outer, &mut f_in, tid_name, diag);
                                }
                                Stmt::ForIn { name, body: fb, .. } => {
                                    let mut f_in = inner.clone();
                                    f_in.insert(name.clone());
                                    check_par_assigns(fb, outer, &mut f_in, tid_name, diag);
                                }
                                _ => {}
                            }
                        }
                    }
                    check_par_assigns(body, &outer_names, &mut tile_locals, &tr.var, self.diag);
                }
                self.wave_depth += 1;
                self.push();
                if let Some(tr) = tile {
                    self.declare(&tr.var, Type::Int, true, *span);
                }
                for s in body {
                    self.check_stmt(s);
                }
                self.pop();
                self.wave_depth -= 1;
                // (6) J(W) is structural: the block's completion is
                // the join. Credit the captured cells in the
                // ENCLOSING frame — the credit dies with the scope
                // (read_J's temporal discipline is lexical; an
                // if-branch wave does not prove the join on the
                // fall-through path), and a later same-function wave
                // may capture them again (case (c)).
                if let Some(frame) = self.joined_stack.last_mut() {
                    frame.extend(captured.iter().cloned());
                }
            }
            Stmt::Guard { cond, else_body, .. } => {
                let ct = self.check_expr(cond);
                if ct != Type::Bool {
                    self.diag.error(cond.span, "guard condition must be bool");
                }
                let narrow = none_narrow(cond);
                self.push();
                if let Some((n, false)) = &narrow {
                    self.rebind_unwrap(n);
                }
                for s in else_body {
                    self.check_stmt(s);
                }
                self.pop();
                if let Some((n, true)) = &narrow {
                    self.rebind_unwrap(n);
                }
            }
            Stmt::NestedFn(f) => {
                // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta):
                // Salt ε's slice-1 boundary — contract clauses on a
                // nested function are rejected, never silently
                // dropped (a nested fn is not in the fn table the
                // discharge walk reads; honoring its clauses would
                // need the per-nesting machinery — a later slice).
                if !f.requires.is_empty() || !f.ensures.is_empty() {
                    self.diag.error(
                        f.span,
                        format!(
                            "contract clauses on a nested function are not supported \
                             in slice 1: '{name}' — contracts live on top-level \
                             functions",
                            name = f.name
                        ),
                    );
                }
                let saved = self.current_fn_ret.clone();
                let ty = Type::Fn {
                    params: f.params.iter().map(|p| resolve_type_ast(&p.ty, self.db)).collect(),
                    ret: Box::new(f.ret.as_ref().map(|t| resolve_type_ast(t, self.db)).unwrap_or(Type::Void)),
                };
                self.declare(&f.name, ty, true, f.span);
                self.closure_boundaries.push(self.scopes.len());
                self.check_fn(f);
                self.closure_boundaries.pop();
                self.current_fn_ret = saved;
            }
            Stmt::Asm { .. } => {}
        }
    }

    pub(super) fn check_ctor_args(&mut self, bp: &BlueprintInfo, resolved: &str, args: &[Arg], span: Span) {
        // Constructor model:
        //   - named args always name a field (assigned by name) and/or a
        //     `create` parameter (passed to create);
        //   - positional args are arguments to `create` when the blueprint
        //     declares one (instance create runs on the new object; a
        //     static create acts as a factory), otherwise they initialize
        //     fields in declaration order;
        //   - `create` arity is checked per parameter: every parameter that
        //     has no default must receive a value, a parameter may not be
        //     bound twice, and a positional argument may not run past the
        //     end of the parameter list.
        let create = self.db.funcs.get(&format!("{resolved}::create")).cloned();
        let has_create = create.is_some();
        let create_params: Vec<(String, Type, bool)> = create
            .as_ref()
            .map(|s| s.params.clone())
            .unwrap_or_default();
        let mut pos_idx = 0usize;
        // Which `create` parameters received a value, by parameter index.
        let mut bound: Vec<bool> = vec![false; create_params.len()];
        for a in args {
            let val_expr = match a {
                Arg::Pos(e) | Arg::Inout(e) => e,
                Arg::Named { value, .. } => value,
            };
            if let Some(local_name) = self.local_address_source(val_expr) {
                if self.scope_depth_of(&local_name).is_some() {
                    self.diag.error(
                        val_expr.span,
                        format!("cannot assign address of local '{local_name}': target outlives declaring scope"),
                    );
                }
            }
            match a {
                Arg::Pos(e) | Arg::Inout(e) => {
                    let vt = self.check_expr(e);
                    if has_create {
                        if let Some(p) = create_params.get(pos_idx) {
                            let int_compat = p.1.is_fixed_int() && matches!(e.kind, ExprKind::Int(_));
                            if !p.1.assignable_from(&vt, &self.db.blueprints) && !int_compat {
                                self.diag.error(
                                    e.span,
                                    format!(
                                        "constructor argument type mismatch: '{resolved}.create' parameter '{}' expects {}, got {vt}",
                                        p.0, p.1
                                    ),
                                );
                            }
                            if bound[pos_idx] {
                                self.diag.error(
                                    e.span,
                                    format!(
                                        "constructor argument for '{resolved}.create' parameter '{}' given twice",
                                        p.0
                                    ),
                                );
                            }
                            bound[pos_idx] = true;
                        } else {
                            self.diag.error(
                                e.span,
                                format!(
                                    "too many constructor arguments for '{resolved}.create': {} parameter(s)",
                                    create_params.len()
                                ),
                            );
                        }
                    } else if let Some(f) = bp.fields.get(pos_idx) {
                        let int_compat = f.ty.is_fixed_int() && matches!(e.kind, ExprKind::Int(_));
                        if !f.ty.assignable_from(&vt, &self.db.blueprints) && !int_compat {
                            self.diag.error(
                                e.span,
                                format!(
                                    "constructor field type mismatch: field '{}' expects {}, got {vt}",
                                    f.name, f.ty
                                ),
                            );
                        }
                    } else {
                        self.diag.error(
                            e.span,
                            format!(
                                "too many constructor arguments for blueprint '{resolved}': {} field(s) and no create method",
                                bp.fields.len()
                            ),
                        );
                    }
                    pos_idx += 1;
                }
                Arg::Named { name, value } => {
                    let vt = self.check_expr(value);
                    // A name may match a field, a `create` parameter, or
                    // both (the common `fn create(str name)` + `str name`
                    // shape). Both bindings are applied, so both types
                    // must accept the value — checking only the field let
                    // an ill-typed `create` argument reach clang.
                    let field_hit = bp.fields.iter().find(|f| f.name == *name);
                    let param_idx = create_params.iter().position(|p| p.0 == *name);
                    if let Some(f) = field_hit {
                        if matches!(f.ty, Type::List(_)) {
                            if let ExprKind::List(els) = &value.kind {
                                if els.is_empty() {
                                    self.set_ty(value.span, f.ty.clone());
                                }
                            }
                        }
                        // Empty map literal: record the field's map type so the map is
                        // built with the right key/value kinds. Without it `{}` defaulted
                        // to pointer-valued kinds and storing an int retained it as a
                        // pointer (SIGSEGV in sn_map_set).
                        if matches!(f.ty, Type::Map(_, _)) {
                            if let ExprKind::Map(entries) = &value.kind {
                                if entries.is_empty() {
                                    self.set_ty(value.span, f.ty.clone());
                                }
                            }
                        }
                        let int_compat = f.ty.is_fixed_int() && matches!(value.kind, ExprKind::Int(_));
                        if !f.ty.assignable_from(&vt, &self.db.blueprints) && !int_compat {
                            self.diag.error(
                                value.span,
                                format!(
                                    "constructor field type mismatch: field '{}' expects {}, got {vt}",
                                    f.name, f.ty
                                ),
                            );
                        }
                    }
                    if let Some(i) = param_idx {
                        let p = &create_params[i];
                        let int_compat = p.1.is_fixed_int() && matches!(value.kind, ExprKind::Int(_));
                        if !p.1.assignable_from(&vt, &self.db.blueprints) && !int_compat {
                            self.diag.error(
                                value.span,
                                format!(
                                    "constructor argument type mismatch: '{resolved}.create' parameter '{}' expects {}, got {vt}",
                                    p.0, p.1
                                ),
                            );
                        }
                        if bound[i] {
                            self.diag.error(
                                value.span,
                                format!(
                                    "constructor argument for '{resolved}.create' parameter '{}' given twice",
                                    p.0
                                ),
                            );
                        }
                        bound[i] = true;
                    }
                    if field_hit.is_none() && param_idx.is_none() {
                        self.diag.error(span, format!("unknown field '{name}'"));
                    }
                }
            }
        }
        if let Some(sig) = &create {
            // A static `create` is a factory: it only runs when arguments
            // bind one of its parameters, so `new T t()` stays legal
            // without them (and must not recurse into the factory that
            // builds the T). Every parameter without a default must have
            // received a value — counting arguments was not enough, since
            // `new T t(y: 9)` left a required `x` silently zero-filled.
            let any_bound = bound.iter().any(|b| *b);
            let arity_applies = !sig.is_static || any_bound;
            if arity_applies {
                for (i, p) in sig.params.iter().enumerate() {
                    if !bound[i] && !p.2 {
                        self.diag.error(
                            span,
                            format!(
                                "missing argument for '{resolved}.create' parameter '{}'",
                                p.0
                            ),
                        );
                    }
                }
            }
        }
    }
}
