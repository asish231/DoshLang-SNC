use super::*;

/// C ABI mapping for a parameter type.
pub(super) fn ffi_param_ty(t: &Type) -> String {
    match t {
        Type::Void => "void".into(),
        Type::Float => "double".into(),
        Type::Bool => "i8".into(),
        Type::Byte | Type::U8 | Type::I8 => "i8".into(),
        Type::U16 | Type::I16 => "i16".into(),
        Type::U32 | Type::I32 => "i32".into(),
        // Fixed-width unsigned types are exactly C's fixed-width integers.
        Type::Int | Type::U64 => "i64".into(),
        // SN strings are heap objects; hand C a NUL-terminated char*.
        _ => "ptr".into(),
    }
}

/// C ABI mapping for a return type.
pub(super) fn ffi_ret_ty(t: &Type) -> String {
    match t {
        Type::Void => "void".into(),
        Type::Float => "double".into(),
        Type::Bool => "i8".into(),
        Type::Byte | Type::U8 | Type::I8 => "i8".into(),
        Type::U16 | Type::I16 => "i16".into(),
        Type::U32 | Type::I32 => "i32".into(),
        Type::Int | Type::U64 => "i64".into(),
        _ => "ptr".into(),
    }
}

impl Cx<'_> {
    /// Call an `extern` C symbol, marshalling SN values to the C ABI.
    /// A2: narrow an i64-resident argument into its C ABI width for an
    /// extern call (`i32`/`i16`/`i8` for the signed/unsigned/bool/byte
    /// families). Wide types pass through untouched.
    pub(super) fn ffi_arg_narrow(&mut self, v: &str, want: &Type) -> String {
        let w = match want {
            Type::I32 | Type::U32 => Some("i32"),
            Type::I16 | Type::U16 => Some("i16"),
            Type::I8 | Type::U8 | Type::Bool | Type::Byte => Some("i8"),
            _ => None,
        };
        match w {
            Some(w) => {
                let p = self.t();
                self.line(&format!("{p} = trunc i64 {v} to {w}"));
                p
            }
            None => v.to_string(),
        }
    }

    pub(super) fn ffi_call(&mut self, sig: &FuncSig, vs: &[(String, Type)]) -> (String, Type) {
        let mut argv = Vec::new();
        for (i, (v, t)) in vs.iter().enumerate() {
            let want = sig.params.get(i).map(|p| p.1.clone()).unwrap_or(Type::Ptr);
            argv.push(match &want {
                // SN strings are refcounted objects; C wants a char*.
                Type::Str | Type::Error => {
                    let c = self.t();
                    self.line(&format!("{c} = call ptr @sn_str_cstr(ptr {v})"));
                    format!("ptr {c}")
                }
                Type::Ptr => match t {
                    // Already a pointer: pass through.
                    Type::Ptr | Type::List(_) | Type::Map(_, _) | Type::Blueprint(_)
                    | Type::Record(_) | Type::Contract(_) | Type::Any
                    | Type::Optional(_) | Type::Ref(_) | Type::Chan(_) | Type::Json => {
                        format!("ptr {v}")
                    }
                    // Integer literals stand in for NULL / cast addresses.
                    Type::Int | Type::U64 | Type::I32 | Type::U32 | Type::I16
                    | Type::U16 | Type::I8 | Type::U8 | Type::Bool | Type::Byte => {
                        let (vi, _) = self.coerce_narrow(v.clone(), t, &Type::Int);
                        let p = self.t();
                        self.line(&format!("{p} = inttoptr i64 {vi} to ptr"));
                        format!("ptr {p}")
                    }
                    _ => format!("ptr {v}"),
                },
                _ => {
                    let want_ty = match &want {
                        Type::Float => Type::Float,
                        Type::Byte | Type::U8 | Type::I8 | Type::Bool => Type::I8,
                        Type::U16 | Type::I16 => Type::I16,
                        Type::U32 | Type::I32 => Type::I32,
                        _ => Type::Int,
                    };
                    if want_ty == Type::Float {
                        // An integer literal must become a real double, not an
                        // integer constant annotated as one.
                        let v2 = if *t == Type::Float {
                            v.clone()
                        } else if let Type::Dec(_) = t {
                            // Z0.3: a Dec value is a SCALED integer
                            // (`2.0` is the i64 20 at scale 1) — coerce
                            // through the divide-by-10^scale path, never
                            // sitofp the raw scale: `sqrt(2.0)` used to
                            // print 4.47… (sqrt(20)).
                            self.coerce(v.clone(), t, &Type::Float).0
                        } else {
                            let r = self.t();
                            self.line(&format!("{r} = sitofp i64 {v} to double"));
                            r
                        };
                        format!("double {v2}")
                    } else {
                        let (v2, _) = self.coerce_narrow(v.clone(), t, &want_ty);
                        // A2 (PRODUCTION_READY_UPGRADE): narrow C params take
                        // their C width, but in-language narrow ints live in
                        // i64 registers — truncate on the way out so the
                        // module never hands C an i64 register typed `i32`.
                        let v2 = self.ffi_arg_narrow(&v2, &want_ty);
                        format!("{} {v2}", ffi_param_ty(&want_ty))
                    }
                }
            });
        }
        if sig.ret == Type::Void {
            self.line(&format!("call void @{}({})", sig.llvm, argv.join(", ")));
            return ("0".into(), Type::Void);
        }
        let rty = ffi_ret_ty(&sig.ret);
        let r = self.t();
        self.line(&format!(
            "{r} = call {rty} @{}({})",
            sig.llvm,
            argv.join(", ")
        ));
        // A2 (PRODUCTION_READY_UPGRADE): narrow C returns arrive in their
        // C ABI width — C `int` is i32, `_Bool`/`byte` are i8 — and the
        // callee only defines those bits. Extend into the in-language i64
        // representation so a C `-1` reads as -1, not 4294967295 (the bug
        // that forced doshvibe's 1001+ sentinel workaround). `int`/`u64`
        // externs stay i64: the runtime's sn_* ABI is int64_t.
        let r = match &sig.ret {
            Type::I32 | Type::I16 | Type::I8 => {
                let e = self.t();
                self.line(&format!("{e} = sext {rty} {r} to i64"));
                e
            }
            Type::U32 | Type::U16 | Type::U8 | Type::Byte | Type::Bool => {
                let e = self.t();
                self.line(&format!("{e} = zext {rty} {r} to i64"));
                e
            }
            _ => r,
        };
        // A C function returning `char *` hands back a raw string; adopt it
        // into the SN heap so the value is refcounted like any other.
        if sig.ret == Type::Str {
            let s = self.t();
            self.line(&format!("{s} = call ptr @sn_str_from_cstr(ptr {r})"));
            return (s, Type::Str);
        }
        (r, sig.ret.clone())
    }
}

impl Cx<'_> {
    pub(super) fn cast_val(&mut self, v: String, from: &Type, to: &Type) -> String {
        if from == to {
            return v;
        }
        // enum <-> int: identity at runtime (type-level only)
        if matches!(from, Type::Enum(_)) && to.is_fixed_int() {
            return v;
        }
        if from.is_fixed_int() && matches!(to, Type::Enum(_)) {
            return self.wrap_int(v, from);
        }
        // int -> int: wrap to target width
        if from.is_fixed_int() && to.is_fixed_int() {
            return self.wrap_int(v, to);
        }
        // int -> float
        if from.is_fixed_int() && *to == Type::Float {
            let r = self.t();
            self.line(&format!("{r} = sitofp i64 {v} to double"));
            return r;
        }
        // float -> int (truncate)
        if *from == Type::Float && to.is_fixed_int() {
            let r = self.t();
            self.line(&format!("{r} = fptosi double {v} to i64"));
            return self.wrap_int(r, to);
        }
        // dec <-> float
        if let (Type::Dec(s), Type::Float) = (from, to) {
            let mut p = 1.0f64;
            for _ in 0..*s {
                p *= 10.0;
            }
            let raw_fp = self.t();
            self.line(&format!("{raw_fp} = sitofp i64 {v} to double"));
            let r = self.t();
            let p_hex = format!("0x{:016X}", p.to_bits());
            self.line(&format!("{r} = fdiv double {raw_fp}, {p_hex}"));
            return r;
        }
        if let (Type::Float, Type::Dec(s)) = (from, to) {
            let mut p = 1.0f64;
            for _ in 0..*s {
                p *= 10.0;
            }
            let scaled = self.t();
            let p_hex = format!("0x{:016X}", p.to_bits());
            self.line(&format!("{scaled} = fmul double {v}, {p_hex}"));
            let r = self.t();
            self.line(&format!("{r} = fptosi double {scaled} to i64"));
            return r;
        }
        // float -> float identity handled above
        let v = match (from, to) {
            (_, Type::Str) => self.to_str(v, from),
            (_, Type::Float) if *from == Type::Str => {
                let r = self.t();
                self.line(&format!("{r} = call double @sn_f64_from_str(ptr {v})"));
                r
            }
            (Type::Str, Type::Int) => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @sn_i64_from_str(ptr {v})"));
                r
            }
            (Type::Int, Type::Dec(s)) => {
                let mut p = 1i64;
                for _ in 0..*s {
                    p *= 10;
                }
                let r = self.t();
                self.line(&format!("{r} = mul i64 {v}, {p}"));
                r
            }
            (Type::Dec(_), Type::Int) => v,
            (Type::Int, Type::Bool) | (Type::Bool, Type::Int) => v,
            _ => v,
        };
        // Z0.5: cast(<int>, ptr) is the explicit-address escape — lower it
        // as a real inttoptr, never by formatting the integer as a pointer
        // constant (`ptr 0` is invalid LLVM; the implicit raw-int-to-ptr
        // passthrough at extern params is now a checked error).
        let v = if matches!(to, Type::Ptr)
            && (matches!(from, Type::Int | Type::U64) || from.is_fixed_int())
        {
            let r = self.t();
            self.line(&format!("{r} = inttoptr i64 {v} to ptr"));
            r
        } else {
            v
        };
        v
    }

    pub(super) fn coerce(&mut self, v: String, from: &Type, to: &Type) -> (String, Type) {
        if let (Type::Tuple(from_ts), Type::Tuple(to_ts)) = (from, to) {
            if from_ts != to_ts && from_ts.len() == to_ts.len() {
                let from_ll = tuple_ll(from_ts);
                let to_ll = tuple_ll(to_ts);
                let mut agg = "zeroinitializer".to_string();
                for (i, (ft, tt)) in from_ts.iter().zip(to_ts.iter()).enumerate() {
                    let el = self.t();
                    self.line(&format!("{el} = extractvalue {from_ll} {v}, {i}"));
                    let (cel, _) = self.coerce(el, ft, tt);
                    let next = self.t();
                    self.line(&format!(
                        "{next} = insertvalue {to_ll} {agg}, {} {cel}, {i}",
                        llty(tt)
                    ));
                    agg = next;
                }
                return (agg, to.clone());
            }
        }
        if from != to && *to == Type::Float {
            if let Type::Dec(s) = from {
                let mut p = 1.0f64;
                for _ in 0..*s {
                    p *= 10.0;
                }
                let raw_fp = self.t();
                self.line(&format!("{raw_fp} = sitofp i64 {v} to double"));
                let r = self.t();
                let p_hex = format!("0x{:016X}", p.to_bits());
                self.line(&format!("{r} = fdiv double {raw_fp}, {p_hex}"));
                return (r, to.clone());
            }
            if from.int_min_max().is_some() || *from == Type::Int {
                let r = self.t();
                self.line(&format!("{r} = sitofp i64 {v} to double"));
                return (r, to.clone());
            }
        }
        if to.assignable_from(from, &self.db.blueprints) && from != to {
            if matches!(to, Type::Optional(inner) if !inner.is_ptr() && from != &Type::None) {
                let b = self.t();
                if matches!(to, Type::Optional(inner) if **inner == Type::Float) {
                    self.line(&format!("{b} = call ptr @sn_box_f64(double {v})"));
                } else {
                    self.line(&format!("{b} = call ptr @sn_box_i64(i64 {v})"));
                }
                return (b, to.clone());
            }
            if from == &Type::None {
                return ("null".into(), to.clone());
            }
        }
        (v, to.clone())
    }

    pub(super) fn as_i1(&mut self, v: String) -> String {
        if v == "null" {
            let t = self.t();
            self.line(&format!("{t} = add i1 0, 0"));
            return t;
        }
        let t = self.t();
        self.line(&format!("{t} = icmp ne i64 {v}, 0"));
        t
    }

    pub(super) fn eq_vals(&mut self, a: String, b: String, t: &Type) -> String {
        let c = self.t();
        if t == &Type::Str {
            self.line(&format!("{c} = call i64 @sn_str_eq(ptr {a}, ptr {b})"));
            return c;
        }
        if let Type::Enum(en) = t {
            if self.db.is_algebraic_enum(en) {
                self.line(&format!("{c} = call i64 @sn_enum_eq(ptr {a}, ptr {b})"));
                return c;
            }
        }
        let i = self.t();
        if t == &Type::Float {
            self.line(&format!("{i} = fcmp oeq double {a}, {b}"));
        } else if t.is_ptr() {
            self.line(&format!("{i} = icmp eq ptr {a}, {b}"));
        } else {
            self.line(&format!("{i} = icmp eq i64 {a}, {b}"));
        }
        let z = self.t();
        self.line(&format!("{z} = zext i1 {i} to i64"));
        z
    }

    pub(super) fn as_bits(&mut self, v: String, t: &Type) -> String {
        if t == &Type::Float {
            let r = self.t();
            self.line(&format!("{r} = bitcast double {v} to i64"));
            return r;
        }
        if t.is_ptr() || matches!(t, Type::Optional(_)) {
            let r = self.t();
            self.line(&format!("{r} = ptrtoint ptr {v} to i64"));
            r
        } else {
            v
        }
    }

    /* SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the SFC
       intrinsics' int-arg reader — the coordinates/keys/codes ride as
       i64 (the as_bits pass-through; the collection args go through
       as_ptr instead — the lane-backed header pointer). */
    pub(super) fn sfc_i(&mut self, vs: &[(String, Type)], i: usize) -> String {
        let a = vs.get(i).cloned().unwrap_or(("0".into(), Type::Int));
        self.as_bits(a.0, &a.1)
    }

    pub(super) fn from_bits(&mut self, bits: String, t: &Type) -> String {
        if t == &Type::Float {
            let r = self.t();
            self.line(&format!("{r} = bitcast i64 {bits} to double"));
            return r;
        }
        if t.is_ptr() || matches!(t, Type::Optional(_)) {
            let r = self.t();
            self.line(&format!("{r} = inttoptr i64 {bits} to ptr"));
            r
        } else {
            bits
        }
    }

    pub(super) fn coerce_narrow(&mut self, v: String, from: &Type, to: &Type) -> (String, Type) {
        if let Type::Optional(inner) = from {
            if to == inner.as_ref() {
                if inner.is_ptr() || matches!(inner.as_ref(), Type::Optional(_) | Type::Json) {
                    return (v, to.clone());
                }
                let u = self.t();
                if inner.as_ref() == &Type::Float {
                    self.line(&format!("{u} = call double @sn_unbox_f64(ptr {v})"));
                } else {
                    self.line(&format!("{u} = call i64 @sn_unbox_i64(ptr {v})"));
                }
                return (u, to.clone());
            }
        }
        self.coerce(v, from, to)
    }
}
