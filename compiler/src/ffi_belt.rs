//! FFI Belt & Gate Manifest Verifier (`E1101`, `E1102`, `E1103`).
//!
//! Cryptographically pins C-ABI signatures of `extern` declarations using
//! FIPS-verified SHA-256 (`cert::sha256_hex`), enforces explicit `@ffi_gate(...)`
//! call sites for belted FFI symbols, validates C-ABI type safety across the
//! boundary, and detects stale or tampered FFI Belt manifests (`sn-ffi-belt-manifest-v1`).
//!
//! Diagnostics:
//!   - E1101: Ungated FFI call site (calling a belted extern without `@ffi_gate("sym")`,
//!            or calling an ungranted extern from a `@ffi_gate`-annotated function).
//!   - E1102: Stale manifest entry (manifest symbol removed or ABI digest drifted).
//!   - E1103: Belt/ABI invalid (non-C-ABI type on belted extern, malformed/mismatched
//!            `@belt("sha256:...")` digest, invalid belt version, or missing manifest entry).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ast::{Arg, Expr, ExprKind, ExternItem, FnItem, InterpPart, Item, Program, Stmt, TypeAst};
use crate::cert::sha256_hex;
use crate::diag::Diagnostics;

pub const BELT_MANIFEST_HEADER: &str = "sn-ffi-belt-manifest-v1";
pub const BELT_ABI_VERSION: u32 = 1;

/// Map a parsed SNlang `TypeAst` to its canonical C-ABI descriptor, or return
/// `Err(reason)` if the type is managed/non-C-ABI across an FFI belt.
pub fn canonical_c_abi_type(ty: &TypeAst) -> Result<String, String> {
    match ty {
        TypeAst::Int => Ok("i64".to_string()),
        TypeAst::I8 => Ok("i8".to_string()),
        TypeAst::I16 => Ok("i16".to_string()),
        TypeAst::I32 => Ok("i32".to_string()),
        TypeAst::U8 | TypeAst::Byte => Ok("u8".to_string()),
        TypeAst::U16 => Ok("u16".to_string()),
        TypeAst::U32 => Ok("u32".to_string()),
        TypeAst::U64 => Ok("u64".to_string()),
        TypeAst::Float => Ok("f64".to_string()),
        TypeAst::Bool => Ok("bool".to_string()),
        TypeAst::Ptr => Ok("ptr".to_string()),
        TypeAst::TapeDelta(tier) => Ok(format!("tape_delta({tier}):ptr")),
        TypeAst::Record(n) => Ok(format!("struct:{n}")),
        TypeAst::Enum(n) => Ok(format!("enum:{n}")),
        TypeAst::Array(elem, len) => {
            let ct = canonical_c_abi_type(elem)?;
            Ok(format!("[{ct};{len}]"))
        }
        TypeAst::Named(n) => match n.as_str() {
            "int" | "i64" => Ok("i64".to_string()),
            "i32" => Ok("i32".to_string()),
            "i16" => Ok("i16".to_string()),
            "i8" => Ok("i8".to_string()),
            "u64" => Ok("u64".to_string()),
            "u32" => Ok("u32".to_string()),
            "u16" => Ok("u16".to_string()),
            "u8" | "byte" => Ok("u8".to_string()),
            "float" | "f64" => Ok("f64".to_string()),
            "f32" => Ok("f32".to_string()),
            "bool" => Ok("bool".to_string()),
            "ptr" | "cstr" => Ok("ptr".to_string()),
            "void" => Ok("void".to_string()),
            "str" => Err("managed 'str' is not raw C-ABI safe (use 'ptr' or 'cstr')".to_string()),
            "json" | "any" => Err(format!("managed dynamic type '{n}' is not C-ABI safe")),
            other => Ok(format!("struct:{other}")),
        },
        TypeAst::Str => Err("managed 'str' is not raw C-ABI safe (use 'ptr' or 'cstr')".to_string()),
        TypeAst::Error => Err("managed 'error' type is not C-ABI safe".to_string()),
        TypeAst::Dec(_) => Err("decimal 'dec' type is not raw C-ABI safe".to_string()),
        TypeAst::Mut(_) => Err("exclusive borrow 'mut<T>' is not raw C-ABI safe (use 'ptr')".to_string()),
        TypeAst::Generic(name, _) => {
            if name == "ptr" {
                Ok("ptr".to_string())
            } else {
                Err(format!(
                    "managed generic type '{name}<...>' is not C-ABI safe across an FFI belt"
                ))
            }
        }
        TypeAst::Any => Err("managed dynamic type 'any' is not C-ABI safe".to_string()),
        TypeAst::List(_) => Err("managed 'list<T>' is not C-ABI safe across an FFI belt".to_string()),
        TypeAst::Map(_, _) => Err("managed 'map<K, V>' is not C-ABI safe across an FFI belt".to_string()),
        TypeAst::Chan(_) => Err("managed 'chan<T>' is not C-ABI safe across an FFI belt".to_string()),
        TypeAst::Ref(_) => Err("managed 'ref<T>' is not C-ABI safe (use 'ptr')".to_string()),
        TypeAst::Own(_) => Err("managed 'own<T>' is not C-ABI safe (use 'ptr')".to_string()),
        TypeAst::Pool(_) => Err("lane-backed 'pool<T>' is not C-ABI safe".to_string()),
        TypeAst::Handle(_) => Err("pool 'handle<T>' is not raw C-ABI safe".to_string()),
        TypeAst::Link(_) => Err("self-relative 'link<T>' is not raw C-ABI safe".to_string()),
        TypeAst::Morton { .. } => Err("lane-backed 'morton' layout is not C-ABI safe".to_string()),
        TypeAst::Hilbert(_, _) => Err("lane-backed 'hilbert' layout is not C-ABI safe".to_string()),
        TypeAst::Tape(_) => Err("lane-backed 'tape<T>' is not C-ABI safe".to_string()),
        TypeAst::Optional(_) => Err("optional type 'T?' is not C-ABI safe".to_string()),
        TypeAst::Tuple(_) => Err("tuple type is not C-ABI safe".to_string()),
        TypeAst::Fn { .. } => Err("SNlang closure/fn type is not C-ABI safe (use 'ptr')".to_string()),
    }
}

/// Return bare lowercase 64-character SHA-256 hex digest (stripping `sha256:` prefix from `cert::sha256_hex`).
pub fn raw_sha256_hex(bytes: &[u8]) -> String {
    let s = sha256_hex(bytes);
    s.strip_prefix("sha256:").unwrap_or(&s).to_ascii_lowercase()
}

/// Build the canonical C-ABI signature string and SHA-256 hex digest for an `extern` fn.
pub fn compute_extern_abi(lib: &str, ef: &FnItem) -> Result<(String, String), String> {
    let sym = ef.symbol_name.as_deref().unwrap_or(&ef.name);
    let mut param_tys = Vec::with_capacity(ef.params.len());
    for p in &ef.params {
        let ct = canonical_c_abi_type(&p.ty)?;
        if p.is_inout {
            param_tys.push(format!("inout:{ct}"));
        } else {
            param_tys.push(ct);
        }
    }
    let ret_ty = match &ef.ret {
        Some(r) => canonical_c_abi_type(r)?,
        None => "void".to_string(),
    };
    let canonical = format!(
        "sn-ffi-abi-v{}|lib={}|sym={}|params=({})|ret={}",
        BELT_ABI_VERSION,
        lib,
        sym,
        param_tys.join(","),
        ret_ty
    );
    let digest = raw_sha256_hex(canonical.as_bytes());
    Ok((canonical, digest))
}

/// Validate a `sha256:<64-hex>` digest string and return the lowercase 64-char hex.
pub fn parse_sha256_pin(raw: &str) -> Result<String, String> {
    let hex = raw
        .strip_prefix("sha256:")
        .ok_or_else(|| format!("expected 'sha256:<64-hex>', got '{raw}'"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid sha256 hex digest '{raw}' (expected 64 hex chars)"));
    }
    Ok(hex.to_ascii_lowercase())
}

/// One entry in an FFI Belt manifest (`sn-ffi-belt-manifest-v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeltManifestEntry {
    pub lib: String,
    pub symbol: String,
    pub abi_sha256: String,
    pub canonical_sig: String,
}

/// Deterministic, sorted FFI Belt manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FfiBeltManifest {
    /// Keyed by `(lib, symbol)` for canonical deterministic ordering.
    pub entries: BTreeMap<(String, String), BeltManifestEntry>,
}

impl FfiBeltManifest {
    /// Mint a fresh manifest from all `extern` blocks in `programs`.
    pub fn mint(programs: &[Program]) -> Result<Self, String> {
        let mut entries = BTreeMap::new();
        for p in programs {
            for item in &p.items {
                if let Item::Extern(eb) = item {
                    for ef in &eb.funcs {
                        let (canonical_sig, abi_sha256) = compute_extern_abi(&eb.lib, ef)?;
                        let symbol = ef.symbol_name.clone().unwrap_or_else(|| ef.name.clone());
                        entries.insert(
                            (eb.lib.clone(), symbol.clone()),
                            BeltManifestEntry {
                                lib: eb.lib.clone(),
                                symbol,
                                abi_sha256,
                                canonical_sig,
                            },
                        );
                    }
                }
            }
        }
        Ok(FfiBeltManifest { entries })
    }

    /// Render the manifest in canonical deterministic text format.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(BELT_MANIFEST_HEADER);
        out.push('\n');
        for e in self.entries.values() {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                e.lib, e.symbol, e.abi_sha256, e.canonical_sig
            ));
        }
        out
    }

    /// Parse a manifest and validate header, hex digests, and sorted order.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header = lines
            .next()
            .ok_or_else(|| "empty FFI belt manifest [E1103]".to_string())?;
        if header.trim() != BELT_MANIFEST_HEADER {
            return Err(format!(
                "E1103: invalid FFI belt manifest header '{}' (expected '{}') [E1103]",
                header.trim(),
                BELT_MANIFEST_HEADER
            ));
        }
        let mut entries = BTreeMap::new();
        let mut prev_key: Option<(String, String)> = None;
        for (idx, line) in lines.enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split('\t').collect();
            if parts.len() != 4 {
                return Err(format!(
                    "E1103: malformed FFI belt manifest line {} (expected 4 tab-separated fields) [E1103]",
                    idx + 2
                ));
            }
            let (lib, sym, digest, sig) = (parts[0], parts[1], parts[2], parts[3]);
            if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!(
                    "E1103: invalid sha256 digest '{}' for '{}::{}' in FFI belt manifest [E1103]",
                    digest, lib, sym
                ));
            }
            let key = (lib.to_string(), sym.to_string());
            if let Some(prev) = &prev_key {
                if &key <= prev {
                    return Err(format!(
                        "E1103: unsorted or duplicate FFI belt manifest entry '{}::{}' [E1103]",
                        lib, sym
                    ));
                }
            }
            prev_key = Some(key.clone());
            entries.insert(
                key,
                BeltManifestEntry {
                    lib: lib.to_string(),
                    symbol: sym.to_string(),
                    abi_sha256: digest.to_ascii_lowercase(),
                    canonical_sig: sig.to_string(),
                },
            );
        }
        Ok(FfiBeltManifest { entries })
    }
}

fn arg_expr(a: &Arg) -> &Expr {
    match a {
        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
    }
}

struct ExternInfo<'a> {
    lib: &'a str,
    ef: &'a FnItem,
    is_belted: bool,
}

/// Verify inline `@belt(...)` ABI pins (`E1103`) and `@ffi_gate(...)` call sites (`E1101`),
/// plus optional manifest verification (`E1102` / `E1103`).
pub fn verify_programs(
    programs: &[Program],
    manifest: Option<&FfiBeltManifest>,
    diag: &mut Diagnostics,
) {
    let mut externs: HashMap<String, ExternInfo> = HashMap::new();
    let mut live_by_key: HashMap<(String, String), (&ExternItem, &FnItem, Result<(String, String), String>)> =
        HashMap::new();

    // 1. Inspect all extern declarations & validate @belt(...) pins (E1103)
    for p in programs {
        for item in &p.items {
            if let Item::Extern(eb) = item {
                for ef in &eb.funcs {
                    let abi_res = compute_extern_abi(&eb.lib, ef);
                    let sym = ef.symbol_name.clone().unwrap_or_else(|| ef.name.clone());
                    let is_belted = ef.belt.is_some();

                    if let Some(belt) = &ef.belt {
                        if belt.version != BELT_ABI_VERSION {
                            diag.error(
                                ef.span,
                                format!(
                                    "E1103: belt/ABI invalid on extern '{}' — unsupported belt version {} (expected {}); re-mint [E1103]",
                                    ef.name, belt.version, BELT_ABI_VERSION
                                ),
                            );
                        }
                        match &abi_res {
                            Err(reason) => {
                                diag.error(
                                    ef.span,
                                    format!(
                                        "E1103: belt/ABI invalid on extern '{}' — {} [E1103]",
                                        ef.name, reason
                                    ),
                                );
                            }
                            Ok((canonical, actual_hex)) => {
                                if let Some(pin) = &belt.abi_pin {
                                    match parse_sha256_pin(pin) {
                                        Err(msg) => {
                                            diag.error(
                                                ef.span,
                                                format!(
                                                    "E1103: belt/ABI invalid on extern '{}' — {} [E1103]",
                                                    ef.name, msg
                                                ),
                                            );
                                        }
                                        Ok(expected_hex) => {
                                            if &expected_hex != actual_hex {
                                                diag.error(
                                                    ef.span,
                                                    format!(
                                                        "E1103: belt/ABI invalid on extern '{}' — pinned sha256:{} does not match computed sha256:{} for '{}' (re-earn or re-mint) [E1103]",
                                                        ef.name, expected_hex, actual_hex, canonical
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    externs.insert(
                        ef.name.clone(),
                        ExternInfo {
                            lib: &eb.lib,
                            ef,
                            is_belted,
                        },
                    );
                    live_by_key.insert((eb.lib.clone(), sym), (eb, ef, abi_res));
                }
            }
        }
    }

    // 2. Verify against external manifest if provided (E1102 stale + E1103 missing/invalid)
    if let Some(mf) = manifest {
        for ((lib, sym), entry) in &mf.entries {
            match live_by_key.get(&(lib.clone(), sym.clone())) {
                None => {
                    diag.error(
                        crate::span::Span { file: 0, start: 0, end: 0 },
                        format!(
                            "E1102: stale manifest entry — extern '{}::{}' in manifest no longer exists in program [E1102]",
                            lib, sym
                        ),
                    );
                }
                Some((_, ef, abi_res)) => match abi_res {
                    Err(reason) => {
                        diag.error(
                            ef.span,
                            format!(
                                "E1103: belt/ABI invalid on manifest-pinned extern '{}::{}' — {} [E1103]",
                                lib, sym, reason
                            ),
                        );
                    }
                    Ok((canonical, actual_hex)) => {
                        if actual_hex != &entry.abi_sha256 {
                            diag.error(
                                ef.span,
                                format!(
                                    "E1102: stale manifest entry for '{}::{}' — manifest sha256:{} != live sha256:{} ('{}'); re-mint manifest [E1102]",
                                    lib, sym, entry.abi_sha256, actual_hex, canonical
                                ),
                            );
                        }
                    }
                },
            }
        }
        // Any belted extern missing from the manifest -> E1103
        for ((lib, sym), (_, ef, _)) in &live_by_key {
            if ef.belt.is_some() && !mf.entries.contains_key(&(lib.clone(), sym.clone())) {
                diag.error(
                    ef.span,
                    format!(
                        "E1103: belt/ABI invalid — belted extern '{}::{}' is missing from FFI belt manifest (re-mint) [E1103]",
                        lib, sym
                    ),
                );
            }
        }
    }

    // 3. Enforce @ffi_gate(...) at every FFI call site (E1101)
    for p in programs {
        for item in &p.items {
            if let Item::Fn(f) = item {
                let gate_set: Option<HashSet<&str>> = f
                    .ffi_gates
                    .as_ref()
                    .map(|gs| gs.iter().map(|s| s.as_str()).collect());
                check_stmts_gates(&f.name, &f.body, &externs, gate_set.as_ref(), diag);
            }
        }
    }
}

fn check_stmts_gates(
    fn_name: &str,
    stmts: &[Stmt],
    externs: &HashMap<String, ExternInfo>,
    gates: Option<&HashSet<&str>>,
    diag: &mut Diagnostics,
) {
    for s in stmts {
        match s {
            Stmt::Decl { value, .. } => {
                if let Some(e) = value {
                    check_expr_gates(fn_name, e, externs, gates, diag);
                }
            }
            Stmt::Assign { target, value, .. } => {
                check_expr_gates(fn_name, target, externs, gates, diag);
                check_expr_gates(fn_name, value, externs, gates, diag);
            }
            Stmt::Return { value, .. } => {
                if let Some(e) = value {
                    check_expr_gates(fn_name, e, externs, gates, diag);
                }
            }
            Stmt::Expr(e) => check_expr_gates(fn_name, e, externs, gates, diag),
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                check_expr_gates(fn_name, cond, externs, gates, diag);
                check_stmts_gates(fn_name, then_body, externs, gates, diag);
                for (c, b) in else_ifs {
                    check_expr_gates(fn_name, c, externs, gates, diag);
                    check_stmts_gates(fn_name, b, externs, gates, diag);
                }
                if let Some(eb) = else_body {
                    check_stmts_gates(fn_name, eb, externs, gates, diag);
                }
            }
            Stmt::While { cond, body, .. } => {
                check_expr_gates(fn_name, cond, externs, gates, diag);
                check_stmts_gates(fn_name, body, externs, gates, diag);
            }
            Stmt::ForCount {
                init,
                cond,
                step,
                body,
                ..
            } => {
                check_stmts_gates(fn_name, &[(**init).clone()], externs, gates, diag);
                check_expr_gates(fn_name, cond, externs, gates, diag);
                check_stmts_gates(fn_name, &[(**step).clone()], externs, gates, diag);
                check_stmts_gates(fn_name, body, externs, gates, diag);
            }
            Stmt::ForIn { iter, body, .. } => {
                check_expr_gates(fn_name, iter, externs, gates, diag);
                check_stmts_gates(fn_name, body, externs, gates, diag);
            }
            Stmt::Wave { body, .. }
            | Stmt::NurseryBlock { body, .. }
            | Stmt::Region { body, .. }
            | Stmt::Defer { body, .. }
            | Stmt::ErrDefer { body, .. } => {
                check_stmts_gates(fn_name, body, externs, gates, diag);
            }
            Stmt::New { args, .. } => {
                for a in args {
                    check_expr_gates(fn_name, arg_expr(a), externs, gates, diag);
                }
            }
            _ => {}
        }
    }
}

fn check_expr_gates(
    fn_name: &str,
    expr: &Expr,
    externs: &HashMap<String, ExternInfo>,
    gates: Option<&HashSet<&str>>,
    diag: &mut Diagnostics,
) {
    match &expr.kind {
        ExprKind::Unary { expr: inner, .. } => check_expr_gates(fn_name, inner, externs, gates, diag),
        ExprKind::Binary { lhs, rhs, .. } => {
            check_expr_gates(fn_name, lhs, externs, gates, diag);
            check_expr_gates(fn_name, rhs, externs, gates, diag);
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for it in items {
                check_expr_gates(fn_name, it, externs, gates, diag);
            }
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                check_expr_gates(fn_name, k, externs, gates, diag);
                check_expr_gates(fn_name, v, externs, gates, diag);
            }
        }
        ExprKind::Interpolate { parts } => {
            for part in parts {
                if let InterpPart::Expr(e) = part {
                    check_expr_gates(fn_name, e, externs, gates, diag);
                }
            }
        }
        ExprKind::Index { base, index } => {
            check_expr_gates(fn_name, base, externs, gates, diag);
            check_expr_gates(fn_name, index, externs, gates, diag);
        }
        ExprKind::Member { base, .. } => check_expr_gates(fn_name, base, externs, gates, diag),
        ExprKind::Call { callee, args, .. } => {
            for a in args {
                check_expr_gates(fn_name, arg_expr(a), externs, gates, diag);
            }
            if let ExprKind::Ident(callee_name) = &callee.kind {
                if let Some(info) = externs.get(callee_name) {
                    let sym = info.ef.symbol_name.as_deref().unwrap_or(&info.ef.name);
                    let must_gate = info.is_belted || gates.is_some();
                    if must_gate {
                        let qualified = format!("{}::{}", info.lib, sym);
                        let lib_wild = format!("{}::*", info.lib);
                        let permitted = gates
                            .map(|gs| {
                                gs.contains("*")
                                    || gs.contains(callee_name.as_str())
                                    || gs.contains(sym)
                                    || gs.contains(qualified.as_str())
                                    || gs.contains(lib_wild.as_str())
                            })
                            .unwrap_or(false);
                        if !permitted {
                            diag.error(
                                expr.span,
                                format!(
                                    "E1101: ungated FFI call site in '{}' — extern '{}::{}' requires @ffi_gate(\"{}\") [E1101]",
                                    fn_name, info.lib, sym, callee_name
                                ),
                            );
                        }
                    }
                }
            } else {
                check_expr_gates(fn_name, callee, externs, gates, diag);
            }
        }
        _ => {}
    }
}

/// Entry point invoked from `check_programs_opts`.
/// If `SN_FFI_BELT_MANIFEST` is set in the environment, loads and verifies against it.
pub fn verify_programs_default(programs: &[Program], diag: &mut Diagnostics) {
    #[cfg(not(target_arch = "wasm32"))]
    let env_manifest: Option<FfiBeltManifest> = std::env::var("SN_FFI_BELT_MANIFEST")
        .ok()
        .and_then(|path| {
            if path.is_empty() {
                return None;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => match FfiBeltManifest::parse(&text) {
                    Ok(mf) => Some(mf),
                    Err(msg) => {
                        diag.error(crate::span::Span { file: 0, start: 0, end: 0 }, msg);
                        None
                    }
                },
                Err(e) => {
                    diag.error(
                        crate::span::Span { file: 0, start: 0, end: 0 },
                        format!(
                            "E1103: failed to read FFI belt manifest '{}': {} [E1103]",
                            path, e
                        ),
                    );
                    None
                }
            }
        });
    #[cfg(target_arch = "wasm32")]
    let env_manifest: Option<FfiBeltManifest> = None;

    verify_programs(programs, env_manifest.as_ref(), diag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_render_parse_roundtrip_and_tamper_rejection() {
        let mut mf = FfiBeltManifest::default();
        let sig = "sn-ffi-abi-v1|lib=c|sym=abs|params=(i64)|ret=i64".to_string();
        let dig = raw_sha256_hex(sig.as_bytes());
        mf.entries.insert(
            ("c".into(), "abs".into()),
            BeltManifestEntry {
                lib: "c".into(),
                symbol: "abs".into(),
                abi_sha256: dig,
                canonical_sig: sig,
            },
        );
        let rendered = mf.render();
        let parsed = FfiBeltManifest::parse(&rendered).expect("valid manifest");
        assert_eq!(parsed, mf);
        assert_eq!(parsed.render(), rendered);

        // Tampered header rejected with E1103
        let bad = rendered.replace(BELT_MANIFEST_HEADER, "bad-header");
        assert!(FfiBeltManifest::parse(&bad).unwrap_err().contains("E1103"));
    }
}
