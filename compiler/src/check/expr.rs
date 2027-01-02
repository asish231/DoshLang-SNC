use super::*;

impl Checker<'_> {
    pub(super) fn check_expr(&mut self, e: &Expr) -> Type {
        let ty = match &e.kind {
            ExprKind::Int(_) => Type::Int,
            ExprKind::Float(_) => Type::Float,
            ExprKind::Dec { scale, .. } => Type::Dec(*scale),
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Str(_) => Type::Str,
            ExprKind::None => Type::None,
            ExprKind::Self_ => {
                if self.in_static {
                    self.diag.error(e.span, "'self' not allowed in a static method");
                    return Type::Int;
                }
                if let Some(bp) = &self.current_bp {
                    Type::Blueprint(bp.clone())
                } else if let Some((t, _)) = self.lookup("self") {
                    t
                } else {
                    self.diag.error(e.span, "self outside method");
                    Type::Int
                }
            }
            ExprKind::Ident(n) => {
                if self.freed.contains(n) {
                    self.diag.error(e.span, format!("use of freed pointer '{n}'"));
                } else if self.moved.contains_key(n) {
                    if self.channel_moved.contains(n) {
                        self.diag.error(
                            e.span,
                            format!("use of moved value '{n}': value was transferred over channel"),
                        );
                    } else if let Some((t, _)) = self.lookup(n) {
                        if Self::is_borrow_type(&t) {
                            self.diag.error(e.span, format!("use of moved ref '{n}'"));
                        } else if matches!(t, Type::Own(_)) {
                            // A4 (PRODUCTION_READY_UPGRADE.md): the honest
                            // own<T> message — it moved by assignment, and
                            // the name is usable again after re-assignment.
                            self.diag.error(
                                e.span,
                                format!(
                                    "use of moved value '{n}': own<T> moves on assignment — re-assign it to use the name again"
                                ),
                            );
                        } else {
                            self.diag.error(
                                e.span,
                                format!("use of moved value '{n}': value was transferred over channel"),
                            );
                        }
                    } else {
                        self.diag.error(
                            e.span,
                            format!("use of moved value '{n}': value was transferred over channel"),
                        );
                    }
                }
                self.check_borrow_epoch(n, e.span);
                if let Some((t, _)) = self.lookup(n) {
                    t
                } else if self.db.blueprints.contains_key(n) {
                    Type::Blueprint(n.to_string())
                } else if let Some((key, sig)) = self.resolve_fn_value(n, e.span) {
                    self.db.resolved_calls.insert((e.span.file, e.span.start, e.span.end), key);
                    Type::Fn {
                        params: sig.params.iter().map(|p| p.1.clone()).collect(),
                        ret: Box::new(sig.ret.clone()),
                    }
                } else if n == "print"
                    || n == "printn"
                    || n == "input"
                    || n == "file_read"
                    || n == "file_write"
                    || n == "file_read_ex"
                    || n == "file_write_ex"
                    || n == "file_append"
                    || n == "file_exists"
                    || n == "file_delete"
                    || n == "file_copy"
                    || n == "file_move"
                    || n == "file_mkdir"
                    || n == "file_rmdir"
                    || n == "file_list"
                    || n == "path_join"
                    || n == "path_base"
                    || n == "path_dir"
                    || n == "path_ext"
                    || n == "os_getenv"
                    || n == "os_exit"
                    || n == "os_args"
                    || n == "os_exec"
                    || n == "os_system"
                    || n == "panic"
                    || n == "well_trap"
                    || n == "alloc"
                    || n == "free"
                    || n == "address"
                    || n == "value"
                    || n == "set"
                    || n == "error"
                    || n == "json_parse"
                    || n == "json_encode"
                    || n == "json_object_new"
                    || n == "json_array_new"
                    || n == "json_string_new"
                    || n == "json_int_new"
                    || n == "json_float_new"
                    || n == "json_bool_new"
                    || n == "json_null_new"
                    || n == "json_set"
                    || n == "json_push"
                    || n == "http_get"
                    || n == "http_post"
                    || n == "http_request"
                    || n == "http_serve_once"
                    || n == "time_now_ms"
                    || n == "time_sleep_ms"
                    || n == "time_format"
                    || n == "sleep_async"
                    || n == "get_async"
                    || n == "future_data"
                    || n == "tcp_listen"
                    || n == "tcp_listen_any"
                    || n == "tcp_local_port"
                    || n == "tcp_connect"
                    || n == "tcp_accept"
                    || n == "tcp_read"
                    || n == "tcp_write"
                    || n == "tcp_close"
                    || n == "select_read"
                    || n == "ptr_int"
                    || n == "bytearray_new"
                    || n == "sb_new"
                    || n == "sb_append"
                    || n == "sb_append_str"
                    || n == "sb_append_cstr"
                    || n == "sb_append_int"
                    || n == "sb_append_byte"
                    || n == "sb_to_str"
                    || n == "sb_len"
                    || n == "sb_clear"
                    || n == "bytearray_len"
                    || n == "bytearray_reserve"
                    || n == "bytearray_push"
                    || n == "bytearray_get"
                    || n == "bytearray_set"
                    || n == "bytearray_append_bytes"
                    || n == "bytearray_append_str"
                    || n == "bytearray_slice"
                    || n == "bytearray_write_at"
                    || n == "bytearray_find"
                    || n == "bytearray_rfind"
                    || n == "bytearray_truncate"
                    || n == "bytearray_clear"
                    || n == "bytearray_data"
                    || n == "bytearray_fill"
                    || n == "sha256"
                    || n == "digest_sha256"
                    || n == "digest_sha512"
                    || n == "digest_md5"
                    || n == "digest_hmac_sha256"
                    || n == "sha512"
                    || n == "md5"
                    || n == "hmac_sha256"
                    || n == "crc32"
                    || n == "crc32_update"
                    || n == "digest_crc32"
                    || n == "digest_crc32_update"
                    || n == "consttime_eq"
                    || n == "secure_zero"
                    || n == "gc_count"
                    || n == "free_checked"
                    || n == "check_live"
                    || n == "alloc_size"
                    || n == "alloc_live_count"
                    || n == "alloc_freed_count"
                    || n == "alloc_guard"
                    || n == "gc_collect"
                    || n == "gc_set_threshold"

                    || n == "ptr_load"
                    || n == "ptr_store"
                    || n == "ptr_load_byte"
                    || n == "ptr_store_byte"
                    || n == "ptr_load_f64"
                    || n == "ptr_store_f64"
                    || n == "gemm_f64"
                    || n == "fwht_f64"
                    || n == "tmac_pack_ternary"
                    || n == "tmac_gemv_f64"
                    || n == "ntt_conv_i64"
                    || n == "ptr_load_str"
                    || n == "ptr_store_str"
                    || n == "ptr_alloc"
                    || n == "int_ptr"
                    || n == "ptr_free"
                    || n == "raw_load_u8"
                    || n == "raw_load_i32"
                    || n == "raw_load_u32"
                    || n == "raw_load_i64"
                    || n == "raw_load_ptr"
                    || n == "raw_store_u8"
                    || n == "raw_store_i32"
                    || n == "raw_store_i64"
                    || n == "raw_store_ptr"
                    || n == "raw_mem_copy"
                    || n == "raw_mem_fill"
                    || n == "wasm_mem_size"
                    || n == "wasm_mem_grow"
                    || n == "wasm_heap_base"
                    || n == "raw_init_globals"
                    || n == "raw_tls_lanes"
                    || n == "str_data_ptr"
                    || n == "sn_clos_fn"
                    || n == "sn_clos_env"
                    || n == "str_from_bytes"
                    || n == "any_box"
                    || n == "hton16" || n == "ntoh16"
                    || n == "hton32" || n == "ntoh32"
                    || n == "hton64" || n == "ntoh64"
                    || n == "swap16" || n == "swap32" || n == "swap64"
                    || n == "lane_alloc"
                    || n == "lane_save"
                    || n == "lane_restore"
                    || n == "lane_used"
                    || n == "lane_freeze"
                    || n == "lane_unfreeze"
                    || n == "pool_new"
                    || n == "pool_insert"
                    || n == "pool_get"
                    || n == "pool_set"
                    || n == "pool_remove"
                    || n == "pool_is_valid"
                    || n == "pool_len"
                    || n == "zset_new"
                    || n == "set_new"
                    || n == "set_add"
                    || n == "set_has"
                    || n == "set_remove"
                    || n == "set_len"
                    || n == "set_keys"
                    || n == "zset_add"
                    || n == "zset_remove"
                    || n == "zset_merge"
                    || n == "zset_delta"
                    || n == "zset_apply"
                    || n == "zset_copy"
                    || n == "zset_count"
                    || n == "zset_total"
                    || n == "zset_len"
                    || n == "zset_keys"
                    || n == "zset_set_prune"
                    /* Tier-L join-semilattice builtins (SWARM RABBIT
                       HOLE, Wave 9, Impl-M; W2C §1.1 Tier L). lcell_retract
                       is RECOGNIZED but ALWAYS rejected in check_call —
                       the (L, exact) capability declaration, E-LRET. */
                    || n == "lcell_new"
                    || n == "lcell_inflate"
                    || n == "lcell_merge"
                    || n == "lcell_delta"
                    || n == "lcell_apply"
                    || n == "lcell_len"
                    || n == "lcell_value"
                    || n == "lcell_has"
                    || n == "lcell_carrier"
                    || n == "lcell_retract"
                    /* Salt-ζ fixpoint builtins (SWARM RABBIT HOLE, Wave 9,
                       Impl-N; W2C §3.3–§3.5). zfix_count / zfix_negate —
                       the two named divergence classes — are RECOGNIZED
                       but ALWAYS rejected in check_call with E-ZADM (the
                       admission checker: refusals are compile-time
                       errors, never silent divergence). */
                    || n == "zfix_new"
                    || n == "zfix_new_l"
                    || n == "zfix_round"
                    || n == "zfix_run"
                    || n == "zfix_rounds"
                    || n == "zfix_len"
                    || n == "zfix_has"
                    || n == "zfix_probes"
                    || n == "zfix_state"
                    || n == "zfix_quiescent_g"
                    || n == "zfix_quiescent_l"
                    || n == "zfix_count"
                    || n == "zfix_negate"
                    /* SFC layout builtins (SWARM RABBIT HOLE, Wave 14,
                       Impl-S, Cohort Delta; A2 §2.4's decision table —
                       morton list = tensor iteration, hilbert map =
                       range queries). The pure index arithmetic
                       (morton_index/x/y, hilbert_code/dx/dy) and the
                       collection ops; the arg-type and dims rules fire
                       in check_call's arms below. */
                    || n == "morton_new"
                    || n == "morton_from_lex"
                    || n == "morton_from_bytes"
                    || n == "morton_get"
                    || n == "morton_set"
                    || n == "morton_index"
                    || n == "morton_x"
                    || n == "morton_y"
                    || n == "morton_len"
                    || n == "morton_scan_get"
                    || n == "morton_to_bytes"
                    || n == "hilbert_new"
                    || n == "hilbert_code"
                    || n == "hilbert_dx"
                    || n == "hilbert_dy"
                    || n == "hilbert_insert"
                    || n == "hilbert_get"
                    || n == "hilbert_has"
                    || n == "hilbert_len"
                    || n == "hilbert_entry_key"
                    || n == "hilbert_entry_x"
                    || n == "hilbert_entry_y"
                    || n == "hilbert_entry_val"
                    || n == "hilbert_box_first"
                    || n == "hilbert_box_next"
                    || n == "morton_new_padded"
                    || n == "morton_from_lex_padded"
                    || n == "morton_from_bytes_padded"
                    || n == "morton_logical_len"
                    || n == "hilbert_insert_unordered"
                    || n == "hilbert_rebuild"
                    || n == "hilbert_is_dirty"
                    || n == "hilbert_epoch"
                    || n == "sfc_path"
                    || n == "wave_stream_new"
                    || n == "wave_emit"
                    || n == "wave_stream_len"
                    || n == "wave_stream_drain_a"
                    || n == "wave_stream_drain_b"
                    || n == "wave_stream_free"
                    || n == "morton3_index"
                    || n == "morton3_x"
                    || n == "morton3_y"
                    || n == "morton3_z"
                    || n == "morton3_new"
                    || n == "morton3_get"
                    || n == "morton3_set"
                    || n == "morton3_len"
                    || n == "morton3_logical_len"
                    || n == "morton3_scan_get"
                    || n == "hilbert_nd_code"
                    || n == "hilbert_nd_decode"
                    || n == "hilbert3_code"
                    || n == "hilbert3_dx"
                    || n == "hilbert3_dy"
                    || n == "hilbert3_dz"
                    || n == "hilbert3_new"
                    || n == "hilbert3_insert"
                    || n == "hilbert3_insert_unordered"
                    || n == "hilbert3_rebuild"
                    || n == "hilbert3_is_dirty"
                    || n == "hilbert3_epoch"
                    || n == "hilbert3_get"
                    || n == "hilbert3_has"
                    || n == "hilbert3_len"
                    || n == "hilbert3_entry_key"
                    || n == "hilbert3_entry_x"
                    || n == "hilbert3_entry_y"
                    || n == "hilbert3_entry_z"
                    || n == "hilbert3_entry_val"
                    || n == "hilbert3_box_first"
                    || n == "hilbert3_box_next"
                    /* Tape builtins (SWARM RABBIT HOLE, Wave 16,
                       Impl-U, Cohort Delta; W2C §36–§38 + §48 item 4 —
                       the P5↔P2 elevation plan made executable). The
                       record kinds (0=opaque, 1=delta, 2=checkpoint)
                       are P2-sanctioned, like wave's contrib; the
                       tier classification + the per-kind arity rule
                       fire in check_call's arms below. */
                    || n == "tape_new"
                    || n == "tape_record"
                    || n == "tape_replay"
                    || n == "tape_len"
                    || n == "tape_rec_kind"
                    || n == "tape_rec_payload"
                {
                    Type::Named(format!("builtin:{n}"))
                } else if let Some(_v) = self.db.extern_consts.get(n) {
                    // A3: an extern `const NAME = <int>` folds to its
                    // literal value at every use (the IR emits the
                    // constant — no storage, no init order).
                    self.set_ty(e.span, Type::Int);
                    Type::Int
                } else if n == "break" {
                    self.diag.error(e.span, "unknown name 'break' (use 'stop' to exit a loop)");
                    Type::Int
                } else if n == "continue" {
                    self.diag.error(e.span, "unknown name 'continue' (use 'skip' to continue to the next iteration)");
                    Type::Int
                } else {
                    self.diag.error(e.span, format!("unknown name '{n}'"));
                    Type::Int
                }
            }
            ExprKind::Binary { op, lhs, rhs } => self.check_bin(*op, lhs, rhs),
            ExprKind::Unary { op, expr } => {
                let t = self.check_expr(expr);
                match op {
                    UnOp::Neg => {
                        if !matches!(
                            t,
                            Type::Int
                                | Type::I8
                                | Type::I16
                                | Type::I32
                                | Type::U8
                                | Type::U16
                                | Type::U32
                                | Type::U64
                                | Type::Byte
                                | Type::Float
                                | Type::Dec(_)
                        ) {
                            self.diag.error(e.span, "cannot negate this type");
                        }
                        t
                    }
                    UnOp::Not => {
                        if t != Type::Bool {
                            self.diag.error(e.span, "not requires bool");
                        }
                        Type::Bool
                    }
                    UnOp::BitNot => {
                        if !t.is_fixed_int() {
                            self.diag.error(e.span, "bitwise not requires integer type");
                        }
                        t
                    }
                }
            }
            ExprKind::Call { callee, type_args, args } => self.check_call(callee, type_args, args, e.span),
            ExprKind::Index { base, index } => {
                let bt = self.check_expr(base);
                let it = self.check_expr(index);
                match bt {
                    Type::List(el) => {
                        if it != Type::Int && !it.is_fixed_int() {
                            self.diag.error(index.span, "list index must be int");
                        }
                        *el
                    }
                    Type::Map(k, v) => {
                        if it != *k && !(k.is_fixed_int() && (it == Type::Int || it.is_fixed_int())) {
                            self.diag.error(index.span, format!("map key must be {k}"));
                        }
                        *v
                    }
                    Type::Str => {
                        if it != Type::Int && !it.is_fixed_int() {
                            self.diag.error(index.span, "string index must be int");
                        }
                        Type::Str
                    }
                    // A6 (PRODUCTION_READY_UPGRADE.md): a fixed-size
                    // stack array — the index is checked int and the
                    // access is bounds-checked at runtime (the check
                    // discharges under contracts when provable).
                    Type::Array(el, _n) => {
                        if it != Type::Int && !it.is_fixed_int() {
                            self.diag.error(index.span, "array index must be int");
                        }
                        *el
                    }
                    other => {
                        self.diag.error(base.span, format!("cannot index {other}"));
                        Type::Int
                    }
                }
            }
            ExprKind::Member { base, name } => {
                let t = self.check_member(base, name, e.span);
                if matches!(base.kind, ExprKind::OptionalChain(_))
                    && !matches!(t, Type::Optional(_) | Type::Void)
                {
                    Type::Optional(Box::new(t))
                } else {
                    t
                }
            }
            ExprKind::Interpolate { parts } => {
                for p in parts {
                    if let InterpPart::Expr(ex) = p {
                        self.check_expr(ex);
                    }
                }
                Type::Str
            }
            ExprKind::List(els) => {
                let mut et = None;
                for el in els {
                    let t = self.check_expr(el);
                    // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort
                    // Delta): the E-GC-IN-LANE store rule, list-
                    // literal form — a lane-backed SFC collection
                    // cannot enter a list (the GC-managed holder
                    // would release lane bytes as heap). Wave 16
                    // (Impl-U): the tape joins the rule with its
                    // own arm (the chronicle header is lane-backed,
                    // the hilbert precedent).
                    if matches!(t, Type::Morton(_, _) | Type::Hilbert(_, _)) {
                        let src = Self::expr_label(el);
                        self.diag.error(
                            el.span,
                            format!(
                                "E-GC-IN-LANE: cannot store '{src}' into a list \
                                 literal — a lane-backed SFC collection cannot enter \
                                 a GC-managed holder (the collector cannot trace \
                                 lane memory and the holder's release would free it); \
                                 SFC collections live in their region's lane and die \
                                 at its rewind [E-GC-IN-LANE]"
                            ),
                        );
                    } else if matches!(t, Type::Tape(_)) {
                        let src = Self::expr_label(el);
                        self.diag.error(
                            el.span,
                            format!(
                                "E-GC-IN-LANE: cannot store '{src}' into a list \
                                 literal — a lane-backed tape cannot enter a \
                                 GC-managed holder (the collector cannot trace \
                                 lane memory and the holder's release would free \
                                 it); tapes live in their region's lane and die at \
                                 its rewind [E-GC-IN-LANE]"
                            ),
                        );
                    }
                    match &et {
                        None => et = Some(t),
                        Some(prev) if prev != &t => {
                            self.diag.error(el.span, "list elements must share a type");
                        }
                        _ => {}
                    }
                }
                Type::List(Box::new(et.unwrap_or(Type::Any)))
            }
            ExprKind::Map(entries) => {
                let mut kt = None;
                let mut vt = None;
                for (k, v) in entries {
                    let kty = self.check_expr(k);
                    let vty = self.check_expr(v);
                    if kt.as_ref().is_some_and(|t| t != &kty) {
                        self.diag.error(k.span, "map keys must share a type");
                    }
                    if vt.as_ref().is_some_and(|t| t != &vty) {
                        self.diag.error(v.span, "map values must share a type");
                    }
                    if !is_hashable_primitive_map_key(&kty) {
                        self.diag.error(
                            k.span,
                            format!("map key type '{kty}' is not a valid hashable primitive"),
                        );
                    }
                    kt = Some(kty);
                    vt = Some(vty);
                }
                if entries.is_empty() {
                    Type::Map(
                        Box::new(Type::Any),
                        Box::new(Type::Any),
                    )
                } else {
                    Type::Map(
                        Box::new(kt.unwrap_or(Type::Str)),
                        Box::new(vt.unwrap_or(Type::Int)),
                    )
                }
            }
            ExprKind::Tuple(xs) => Type::Tuple(xs.iter().map(|x| self.check_expr(x)).collect()),
            ExprKind::Cast { expr, ty } => {
                self.check_expr(expr);
                let t = resolve_type_ast(ty, self.db);
                validate_map_keys(&t, e.span, &mut self.diag);
                t
            }
            ExprKind::SuperCall { method, args } => {
                let bp = self.current_bp.clone().unwrap_or_default();
                let parent = self
                    .db
                    .blueprints
                    .get(&bp)
                    .and_then(|b| b.parent.clone())
                    .unwrap_or_default();
                if parent.is_empty() {
                    self.diag.error(e.span, "super outside inherited method");
                    return Type::Void;
                }
                let key = format!("{parent}::{method}");
                let Some(sig) = self.db.funcs.get(&key).cloned() else {
                    self.diag.error(e.span, format!("super has no method '{method}'"));
                    return Type::Void;
                };
                self.check_arity(&sig, args, e.span);
                for a in args {
                    if let Arg::Pos(ex) | Arg::Inout(ex) = a {
                        self.check_expr(ex);
                    } else if let Arg::Named { value, .. } = a {
                        self.check_expr(value);
                    }
                }
                sig.ret
            }
            ExprKind::Await(inner) => {
                let t = self.check_expr(inner);
                if !self.in_async && self.current_fn_ret != Type::Void {
                    // allow await in main for MVP async I/O demos
                }
                match t {
                    Type::Named(n) if n == "future" => Type::Int,
                    _ => {
                        self.diag.error(inner.span, format!("cannot await non-future type '{t}'"));
                        Type::Int
                    }
                }
            }
            ExprKind::Try(inner) => {
                let t = self.check_expr(inner);
                match t {
                    Type::Tuple(ts) if ts.len() == 2 && ts[1] == Type::Error => ts[0].clone(),
                    Type::Error => {
                        self.diag.error(e.span, "try expects (T, error), not error alone");
                        Type::Error
                    }
                    other => {
                        self.diag.error(
                            e.span,
                            format!("try expects (T, error), got {other}"),
                        );
                        other
                    }
                }
            }
            ExprKind::OptionalChain(inner) => {
                let t = self.check_expr(inner);
                if matches!(t, Type::Optional(_)) {
                    t
                } else {
                    Type::Optional(Box::new(t))
                }
            }
            ExprKind::ForceUnwrap(inner) => {
                let t = self.check_expr(inner);
                match t {
                    Type::Optional(inner_ty) => *inner_ty,
                    Type::Error => {
                        self.diag.error(e.span, "use try or match for error, not !!");
                        Type::Error
                    }
                    other => {
                        self.diag
                            .error(e.span, format!("!! requires T?, got {other}"));
                        other
                    }
                }
            }
            ExprKind::Lambda { params, ret, body } => {
                let saved = self.current_fn_ret.clone();
                self.push();
                self.closure_boundaries.push(self.scopes.len() - 1);
                for p in params {
                    self.declare(&p.name, resolve_type_ast(&p.ty, self.db), false, e.span);
                }
                self.current_fn_ret = ret.as_ref().map(|t| resolve_type_ast(t, self.db)).unwrap_or(Type::Void);
                for s in body {
                    self.check_stmt(s);
                }
                self.closure_boundaries.pop();
                self.pop();
                self.current_fn_ret = saved;
                Type::Fn {
                    params: params.iter().map(|p| resolve_type_ast(&p.ty, self.db)).collect(),
                    ret: Box::new(ret.as_ref().map(|t| resolve_type_ast(t, self.db)).unwrap_or(Type::Void)),
                }
            }
        };
        self.set_ty(e.span, ty)
    }

    pub(super) fn int_lit_value(e: &Expr) -> Option<i64> {
        match &e.kind {
            ExprKind::Int(n) => Some(*n),
            ExprKind::Unary { op, expr } if *op == UnOp::Neg => {
                match &expr.kind {
                    ExprKind::Int(n) => Some(-*n),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /* SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the SFC
       intrinsic arms' argument readers. ident_call pre-checks every
       positional argument (check_expr at the call head), so the
       recorded expr_ty is the checked type; these helpers read it
       back and report the E-SFC arg-type mismatches at the call's
       span (the verbatim arms the golden suite pins). */
    pub(super) fn sfc_arg_ty(&self, args: &[Arg], i: usize) -> Type {
        args.get(i)
            .and_then(|a| {
                let e = match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                };
                self.db
                    .expr_ty
                    .get(&(e.span.file, e.span.start, e.span.end))
                    .cloned()
            })
            .unwrap_or(Type::Int)
    }

    pub(super) fn sfc_lit_arg(&self, args: &[Arg], i: usize) -> Option<i64> {
        args.get(i).and_then(|a| match a {
            Arg::Pos(e) => Self::int_lit_value(e),
            _ => None,
        })
    }

    pub(super) fn sfc_int_arg(&mut self, args: &[Arg], i: usize, op: &str, span: Span) {
        let t = self.sfc_arg_ty(args, i);
        if !t.is_fixed_int() && !matches!(t, Type::Int | Type::Any) {
            self.diag
                .error(span, format!("{op}'s argument {} must be an int, got {t}", i + 1));
        }
    }

    pub(super) fn sfc_morton_arg(&mut self, args: &[Arg], i: usize, op: &str, span: Span) {
        let t = self.sfc_arg_ty(args, i);
        if !matches!(t, Type::Morton(_, _)) {
            self.diag.error(
                span,
                format!(
                    "{op} operates on a morton list (morton list<T, dims=[n1, n2]>), got {t}"
                ),
            );
        }
    }

    pub(super) fn sfc_hilbert_arg(&mut self, args: &[Arg], i: usize, op: &str, span: Span) {
        let t = self.sfc_arg_ty(args, i);
        if !matches!(t, Type::Hilbert(_, _)) {
            self.diag
                .error(span, format!("{op} operates on a hilbert map<K, V>, got {t}"));
        }
    }

    /* SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the tape
       surface's arg discipline (the sfc_morton_arg precedent): the
       first argument of every tape op is the chronicle — the
       `tape<int>`-typed binding. */
    pub(super) fn tape_arg(&mut self, args: &[Arg], op: &str, span: Span) {
        let t = self.sfc_arg_ty(args, 0);
        if !matches!(t, Type::Tape(_)) {
            self.diag
                .error(span, format!("{op} operates on a tape (tape<int>), got {t}"));
        }
    }

    /* SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): THE TIER
       CLASSIFICATION — W2C §1.1's three-tier backbone + §38's E2
       (embeddability), as a PURE FUNCTION of the expression's
       origin. The final report §332's tier-parametric per-operation
       laws consume this:
         Tier G (1) — the ℤ[X] Z-set carrier: the state space IS the
           change space; deletions are −[x]; cancellative ⇒ embeds in
           the group world (the Grothendieck completion the Tier-L
           work priced). Origins: the zset_* constructors, an E1
           tape_delta(G) extern's results.
         Tier L (2) — the join-semilattice carriers (max/gset/lww):
           deltas are state-relative fragments via the mutator law;
           NO ⊖ (the Grothendieck triviality — x⊔x = x ⇒ [x] = 0).
           Origins: the lcell_* constructors, a tape_delta(L) extern.
         Tier O (None) — everything else: no delta-local maintenance
           law at any price (median(A) + dA does not determine
           median(A⊕dA) — DBSP's own negative result; the cell-probe
           barriers). The tape falls back to OPAQUE for O values
           (E2's honest fallback) and the delta kind is REFUSED.
       Classification inputs: the local origin table (the declared
       initializer — the lcell_globals discipline at function
       scope) and the direct-constructor/extern call shape. The
       runtime's KIND guard is the backstop (a re-typed binding
       classifies by origin here and fails on kind there). */
    pub(super) fn tape_delta_tier_of_expr(&self, e: &Expr) -> Option<i64> {
        match &e.kind {
            ExprKind::Ident(n) => {
                /* Only a Ptr-typed binding can hold a carrier: an
                   int-rebind of the same name must not inherit the
                   stale tier. */
                let is_ptr_binding = self
                    .lookup(n)
                    .map(|(t, _)| matches!(t, Type::Ptr))
                    .unwrap_or(false);
                if is_ptr_binding {
                    self.tape_local_tiers.get(n).copied()
                } else {
                    None
                }
            }
            ExprKind::Call { callee, .. } => {
                let ExprKind::Ident(f) = &callee.kind else { return None };
                if let Some(t) = self.db.extern_delta_tiers.get(f) {
                    return Some(*t);
                }
                match f.as_str() {
                    "zset_new" | "zset_copy" | "zset_delta" | "zset_apply" => Some(1),
                    "lcell_new" | "lcell_delta" | "lcell_apply" => Some(2),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub(super) fn check_bin(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) -> Type {
        let lt = self.check_expr(lhs);
        let rt = self.check_expr(rhs);
        match op {
            BinOp::Otherwise => {
                if let Some(inner) = lt.unwrap_optional() {
                    if inner != &rt && rt != Type::None {
                        self.diag.error(rhs.span, "otherwise type mismatch");
                    }
                    inner.clone()
                } else if lt == Type::None {
                    rt
                } else {
                    self.diag
                        .error(lhs.span, "otherwise requires a nullable left operand");
                    rt
                }
            }
            BinOp::And | BinOp::Or => {
                if lt != Type::Bool || rt != Type::Bool {
                    self.diag.error(lhs.span, "logical ops require bool");
                }
                Type::Bool
            }
            BinOp::Eq | BinOp::Ne => {
                if let (Type::Enum(a), Type::Enum(b)) = (&lt, &rt) {
                    if a != b {
                        self.diag.error(
                            lhs.span,
                            format!("cannot compare enums '{a}' and '{b}'"),
                        );
                    }
                }
                Type::Bool
            }
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                let float_mix = (lt == Type::Float && (matches!(rt, Type::Dec(_) | Type::Int) || rt.int_min_max().is_some()))
                    || (rt == Type::Float && (matches!(lt, Type::Dec(_) | Type::Int) || lt.int_min_max().is_some()));
                if lt != rt && !(lt.int_min_max().is_some() && rt.int_min_max().is_some()) && !float_mix {
                    self.diag.error(lhs.span, "comparison type mismatch");
                }
                Type::Bool
            }
            BinOp::Add if lt == Type::Str && rt == Type::Str => Type::Str,
            BinOp::In => {
                match (&lt, &rt) {
                    (elem, Type::List(el)) if **el == *elem || el.assignable_from(elem, &self.db.blueprints) => Type::Bool,
                    (Type::Str, Type::Str) => Type::Bool,
                    (elem, Type::Map(k, _)) if **k == *elem || k.assignable_from(elem, &self.db.blueprints) => Type::Bool,
                    _ => {
                        self.diag.error(
                            lhs.span,
                            format!("'in' requires elem in list<T>, substring in str, or key in map<K, V>, got {lt} and {rt}"),
                        );
                        Type::Bool
                    }
                }
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div if lt == Type::Float && rt == Type::Float => {
                Type::Float
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => {
                if lt == Type::Float || rt == Type::Float {
                    if lt != Type::Float || rt != Type::Float {
                        // allow Int literal / Dec promotion to float at type level
                        let lit_ok = (lt == Type::Float && (Self::int_lit_value(rhs).is_some() || matches!(rt, Type::Dec(_))))
                            || (rt == Type::Float && (Self::int_lit_value(lhs).is_some() || matches!(lt, Type::Dec(_))));
                        if !lit_ok {
                            self.diag.error(lhs.span, format!("float arithmetic on {lt} and {rt} (both must be float)"));
                        }
                    }
                    return Type::Float;
                }
                if lt != rt {
                    // mixed fixed-width ints: C-style promotion to int (i64)
                    if lt.int_min_max().is_some() && rt.int_min_max().is_some() {
                        return Type::Int;
                    }
                    // legacy int/byte mixing allowed
                    let legacy = matches!((&lt, &rt), (Type::Int, Type::Byte) | (Type::Byte, Type::Int));
                    // Int literal may mix with any fixed int if in range
                    let mut lit_mix = false;
                    if lt.is_fixed_int() && rt == Type::Int {
                        if let Some(n) = Self::int_lit_value(rhs) {
                            lit_mix = lt.int_range().map(|(lo, hi)| n >= lo && n <= hi).unwrap_or(true) && !(matches!(lt, Type::U64) && n < 0);
                            if !lit_mix {
                                self.diag.error(rhs.span, format!("integer {n} out of range for {lt}"));
                            }
                        }
                    } else if rt.is_fixed_int() && lt == Type::Int {
                        if let Some(n) = Self::int_lit_value(lhs) {
                            lit_mix = rt.int_range().map(|(lo, hi)| n >= lo && n <= hi).unwrap_or(true) && !(matches!(rt, Type::U64) && n < 0);
                            if !lit_mix {
                                self.diag.error(lhs.span, format!("integer {n} out of range for {rt}"));
                            }
                        }
                    }
                    if !legacy && !lit_mix {
                        // if one side is a plain Int literal and other is fixed, accept as fixed
                        let accept = (lt.is_fixed_int() && Self::int_lit_value(rhs).is_some())
                            || (rt.is_fixed_int() && Self::int_lit_value(lhs).is_some());
                        if !accept {
                            self.diag.error(lhs.span, format!("arithmetic on {lt} and {rt}"));
                        }
                    }
                    if lt.is_fixed_int() {
                        return lt;
                    }
                    if rt.is_fixed_int() {
                        return rt;
                    }
                }
                lt
            }
            BinOp::Shl | BinOp::Shr => {
                if !lt.is_fixed_int() {
                    self.diag.error(
                        lhs.span,
                        format!("shift target must be an integer, got {lt}"),
                    );
                }
                if !rt.is_fixed_int() {
                    self.diag.error(
                        rhs.span,
                        format!("shift amount must be an integer, got {rt}"),
                    );
                }
                lt
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => {
                let mut lt2 = lt.clone();
                let rt2 = rt.clone();
                // allow Int literal to take the fixed type of the other side
                if lt2 == Type::Int && rt2.is_fixed_int() && Self::int_lit_value(lhs).is_some() {
                    lt2 = rt2.clone();
                } else if rt2 == Type::Int && lt2.is_fixed_int() && Self::int_lit_value(rhs).is_some() {
                    // keep lt2
                }
                let ok = lt2.is_fixed_int() && (rt2.is_fixed_int() || rt2 == Type::Int);
                if !ok {
                    self.diag.error(
                        lhs.span,
                        format!("bitwise ops require integer types, got {lt} and {rt}"),
                    );
                }
                if lt != rt {
                    let lit_ok = (lt.is_fixed_int() && Self::int_lit_value(rhs).is_some())
                        || (rt.is_fixed_int() && Self::int_lit_value(lhs).is_some());
                    if !lit_ok {
                        self.diag.error(lhs.span, format!("bitwise on {lt} and {rt}"));
                    }
                }
                if lt.is_fixed_int() {
                    return lt;
                }
                if rt.is_fixed_int() {
                    return rt;
                }
                lt
            }
        }
    }

    /* SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the link
       intrinsics' checker surface (kills G1 §1 A2 → S4). The
       self-relative link system's runtime half: the block carriers
       (contiguous records with `link<T, u16>` fields — the
       self-contained slice of the spec's model), the position-checked
       encode/decode, relocate_node/relocate_range (the re-encode
       semantics + the constant-shift exemption), and the to_bytes
       sender-side scan. The checker validates the record type
       argument's layout (link fields, the ≤4 bound the runtime calls
       carry) and the static link-field ordinals; the ir.rs lowering
       reads the same layout and emits the runtime calls with the
       offsets, field names, target labels and source labels the
       verbatim E0801 diagnostics name. */
    pub(super) fn check_link_intrinsic(
        &mut self,
        n: &str,
        type_args: &[TypeAst],
        args: &[Arg],
        span: Span,
    ) -> Option<Type> {
        const LINK_INTRINSICS: [&str; 8] = [
            "link_block_new",
            "link_set",
            "link_get",
            "link_elem",
            "relocate_node",
            "relocate_range",
            "link_to_bytes",
            "link_to_bytes_raw",
        ];
        if !LINK_INTRINSICS.contains(&n) {
            return None;
        }
        let arity = match n {
            "link_block_new" => 1, // (count) — the size comes from the type
            "link_elem" => 2,     // (block, index)
            "link_get" => 3,      // (block, index, link-field ordinal)
            "relocate_node" => 4, // (src, si, dst, di)
            "relocate_range" | "link_to_bytes" | "link_to_bytes_raw" => 3,
            _ => 5, // link_set: (block, i, ordinal, tblock, ti)
        };
        if args.len() != arity {
            self.diag
                .error(span, format!("'{n}' expects {arity} args, got {}", args.len()));
            return Some(Type::Ptr);
        }
        let Some(ta) = type_args.first() else {
            self.diag.error(
                span,
                format!("'{n}' requires an explicit record type argument: {n}<Record>(...)"),
            );
            return Some(Type::Ptr);
        };
        let t = resolve_type_ast(ta, self.db);
        let Type::Record(rec) = &t else {
            self.diag.error(
                span,
                format!(
                    "'{n}' requires a record type argument (the link carriers are \
                     records with 'link<T, u16>' fields); got {t}"
                ),
            );
            return Some(Type::Ptr);
        };
        let links = self.db.link_fields_of(rec);
        if links.len() > 4 {
            self.diag.error(
                span,
                format!(
                    "record '{rec}' has {} link fields; the link intrinsics \
                     support at most 4 per record (the runtime calls carry a \
                     fixed offset/name window)",
                    links.len()
                ),
            );
            return Some(Type::Ptr);
        }
        // link_set/link_get name the link field by its 0-based ordinal
        // among the record's link fields — a static index, so the
        // lowering can emit the byte offset as an immediate.
        if n == "link_set" || n == "link_get" {
            let field_arg = match args.get(2) {
                Some(Arg::Pos(e)) => e,
                _ => {
                    self.diag.error(
                        span,
                        format!("'{n}''s link-field ordinal must be a positional integer literal"),
                    );
                    return Some(Type::Int);
                }
            };
            let Some(idx) = Self::int_lit_value(field_arg) else {
                self.diag.error(
                    field_arg.span,
                    format!(
                        "'{n}''s link-field ordinal must be an integer literal \
                         (0-based, among '{rec}''s link fields)"
                    ),
                );
                return Some(Type::Int);
            };
            if links.is_empty() {
                self.diag.error(
                    field_arg.span,
                    format!(
                        "record '{rec}' has no 'link<T, u16>' fields; there is no \
                         link field for '{n}' to name"
                    ),
                );
            } else if idx < 0 || idx as usize >= links.len() {
                self.diag.error(
                    field_arg.span,
                    format!(
                        "link-field ordinal {idx} out of range: record '{rec}' has \
                         {} link field(s)",
                        links.len()
                    ),
                );
            }
        }
        Some(match n {
            "link_block_new" | "link_elem" | "link_to_bytes" | "link_to_bytes_raw" => Type::Ptr,
            "link_get" => Type::Int,
            _ => Type::Void,
        })
    }

    pub(super) fn resolve_module_path(&self, base: &Expr) -> Option<(u32, String)> {
        let mut parts = Vec::new();
        let mut cur = base;
        loop {
            match &cur.kind {
                ExprKind::Ident(n) => {
                    parts.push(n.clone());
                    break;
                }
                ExprKind::Member { base: inner, name } => {
                    parts.push(name.clone());
                    cur = inner;
                }
                _ => return None,
            }
        }
        parts.reverse();
        let root = parts.first()?;
        if self.lookup(root).is_some()
            || self.db.blueprints.contains_key(root)
            || self.db.enums.contains_key(root)
        {
            return None;
        }
        let key = parts.join(".");
        self.imported_modules.get(&key).cloned()
    }

    pub(super) fn resolve_fn_value(&self, n: &str, _span: Span) -> Option<(String, FuncSig)> {
        if let Some(sig) = self.db.module_funcs.get(&(self.cur_file, n.to_string())).cloned() {
            return Some((format!("__mod_{}::{n}", self.cur_file), sig));
        }
        if let Some(defs) = self.db.fn_defs.get(n) {
            if defs.len() == 1 {
                let key = &defs[0].2;
                if let Some(sig) = self.db.funcs.get(key).cloned() {
                    return Some((key.clone(), sig));
                }
            } else if defs.len() > 1 {
                return None;
            }
        }
        self.db.funcs.get(n).cloned().map(|s| (n.to_string(), s))
    }

    pub(super) fn check_call(&mut self, callee: &Expr, type_args: &[TypeAst], args: &[Arg], span: Span) -> Type {
        if let ExprKind::Member { base, name } = &callee.kind {
            if let Some((target_file, mod_label)) = self.resolve_module_path(base) {
                for a in args {
                    match a {
                        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => {
                            self.check_expr(e);
                        }
                    }
                }
                let Some(sig) = self.db.module_funcs.get(&(target_file, name.clone())).cloned() else {
                    self.diag.error(span, format!("unknown function '{name}' in module '{mod_label}'"));
                    return Type::Void;
                };
                let mkey = format!("__mod_{target_file}::{name}");
                self.db.resolved_calls.insert((span.file, span.start, span.end), mkey.clone());
                self.check_arity(&sig, args, span);
                if self.db.fn_contracts.contains_key(&mkey) {
                    self.contract_check_call_site(&mkey, &sig, args, span);
                }
                if sig.is_extern {
                    self.check_extern_args(&sig, args, span);
                }
                return sig.ret;
            }
            // Static call: BlueprintName.static_method(...)
            if let ExprKind::Ident(bpname) = &base.kind {
                if self.lookup(bpname).is_none() && self.db.blueprints.contains_key(bpname) {
                    for a in args {
                        match a {
                            Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => {
                                self.check_expr(e);
                            }
                        }
                    }
                    let Some(sig) = self.blueprint_sig(bpname, name).cloned() else {
                        self.diag.error(span, format!("unknown method '{name}' on {bpname}"));
                        return Type::Void;
                    };
                    if !sig.is_static {
                        self.diag.error(span, format!("'{name}' is not static; call it on an instance"));
                        return sig.ret;
                    }
                    self.check_arity(&sig, args, span);
                    return sig.ret;
                }
                if self.lookup(bpname).is_none() && self.db.enums.contains_key(bpname) {
                    if let Some(variant_infos) = self.db.enum_variants.get(bpname).cloned() {
                        if let Some(var) = variant_infos.iter().find(|v| &v.name == name) {
                            if var.fields.len() != args.len() {
                                self.diag.error(
                                    span,
                                    format!(
                                        "enum variant '{bpname}.{name}' expects {} arguments, got {}",
                                        var.fields.len(),
                                        args.len()
                                    ),
                                );
                            } else {
                                for (i, a) in args.iter().enumerate() {
                                    let arg_expr = match a {
                                        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                                    };
                                    let at = self.check_expr(arg_expr);
                                    let expected_ty = &var.fields[i].1;
                                    if !expected_ty.assignable_from(&at, &self.db.blueprints) && expected_ty != &at {
                                        self.diag.error(
                                            arg_expr.span,
                                            format!(
                                                "argument {} for '{bpname}.{name}' expected {}, got {}",
                                                i + 1,
                                                expected_ty,
                                                at
                                            ),
                                        );
                                    }
                                }
                            }
                            return Type::Enum(bpname.clone());
                        }
                    }
                }
            }
            let bt = self.check_expr(base);
            for a in args {
                match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => {
                        self.check_expr(e);
                    }
                }
            }
            if matches!(bt, Type::List(_) | Type::Map(_, _)) {
                if matches!(name.as_str(), "push" | "push_ref" | "insert" | "clear" | "pop" | "truncate" | "remove") {
                    if let Some(root) = Self::root_var_of_expr(base) {
                        let borrower = self.borrowed.get(&root).map(|(b, _)| b.clone()).or_else(|| {
                            self.borrow_owner.iter().find(|(_, o)| *o == &root).map(|(b, _)| b.clone())
                        });
                        if let Some(borrower) = borrower {
                            self.diag.error(
                                span,
                                format!("cannot mutate '{root}' while borrowed by '{borrower}'"),
                            );
                        }
                        // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-1 Rule 1a
                        // step 1 / W2A §1.3 S6): growth on a path rooted at
                        // THIS function's own inout param records pushes(f, i)
                        // — the scc_accum_params seed. Growth is NOT an epoch
                        // tick (growth never invalidates refs, STRATA:75);
                        // this is the growth axis the shrinks-only summary
                        // missed (G1 A5a's hole).
                        if matches!(name.as_str(), "push" | "push_ref" | "insert") {
                            if let (Some(key), Some((_, idx))) = (
                                self.current_fn_key.clone(),
                                self.current_inout_params.iter().find(|(pn, _)| pn == &root),
                            ) {
                                self.db.fn_growth_seeds.entry(key).or_default().insert(*idx);
                            }
                            // SWARM RABBIT HOLE — Wave 8 (Impl-J): W2A
                            // §1.5 T-PUSH — the escape rule at the
                            // container store sites. push/insert store
                            // the argument into a cell of `root`'s
                            // container, so a ref-valued argument's
                            // target region must ⊑ₗ root's region
                            // (§4.1 P-I's RI invariant); a violation is
                            // E-ESCAPE. (push_ref's argument is the
                            // elem type — escape_check_store's type
                            // gate skips it; pool insert is
                            // handle/slot_gen tier, not ⊑ₗ.)
                            // Wave 8 (Impl-L): the GC-scoping companion
                            // (E-GC-IN-LANE, D0 gap #6) runs alongside —
                            // same container sites, category rule.
                            for a in args {
                                if let Arg::Pos(e) = a {
                                    self.escape_check_store(e, &root, e.span);
                                    self.gc_scoping_check_store(e, &root, e.span);
                                }
                            }
                        }
                    }
                }
            }
            if matches!(bt, Type::List(_)) && (name == "pop" || name == "clear" || name == "truncate") {
                if let Some(root) = Self::root_var_of_expr(base) {
                    let ep = self.list_epochs.entry(root).or_insert(0);
                    *ep += 1;
                }
            }
            let t = self.method_ret(base, &bt, name, args, span);
            if matches!(base.kind, ExprKind::OptionalChain(_))
                && !matches!(t, Type::Optional(_) | Type::Void)
            {
                return Type::Optional(Box::new(t));
            }
            return t;
        }
        if let ExprKind::Ident(n) = &callee.kind {
            if let Some(template) = self.db.fn_templates.get(n).cloned() {
                let mut effective_args = type_args.to_vec();
                if effective_args.is_empty() {
                    let type_param_names = template_param_names(&template.type_params);
                    let mut inferred: HashMap<String, TypeAst> = HashMap::new();
                    for (i, p) in template.params.iter().enumerate() {
                        if let Some(arg) = args.get(i) {
                            let arg_expr = match arg {
                                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                            };
                            let aty = self.check_expr(arg_expr);
                            infer_type_param(&p.ty, &aty, &type_param_names, &mut inferred);
                        }
                    }
                    for tp in &template.type_params {
                        if let Some(t) = inferred.get(&tp.name) {
                            effective_args.push(t.clone());
                        } else {
                            self.diag.error(
                                span,
                                format!("could not infer type argument for '{}' on '{}'", tp.name, n),
                            );
                            effective_args.push(TypeAst::Int);
                        }
                    }
                } else if effective_args.len() != template.type_params.len() {
                    self.diag.error(
                        span,
                        format!(
                            "generic function '{n}' expects {} type arguments, got {}",
                            template.type_params.len(),
                            effective_args.len()
                        ),
                    );
                }
                check_type_arg_bounds_fn(self.db, &template, &effective_args, span, self.diag);
                let mono = self.instantiate_fn(&template, &effective_args, span);
                self.db.resolved_calls.insert((span.file, span.start, span.end), mono.clone());
                self.db.resolved_calls.insert((callee.span.file, callee.span.start, callee.span.end), mono.clone());
                for a in args {
                    match a {
                        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => {
                            self.check_expr(e);
                        }
                    }
                }
                if let Some(sig) = self.db.funcs.get(&mono).cloned() {
                    self.check_arity(&sig, args, span);
                    return sig.ret;
                }
            }
            if n == "free" {
                if args.len() != 1 {
                    self.diag.error(span, "free expects 1 arg");
                    return Type::Void;
                }
                let arg = &args[0];
                let arg_expr = match arg {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                };
                if let Some(p_name) = Self::root_var_of_expr(arg_expr) {
                    if self.freed.contains(&p_name) {
                        self.diag.error(span, format!("double free of '{p_name}'"));
                        return Type::Void;
                    }
                    self.check_expr(arg_expr);
                    self.freed.insert(p_name.clone());
                    self.moved.insert(p_name, span);
                    return Type::Void;
                }
            }
            for a in args {
                match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => {
                        self.check_expr(e);
                    }
                }
            }
            if n == "pool_new" {
                if let Some(arg) = type_args.first() {
                    return Type::Pool(Box::new(resolve_type_ast(arg, self.db)));
                }
                return Type::Ptr;
            }
            // A5b (PRODUCTION_READY_UPGRADE): set_keys is the one set
            // builtin whose type depends on the call site — the list
            // element is the set's T, passed explicitly like pool_new's.
            if n == "set_keys" {
                if let Some(arg) = type_args.first() {
                    return Type::List(Box::new(resolve_type_ast(arg, self.db)));
                }
            }
            // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the link
            // intrinsics — the runtime half of the E0801 seam closure
            // (relocate_node / relocate_range / the to_bytes scan, plus
            // the block constructors the discipline's tests and
            // benchmarks drive). Recognized here (before ident_call)
            // because they all carry an explicit record type argument
            // whose layout the checker validates.
            if let Some(t) = self.check_link_intrinsic(n, type_args, args, span) {
                return t;
            }
            return self.ident_call(n, args, span);
        }
        let ct = self.check_expr(callee);
        for a in args {
            match a {
                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => {
                    self.check_expr(e);
                }
            }
        }
        match ct {
            Type::Fn { ret, params } => {
                if args.len() != params.len() {
                    self.diag.error(
                        span,
                        format!("function value expects {} args, got {}", params.len(), args.len()),
                    );
                }
                *ret
            }
            _ => Type::Void,
        }
    }

    pub(super) fn ident_call(&mut self, n: &str, args: &[Arg], span: Span) -> Type {
        // A function brought in by `use` (or declared in the file) shadows a
        // builtin of the same name, which is what lets the stdlib wrap
        // builtins like `sha256`.
        let resolved = if let Some(sig) = self.db.module_funcs.get(&(self.cur_file, n.to_string())).cloned() {
            Some((format!("__mod_{}::{n}", self.cur_file), sig))
        } else if let Some(defs) = self.db.fn_defs.get(n).cloned() {
            if defs.len() == 1 {
                let key = defs[0].2.clone();
                self.db.funcs.get(&key).cloned().map(|sig| (key, sig))
            } else if defs.len() > 1 {
                let mods: Vec<String> = defs.iter().map(|(_, m, _)| m.clone()).collect();
                self.diag.error(
                    span,
                    format!(
                        "ambiguous function '{n}' defined in modules {}; qualify with <module>.{n}()",
                        mods.join(" and ")
                    ),
                );
                return Type::Void;
            } else {
                None
            }
        } else {
            self.db.funcs.get(n).cloned().map(|sig| (n.to_string(), sig))
        };
        if let Some((key, sig)) = resolved {
            self.db.resolved_calls.insert((span.file, span.start, span.end), key.clone());
            self.check_arity(&sig, args, span);
            // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt
            // ε's call-site discharge walk — every requires atom of a
            // contracted callee is discharged, refuted, or degraded
            // HERE, per site (the caller's facts are the proof
            // context; a contracted fn with no requires atoms costs
            // nothing).
            if self.db.fn_contracts.contains_key(&key) {
                self.contract_check_call_site(&key, &sig, args, span);
            }
            if sig.is_extern {
                self.check_extern_args(&sig, args, span);
            }
            return sig.ret;
        }
        if let Some((min_args, max_args)) = builtin_arity(n) {
            let given = args.len();
            if given < min_args || given > max_args {
                if min_args == max_args {
                    self.diag.error(span, format!("builtin '{n}' expects {min_args} arguments, got {given}"));
                } else {
                    self.diag.error(span, format!("builtin '{n}' expects {min_args}..{max_args} arguments, got {given}"));
                }
                return Type::Void;
            }
        }
        match n {
            "print" | "printn" | "free" | "panic" | "well_trap" => Type::Void,
            "set" => {
                if args.len() != 2 {
                    self.diag.error(span, "set expects 2 args: set(ptr, value)");
                    return Type::Void;
                }
                if let (Some(Arg::Pos(p_expr)), Some(Arg::Pos(v_expr))) = (args.first(), args.get(1)) {
                    if let Some(root) = Self::root_var_of_expr(p_expr) {
                        if let Some((_, is_const)) = self.lookup(&root) {
                            if is_const {
                                self.diag.error(p_expr.span, format!("cannot mutate const '{root}' via pointer"));
                            }
                        }
                    }
                    if let ExprKind::Ident(ref n) = p_expr.kind {
                        if let Some(owner) = self.borrow_owner.get(n) {
                            if let Some((_, is_const)) = self.lookup(owner) {
                                if is_const {
                                    self.diag.error(p_expr.span, format!("cannot mutate const '{owner}' via pointer"));
                                }
                            }
                        }
                    }
                    let pt = self.db.expr_ty.get(&(p_expr.span.file, p_expr.span.start, p_expr.span.end)).cloned().unwrap_or(Type::Ptr);
                    let vt = self.db.expr_ty.get(&(v_expr.span.file, v_expr.span.start, v_expr.span.end)).cloned().unwrap_or(Type::Int);
                    match &pt {
                        Type::Ref(inner) | Type::Mut(inner) => {
                            let int_compat = matches!(**inner, Type::Byte | Type::Int | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32 | Type::U64)
                                && matches!(vt, Type::Byte | Type::Int | Type::I8 | Type::I16 | Type::I32 | Type::U8 | Type::U16 | Type::U32 | Type::U64);
                            if !inner.assignable_from(&vt, &self.db.blueprints) && !int_compat {
                                self.diag.error(v_expr.span, format!("cannot store {vt} into pointer to {inner}"));
                            }
                        }
                        Type::Ptr => {}
                        other => {
                            self.diag.error(p_expr.span, format!("set requires a ref<T>, mut<T>, or ptr, got {other}"));
                        }
                    }
                }
                Type::Void
            }
            "input" | "file_read" => Type::Str,
            "file_write" => Type::Bool,
            "file_read_ex" => Type::Tuple(vec![Type::Str, Type::Error]),
            "file_write_ex" | "file_append" | "file_delete" | "file_copy" | "file_move"
            | "file_mkdir" | "file_rmdir" => Type::Error,
            "file_exists" => Type::Bool,
            "file_list" => Type::Tuple(vec![Type::List(Box::new(Type::Str)), Type::Error]),
            "path_join" | "path_base" | "path_dir" | "path_ext" => Type::Str,
            "os_getenv" => Type::Optional(Box::new(Type::Str)),
            "os_exit" => Type::Void,
            "os_args" => Type::List(Box::new(Type::Str)),
            "os_exec" | "os_system" => Type::Tuple(vec![Type::Int, Type::Str, Type::Error]),
            "alloc" => Type::Ref(Box::new(Type::Byte)),
            "address" => {
                if let Some(Arg::Pos(e)) = args.first() {
                    Type::Ref(Box::new(self.db.expr_ty.get(&(e.span.file, e.span.start, e.span.end)).cloned().unwrap_or(Type::Int)))
                } else {
                    Type::Ref(Box::new(Type::Int))
                }
            }
            "value" => {
                if let Some(Arg::Pos(e)) = args.first() {
                    match self.db.expr_ty.get(&(e.span.file, e.span.start, e.span.end)) {
                        Some(Type::Ref(t)) => *t.clone(),
                        Some(Type::Mut(t)) => *t.clone(),
                        _ => Type::Int,
                    }
                } else {
                    Type::Int
                }
            }
            "error" => Type::Error,
            "json_parse" => Type::Tuple(vec![Type::Json, Type::Error]),
            "json_encode" => Type::Str,
            "json_object_new" | "json_array_new" | "json_bool_new" | "json_null_new"
            | "json_string_new" | "json_int_new" | "json_float_new" => Type::Json,
            "json_set" | "json_push" => Type::Void,
            "http_get" | "http_post" | "http_request" => Type::Tuple(vec![Type::Str, Type::Error]),
            "http_serve_once" => Type::Error,
            "time_now_ms" => Type::Int,
            "time_sleep_ms" => Type::Void,
            "time_format" => Type::Str,
            "sleep_async" => Type::Named("future".into()),
            "get_async" => Type::Named("future".into()),
            "future_data" => Type::Str,
            "tcp_listen" | "tcp_listen_any" => Type::Int,
            "tcp_local_port" => Type::Int,
            "tcp_connect" => Type::Int,
            "tcp_accept" => Type::Int,
            "tcp_read" => Type::Str,
            "tcp_write" => Type::Int,
            "tcp_close" => Type::Void,
            "select_read" => Type::Int,
            "bytearray_new" | "bytearray_slice" | "sb_new" => Type::Ptr,
            "sb_to_str" => Type::Str,
            "sb_len" => Type::Int,
            "sb_append" | "sb_append_str" | "sb_append_cstr" | "sb_append_int" | "sb_append_byte"
            | "sb_clear" => Type::Void,
            "bytearray_data" => Type::Ptr,
            "sha256" | "sha512" | "md5" | "hmac_sha256" => Type::Ptr,
            "digest_sha256" | "digest_sha512" | "digest_md5" | "digest_hmac_sha256" => Type::Ptr,
            "digest_crc32" | "digest_crc32_update" => Type::Int,
            "bytearray_len" | "bytearray_push" | "bytearray_get" | "bytearray_write_at"
            | "bytearray_find" | "bytearray_rfind" | "crc32" | "crc32_update" => Type::Int,
            "consttime_eq" => Type::Bool,
            "bytearray_reserve" | "bytearray_set" | "bytearray_clear" | "bytearray_fill"
            | "bytearray_truncate" | "bytearray_append_bytes" | "secure_zero" => Type::Void,
            "bytearray_append_str" => Type::Ptr,
            "gc_count" | "free_checked" | "check_live" | "alloc_size"
            | "alloc_live_count" | "alloc_freed_count" => Type::Int,
            "alloc_guard" => Type::Void,
            "gc_collect" | "gc_set_threshold" => Type::Void,
            "ptr_int" => Type::Int,
            "ptr_load" | "ptr_load_byte" => Type::Int,
            "ptr_alloc" | "int_ptr" => Type::Ptr,
            "ptr_load_f64" => Type::Float,
            "ptr_load_str" => Type::Str,
            "ptr_store" | "ptr_store_byte" | "ptr_store_str" | "ptr_free" => Type::Void,
            "ptr_store_f64" => Type::Void,
            "gemm_f64" | "fwht_f64" | "ntt_conv_i64" | "tmac_pack_ternary" | "tmac_gemv_f64" => Type::Void,
            "raw_load_u8" | "raw_load_i32" | "raw_load_u32" | "raw_load_i64"
            | "wasm_mem_size" | "wasm_mem_grow" => Type::Int,
            "raw_load_ptr" | "wasm_heap_base" | "raw_tls_lanes" | "str_data_ptr"
            | "sn_clos_fn" | "sn_clos_env" => Type::Ptr,
            "str_from_bytes" => Type::Str,
            "raw_store_u8" | "raw_store_i32" | "raw_store_i64" | "raw_store_ptr"
            | "raw_mem_copy" | "raw_mem_fill" | "raw_init_globals" => Type::Void,
            "any_box" => Type::Any,
            "select" => {
                if args.len() < 2 || args.len() > 3 {
                    self.diag.error(span, "select expects (chan, chan[, timeout_ms])");
                }
                // chan-typed args required
                for a in args {
                    if let Arg::Pos(e) = a {
                        if let Some(t) = self.db.expr_ty.get(&(e.span.file, e.span.start, e.span.end)) {
                            if !matches!(t, Type::Chan(_) | Type::Int) {
                                self.diag.error(e.span, format!("select arg must be chan<T> or int timeout, got {t}"));
                            }
                        }
                    }
                }
                Type::Int
            }
            "hton16" | "ntoh16" | "swap16" => Type::U16,
            "hton32" | "ntoh32" | "swap32" => Type::U32,
            "hton64" | "ntoh64" | "swap64" => Type::U64,
            "lane_alloc" | "lane_save" | "pool_new" => Type::Ptr,
            "lane_restore" | "lane_freeze" | "lane_unfreeze" => Type::Void,
            // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
            // E0803.3 gate on the intrinsic forms (`pool_set(gp, h, v)`
            // / `pool_remove(gp, h)`) — the pool is the first
            // argument's root, exactly like the pool_insert arm above.
            "pool_set" | "pool_remove" => {
                if let Some(Arg::Pos(p_expr)) = args.first() {
                    self.check_global_pool_mutation(
                        p_expr,
                        if n == "pool_set" { "set" } else { "remove" },
                        span,
                    );
                }
                Type::Void
            }
            "lane_used" | "pool_len" => Type::Int,
            "pool_is_valid" => Type::Bool,
            /* Tier-G Z-set builtins (SWARM RABBIT HOLE, P5 slice 1; W2C §1.1).
               zset_merge mutates dst; zset_add/zset_remove mutate the Z-set's
               coefficients (count += delta / count -= delta, O(1)/key). */
            "zset_new" | "zset_copy" | "zset_delta" | "zset_apply" => Type::Ptr,
            "zset_keys" => Type::List(Box::new(Type::Int)),
            "zset_add" | "zset_remove" | "zset_merge" | "zset_set_prune" => Type::Void,
            "zset_count" | "zset_total" | "zset_len" => Type::Int,
            /* A5b (PRODUCTION_READY_UPGRADE): the std.set builtins.
               set_keys with an explicit <T> is typed at the call site
               above; the bare form is an honest error. */
            "set_new" => Type::Ptr,
            "set_add" => Type::Void,
            "set_has" | "set_remove" => Type::Bool,
            "set_len" => Type::Int,
            "set_keys" => {
                self.diag.error(
                    span,
                    "set_keys needs an explicit element type: set_keys<T>(raw)",
                );
                Type::List(Box::new(Type::Int))
            }
            /* Tier-L join-semilattice builtins (SWARM RABBIT HOLE, Wave 9,
               Impl-M; W2C §1.1 Tier L; final report §8.1). lcell_merge
               mutates dst; lcell_inflate is the ONLY mutator on the L
               surface (values only inflate). Carrier confusion between
               two cells is invisible here (the surface type is an untyped
               ptr) and is fail-fast policed at runtime [E-LKIND]. */
            "lcell_new" | "lcell_delta" | "lcell_apply" => Type::Ptr,
            /* SWARM RABBIT HOLE — Wave 13 (Impl-R): the E-R1
               MERGE-POSITION RULE — Rule R1's static arm (W2B §4.3:
               "capture legal only if every fallback merge into c is
               HB-before the capture or after J(W)"). The provable arm
               is program-order-before: a fallback merge
               (lcell_inflate — the S1 payload application; lcell_merge
               — the join) into a SEAM cell is legal only when every
               wave claiming that cell sits textually LATER in the
               SAME function. The "after J(W)" arm is deliberately
               NOT implemented: lexical order cannot prove it (a
               textually-later merge can sit BETWEEN two J(W)s when
               the capture is loop-shaped — the exact
               conditional-determinism window R1 exists to close),
               and a cross-function merge's order is unknowable.
               Mixed use without proof ⇒ conditional determinism ⇒
               the checked refusal, fired at the merge. In-wave
               merges are the E0812 walk's jurisdiction (the J0
               immediate-merge arm), so this rule is fallback-only. */
            "lcell_inflate" | "lcell_merge" => {
                if self.wave_depth == 0 {
                    if let Some(Arg::Pos(e)) = args.first() {
                        if let ExprKind::Ident(n) = &e.kind {
                            if self.db.lcell_globals.contains_key(n) {
                                let cur_fn = self.current_fn_key.clone();
                                let mut violating = false;
                                if let Some(claims) = self.db.wave_claims.get(n) {
                                    for (fnk, wspan) in claims {
                                        let same_fn_later =
                                            Some(fnk.as_str()) == cur_fn.as_deref()
                                                && wspan.start > span.start;
                                        if !same_fn_later {
                                            violating = true;
                                            break;
                                        }
                                    }
                                }
                                if violating {
                                    self.diag.error(
                                        span,
                                        format!(
                                            "E-R1: capture of '{n}' is not R1-quiescent: a \
                                             fallback merge into '{n}' is not HB-before this \
                                             wave — determinism would be conditional; make \
                                             the merge program-order-before the wave, or use \
                                             contrib-only [E-R1]"
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
                Type::Void
            }
            /* SWARM RABBIT HOLE — Wave 13 (Impl-R): the wave seam's
               TYPED READ-MODE SURFACE (W2B §3 — "the mode is in the
               type"). read_W: the frozen capture's readout (wave
               bodies only — the deterministic read mode). contrib:
               stage the payload pair (a,b) — exactly an lcell_inflate
               offer — into the enclosing wave's J(W) (wave bodies
               only). read_J: the fold-valued readout, legal only
               where J(W) provably happened (the joined-credit
               discipline); lowered to the same sn_lcell_value the
               fallback read uses — the MODE is the checked temporal
               claim, the value is the fold. */
            "read_W" => {
                if self.wave_depth == 0 {
                    self.diag.error(
                        span,
                        "E-R1: read_W reads the frozen capture of an enclosing wave; \
                         there is no enclosing wave here — use lcell_value (read_S: \
                         defined + session-monotone, schedule-dependent) [E-R1]",
                    );
                }
                self.wave_seam_arg(args, "read_W");
                Type::Int
            }
            "contrib" => {
                if self.wave_depth == 0 {
                    self.diag.error(
                        span,
                        "E-R1: contrib stages a payload into the enclosing wave's \
                         join (J(W)); there is no enclosing wave here — use the \
                         fallback ops (lcell_inflate / lcell_merge, the S1 path) \
                         [E-R1]",
                    );
                }
                self.wave_seam_arg(args, "contrib");
                Type::Void
            }
            "read_J" => {
                if let Some(name) = self.wave_seam_arg(args, "read_J") {
                    if !self.joined_has(&name) {
                        self.diag.error(
                            span,
                            format!(
                                "E-R1: read_J requires J(W) to have happened — \
                                 '{name}' has no wave joined at this point; the value \
                                 is not yet fold-valued; use lcell_value (read_S) [E-R1]"
                            ),
                        );
                    }
                }
                Type::Int
            }
            "lcell_len" | "lcell_value" | "lcell_carrier" => Type::Int,
            "lcell_has" => Type::Bool,
            /* THE (L, exact) REJECTION — the Grothendieck argument as a
               checked compile error. Tier L's merge operator is
               idempotent (x⊔x = x), and the Grothendieck completion of
               an idempotent operator is trivial: in the group of
               fractions [x] = [x⊔x] − [x] = 0, so the only
               group-embeddable join-semilattice is the trivial carrier.
               ⊖ therefore does not exist on the Tier-L surface, and the
               exact-retraction capability declared via lcell_retract is
               ALWAYS rejected — retraction on Tier L is tombstoned or
               none, never exact (W2C §1.1; final report §8.1's compile-
               time rejection list). The name is RECOGNIZED (a named,
               checked diagnostic — not "unknown function"), and no IR
               lowering exists for it, so the runtime never sees it. */
            "lcell_retract" => {
                self.diag.error(
                    span,
                    "exact retraction on a Tier-L join-semilattice is impossible \
                     (the merge operator is non-embeddable: x⊔x = x ⇒ [x] = 0 — \
                     Grothendieck triviality; retraction on Tier L is tombstoned \
                     or none, never exact); use a Tier-G Z-set (zset_*) for exact \
                     retraction [E-LRET]",
                );
                Type::Void
            }
            /* THE SALT-ζ ADMISSION CHECKER (E-ZADM) — the convergence
               theorem's sufficient condition made executable (SWARM
               RABBIT HOLE, Wave 9, Impl-N; W2C §3.3–§3.5).
               THEOREM (convergence): a MONOTONE body (in the recursive
               variable) over a FINITE-HEIGHT per-key lattice ⇒ the
               δ₀/∫ bracket terminates in ≤ height rounds at the LEAST
               fixpoint (Knaster–Tarski; Cousot–Cousot Pacific J. Math.
               82(1) 1979). Both premises are REQUIRED — monotone alone
               is not enough (counting-through-recursion is monotone
               and diverges on the infinite-height carrier), and
               finite-height alone is not enough (negation-through-
               recursion oscillates on any carrier). ADMISSION IS
               UNDECIDABLE IN GENERAL — the check below is the
               SUFFICIENT CONDITION priced at expressiveness ("arbitrary
               SQL/Datalog" shrinks to the stratified-monotone fragment),
               mandatory per the mandate's no-handwaving rule (W2C §3.5:
               refusals are compile-time errors, never silent
               divergence). HONEST SCOPE: the surface has no user-
               defined fixpoint bodies yet, so the check is per-mode on
               the built-in body; a user-body certifier (the Propel-
               style checked-not-proven class, W2C §6.4) is a later
               slice.
               ADMITTED — zfix_new (transitive closure reach(a) :-
               edge(a,b), reach(b)): the body is monotone in the
               recursive variable, and the carrier is presence {0,1}
               over the keys of the FINITE edge universe (sets over a
               finite universe qualify; ℤ-valued recursion through the
               recursive variable does not). ADMITTED — zfix_new_l (the
               Tier-L GSET-closure variant): Tier-L carriers qualify BY
               CONSTRUCTION (W2C §3.3's admission rule — the premise
               Impl-M's SnLCell landed). REJECTED, always, with the
               divergence class named: zfix_count and zfix_negate below
               — recognized intrinsics in the E-LRET shape (a named,
               checked diagnostic; no IR lowering, no runtime fn). */
            "zfix_new" | "zfix_new_l" | "zfix_state" => Type::Ptr,
            "zfix_round" | "zfix_run" | "zfix_rounds" | "zfix_len" | "zfix_probes" => Type::Int,
            "zfix_has" | "zfix_quiescent_g" | "zfix_quiescent_l" => Type::Bool,
            /* DIVERGENCE CLASS 1 — counting-through-recursion
               (r(a) :- r(a) with seed 1, generalized to r(a) += incr
               every round): monotone, but the per-key carrier is ℤ —
               INFINITE height — so the convergence theorem's premise
               fails and the bracket would never quiesce. ALWAYS
               REJECTED (W2C §3.3's first named divergence class). */
            "zfix_count" => {
                self.diag.error(
                    span,
                    "fixpoint body diverges: counting-through-recursion — \
                     the body increments a ℤ-valued count through the recursive \
                     variable each round, so the per-key carrier has infinite \
                     height and the convergence theorem's premise fails \
                     (monotone ≠ finite-height, both required); the bracket \
                     would never quiesce [E-ZADM]",
                );
                Type::Void
            }
            /* DIVERGENCE CLASS 2 — negation-through-recursion
               (μy. 1⊖y): ⊖/negation through the recursive variable
               makes the body NON-MONOTONE, so Knaster–Tarski does not
               apply and the iterates oscillate. The failure is the
               non-monotone BODY, tier-orthogonal (1⊖y is group
               arithmetic — no carrier choice repairs it). ALWAYS
               REJECTED (W2C §3.3's second named divergence class). */
            "zfix_negate" => {
                self.diag.error(
                    span,
                    "fixpoint body diverges: negation-through-recursion — \
                     the body applies ⊖/negation through the recursive variable, \
                     so it is NOT monotone in the recursive variable and \
                     Knaster–Tarski does not apply (μy. 1⊖y oscillates; the \
                     failure is the non-monotone body, tier-orthogonal) [E-ZADM]",
                );
                Type::Void
            }
            /* SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the
               SFC layouts' intrinsic arms (A2 §2.4's decision table,
               executable). morton list<T, dims=[n1, n2]> — tensor
               iteration with per-element indexed access: the
               constructors carry the dims as literals (the dims are
               in the type; the declaration arm cross-checks
               agreement), the coordinate ops are bounds-checked at
               runtime ([E-SFC], fail-fast), and the pure index
               arithmetic (morton_index/x/y) is the feature-dispatched
               interleave (C2.8). hilbert map<int, int> — range
               queries: the Butz/Skilling key (hilbert_code/dx/dy,
               Θ(k), no LUT), the append-in-key-order insert (the
               sorted lane IS the index), the binary-search point
               lookup, and the segment-advance box iterator
               (hilbert_box_first/next — the explicit slice-1 form of
               the FUR-Hilbert lowering shape). */
            "morton_new" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("morton_new expects 2 args (d1, d2), got {}", args.len()));
                    return Type::Morton(Box::new(Type::Int), vec![8, 8]);
                }
                let dims = match (self.sfc_lit_arg(args, 0), self.sfc_lit_arg(args, 1)) {
                    (Some(d1), Some(d2)) => vec![d1, d2],
                    _ => {
                        self.diag.error(
                            span,
                            "morton_new's dims must be integer literals — the dims \
                             are part of the type (morton list<T, dims=[n1, n2]>) \
                             and the power-of-two rule is a compile-time fact",
                        );
                        return Type::Morton(Box::new(Type::Int), vec![8, 8]);
                    }
                };
                check_sfc_type(&Type::Morton(Box::new(Type::Int), dims.clone()), span, &mut self.diag);
                Type::Morton(Box::new(Type::Int), dims)
            }
            "morton_from_lex" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("morton_from_lex expects 3 args (src, d1, d2), got {}", args.len()));
                    return Type::Morton(Box::new(Type::Int), vec![8, 8]);
                }
                let st = self.sfc_arg_ty(args, 0);
                if !matches!(&st, Type::List(e) if e.is_fixed_int() || matches!(**e, Type::Any)) {
                    self.diag.error(
                        span,
                        format!("morton_from_lex's source must be a list<int> (the lexicographic row-major twin), got {st}"),
                    );
                }
                let dims = match (self.sfc_lit_arg(args, 1), self.sfc_lit_arg(args, 2)) {
                    (Some(d1), Some(d2)) => vec![d1, d2],
                    _ => {
                        self.diag.error(
                            span,
                            "morton_from_lex's dims must be integer literals — the dims are part of the type",
                        );
                        return Type::Morton(Box::new(Type::Int), vec![8, 8]);
                    }
                };
                check_sfc_type(&Type::Morton(Box::new(Type::Int), dims.clone()), span, &mut self.diag);
                Type::Morton(Box::new(Type::Int), dims)
            }
            "morton_from_bytes" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("morton_from_bytes expects 3 args (bytes, d1, d2), got {}", args.len()));
                    return Type::Morton(Box::new(Type::Int), vec![8, 8]);
                }
                let st = self.sfc_arg_ty(args, 0);
                if !matches!(st, Type::Ptr | Type::Any) {
                    self.diag.error(
                        span,
                        format!("morton_from_bytes expects the to_bytes blob (a ptr), got {st}"),
                    );
                }
                let dims = match (self.sfc_lit_arg(args, 1), self.sfc_lit_arg(args, 2)) {
                    (Some(d1), Some(d2)) => vec![d1, d2],
                    _ => {
                        self.diag.error(
                            span,
                            "morton_from_bytes's dims must be integer literals — the dims are part of the type (the runtime checks the blob's header agrees)",
                        );
                        return Type::Morton(Box::new(Type::Int), vec![8, 8]);
                    }
                };
                Type::Morton(Box::new(Type::Int), dims)
            }
            "morton_get" | "morton_set" => {
                self.sfc_morton_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                self.sfc_int_arg(args, 2, n, span);
                if n == "morton_set" {
                    if args.len() != 4 {
                        self.diag.error(span, format!("morton_set expects 4 args (m, i, j, v), got {}", args.len()));
                    }
                    Type::Void
                } else {
                    if args.len() != 3 {
                        self.diag.error(span, format!("morton_get expects 3 args (m, i, j), got {}", args.len()));
                    }
                    Type::Int
                }
            }
            "morton_index" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("morton_index expects 2 args (i, j), got {}", args.len()));
                }
                self.sfc_int_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                Type::Int
            }
            "morton_x" | "morton_y" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("{n} expects 1 arg (the code), got {}", args.len()));
                }
                self.sfc_int_arg(args, 0, n, span);
                Type::Int
            }
            "morton_len" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("morton_len expects 1 arg (m), got {}", args.len()));
                }
                self.sfc_morton_arg(args, 0, n, span);
                Type::Int
            }
            "morton_scan_get" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("morton_scan_get expects 2 args (m, k), got {}", args.len()));
                }
                self.sfc_morton_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                Type::Int
            }
            "morton_to_bytes" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("morton_to_bytes expects 1 arg (m), got {}", args.len()));
                }
                self.sfc_morton_arg(args, 0, n, span);
                Type::Ptr
            }
            "hilbert_new" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("hilbert_new expects 1 arg (the order k), got {}", args.len()));
                    return Type::Hilbert(Box::new(Type::Int), Box::new(Type::Int));
                }
                match self.sfc_lit_arg(args, 0) {
                    Some(k) if (1..=31).contains(&k) => {}
                    Some(_) => {
                        self.diag.error(
                            span,
                            "hilbert_new's order k must be in 1..=31 (the d=2 grid \
                             side is 2^k and the code must fit the 62-bit space)",
                        );
                    }
                    None => {
                        self.diag.error(
                            span,
                            "hilbert_new's order k must be an integer literal (the grid side 2^k is a compile-time fact)",
                        );
                    }
                }
                Type::Hilbert(Box::new(Type::Int), Box::new(Type::Int))
            }
            "hilbert_code" | "hilbert_dx" | "hilbert_dy" => {
                let want = if n == "hilbert_code" { 3 } else { 2 };
                if args.len() != want {
                    self.diag.error(span, format!("{n} expects {want} int args, got {}", args.len()));
                }
                for i in 0..want {
                    self.sfc_int_arg(args, i, n, span);
                }
                Type::Int
            }
            "hilbert_insert" => {
                if args.len() != 4 {
                    self.diag.error(span, format!("hilbert_insert expects 4 args (h, x, y, v), got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                self.sfc_int_arg(args, 2, n, span);
                self.sfc_int_arg(args, 3, n, span);
                Type::Void
            }
            "hilbert_get" | "hilbert_has" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("{n} expects 3 args (h, x, y), got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                self.sfc_int_arg(args, 2, n, span);
                if n == "hilbert_get" { Type::Int } else { Type::Bool }
            }
            "hilbert_len" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("hilbert_len expects 1 arg (h), got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                Type::Int
            }
            "hilbert_entry_key" | "hilbert_entry_x" | "hilbert_entry_y" | "hilbert_entry_val" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("{n} expects 2 args (h, idx), got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                Type::Int
            }
            "hilbert_box_first" | "hilbert_box_next" => {
                let want = if n == "hilbert_box_first" { 5 } else { 6 };
                if args.len() != want {
                    self.diag.error(span, format!("{n} expects {want} args, got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                for i in 1..want {
                    self.sfc_int_arg(args, i, n, span);
                }
                Type::Int
            }
            /* The dispatch readout (C2.8's honest self-report): 0 =
               the software shift-or path (this AArch64 machine), 1 =
               BMI2 PDEP/PEXT. */
            "morton_new_padded" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("morton_new_padded expects 2 args (d1, d2), got {}", args.len()));
                }
                self.sfc_int_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                Type::Morton(Box::new(Type::Int), Vec::new())
            }
            "morton_from_lex_padded" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("morton_from_lex_padded expects 3 args (src, d1, d2), got {}", args.len()));
                }
                let st = self.sfc_arg_ty(args, 0);
                if !matches!(&st, Type::List(e) if e.is_fixed_int() || matches!(**e, Type::Any)) {
                    self.diag.error(span, format!("morton_from_lex_padded arg 1 must be list<int>, got {st}"));
                }
                self.sfc_int_arg(args, 1, n, span);
                self.sfc_int_arg(args, 2, n, span);
                Type::Morton(Box::new(Type::Int), Vec::new())
            }
            "morton_from_bytes_padded" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("morton_from_bytes_padded expects 3 args (bytes, d1, d2), got {}", args.len()));
                }
                let st = self.sfc_arg_ty(args, 0);
                if !matches!(st, Type::Ptr | Type::Any) {
                    self.diag.error(span, format!("morton_from_bytes_padded arg 1 must be a to_bytes blob (ptr), got {st}"));
                }
                self.sfc_int_arg(args, 1, n, span);
                self.sfc_int_arg(args, 2, n, span);
                Type::Morton(Box::new(Type::Int), Vec::new())
            }
            "morton_logical_len" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("morton_logical_len expects 1 arg (m), got {}", args.len()));
                }
                self.sfc_morton_arg(args, 0, n, span);
                Type::Int
            }
            "hilbert_insert_unordered" => {
                if args.len() != 4 {
                    self.diag.error(span, format!("hilbert_insert_unordered expects 4 args (h, x, y, v), got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                self.sfc_int_arg(args, 2, n, span);
                self.sfc_int_arg(args, 3, n, span);
                Type::Void
            }
            "hilbert_rebuild" | "hilbert_epoch" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("{n} expects 1 arg (h), got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                Type::Int
            }
            "hilbert_is_dirty" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("hilbert_is_dirty expects 1 arg (h), got {}", args.len()));
                }
                self.sfc_hilbert_arg(args, 0, n, span);
                Type::Bool
            }
            "sfc_path" => Type::Int,
            "wave_stream_new" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("wave_stream_new expects 1 arg (ntiles), got {}", args.len()));
                }
                self.sfc_int_arg(args, 0, n, span);
                Type::Ptr
            }
            "wave_emit" => {
                if args.len() != 5 {
                    self.diag.error(span, format!("wave_emit expects 5 args (stream, tid, seq, a, b), got {}", args.len()));
                }
                for i in 1..5 { self.sfc_int_arg(args, i, n, span); }
                Type::Void
            }
            "wave_stream_len" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("wave_stream_len expects 1 arg (stream), got {}", args.len()));
                }
                Type::Int
            }
            "wave_stream_drain_a" | "wave_stream_drain_b" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("{n} expects 1 arg (stream), got {}", args.len()));
                }
                Type::List(Box::new(Type::Int))
            }
            "wave_stream_free" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("wave_stream_free expects 1 arg (stream), got {}", args.len()));
                }
                Type::Void
            }
            "morton3_index" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("morton3_index expects 3 args (x, y, z), got {}", args.len()));
                }
                for i in 0..3 { self.sfc_int_arg(args, i, n, span); }
                Type::Int
            }
            "morton3_x" | "morton3_y" | "morton3_z" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("{n} expects 1 arg (c), got {}", args.len()));
                }
                self.sfc_int_arg(args, 0, n, span);
                Type::Int
            }
            "morton3_new" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("morton3_new expects 3 args (d1, d2, d3), got {}", args.len()));
                }
                for i in 0..3 { self.sfc_int_arg(args, i, n, span); }
                Type::Ptr
            }
            "morton3_get" => {
                if args.len() != 4 {
                    self.diag.error(span, format!("morton3_get expects 4 args (m, x, y, z), got {}", args.len()));
                }
                for i in 1..4 { self.sfc_int_arg(args, i, n, span); }
                Type::Int
            }
            "morton3_set" => {
                if args.len() != 5 {
                    self.diag.error(span, format!("morton3_set expects 5 args (m, x, y, z, v), got {}", args.len()));
                }
                for i in 1..5 { self.sfc_int_arg(args, i, n, span); }
                Type::Void
            }
            "morton3_len" | "morton3_logical_len" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("{n} expects 1 arg (m), got {}", args.len()));
                }
                Type::Int
            }
            "morton3_scan_get" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("morton3_scan_get expects 2 args (m, k), got {}", args.len()));
                }
                self.sfc_int_arg(args, 1, n, span);
                Type::Int
            }
            "hilbert_nd_code" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("hilbert_nd_code expects 2 args (coords, k), got {}", args.len()));
                }
                let st = self.sfc_arg_ty(args, 0);
                if !matches!(&st, Type::List(e) if e.is_fixed_int() || matches!(**e, Type::Any)) {
                    self.diag.error(span, format!("hilbert_nd_code arg 1 must be list<int>, got {st}"));
                }
                self.sfc_int_arg(args, 1, n, span);
                Type::Int
            }
            "hilbert_nd_decode" => {
                if args.len() != 3 {
                    self.diag.error(span, format!("hilbert_nd_decode expects 3 args (code, dims, k), got {}", args.len()));
                }
                for i in 0..3 { self.sfc_int_arg(args, i, n, span); }
                Type::List(Box::new(Type::Int))
            }
            "hilbert3_code" => {
                if args.len() != 4 {
                    self.diag.error(span, format!("hilbert3_code expects 4 args (x, y, z, k), got {}", args.len()));
                }
                for i in 0..4 { self.sfc_int_arg(args, i, n, span); }
                Type::Int
            }
            "hilbert3_dx" | "hilbert3_dy" | "hilbert3_dz" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("{n} expects 2 args (c, k), got {}", args.len()));
                }
                self.sfc_int_arg(args, 0, n, span);
                self.sfc_int_arg(args, 1, n, span);
                Type::Int
            }
            "hilbert3_new" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("hilbert3_new expects 1 arg (k), got {}", args.len()));
                }
                self.sfc_int_arg(args, 0, n, span);
                Type::Ptr
            }
            "hilbert3_insert" | "hilbert3_insert_unordered" => {
                if args.len() != 5 {
                    self.diag.error(span, format!("{n} expects 5 args (h, x, y, z, v), got {}", args.len()));
                }
                for i in 1..5 { self.sfc_int_arg(args, i, n, span); }
                Type::Void
            }
            "hilbert3_rebuild" | "hilbert3_epoch" | "hilbert3_len" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("{n} expects 1 arg (h), got {}", args.len()));
                }
                Type::Int
            }
            "hilbert3_is_dirty" => {
                if args.len() != 1 {
                    self.diag.error(span, format!("hilbert3_is_dirty expects 1 arg (h), got {}", args.len()));
                }
                Type::Bool
            }
            "hilbert3_get" => {
                if args.len() != 4 {
                    self.diag.error(span, format!("hilbert3_get expects 4 args (h, x, y, z), got {}", args.len()));
                }
                for i in 1..4 { self.sfc_int_arg(args, i, n, span); }
                Type::Int
            }
            "hilbert3_has" => {
                if args.len() != 4 {
                    self.diag.error(span, format!("hilbert3_has expects 4 args (h, x, y, z), got {}", args.len()));
                }
                for i in 1..4 { self.sfc_int_arg(args, i, n, span); }
                Type::Bool
            }
            "hilbert3_entry_key" | "hilbert3_entry_x" | "hilbert3_entry_y"
            | "hilbert3_entry_z" | "hilbert3_entry_val" => {
                if args.len() != 2 {
                    self.diag.error(span, format!("{n} expects 2 args (h, idx), got {}", args.len()));
                }
                self.sfc_int_arg(args, 1, n, span);
                Type::Int
            }
            "hilbert3_box_first" | "hilbert3_box_next" => {
                let want = if n == "hilbert3_box_first" { 7 } else { 8 };
                if args.len() != want {
                    self.diag.error(span, format!("{n} expects {want} args, got {}", args.len()));
                }
                for i in 1..want { self.sfc_int_arg(args, i, n, span); }
                Type::Int
            }
            /* SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta):
               THE TAPE — W2C's P5↔P2 elevation plan made executable
               (§36–§38; §48 item 4: "tape record kinds for deltas —
               a P2-sanctioned record kind, like wave's"). The
               append-only δ₀-chronicle over int64 payloads with
               THREE record kinds (0=opaque, 1=delta, 2=checkpoint):
                 opaque      — the free-monoid baseline (§36): raw
                               payloads, no algebra, no law;
                 delta       — the (prev → next) carrier pair: the
                               change is derived and the
                               TIER-PARAMETRIC LAW is checked at
                               this boundary (the effect boundary —
                               §332's per-operation laws: G checks
                               ILC's a⊕(b⊖a)=b on total ⊕/⊖; L
                               checks the mutator law X ⊔ m^δ(X) =
                               m(X) and surfaces NO ⊖ — the E-LRET
                               precedent; O checks NOTHING — the
                               kind is REFUSED, E2's honest
                               fallback to opaque);
                 checkpoint  — the carrier state snapshot; replay
                               re-integrates from the LAST one
                               (§36's shape).
               THE BOUNDARY RULE (one tape, one ledger — the P2↔wave
               boundary rule extended to P5, §4's E4): the whole tape
               surface is refused inside a wave body. */
            "tape_new" => {
                if args.len() != 1 {
                    self.diag.error(
                        span,
                        format!(
                            "E-TAPE: tape_new expects 1 arg (the chronicle's \
                             name), got {} [E-TAPE]",
                            args.len()
                        ),
                    );
                }
                Type::Tape(Box::new(Type::Int))
            }
            "tape_record" => {
                self.tape_arg(args, "tape_record", span);
                if self.wave_depth > 0 {
                    self.diag.error(
                        span,
                        "E-TAPE-WAVE: a tape op cannot cross a wave body — one tape, \
                         one ledger: the P2↔wave boundary rule (E0812's bracket, \
                         NI(ii) 'ports don't escape') extended to P5 (W2C §4); the \
                         wave stages its own effects (contrib → J(W)) and the tape's \
                         chronicle must stay one linear ledger of the fallback state; \
                         record and read program-order-outside the wave [E-TAPE-WAVE]",
                    );
                }
                /* The kind is a compile-time fact — the literal the
                   classification and the arity rule fire on. */
                let kind = args
                    .get(1)
                    .and_then(|a| match a {
                        Arg::Pos(e) => Self::int_lit_value(e),
                        _ => None,
                    });
                let Some(kind) = kind else {
                    self.diag.error(
                        span,
                        "E-TAPE: the record kind must be a literal — 0=opaque, \
                         1=delta, 2=checkpoint — the kind is a compile-time fact \
                         (the tier classification and the arity rule fire on it) \
                         [E-TAPE]",
                    );
                    return Type::Void;
                };
                match kind {
                    0 => {
                        if args.len() != 3 {
                            self.diag.error(
                                span,
                                format!(
                                    "E-TAPE: tape_record(t, kind, ...) — the opaque kind \
                                     takes 1 int payload, the delta kind takes the \
                                     (prev, next) carrier pair, the checkpoint kind \
                                     takes the carrier state; got {} args [E-TAPE]",
                                    args.len()
                                ),
                            );
                        } else {
                            let t = self.sfc_arg_ty(args, 2);
                            if !t.is_fixed_int() && !matches!(t, Type::Int | Type::Any) {
                                self.diag.error(
                                    span,
                                    format!(
                                        "E-TAPE: the opaque payload is an int \
                                         (tape<int> — W2C §36's raw chronicle), got \
                                         {t} [E-TAPE]"
                                    ),
                                );
                            }
                        }
                    }
                    1 => {
                        if args.len() != 4 {
                            self.diag.error(
                                span,
                                format!(
                                    "E-TAPE: tape_record(t, kind, ...) — the opaque kind \
                                     takes 1 int payload, the delta kind takes the \
                                     (prev, next) carrier pair, the checkpoint kind \
                                     takes the carrier state; got {} args [E-TAPE]",
                                    args.len()
                                ),
                            );
                        }
                        /* THE TIER-PARAMETRIC CLASSIFICATION (E2):
                           both endpoints must classify G or both L —
                           anything else is the honest refusal. */
                        let ta = args.get(2).and_then(|a| match a {
                            Arg::Pos(e) => Some(e),
                            _ => None,
                        });
                        let tb = args.get(3).and_then(|a| match a {
                            Arg::Pos(e) => Some(e),
                            _ => None,
                        });
                        let ca = ta.and_then(|e| self.tape_delta_tier_of_expr(e));
                        let cb = tb.and_then(|e| self.tape_delta_tier_of_expr(e));
                        match (ca, cb) {
                            (Some(1), Some(1)) | (Some(2), Some(2)) => {}
                            (None, _) | (_, None) => {
                                let (who, none_side) = if ca.is_none() {
                                    (ta, true)
                                } else {
                                    (tb, false)
                                };
                                let _ = none_side;
                                let label = who
                                    .map(Self::expr_label)
                                    .unwrap_or_else(|| "the argument".into());
                                self.diag.error(
                                    span,
                                    format!(
                                        "E-TAPE: a delta record needs tier-classified \
                                         endpoints — '{label}' is classified O (no \
                                         delta-local law at any price, W2C §1.1 Tier O; \
                                         the ⊕/⊖ laws do not exist there); record it \
                                         opaque (kind 0), or produce it from a tier \
                                         origin: a zset_*/lcell_* constructor or a \
                                         tape_delta(G|L) extern (E1) [E-TAPE]"
                                    ),
                                );
                            }
                            _ => {
                                let la = ta.map(Self::expr_label).unwrap_or_default();
                                let lb = tb.map(Self::expr_label).unwrap_or_default();
                                let (ta_name, tb_name) = if ca == Some(1) {
                                    ("Tier G", "Tier L")
                                } else {
                                    ("Tier L", "Tier G")
                                };
                                self.diag.error(
                                    span,
                                    format!(
                                        "E-TAPE: a delta record's endpoints must share \
                                         one tier — '{la}' is classified {ta_name} and \
                                         '{lb}' is classified {tb_name}; the Tier-G ⊕ \
                                         and the Tier-L ⊔ do not mix (E-LKIND's \
                                         tier-confusion seam; W2C §1.1) [E-TAPE]"
                                    ),
                                );
                            }
                        }
                    }
                    2 => {
                        if args.len() != 3 {
                            self.diag.error(
                                span,
                                format!(
                                    "E-TAPE: tape_record(t, kind, ...) — the opaque kind \
                                     takes 1 int payload, the delta kind takes the \
                                     (prev, next) carrier pair, the checkpoint kind \
                                     takes the carrier state; got {} args [E-TAPE]",
                                    args.len()
                                ),
                            );
                        }
                        /* A checkpoint is a CARRIER SNAPSHOT — Tier O
                           has no carrier to offer. */
                        let s = args.get(2).and_then(|a| match a {
                            Arg::Pos(e) => Some(e),
                            _ => None,
                        });
                        if let Some(e) = s {
                            if self.tape_delta_tier_of_expr(e).is_none() {
                                self.diag.error(
                                    span,
                                    format!(
                                        "E-TAPE: a checkpoint is a carrier snapshot (a \
                                         Tier-G Z-set or a Tier-L cell) — '{}' is \
                                         classified O (no carrier to snapshot, W2C §1.1 \
                                         Tier O); checkpoint a classified state or record \
                                         opaque [E-TAPE]",
                                        Self::expr_label(e)
                                    ),
                                );
                            }
                        }
                    }
                    _ => {
                        self.diag.error(
                            span,
                            format!(
                                "E-TAPE: unknown tape record kind {} — 0=opaque, \
                                 1=delta, 2=checkpoint [E-TAPE]",
                                kind
                            ),
                        );
                    }
                }
                Type::Void
            }
            "tape_replay" => {
                self.tape_arg(args, "tape_replay", span);
                if args.len() != 2 {
                    self.diag.error(
                        span,
                        format!(
                            "E-TAPE: tape_replay expects 2 args (the tape, the \
                             target carrier), got {} [E-TAPE]",
                            args.len()
                        ),
                    );
                }
                if self.wave_depth > 0 {
                    self.diag.error(
                        span,
                        "E-TAPE-WAVE: a tape op cannot cross a wave body — one tape, \
                         one ledger: the P2↔wave boundary rule (E0812's bracket, \
                         NI(ii) 'ports don't escape') extended to P5 (W2C §4); the \
                         wave stages its own effects (contrib → J(W)) and the tape's \
                         chronicle must stay one linear ledger of the fallback state; \
                         record and read program-order-outside the wave [E-TAPE-WAVE]",
                    );
                }
                Type::Void
            }
            "tape_len" => {
                self.tape_arg(args, "tape_len", span);
                if self.wave_depth > 0 {
                    self.diag.error(
                        span,
                        "E-TAPE-WAVE: a tape op cannot cross a wave body — one tape, \
                         one ledger: the P2↔wave boundary rule (E0812's bracket, \
                         NI(ii) 'ports don't escape') extended to P5 (W2C §4); the \
                         wave stages its own effects (contrib → J(W)) and the tape's \
                         chronicle must stay one linear ledger of the fallback state; \
                         record and read program-order-outside the wave [E-TAPE-WAVE]",
                    );
                }
                Type::Int
            }
            "tape_rec_kind" | "tape_rec_payload" => {
                self.tape_arg(args, n, span);
                if self.wave_depth > 0 {
                    self.diag.error(
                        span,
                        "E-TAPE-WAVE: a tape op cannot cross a wave body — one tape, \
                         one ledger: the P2↔wave boundary rule (E0812's bracket, \
                         NI(ii) 'ports don't escape') extended to P5 (W2C §4); the \
                         wave stages its own effects (contrib → J(W)) and the tape's \
                         chronicle must stay one linear ledger of the fallback state; \
                         record and read program-order-outside the wave [E-TAPE-WAVE]",
                    );
                }
                let t = self.sfc_arg_ty(args, 1);
                if !t.is_fixed_int() && !matches!(t, Type::Int | Type::Any) {
                    self.diag.error(
                        span,
                        format!(
                            "E-TAPE: {n}'s record index must be an int, got {t} \
                             [E-TAPE]"
                        ),
                    );
                }
                Type::Int
            }
            "pool_insert" => {
                // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                // E0803.3 gate on the intrinsic form — the pool is the
                // first argument's root (`pool_insert(gp, v)`).
                if let Some(Arg::Pos(p_expr)) = args.first() {
                    self.check_global_pool_mutation(p_expr, "insert", span);
                    let pt = self.db.expr_ty.get(&(p_expr.span.file, p_expr.span.start, p_expr.span.end)).cloned().unwrap_or(Type::Ptr);
                    if let Type::Pool(elem) = pt {
                        Type::Handle(elem)
                    } else {
                        Type::Int
                    }
                } else {
                    Type::Int
                }
            }
            "pool_get" => {
                if let Some(Arg::Pos(p_expr)) = args.first() {
                    let pt = self.db.expr_ty.get(&(p_expr.span.file, p_expr.span.start, p_expr.span.end)).cloned().unwrap_or(Type::Ptr);
                    if let Type::Pool(elem) = pt {
                        *elem
                    } else {
                        Type::Int
                    }
                } else {
                    Type::Int
                }
            }
            _ => {
                if let Some((Type::Fn { ret, params }, _)) = self.lookup(n) {
                    if args.len() != params.len() {
                        self.diag.error(
                            span,
                            format!(
                                "'{n}' expects {} args, got {}",
                                params.len(),
                                args.len()
                            ),
                        );
                    }
                    return *ret;
                }
                if let Some(sig) = self.db.funcs.get(n).cloned() {
                    self.check_arity(&sig, args, span);
                    if sig.is_extern {
                        self.check_extern_args(&sig, args, span);
                    }
                    sig.ret
                } else if self.db.blueprints.contains_key(n) {
                    Type::Blueprint(n.to_string())
                } else {
                    self.diag.error(span, format!("unknown function '{n}'"));
                    Type::Int
                }
            }
        }
    }

    /// FFI calls marshal `str` to `char *`. Handing a `str` to a `ptr`
    /// parameter would pass an internal object pointer where C expects a C
    /// string, so reject it instead of corrupting memory silently.
    pub(super) fn check_extern_args(&mut self, sig: &FuncSig, args: &[Arg], _span: Span) {
        for (i, a) in args.iter().enumerate() {
            let Some((_, pty, _)) = sig.params.get(i) else {
                continue;
            };
            let expr = match a {
                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
            };
            let aty = self.db
                .expr_ty
                .get(&(expr.span.file, expr.span.start, expr.span.end))
                .cloned()
                .unwrap_or(Type::Int);
            if matches!(pty, Type::Ptr) && matches!(aty, Type::Str) {
                self.diag.error(
                    expr.span,
                    format!(
                        "'{}' takes ptr for parameter {}; declare it as `str` to pass a C string",
                        sig.name,
                        i + 1
                    ),
                );
            }
        }
    }
}

impl Checker<'_> {
    pub(super) fn check_arity(&mut self, sig: &FuncSig, args: &[Arg], span: Span) {
        let is_method = sig.is_method && !sig.is_static
            && sig.params.first().map(|p| p.0 == "self").unwrap_or(false);
        let param_offset = if is_method { 1 } else { 0 };
        let params = if is_method {
            &sig.params[param_offset..]
        } else {
            &sig.params[..]
        };
        let given = args.len();
        let required = params.iter().filter(|p| !p.2).count();
        if given < required || given > params.len() {
            self.diag.error(
                span,
                format!(
                    "'{}' expects {}..{} args, got {given}",
                    sig.name,
                    required,
                    params.len()
                ),
            );
            return;
        }
        for (i, a) in args.iter().enumerate() {
            let expr = match a {
                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
            };
            let p = match a {
                Arg::Named { name, .. } => params.iter().find(|p| &p.0 == name),
                _ => params.get(i),
            };
            let Some(p) = p else { continue };
            let at = self.db.expr_ty.get(&(expr.span.file, expr.span.start, expr.span.end)).cloned().unwrap_or_else(|| self.check_expr(expr));
            let expected = &p.1;
            if matches!(expected, Type::List(_)) {
                if let ExprKind::List(els) = &expr.kind {
                    if els.is_empty() {
                        self.set_ty(expr.span, expected.clone());
                    }
                }
            }
            if matches!(expected, Type::Map(_, _)) {
                if let ExprKind::Map(entries) = &expr.kind {
                    if entries.is_empty() {
                        self.set_ty(expr.span, expected.clone());
                    }
                }
            }
            let ptr_compat = at == Type::Ptr && expected.is_ptr();
            // A3 (PRODUCTION_READY_UPGRADE.md): a record value passed to
            // an extern `ptr` parameter is the record's storage — the
            // exact FFI shape for C struct arguments (the IR lowering
            // already passes the record's pointer through).
            let record_compat = *expected == Type::Ptr && matches!(at, Type::Record(_));
            // A4: an own<T> unwraps to its handle at an extern boundary
            // (and moving a handle into a call is a use, not a borrow).
            let own_compat = matches!(&at, Type::Own(inner) if expected == inner.as_ref() || (*expected == Type::Ptr && inner.is_ptr()));
            // B1 (PRODUCTION_READY_UPGRADE.md): a fixed array passes its
            // inline storage slot to an extern `ptr` param — the byte
            // buffers read()/write()/poll() fill.
            let array_compat = *expected == Type::Ptr && matches!(at, Type::Array(_, _));
            // B3: a list passes its heap object to an extern `ptr`
            // param (the IR already marshals it — sn_proc_start's argv).
            let list_compat = *expected == Type::Ptr && matches!(at, Type::List(_));
            // A10: a closure value IS its runtime Clos object —
            // passing it to an extern `ptr` is how the C callback
            // pattern (fn ptr + user_data) crosses the boundary.
            let fn_compat = *expected == Type::Ptr && matches!(at, Type::Fn { .. });
            let int_compat = expected.is_fixed_int() && (at == Type::Int || at.is_fixed_int());
            let lit_compat = (matches!(expr.kind, ExprKind::Int(_)) && expected.is_fixed_int())
                || (matches!(expr.kind, ExprKind::Float(_)) && *expected == Type::Float);
            // Z0.5 (ZEROTH_VERSION_UPGRADE_PLAN.md Track 0): a raw integer
            // for an extern `ptr` parameter compiles today (the IR
            // inttoptr's it) and is the classic SIGSEGV — `qsort(b, 2, 8, 0)`
            // compiles cleanly, then calls address 0 (rc = -11). Null must
            // cross as `none` (now accepted here and lowered as LLVM null);
            // a real address as cast(<int>, ptr).
            let int_to_ptr = *expected == Type::Ptr
                && (at == Type::Int || at == Type::U64 || at.is_fixed_int());
            let none_for_ptr = *expected == Type::Ptr && at == Type::None;
            if int_to_ptr {
                self.diag.error(
                    expr.span,
                    format!(
                        "argument {} for '{}' expected ptr: a raw integer is not a pointer — pass none for NULL, or cast(<int>, ptr) for an address",
                        i + 1, sig.name
                    ),
                );
                continue;
            }
            if !expected.assignable_from(&at, &self.db.blueprints)
                && expected != &at
                && !int_compat
                && !lit_compat
                && !ptr_compat
                && !record_compat
                && !own_compat
                && !array_compat
                && !list_compat
                && !fn_compat
                && !none_for_ptr
            {
                self.diag.error(
                    expr.span,
                    format!("argument {} for '{}' expected {}, got {}", i + 1, sig.name, expected, at),
                );
            }
        }
        // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the param
        // form of the alias gate — passing a pool OBJECT by value into
        // a pool-typed parameter rebinds the runtime object under a
        // local name whose mutation the checker cannot mode-check
        // (the callee's body sees a single-thread local). Pool
        // objects are not copyable values; only handles cross.
        for (i, a) in args.iter().enumerate() {
            if let Some(p) = params.get(i) {
                if !matches!(p.1, Type::Pool(_)) {
                    continue;
                }
                let expr = match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                };
                if let Some(src) = Self::root_var_of_expr(expr) {
                    let src_is_pool = self
                        .lookup(&src)
                        .map(|(t, _)| matches!(t, Type::Pool(_)))
                        .unwrap_or(false);
                    if src_is_pool {
                        self.diag.error(
                            expr.span,
                            format!(
                                "cannot pass pool '{src}' by value to '{}': pool objects \
                                 are not copyable values — the parameter binding accepts \
                                 unguarded mutation and the declared mode cannot follow \
                                 the call. Pass the pool's handles (ints), or make the \
                                 callee take the pool as 'ptr' and re-prove its \
                                 discipline. [E0803]",
                                sig.name
                            ),
                        );
                    }
                }
            }
        }
        // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the E0801
        // by-value-copy rejection, PASS-BY-VALUE form (the spec's rule
        // 2, kills G1 §1 A2 → S4). A HasSelfLink lvalue-load passed
        // into a by-value parameter copies the stored bytes to the
        // parameter's address — every 2-byte delta in the copy would
        // decode against the parameter's address, not the link's
        // target. Fires iff has_self_link(param) ∧ the arg is a
        // positional lvalue-load; `Arg::Inout` (the ref/inout form) and
        // freshly materializing args (call/literal — sret) stay legal.
        for (i, a) in args.iter().enumerate() {
            let Some(p) = params.get(i) else { continue };
            if !self.db.has_self_link(&p.1) {
                continue;
            }
            let expr = match a {
                Arg::Pos(e) => e,
                _ => continue,
            };
            if Self::is_lvalue_load(expr) {
                let src = Self::expr_label(expr);
                let t = p.1.to_string();
                self.diag.error(
                    expr.span,
                    format!(
                        "E0801 (call): cannot pass '{src}' by value to parameter \
                         '{}' of '{}': '{t}' contains a self-relative \
                         'link<{t}, u16>' (the copied delta would decode against \
                         the parameter's address, not the link's target); pass \
                         'ref<{t}>' (or 'inout'), or use 'relocate_node(src, dst)'. \
                         [E0801]",
                        p.0, sig.name
                    ),
                );
            }
        }
        let inout_flags = if is_method && sig.inout_params.len() > param_offset {
            &sig.inout_params[param_offset..]
        } else {
            &sig.inout_params[..]
        };
        // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-1 Rule 1a): record the
        // module call-graph edge (Tarjan input) for the function being
        // checked — every resolved call, inout or not: the SCC of a
        // growth seed is defined by the full call graph, not only its
        // inout edges.
        if let Some(caller) = self.current_fn_key.clone() {
            self.db
                .call_edges
                .entry(caller)
                .or_default()
                .insert(summary_key_of(sig));
        }
        let mut inout_roots: Vec<String> = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let is_param_inout = inout_flags.get(i).copied().unwrap_or(false);
            let (expr, arg_marked_inout) = match a {
                Arg::Inout(e) => (e, true),
                Arg::Pos(e) | Arg::Named { value: e, .. } => (e, false),
            };
            if arg_marked_inout && !is_param_inout {
                self.diag.error(
                    expr.span,
                    format!("parameter {} of '{}' is not declared 'inout'", i + 1, sig.name),
                );
            }
            if is_param_inout {
                // SWARM RABBIT HOLE — Wave 6 (Impl-E, DIFF-1 Rules 1a/1b):
                // record the inout-argument edge and the deferred
                // allocation-site check; `scc_accum_fixpoint` consumes them
                // after all functions are checked.
                self.record_scc_accum_arg(sig, param_offset + i, expr);
                match &expr.kind {
                    ExprKind::Ident(var) => {
                        if self.lookup(var).map(|(_, is_c)| is_c).unwrap_or(false) {
                            self.diag.error(expr.span, format!("cannot pass const '{var}' as 'inout'"));
                        }
                        if self.borrowed.contains_key(var) {
                            self.diag.error(
                                expr.span,
                                format!("cannot pass '{var}' as 'inout' while it is borrowed"),
                            );
                        }
                        if inout_roots.contains(var) {
                            self.diag.error(
                                expr.span,
                                format!("cannot pass '{var}' to multiple 'inout' parameters in the same call (law of exclusivity)"),
                            );
                        }
                        inout_roots.push(var.clone());
                    }
                    ExprKind::Index { .. } | ExprKind::Member { .. } => {
                        if let Some(root) = Self::root_var_of_expr(expr) {
                            if inout_roots.contains(&root) {
                                self.diag.error(
                                    expr.span,
                                    format!("cannot pass '{root}' to multiple 'inout' parameters in the same call (law of exclusivity)"),
                                );
                            }
                            inout_roots.push(root);
                        }
                    }
                    _ => {
                        self.diag.error(expr.span, "'inout' argument must be a mutable variable");
                    }
                }
            }
        }
        for (i, a) in args.iter().enumerate() {
            let is_param_inout = inout_flags.get(i).copied().unwrap_or(false);
            if !is_param_inout {
                let expr = match a {
                    Arg::Inout(e) | Arg::Pos(e) | Arg::Named { value: e, .. } => e,
                };
                if let ExprKind::Ident(var) = &expr.kind {
                    if inout_roots.contains(var) {
                        self.diag.error(
                            expr.span,
                            format!("cannot pass '{var}' as both 'inout' and shared argument in the same call (law of exclusivity)"),
                        );
                    }
                }
            }
        }
    }

    /// SWARM RABBIT HOLE — Wave 6 (Impl-E), DIFF-1 Rules 1a/1b bookkeeping
    /// at an inout call site: the own-param propagation edge (Rule 1a
    /// steps 2/3 — the pin obligation travels caller-ward along inout
    /// chains) or, for a plain local, the deferred Rule-1b
    /// allocation-site candidate whose lane class decides E0802 after
    /// the fixpoint.
    pub(super) fn record_scc_accum_arg(&mut self, sig: &FuncSig, param_idx: usize, arg: &Expr) {
        if self.current_fn_key.is_none() {
            return;
        }
        let callee = summary_key_of(sig);
        let root = match &arg.kind {
            ExprKind::Ident(v) => v.clone(),
            ExprKind::Index { base, .. } | ExprKind::Member { base, .. } => {
                match Self::root_var_of_expr(base) {
                    Some(r) => r,
                    None => return,
                }
            }
            _ => return,
        };
        if let Some((_, j)) = self.current_inout_params.iter().find(|(n, _)| *n == root) {
            self.db.inout_call_edges.push(InoutEdge {
                caller: self.current_fn_key.clone().unwrap(),
                caller_param: Some(*j),
                callee,
                callee_param: param_idx,
            });
        } else {
            let lane = self.lane_of.get(&root).cloned();
            self.db.scc_accum_sites.push(SccAccumSite {
                callee,
                callee_param: param_idx,
                // Wave 8 (Impl-I): the pre-colored local lives in the
                // caller's frame — db.lane_assignment is keyed by it.
                caller: self.current_fn_key.clone().unwrap(),
                local: root,
                lane,
                pinned_lane: None,
                span: arg.span,
            });
        }
    }

    /// Abstract methods declared anywhere in the chain that this blueprint
    /// never provides a concrete implementation for.
    pub(super) fn unimplemented_abstracts(&self, bp: &str) -> Vec<String> {
        // Collect every abstract declaration up the inheritance chain.
        let mut declared: Vec<String> = Vec::new();
        let mut cur = Some(bp.to_string());
        while let Some(name) = cur {
            if let Some(info) = self.db.blueprints.get(&name) {
                for m in &info.abstract_methods {
                    if !declared.contains(m) {
                        declared.push(m.clone());
                    }
                }
            }
            cur = self.db.blueprints.get(&name).and_then(|b| b.parent.clone());
        }
        declared
            .into_iter()
            .filter(|m| !self.has_concrete_impl(bp, m))
            .collect()
    }

    pub(super) fn has_concrete_impl(&self, bp: &str, m: &str) -> bool {
        let mut cur = Some(bp.to_string());
        while let Some(name) = cur {
            if let Some(info) = self.db.blueprints.get(&name) {
                if info.concrete_methods.iter().any(|n| n == m) {
                    return true;
                }
            }
            cur = self.db.blueprints.get(&name).and_then(|b| b.parent.clone());
        }
        false
    }

    pub(super) fn blueprint_sig(&self, bp: &str, m: &str) -> Option<&FuncSig> {
        let mut cur: Option<String> = Some(bp.to_string());
        while let Some(c) = cur {
            let key = format!("{c}::{m}");
            if let Some(sig) = self.db.funcs.get(&key) {
                return Some(sig);
            }
            cur = self.db.blueprints.get(&c).and_then(|b| b.parent.clone());
        }
        None
    }

    pub(super) fn chan_recv_elem_ty(&mut self, expr: &Expr) -> Option<Type> {
        if let ExprKind::Call { callee, args, .. } = &expr.kind {
            if args.is_empty() {
                if let ExprKind::Member { base, name } = &callee.kind {
                    if name == "receive" {
                        let bt = self.check_expr(base);
                        if let Type::Chan(inner) = bt {
                            return Some(*inner);
                        }
                    }
                }
            }
        }
        None
    }

    /// SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): `recv` (the
    /// method-call receiver expression) is now carried alongside the
    /// receiver type — the E0803.3 mutation gate roots the pool's
    /// identity from the receiver (`gp.insert(..)` → pool `gp`),
    /// exactly like the borrow bookkeeping at the list/map mutation
    /// sites.
    pub(super) fn method_ret(&mut self, recv: &Expr, bt: &Type, name: &str, args: &[Arg], span: Span) -> Type {
        let base = match bt {
            Type::Optional(inner) => inner.as_ref(),
            other => other,
        };
        match (base, name) {
            (Type::Str, m) => {
                let key = format!("str::{m}");
                if let Some(sig) = self.db.funcs.get(&key).cloned() {
                    self.check_arity(&sig, args, span);
                    return sig.ret;
                }
                match m {
                    "length" => Type::Int,
                    // A5a (PRODUCTION_READY_UPGRADE): display metrics.
                    // width() is terminal columns (wide CJK/emoji = 2,
                    // combining = 0); char_count() is codepoints.
                    "width" | "char_count" | "grapheme_count" => {
                        if !args.is_empty() {
                            self.diag
                                .error(span, format!("str.{m} takes no arguments"));
                        }
                        Type::Int
                    }
                    "slice" => Type::Str,
                    "contains" => Type::Bool,
                    "find" => {
                        if args.len() > 2 {
                            self.diag.error(span, "str.find takes 1 or 2 arguments (substring, optional start)");
                        } else if args.len() == 2 {
                            let a1 = match &args[1] {
                                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                            };
                            let at = self.check_expr(a1).clone();
                            if at != Type::Int {
                                self.diag.error(span, "str.find start must be int");
                            }
                        }
                        Type::Int
                    }
                    "split" => Type::List(Box::new(Type::Str)),
                    "replace" => Type::Str,
                    "upper" | "lower" => Type::Str,
                    _ => {
                        self.diag.error(span, format!("unknown method '{m}' on str"));
                        Type::Void
                    }
                }
            }
            (Type::Any, m) => match m {
                "as_int" => Type::Int,
                "as_str" => Type::Str,
                "as_bool" => Type::Bool,
                "type_name" => Type::Str,
                _ => {
                    self.diag.error(span, format!("unknown method '{m}' on any"));
                    Type::Void
                }
            },
            (Type::List(elem), "push") => {
                if args.len() != 1 {
                    self.diag.error(span, "push expects 1 arg");
                    return Type::Void;
                }
                if let Some(Arg::Pos(e)) = args.first() {
                    let t = self.check_expr(e);
                    // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort
                    // Delta): the E-GC-IN-LANE store rule at the SFC
                    // boundary. A lane-backed SFC collection cannot
                    // enter a GC-managed holder: the collector cannot
                    // trace into lane memory (a lane pointer is not a
                    // heap object — tracking it would put lane bytes
                    // on the free list), and the holder's release
                    // would free lane bytes as heap. SFC collections
                    // live in their region's lane and die at its
                    // rewind — the lane-backed list discipline. Wave
                    // 16 (Impl-U): the tape joins the rule (the
                    // chronicle header is lane-backed, the hilbert
                    // precedent) with its own diagnostic text.
                    if matches!(t, Type::Morton(_, _) | Type::Hilbert(_, _)) {
                        let src = Self::expr_label(e);
                        let dst = Self::root_var_of_expr(recv)
                            .unwrap_or_else(|| Self::expr_label(recv));
                        self.diag.error(
                            e.span,
                            format!(
                                "E-GC-IN-LANE: cannot store '{src}' into '{dst}' — a \
                                 lane-backed SFC collection cannot enter a \
                                 GC-managed holder (the collector cannot trace lane \
                                 memory and the holder's release would free it); SFC \
                                 collections live in their region's lane and die at \
                                 its rewind [E-GC-IN-LANE]"
                            ),
                        );
                    } else if matches!(t, Type::Tape(_)) {
                        let src = Self::expr_label(e);
                        let dst = Self::root_var_of_expr(recv)
                            .unwrap_or_else(|| Self::expr_label(recv));
                        self.diag.error(
                            e.span,
                            format!(
                                "E-GC-IN-LANE: cannot store '{src}' into '{dst}' — a \
                                 lane-backed tape cannot enter a GC-managed holder \
                                 (the collector cannot trace lane memory and the \
                                 holder's release would free it); tapes live in \
                                 their region's lane and die at its rewind \
                                 [E-GC-IN-LANE]"
                            ),
                        );
                    }
                    if !elem.assignable_from(&t, &self.db.blueprints) {
                        self.diag.error(e.span, format!("cannot push {t} into list<{elem}>"));
                    }
                    // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P):
                    // THE A2 KILL — the E0801 by-value-copy rejection,
                    // PUSH form (the spec's verbatim diagnostic, kills
                    // G1 §1 A2 → S4). The spec-as-written rule 2 covered
                    // assignment and pass-by-value but was SILENT on
                    // push/insert: `dst.push(src[0])` copies a
                    // HasSelfLink value by value — the pushed bytes
                    // carry deltas encoded against the SOURCE field
                    // addresses, which would decode against dst's
                    // address. Fires iff has_self_link(elem type) ∧ the
                    // pushed RHS is an lvalue-load; a freshly
                    // materializing RHS (`xs.push(make())` — sret
                    // builds it at the destination) and push_ref (the
                    // ref<T> form — no byte copy) stay legal.
                    if self.db.has_self_link(elem) && Self::is_lvalue_load(e) {
                        let src = Self::expr_label(e);
                        let dst = Self::root_var_of_expr(recv)
                            .unwrap_or_else(|| Self::expr_label(recv));
                        let t = elem.to_string();
                        self.diag.error(
                            e.span,
                            format!(
                                "E0801 (push): cannot push '{src}' into '{dst}' by \
                                 value because '{t}' contains a self-relative \
                                 'link<{t}, u16>' (the copied delta would decode \
                                 against '{dst}''s address, not the link's target); \
                                 push a freshly constructed value (built in place \
                                 via sret), pass 'ref<{t}>', or use \
                                 'relocate_node(src, dst)'. [E0801]"
                            ),
                        );
                    }
                }
                Type::Void
            }
            (Type::List(elem), "push_ref") => {
                if args.len() != 1 {
                    self.diag.error(span, "push_ref expects 1 arg");
                    return Type::Ref(elem.clone());
                }
                if let Some(Arg::Pos(e)) = args.first() {
                    let t = self.check_expr(e);
                    if !elem.assignable_from(&t, &self.db.blueprints) {
                        self.diag.error(e.span, format!("cannot push {t} into list<{elem}>"));
                    }
                }
                Type::Ref(elem.clone())
            }
            (Type::List(elem), "pop") => {
                if !args.is_empty() {
                    self.diag.error(span, "pop expects 0 args");
                }
                *elem.clone()
            }
            (Type::List(_), "clear") => {
                if !args.is_empty() {
                    self.diag.error(span, "clear expects 0 args");
                }
                Type::Void
            }
            (Type::List(_), "length") => Type::Int,
            (Type::Map(_, _), "length") => Type::Int,
            (Type::Map(k, _), "keys") => Type::List(k.clone()),
            (Type::Map(_, v), "values") => Type::List(v.clone()),
            (Type::Map(k, _), "contains") | (Type::Map(k, _), "has") => {
                if args.len() != 1 {
                    self.diag.error(span, "contains expects 1 arg");
                    return Type::Bool;
                }
                if let Some(Arg::Pos(e)) = args.first() {
                    let t = self.check_expr(e);
                    if !k.assignable_from(&t, &self.db.blueprints) {
                        self.diag.error(e.span, format!("cannot check key {t} in map<{k}, ...>"));
                    }
                }
                Type::Bool
            }
            // A5b (PRODUCTION_READY_UPGRADE): exact removal — the
            // primitive std.set is built on. Returns whether the key
            // was present.
            (Type::Map(k, _), "remove") => {
                if args.len() != 1 {
                    self.diag.error(span, "remove expects 1 arg");
                    return Type::Bool;
                }
                if let Some(Arg::Pos(e)) = args.first() {
                    let t = self.check_expr(e);
                    if !k.assignable_from(&t, &self.db.blueprints) {
                        self.diag
                            .error(e.span, format!("cannot remove key {t} from map<{k}, ...>"));
                    }
                }
                Type::Bool
            }
            (Type::Map(k, v), "insert") => {
                if args.len() != 2 {
                    self.diag.error(span, "insert expects 2 args");
                    return Type::Void;
                }
                if let (Some(Arg::Pos(ke)), Some(Arg::Pos(ve))) = (args.first(), args.get(1)) {
                    let kt = self.check_expr(ke);
                    let vt = self.check_expr(ve);
                    if !k.assignable_from(&kt, &self.db.blueprints) {
                        self.diag.error(ke.span, format!("cannot use key of type {kt} for map<{k}, {v}>"));
                    }
                    if !v.assignable_from(&vt, &self.db.blueprints) {
                        self.diag.error(ve.span, format!("cannot insert value of type {vt} into map<{k}, {v}>"));
                    }
                    // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the
                    // E0801 push rejection's INSERT twin — the spec's
                    // rejection set is "push/insert of an lvalue-read":
                    // inserting a HasSelfLink lvalue-load into a map
                    // cell copies the stored bytes (the same
                    // delta-decode hazard as the push form). Same
                    // predicate, same verbatim diagnostic family,
                    // dst = the map.
                    if self.db.has_self_link(v) && Self::is_lvalue_load(ve) {
                        let src = Self::expr_label(ve);
                        let dst = Self::root_var_of_expr(recv)
                            .unwrap_or_else(|| Self::expr_label(recv));
                        let t = v.to_string();
                        self.diag.error(
                            ve.span,
                            format!(
                                "E0801 (push): cannot push '{src}' into '{dst}' by \
                                 value because '{t}' contains a self-relative \
                                 'link<{t}, u16>' (the copied delta would decode \
                                 against '{dst}''s address, not the link's target); \
                                 push a freshly constructed value (built in place \
                                 via sret), pass 'ref<{t}>', or use \
                                 'relocate_node(src, dst)'. [E0801]"
                            ),
                        );
                    }
                }
                Type::Void
            }
            (Type::Map(_, _), "clear") => {
                if !args.is_empty() {
                    self.diag.error(span, "clear expects 0 args");
                }
                Type::Void
            }
            (Type::Chan(t), "send") => {
                if args.len() != 1 {
                    self.diag.error(span, "send expects 1 argument");
                    return Type::Void;
                }
                let arg_expr = match args.first() {
                    Some(Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. }) => e,
                    None => return Type::Void,
                };
                let at = self.check_expr(arg_expr);
                if matches!(at, Type::Ref(_) | Type::Mut(_) | Type::Ptr) || matches!(**t, Type::Ref(_) | Type::Mut(_) | Type::Ptr) {
                    self.diag.error(arg_expr.span, "cannot send references or pointers across channels");
                } else if !t.assignable_from(&at, &self.db.blueprints) && at != **t {
                    self.diag.error(arg_expr.span, format!("cannot send value of type {at} over chan<{t}>"));
                }
                // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                // chan-send Sendable gate for pools and handles (kills
                // G1 §1 A6c). A channel handoff crosses threads
                // exactly like an unscoped spawn: a local pool is not
                // Sendable; a ThreadConfined pool/handle never leaves
                // its declaring thread (E0803.1); a Frozen pool's
                // handle sent while the pool is unfrozen at the send
                // site is E0803.2 (the receiver could race the
                // freelist with the mutator); Frozen-outside-window and
                // Synchronized handles send freely. Handle provenance
                // keys on handle_home — handles are held in int vars on
                // this surface, so the declared type does not identify
                // them.
                if matches!(at, Type::Pool(_)) {
                    if let Some(n) = Self::root_var_of_expr(arg_expr) {
                        self.check_pool_capture(&n, arg_expr.span);
                    }
                } else if let Some(h) = Self::root_var_of_expr(arg_expr) {
                    if let Some(p) = self.handle_home.get(&h).cloned() {
                        self.check_handle_capture(&h, &p, arg_expr.span);
                    }
                }
                if let Some(x) = Self::root_var_of_expr(arg_expr) {
                    let targets: Vec<String> = if let Some(set) = self.alias_sets.get(&x) {
                        set.iter().cloned().collect()
                    } else {
                        vec![x.clone()]
                    };
                    for t in targets {
                        self.moved.insert(t.clone(), span);
                        self.channel_moved.insert(t);
                    }
                }
                Type::Void
            }
            (Type::Chan(t), "receive") => {
                if let Some(Type::Tuple(ts)) = self.db.expr_ty.get(&(span.file, span.start, span.end)).cloned() {
                    Type::Tuple(ts)
                } else {
                    *t.clone()
                }
            }
            (Type::Chan(_), "close") => Type::Void,
            (Type::Error, "message") => Type::Str,
            (Type::Json, "encode") | (Type::Json, "as_str") => Type::Str,
            (Type::Json, "as_int") => Type::Int,
            (Type::Json, "as_float") => Type::Float,
            (Type::Json, "as_bool") => Type::Bool,
            (Type::Json, "is_null")
            | (Type::Json, "is_object")
            | (Type::Json, "is_list")
            | (Type::Json, "is_int")
            | (Type::Json, "is_float") => Type::Bool,
            (Type::Json, "length") => Type::Int,
            (Type::Json, "get") => Type::Json,
            (Type::Json, "at") => Type::Json,
            (Type::Json, "keys") => Type::List(Box::new(Type::Str)),
            (Type::Pool(elem), "insert") => {
                // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
                // E0803.3 gate at the mutation seam — insert/set/
                // remove on a Frozen global pool outside an
                // `unfrozen` window (frozen-by-default enforcement).
                self.check_global_pool_mutation(recv, "insert", span);
                if let Some(Arg::Pos(e)) = args.first() {
                    let vt = self.check_expr(e);
                    if !elem.assignable_from(&vt, &self.db.blueprints) {
                        self.diag.error(e.span, format!("cannot insert {vt} into pool<{elem}>"));
                    }
                }
                Type::Handle(elem.clone())
            }
            (Type::Pool(elem), "get") => {
                if let Some(Arg::Pos(e)) = args.first() {
                    self.check_expr(e);
                }
                (**elem).clone()
            }
            (Type::Pool(elem), "get_ref") => {
                if let Some(Arg::Pos(e)) = args.first() {
                    self.check_expr(e);
                }
                Type::Ref(elem.clone())
            }
            (Type::Pool(elem), "set") => {
                // DIFF-4 (Impl-O): the E0803.3 gate — see the insert arm.
                self.check_global_pool_mutation(recv, "set", span);
                if let Some(Arg::Pos(e)) = args.first() {
                    self.check_expr(e);
                }
                if let Some(Arg::Pos(e)) = args.get(1) {
                    let vt = self.check_expr(e);
                    if !elem.assignable_from(&vt, &self.db.blueprints) {
                        self.diag.error(e.span, format!("cannot set {vt} in pool<{elem}>"));
                    }
                }
                Type::Void
            }
            (Type::Pool(_), "remove") => {
                // DIFF-4 (Impl-O): the E0803.3 gate — see the insert arm.
                self.check_global_pool_mutation(recv, "remove", span);
                if let Some(Arg::Pos(e)) = args.first() {
                    self.check_expr(e);
                }
                Type::Void
            }
            (Type::Pool(_), "is_valid") => {
                if let Some(Arg::Pos(e)) = args.first() {
                    self.check_expr(e);
                }
                Type::Bool
            }
            (Type::Pool(_), "length") | (Type::Pool(_), "len") => Type::Int,
            (Type::Blueprint(bp), m) => {
                // Static methods must be invoked as Blueprint.method(), not on an instance.
                if let Some(sig) = self.blueprint_sig(bp, m).cloned() {
                    if sig.is_static {
                        self.diag.error(span, format!("'{m}' is static; call it as {bp}.{m}()"));
                        return sig.ret;
                    }
                    self.check_method_access(bp, m, span);
                    self.check_arity(&sig, args, span);
                    return sig.ret;
                }
                self.diag.error(span, format!("unknown method '{m}' on {bp}"));
                Type::Void
            }
            (Type::Contract(c), m) => {
                let cms = self
                    .db
                    .contracts
                    .get(c)
                    .map(|ct| ct.methods.clone())
                    .unwrap_or_default();
                for cm in cms {
                    if cm.name == m {
                        if args.len() != cm.params.len() {
                            self.diag.error(span, format!("contract method '{m}' expects {} args, got {}", cm.params.len(), args.len()));
                        }
                        for a in args {
                            match a {
                                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => { self.check_expr(e); }
                            }
                        }
                        return cm.ret.clone();
                    }
                }
                self.diag.error(span, format!("'{c}' contract has no method '{m}'"));
                Type::Void
            }
            // A6 (PRODUCTION_READY_UPGRADE.md): the fixed array's
            // length is the type's dimension.
            (Type::Array(_, _), "length") => Type::Int,
            (Type::Record(rn), m) | (Type::Enum(rn), m) => {
                let key = format!("{rn}::{m}");
                if let Some(sig) = self.db.funcs.get(&key).cloned() {
                    self.check_arity(&sig, args, span);
                    return sig.ret;
                }
                self.diag.error(span, format!("unknown method '{m}' on {rn}"));
                Type::Void
            }
            _ => {
                self.diag.error(span, format!("unknown method '{name}'"));
                Type::Void
            }
        }
    }

    pub(super) fn check_member(&mut self, base: &Expr, name: &str, span: Span) -> Type {
        if let ExprKind::Ident(en) = &base.kind {
            if let Some(vars) = self.db.enums.get(en).cloned() {
                if vars.iter().any(|v| v == name) {
                    if let Some(v_info) = self.db.enum_variants.get(en).and_then(|vs| vs.iter().find(|v| &v.name == name)) {
                        if !v_info.fields.is_empty() {
                            self.diag.error(span, format!("variant '{en}.{name}' requires arguments"));
                        }
                    }
                    return Type::Enum(en.clone());
                }
                self.diag.error(span, format!("unknown variant '{name}' for enum '{en}'"));
                return Type::Enum(en.clone());
            }
        }
        let bt = self.check_expr(base);
        let base_ty = match &bt {
            Type::Optional(inner) => inner.as_ref(),
            other => other,
        };
        match (base_ty, name) {
            (Type::Str, "length") => Type::Int,
            // A6: the fixed array's length is in the type.
            (Type::Array(_, _), "length") => Type::Int,
            (Type::Str, "width") | (Type::Str, "char_count") | (Type::Str, "grapheme_count") => Type::Int,
            (Type::List(_), "length") => Type::Int,
            (Type::Map(_, _), "length") => Type::Int,
            (Type::Chan(_), "open") => Type::Bool,
            (Type::Error, "message") => Type::Str,
            (Type::Json, "length") => Type::Int,
            (Type::Pool(_), "length") | (Type::Pool(_), "len") => Type::Int,
            (Type::Record(rn), field) => {
                if let Some(info) = self.db.records.get(rn) {
                    if let Some(f) = info.fields.iter().find(|f| f.name == *field) {
                        return f.ty.clone();
                    }
                }
                self.diag.error(span, format!("unknown record field '{field}'"));
                Type::Int
            }
            (Type::Blueprint(bp), field) => {
                if let Some(info) = self.db.blueprints.get(bp).cloned() {
                    if let Some(f) = info.fields.iter().find(|f| f.name == *field) {
                        self.check_access(&info, f, span);
                        return f.ty.clone();
                    }
                    if info.methods.iter().any(|m| m == field) {
                        return Type::Named(format!("method:{bp}::{field}"));
                    }
                }
                self.diag.error(span, format!("unknown member '{field}'"));
                Type::Int
            }
            _ => {
                // method used as property; typecheck as method later if called
                Type::Named(format!("member:{name}"))
            }
        }
    }

    /// `closed` methods are private to the blueprint that declares them, but a
    /// subclass may still call an inherited closed method on itself.
    pub(super) fn check_method_access(&mut self, bp: &str, m: &str, span: Span) {
        let declares_closed = self
            .db
            .blueprints
            .get(bp)
            .map(|i| i.closed_methods.iter().any(|n| n == m))
            .unwrap_or(false);
        if declares_closed && self.current_bp.as_deref() != Some(bp) {
            self.diag.error(span, format!("method '{m}' is closed on {bp}"));
        }
    }

    pub(super) fn check_access(&mut self, bp: &BlueprintInfo, field: &FieldInfo, span: Span) {
        match field.access {
            Access::Open => {}
            Access::Closed => {
                if self.current_bp.as_deref() != Some(bp.name.as_str()) {
                    self.diag.error(
                        span,
                        format!("field '{}' is closed on {}", field.name, bp.name),
                    );
                }
            }
            Access::Guarded => {
                let ok = self
                    .current_bp_hierarchy
                    .iter()
                    .any(|n| n == &bp.name)
                    || self.current_bp.as_deref() == Some(bp.name.as_str());
                if !ok {
                    self.diag.error(
                        span,
                        format!("field '{}' is guarded on {}", field.name, bp.name),
                    );
                }
            }
        }
    }

    pub(super) fn check_int_literal_range(ty: &Type, val: Option<&Expr>, span: Span, diag: &mut Diagnostics) {
        let Some(v) = val else { return };
        if let Some(n) = Self::int_lit_value(v) {
            if let Some((lo, hi)) = ty.int_range() {
                if n < lo || n > hi {
                    diag.error(span, format!("integer {n} out of range for {ty} ({lo}..={hi})"));
                }
            }
            if matches!(ty, Type::U64) && n < 0 {
                diag.error(span, format!("integer {n} out of range for u64"));
            }
        }
    }

    pub(super) fn rebind_unwrap(&mut self, name: &str) {
        let found = self.lookup(name);
        if let Some((Type::Optional(inner), is_const)) = found {
            if let Some(scope) = self.scopes.last_mut() {
                scope.insert(name.to_string(), (*inner, is_const));
            }
        }
    }
}
