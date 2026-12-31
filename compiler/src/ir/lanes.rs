use super::*;

/// Coverage instrumentation state for the current lowering pass.
///
/// Lowering is single-threaded, so a thread-local keeps `Cx` free of another
/// field to thread through every helper. Each distinct source line gets one
/// counter slot; `sn_cov_hit` bumps it at run time.
#[derive(Default)]
pub(super) struct CovState {
    on: bool,
    slots: Vec<(u32, u32)>,
    index: std::collections::HashMap<(u32, u32), u64>,
}

thread_local! {
    static COV: std::cell::RefCell<CovState> = std::cell::RefCell::new(CovState::default());
}

/// Slot id for a source line, allocating one on first use.
pub(super) fn cov_slot(file: u32, line: u32) -> Option<u64> {
    COV.with(|c| {
        let mut c = c.borrow_mut();
        if !c.on {
            return None;
        }
        let key = (file, line);
        if let Some(i) = c.index.get(&key) {
            return Some(*i);
        }
        let id = c.slots.len() as u64;
        c.slots.push(key);
        c.index.insert(key, id);
        Some(id)
    })
}

/// Begin (or end) collecting coverage slots. Returns what was collected.
pub fn cov_collect(on: bool) -> Vec<(u32, u32)> {
    COV.with(|c| {
        let mut c = c.borrow_mut();
        if on {
            c.on = true;
            c.slots.clear();
            c.index.clear();
        } else {
            c.on = false;
            let s = std::mem::take(&mut c.slots);
            c.index.clear();
            return s;
        }
        Vec::new()
    })
}

thread_local! {
    /// Inline lane bump/reset gate (SWARM RABBIT HOLE, D0 gap #2,
    /// Impl-B): the driver clears it for debug builds (-O0) so every lane
    /// operation keeps the checked, poisoning runtime calls there; -O1+
    /// lowers the inline load/gep/store fast path instead.
    static LANE_INLINE: std::cell::Cell<bool> = std::cell::Cell::new(true);

    /// Compile-time 0xAA poison emission (SWARM RABBIT HOLE, Wave 6,
    /// Impl-D — bench/RESULTS.md §5 "A control the inline path breaks"):
    /// SN_POISON=1 was a silent no-op on the inline fast path, so the
    /// T-FIBR debug guarantee (W4A repair 2) vanished for constant-size
    /// allocations. When the driver sets this, EVERY lane allocation the
    /// compiler lowers — inline fast path, inline slow path and runtime
    /// call — emits its own `llvm.memset(p, 0xAA, size)`, and every
    /// region-exit rewind re-poisons [watermark, old_top) inline: the
    /// guarantee no longer depends on which codegen path ran or on the
    /// runtime's env flag. Active for -O0, `snc debug` and `--poison`.
    static LANE_POISON: std::cell::Cell<bool> = std::cell::Cell::new(false);
}

/// Enable or disable the inline lane fast path for the next `lower` pass.
pub fn lane_inline(on: bool) {
    LANE_INLINE.with(|c| c.set(on));
}

pub(super) fn lane_inline_on() -> bool {
    LANE_INLINE.with(|c| c.get())
}

/// Enable compile-time poison emission for the next `lower` pass.
pub fn lane_poison(on: bool) {
    LANE_POISON.with(|c| c.set(on));
}

pub(super) fn lane_poison_on() -> bool {
    LANE_POISON.with(|c| c.get())
}

thread_local! {
    /// S1b (BOOST_COMPILE_SPEED_ARCHITECTURE.md §3.4): DWARF `!dbg` emission
    /// gate. Unconditional metadata bloated release IR by ~37% (1.09 MB of
    /// `os_verify.ll`) and slowed clang; the driver enables it only for
    /// `-O0`, `snc debug` (which links with `-g`) or an explicit
    /// `--debug-info` flag. When off, no subprogram or location is
    /// registered, so `emit_llvm` drops the whole DWARF section and
    /// release `.ll` output carries zero `!dbg` nodes.
    static DBG_INFO: std::cell::Cell<bool> = std::cell::Cell::new(false);
}

/// Enable or disable DWARF debug-info emission for the next `lower` pass.
pub fn emit_debug_info_enabled(on: bool) {
    DBG_INFO.with(|c| c.set(on));
}

pub(super) fn dbg_info_on() -> bool {
    DBG_INFO.with(|c| c.get())
}

impl Cx<'_> {
    /// Resolve a statement to `(file_idx, line, col)`, or `None` when the
    /// span is outside the loaded file table.
    pub(super) fn stmt_loc(&self, s: &Stmt) -> Option<(u32, u32, u32)> {
        let span = match s {
            Stmt::Expr(e) => &e.span,
            Stmt::Decl { span, .. }
            | Stmt::Assign { span, .. }
            | Stmt::If { span, .. }
            | Stmt::While { span, .. }
            | Stmt::ForCount { span, .. }
            | Stmt::ForIn { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::Stop(span)
            | Stmt::Skip(span)
            | Stmt::SpawnBlock { span, .. }
            | Stmt::SpawnExpr { span, .. }
            | Stmt::LockBlock { span, .. }
            | Stmt::New { span, .. }
            | Stmt::GoroutineBlock { span, .. }
            | Stmt::Defer { span, .. }
            | Stmt::ErrDefer { span, .. }
            | Stmt::Guard { span, .. }
            | Stmt::Region { span, .. }
            | Stmt::NurseryBlock { span, .. }
            | Stmt::Frozen { span, .. }
            | Stmt::Unfrozen { span, .. }
            | Stmt::Wave { span, .. }
            | Stmt::Asm { span, .. } => span,
            Stmt::NestedFn(_) => return None,
        };
        let f = self.files.get(span.file as usize)?;
        let (line, col) = f.loc(span.start as usize);
        Some((span.file, line, col))
    }

    /// Bump the coverage counter for this statement's line.
    pub(super) fn cov_stmt(&mut self, s: &Stmt) {
        let span = match s {
            Stmt::Expr(e) => &e.span,
            Stmt::Decl { span, .. }
            | Stmt::Assign { span, .. }
            | Stmt::If { span, .. }
            | Stmt::While { span, .. }
            | Stmt::ForCount { span, .. }
            | Stmt::ForIn { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::Stop(span)
            | Stmt::Skip(span)
            | Stmt::SpawnBlock { span, .. }
            | Stmt::SpawnExpr { span, .. }
            | Stmt::LockBlock { span, .. }
            | Stmt::New { span, .. }
            | Stmt::GoroutineBlock { span, .. }
            | Stmt::Defer { span, .. }
            | Stmt::ErrDefer { span, .. }
            | Stmt::Guard { span, .. }
            | Stmt::Region { span, .. }
            | Stmt::NurseryBlock { span, .. }
            | Stmt::Frozen { span, .. }
            | Stmt::Unfrozen { span, .. }
            | Stmt::Wave { span, .. }
            | Stmt::Asm { span, .. } => span,
            Stmt::NestedFn(_) => return,
        };
        // Keyed by byte offset: `Cx` has no source-line table, and the driver
        // resolves offsets to lines once lowering finishes.
        let Some(slot) = cov_slot(span.file, span.start) else {
            return;
        };
        // The runtime keeps one counter per slot; nothing to allocate here.
        self.line(&format!("call void @sn_cov_hit(i64 {slot})"));
    }
}

impl Cx<'_> {
    /// Address of a field inside the thread-local lane array
    /// (`@g_tls_lanes[lane].field`) for the inline bump/reset fast path
    /// (SWARM RABBIT HOLE, D0 gap #2, Impl-B; W2F §1(b): TLS-reloaded, no
    /// hidden-arg ABI). Field indices mirror runtime.c's SnLane via the
    /// %sn_lane_t type in llvm.rs: 1 = top, 3 = limit, 4 = initialized,
    /// 5 = frozen_depth (offsets pinned by _Static_asserts in runtime.c).
    pub(super) fn lane_field_addr(&mut self, lane: &str, field: u32) -> String {
        let g = self.t();
        self.line(&format!(
            "{g} = getelementptr [8 x %sn_lane_t], ptr @g_tls_lanes, i64 0, i64 {lane}, i32 {field}"
        ));
        g
    }

    /// Poison-fill `[p, p + bytes)` with 0xAA for a compile-time-known
    /// positive size (SWARM RABBIT HOLE, Wave 6, Impl-D — T-FIBR, W4A
    /// repair 2: the debug poison-fill guarantee must not depend on which
    /// codegen path ran). `bytes` here is the *requested* size, matching
    /// runtime.c's `sn_lane_alloc` (padding to the 8-byte round-up is
    /// never handed out, so it is not filled).
    pub(super) fn emit_poison_const(&mut self, p: &str, bytes: i64) {
        self.line(&format!(
            "call void @llvm.memset.p0.i64(ptr {p}, i8 171, i64 {bytes}, i1 false)"
        ));
    }

    /// Poison-fill `[p, p + bytes)` where `bytes` is a runtime i64 value:
    /// negative sizes fill nothing (the runtime call clamps them to 0; a
    /// raw memset would instead fill ~2^64 bytes).
    pub(super) fn emit_poison_dynamic(&mut self, p: &str, bytes: &str) {
        let pos = self.t();
        self.line(&format!("{pos} = icmp sgt i64 {bytes}, 0"));
        let len = self.t();
        self.line(&format!("{len} = select i1 {pos}, i64 {bytes}, i64 0"));
        self.line(&format!(
            "call void @llvm.memset.p0.i64(ptr {p}, i8 171, i64 {len}, i1 false)"
        ));
    }

    /// Poison-fill `[from, to)` — the rewind re-poison shape of
    /// runtime.c's `sn_lane_restore` (T-FIBR "rewind re-poisons": a
    /// written byte is never trusted across a rewind). An empty or
    /// inverted range (to < from — e.g. a user `lane_restore` inside the
    /// region moved top below the watermark) fills nothing, mirroring
    /// `sn_lane_poison`'s hi<lo guard.
    pub(super) fn emit_poison_range(&mut self, from: &str, to: &str) {
        let neg = self.t();
        self.line(&format!("{neg} = icmp ult ptr {to}, {from}"));
        let hi = self.t();
        self.line(&format!("{hi} = ptrtoint ptr {to} to i64"));
        let lo = self.t();
        self.line(&format!("{lo} = ptrtoint ptr {from} to i64"));
        let d = self.t();
        self.line(&format!("{d} = sub i64 {hi}, {lo}"));
        let len = self.t();
        self.line(&format!("{len} = select i1 {neg}, i64 0, i64 {d}"));
        self.line(&format!(
            "call void @llvm.memset.p0.i64(ptr {from}, i8 171, i64 {len}, i1 false)"
        ));
    }

    /// SWARM RABBIT HOLE — Wave 8 (Impl-I), DIFF-1 Rule 1b: the pinned
    /// lane the checker pre-colored this function's local onto
    /// (CheckDb.lane_assignment — an scc_accum accumulator's allocation
    /// site; W2A §1.3 S6: "allocation sites flowing into scc_accum_params
    /// positions are colored onto pinned π_j at compile time").
    pub(super) fn pinned_lane_of(&self, name: &str) -> Option<u8> {
        self.db
            .lane_assignment
            .get(&self.fn_key)?
            .get(name)
            .copied()
    }

    /// The pinned-lane twin of the list-literal lowering (Impl-I, Wave 8,
    /// DIFF-1 Rule 1b / W2A §1.7 K1): the growable's header is
    /// constructed ON the pinned lane (runtime sn_list_new_lane →
    /// sn_lane_alloc(π_j)) instead of the malloc'd sn_list_new. K1 —
    /// nothing else opens on π_j — so no scratch scope exit can truncate
    /// the accumulator while its SCC is live: the E0802 buried-top
    /// hazard is unrepresentable. The element backing array stays
    /// malloc/slab-backed (W2A §1.5 E-NESTED: element storage is
    /// pool-backed by design).
    pub(super) fn expr_list_on_pinned_lane(
        &mut self,
        els: &[Expr],
        declared: &Type,
        lane: u8,
    ) -> (String, Type) {
        let elem = match declared {
            Type::List(e) => (**e).clone(),
            _ if let Some(x) = els.first() => self.lookup_ty(x),
            _ => Type::Int,
        };
        let kind = list_elem_kind(&elem, self.db);
        let l = self.t();
        self.line(&format!(
            "{l} = call ptr @sn_list_new_lane(i64 {kind}, i64 {lane})"
        ));
        for el in els {
            let (v, vt) = self.expr(el);
            if kind != 0 {
                self.line(&format!("call void @sn_list_push_ptr(ptr {l}, ptr {v})"));
            } else {
                let vb = self.as_bits(v, &vt);
                self.line(&format!("call void @sn_list_push_i64(ptr {l}, i64 {vb})"));
            }
        }
        (l, Type::List(Box::new(elem)))
    }
}
