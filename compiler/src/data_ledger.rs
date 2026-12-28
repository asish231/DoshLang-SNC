//! Track #7: Data Ledger v2 — Schema Epoch Evolution, Graph Reachability &
//! Total Migration Verifier (`E1601`, `E1602`, `E1613`, `E1615`).
//!
//! Enforces compile-time schema governance with zero runtime overhead:
//!   - `E1601` (Error): Definition changed without epoch bump — a record's
//!     structural SHA-256 fingerprint changed while its `@epoch` version stayed
//!     constant (against `SN_DATA_LEDGER_BASELINE` or an inline `pin`).
//!   - `E1602` (Error): Non-total migration — a `@migrate(from = ..., to = ...)`
//!     function is not statically total (missing return on a branch, invokes a
//!     partial/panicking operation like `panic`/`assert`/`unwrap`, contains an
//!     unbounded loop, or divides by a non-literal denominator).
//!   - `E1613` (Error): Orphan epoch — a declared schema epoch `v < v_head` has
//!     no directed path of total forward migrations reaching the family's head
//!     epoch `v_head` (or a `@migrate` references an unknown record).
//!   - `E1615` (Error): Boundary refusal — a `@schema_boundary(...)` or ledger
//!     boundary check detected a structural fingerprint mismatch, reporting BOTH
//!     SHA-256 fingerprints and a field-level structural diff.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::ast::{
    Arg, BinOp, Expr, ExprKind, FnItem, Item, Program, RecordItem, Stmt, TypeAst,
};
use crate::cert::sha256_hex;
use crate::diag::Diagnostics;
use crate::span::Span;

pub const DATA_LEDGER_HEADER: &str = "sn-data-ledger-v1";

/// Canonical deterministic type representation for schema structural hashing.
pub fn canonical_schema_type(ty: &TypeAst) -> String {
    match ty {
        TypeAst::Int => "i64".into(),
        TypeAst::I8 => "i8".into(),
        TypeAst::I16 => "i16".into(),
        TypeAst::I32 => "i32".into(),
        TypeAst::U8 | TypeAst::Byte => "u8".into(),
        TypeAst::U16 => "u16".into(),
        TypeAst::U32 => "u32".into(),
        TypeAst::U64 => "u64".into(),
        TypeAst::Float => "f64".into(),
        TypeAst::Str => "str".into(),
        TypeAst::Bool => "bool".into(),
        TypeAst::Error => "error".into(),
        TypeAst::Dec(n) => format!("dec({n})"),
        TypeAst::Mut(inner) => format!("mut<{}>", canonical_schema_type(inner)),
        TypeAst::Ptr => "ptr".into(),
        TypeAst::Named(n) => n.clone(),
        TypeAst::Generic(n, args) => {
            let a: Vec<String> = args.iter().map(canonical_schema_type).collect();
            format!("{n}<{}>", a.join(","))
        }
        TypeAst::Any => "any".into(),
        TypeAst::Record(n) => format!("record:{n}"),
        TypeAst::Enum(n) => format!("enum:{n}"),
        TypeAst::List(e) => format!("list<{}>", canonical_schema_type(e)),
        TypeAst::Map(k, v) => format!(
            "map<{},{}>",
            canonical_schema_type(k),
            canonical_schema_type(v)
        ),
        TypeAst::Chan(e) => format!("chan<{}>", canonical_schema_type(e)),
        TypeAst::Ref(e) => format!("ref<{}>", canonical_schema_type(e)),
        TypeAst::Own(e) => format!("own<{}>", canonical_schema_type(e)),
        TypeAst::Array(e, len) => format!("[{};{len}]", canonical_schema_type(e)),
        TypeAst::Pool(e) => format!("pool<{}>", canonical_schema_type(e)),
        TypeAst::Handle(e) => format!("handle<{}>", canonical_schema_type(e)),
        TypeAst::Link(e) => format!("link<{}>", canonical_schema_type(e)),
        TypeAst::Morton { elem, dims } => {
            let ds: Vec<String> = dims.iter().map(|d| d.to_string()).collect();
            format!("morton<{},[{}]>", canonical_schema_type(elem), ds.join(","))
        }
        TypeAst::Hilbert(k, v) => format!(
            "hilbert<{},{}>",
            canonical_schema_type(k),
            canonical_schema_type(v)
        ),
        TypeAst::Tape(e) => format!("tape<{}>", canonical_schema_type(e)),
        TypeAst::TapeDelta(t) => format!("tape_delta({t})"),
        TypeAst::Optional(e) => format!("{}?", canonical_schema_type(e)),
        TypeAst::Tuple(es) => {
            let parts: Vec<String> = es.iter().map(canonical_schema_type).collect();
            format!("({})", parts.join(","))
        }
        TypeAst::Fn { params, ret } => {
            let ps: Vec<String> = params.iter().map(canonical_schema_type).collect();
            let r = ret
                .as_deref()
                .map(canonical_schema_type)
                .unwrap_or_else(|| "void".into());
            format!("fn({})->{}", ps.join(","), r)
        }
    }
}

/// Canonical `(field_name, canonical_type)` list for a `RecordItem`.
pub fn record_fields_signature(r: &RecordItem) -> Vec<(String, String)> {
    r.fields
        .iter()
        .map(|f| (f.name.clone(), canonical_schema_type(&f.ty)))
        .collect()
}

/// Format fields as `name1:type1,name2:type2`.
pub fn format_fields_sig(fields: &[(String, String)]) -> String {
    fields
        .iter()
        .map(|(n, t)| format!("{n}:{t}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Parse `name1:type1,name2:type2` back into `(name, type)` pairs.
pub fn parse_fields_sig(s: &str) -> Vec<(String, String)> {
    if s.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    // Split on top-level commas (outside `<...>` and `(...)`)
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                let piece = s[start..i].trim();
                if let Some((n, t)) = piece.split_once(':') {
                    out.push((n.trim().to_string(), t.trim().to_string()));
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if let Some((n, t)) = tail.split_once(':') {
        out.push((n.trim().to_string(), t.trim().to_string()));
    }
    out
}

/// Compute the canonical structural descriptor and bare 64-hex SHA-256 digest
/// for a record's layout (packed flag + ordered fields).
pub fn compute_structural_fingerprint(
    packed: bool,
    fields: &[(String, String)],
) -> (String, String) {
    let canonical = format!(
        "sn-schema-struct-v1|packed={}|fields=[{}]",
        packed,
        format_fields_sig(fields)
    );
    let full = sha256_hex(canonical.as_bytes());
    let hex = full
        .strip_prefix("sha256:")
        .unwrap_or(&full)
        .to_ascii_lowercase();
    (canonical, hex)
}

/// Compute a human-readable structural diff between an `old` schema and a `new` schema.
pub fn structural_diff(
    old_packed: bool,
    old_fields: &[(String, String)],
    new_packed: bool,
    new_fields: &[(String, String)],
) -> String {
    let mut diffs = Vec::new();
    if old_packed != new_packed {
        diffs.push(format!("~packed: {old_packed} -> {new_packed}"));
    }
    let old_map: HashMap<&str, &str> = old_fields
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    let new_map: HashMap<&str, &str> = new_fields
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();

    for (n, t) in old_fields {
        match new_map.get(n.as_str()) {
            None => diffs.push(format!("-{n}:{t}")),
            Some(&nt) if nt != t.as_str() => diffs.push(format!("~{n}: {t} -> {nt}")),
            _ => {}
        }
    }
    for (n, t) in new_fields {
        if !old_map.contains_key(n.as_str()) {
            diffs.push(format!("+{n}:{t}"));
        }
    }
    // Detect pure field reordering when names and types match
    if diffs.is_empty() && old_fields != new_fields {
        let old_ord: Vec<&str> = old_fields.iter().map(|(n, _)| n.as_str()).collect();
        let new_ord: Vec<&str> = new_fields.iter().map(|(n, _)| n.as_str()).collect();
        diffs.push(format!(
            "~order: [{}] -> [{}]",
            old_ord.join(","),
            new_ord.join(",")
        ));
    }
    if diffs.is_empty() {
        "no structural change".to_string()
    } else {
        diffs.join("; ")
    }
}

/// One entry in a canonical `DataLedger` (`sn-data-ledger-v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLedgerEntry {
    pub family: String,
    pub epoch: u32,
    pub record_name: String,
    pub packed: bool,
    pub fields: Vec<(String, String)>,
    pub structural_sha256: String,
}

/// Deterministic, sorted Data Ledger snapshot (`sn-data-ledger-v1`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataLedger {
    /// Keyed by `(family, epoch)` for deterministic ordering.
    pub entries: BTreeMap<(String, u32), DataLedgerEntry>,
}

impl DataLedger {
    /// Mint a fresh `DataLedger` from all `@epoch(...)`-annotated records in `programs`.
    pub fn mint(programs: &[Program]) -> Self {
        let mut entries = BTreeMap::new();
        for p in programs {
            for item in &p.items {
                if let Item::Record(r) = item {
                    if let Some(spec) = &r.epoch {
                        let family = spec
                            .family
                            .clone()
                            .unwrap_or_else(|| r.name.clone());
                        let fields = record_fields_signature(r);
                        let (_, structural_sha256) =
                            compute_structural_fingerprint(r.packed, &fields);
                        entries.insert(
                            (family.clone(), spec.version),
                            DataLedgerEntry {
                                family,
                                epoch: spec.version,
                                record_name: r.name.clone(),
                                packed: r.packed,
                                fields,
                                structural_sha256,
                            },
                        );
                    }
                }
            }
        }
        Self { entries }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(DATA_LEDGER_HEADER);
        out.push('\n');
        for e in self.entries.values() {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                e.family,
                e.epoch,
                e.record_name,
                e.packed,
                e.structural_sha256,
                format_fields_sig(&e.fields)
            ));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header = lines
            .next()
            .ok_or_else(|| "E1615: empty data ledger [E1615]".to_string())?;
        if header.trim() != DATA_LEDGER_HEADER {
            return Err(format!(
                "E1615: invalid data ledger header '{}' (expected '{}') [E1615]",
                header.trim(),
                DATA_LEDGER_HEADER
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
                    "E1615: malformed data ledger line {} (expected 6 tab-separated fields) [E1615]",
                    idx + 2
                ));
            }
            let family = parts[0].to_string();
            let epoch: u32 = parts[1].parse().map_err(|_| {
                format!(
                    "E1615: invalid epoch '{}' on data ledger line {} [E1615]",
                    parts[1],
                    idx + 2
                )
            })?;
            let record_name = parts[2].to_string();
            let packed: bool = parts[3].parse().map_err(|_| {
                format!(
                    "E1615: invalid packed flag '{}' on data ledger line {} [E1615]",
                    parts[3],
                    idx + 2
                )
            })?;
            let structural_sha256 = parts[4].to_ascii_lowercase();
            let fields = parse_fields_sig(parts[5]);
            let (_, expected_hex) = compute_structural_fingerprint(packed, &fields);
            if structural_sha256 != expected_hex {
                return Err(format!(
                    "E1615: tampered data ledger entry '{}@v{}' — recorded sha256:{} != fields sha256:{} [E1615]",
                    family, epoch, structural_sha256, expected_hex
                ));
            }
            entries.insert(
                (family.clone(), epoch),
                DataLedgerEntry {
                    family,
                    epoch,
                    record_name,
                    packed,
                    fields,
                    structural_sha256,
                },
            );
        }
        Ok(Self { entries })
    }
}

/// Normalize a `sha256:<64-hex>` pin string.
fn parse_sha256_pin(raw: &str) -> Result<String, String> {
    let hex = raw
        .strip_prefix("sha256:")
        .ok_or_else(|| format!("expected 'sha256:<64-hex>', got '{raw}'"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid sha256 hex digest '{raw}'"));
    }
    Ok(hex.to_ascii_lowercase())
}

// ---------------------------------------------------------------------------
// Static Totality Checker for `@migrate(from = ..., to = ...)` (`E1602`)
// ---------------------------------------------------------------------------

fn arg_expr(a: &Arg) -> &Expr {
    match a {
        Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
    }
}

/// Check whether `stmts` unconditionally returns along every control-flow path.
fn block_always_returns(stmts: &[Stmt]) -> bool {
    for s in stmts {
        match s {
            Stmt::Return { .. } => return true,
            Stmt::If {
                then_body,
                else_body: Some(eb),
                ..
            } => {
                if block_always_returns(then_body) && block_always_returns(eb) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Collect any non-total operations (panics, assertions, unbounded loops,
/// non-literal division/modulo) inside a migration body.
fn check_total_stmts(stmts: &[Stmt], reasons: &mut Vec<String>) {
    for s in stmts {
        match s {
            Stmt::Decl { value, .. } => {
                if let Some(e) = value {
                    check_total_expr(e, reasons);
                }
            }
            Stmt::Assign { target, value, .. } => {
                check_total_expr(target, reasons);
                check_total_expr(value, reasons);
            }
            Stmt::Return { value, .. } => {
                if let Some(e) = value {
                    check_total_expr(e, reasons);
                }
            }
            Stmt::Expr(e) => check_total_expr(e, reasons),
            Stmt::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                check_total_expr(cond, reasons);
                check_total_stmts(then_body, reasons);
                if let Some(eb) = else_body {
                    check_total_stmts(eb, reasons);
                }
            }
            Stmt::While { .. } => {
                reasons.push("contains unbounded 'while' loop (may diverge)".to_string());
            }
            Stmt::ForIn { body, .. } => {
                check_total_stmts(body, reasons);
            }
            _ => {}
        }
    }
}

fn check_total_expr(e: &Expr, reasons: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Binary { op, lhs, rhs } => {
            check_total_expr(lhs, reasons);
            check_total_expr(rhs, reasons);
            if matches!(op, BinOp::Div | BinOp::Mod) {
                match &rhs.kind {
                    ExprKind::Int(v) if *v != 0 => {}
                    _ => reasons.push(
                        "division/modulo by non-constant or zero denominator (potential trap)"
                            .to_string(),
                    ),
                }
            }
        }
        ExprKind::Unary { expr, .. } => check_total_expr(expr, reasons),
        ExprKind::Call { callee, args, .. } => {
            for a in args {
                check_total_expr(arg_expr(a), reasons);
            }
            if let ExprKind::Ident(name) = &callee.kind {
                if matches!(
                    name.as_str(),
                    "panic" | "abort" | "assert" | "exit" | "unreachable" | "todo"
                ) {
                    reasons.push(format!("calls partial/aborting operation '{name}'"));
                }
            } else if let ExprKind::Member { base, name } = &callee.kind {
                check_total_expr(base, reasons);
                if matches!(name.as_str(), "unwrap" | "expect") {
                    reasons.push(format!("calls partial method '.{name}()'"));
                }
            } else {
                check_total_expr(callee, reasons);
            }
        }
        ExprKind::List(es) | ExprKind::Tuple(es) => {
            for x in es {
                check_total_expr(x, reasons);
            }
        }
        ExprKind::Index { base, index } => {
            check_total_expr(base, reasons);
            check_total_expr(index, reasons);
        }
        ExprKind::Member { base, .. } => check_total_expr(base, reasons),
        _ => {}
    }
}

/// Extract simple named/record type name from a `TypeAst`.
fn type_record_name(ty: &TypeAst) -> Option<&str> {
    match ty {
        TypeAst::Named(n) | TypeAst::Record(n) => Some(n.as_str()),
        _ => None,
    }
}

/// Verify a `@migrate(from = ..., to = ...)` function for static totality (`E1602`).
/// Returns `true` if the migration is total, `false` otherwise.
fn verify_migration_totality(
    f: &FnItem,
    from_rec: &str,
    to_rec: &str,
    diag: &mut Diagnostics,
) -> bool {
    let mut reasons = Vec::new();

    if f.params.len() != 1 {
        reasons.push(format!(
            "expected exactly 1 parameter of type '{from_rec}', found {}",
            f.params.len()
        ));
    } else if type_record_name(&f.params[0].ty) != Some(from_rec) {
        reasons.push(format!(
            "parameter '{}' must have type '{from_rec}'",
            f.params[0].name
        ));
    }

    match &f.ret {
        Some(rt) if type_record_name(rt) == Some(to_rec) => {}
        Some(TypeAst::Optional(_)) => {
            reasons.push(format!(
                "returns optional type instead of total '{to_rec}'"
            ));
        }
        _ => {
            reasons.push(format!("must return '{to_rec}' unconditionally"));
        }
    }

    if !block_always_returns(&f.body) {
        reasons.push("not all control-flow paths return a value".to_string());
    }
    check_total_stmts(&f.body, &mut reasons);

    if !reasons.is_empty() {
        diag.error(
            f.span,
            format!(
                "E1602: non-total migration '{}' ({} -> {}) — {} [E1602]",
                f.name,
                from_rec,
                to_rec,
                reasons.join("; ")
            ),
        );
        return false;
    }
    true
}

/// Main Track #7 verifier entry point:
///   - `E1601`: Definition changed without epoch bump (against baseline or inline pin)
///   - `E1602`: Non-total migration
///   - `E1613`: Orphan epoch (unreachable from head epoch via total forward migrations)
///   - `E1615`: Boundary refusal (both SHA-256 fingerprints + structural diff)
pub fn verify_programs(
    programs: &[Program],
    baseline: Option<&DataLedger>,
    diag: &mut Diagnostics,
) {
    struct LiveRecord<'a> {
        rec: &'a RecordItem,
        family: String,
        epoch: Option<u32>,
        fields: Vec<(String, String)>,
        sha256: String,
    }

    let mut records_by_name: HashMap<String, LiveRecord> = HashMap::new();
    let mut families: BTreeMap<String, BTreeMap<u32, String>> = BTreeMap::new();

    // 1. Collect all records, compute structural SHA-256 fingerprints, and check inline pins (E1601)
    for p in programs {
        for item in &p.items {
            if let Item::Record(r) = item {
                let fields = record_fields_signature(r);
                let (_, sha) = compute_structural_fingerprint(r.packed, &fields);
                let (family, epoch, pin) = if let Some(spec) = &r.epoch {
                    let fam = spec.family.clone().unwrap_or_else(|| r.name.clone());
                    families
                        .entry(fam.clone())
                        .or_default()
                        .insert(spec.version, r.name.clone());
                    (fam, Some(spec.version), spec.pin.clone())
                } else {
                    (r.name.clone(), None, None)
                };

                if let Some(pin_raw) = &pin {
                    match parse_sha256_pin(pin_raw) {
                        Err(msg) => {
                            diag.error(
                                r.span,
                                format!(
                                    "E1601: invalid @epoch pin on record '{}' — {} [E1601]",
                                    r.name, msg
                                ),
                            );
                        }
                        Ok(expected_hex) => {
                            if expected_hex != sha {
                                diag.error(
                                    r.span,
                                    format!(
                                        "E1601: definition changed without epoch bump on '{}@v{}' — pinned sha256:{} != live sha256:{} [E1601]",
                                        family,
                                        epoch.unwrap_or(0),
                                        expected_hex,
                                        sha
                                    ),
                                );
                            }
                        }
                    }
                }

                records_by_name.insert(
                    r.name.clone(),
                    LiveRecord {
                        rec: r,
                        family,
                        epoch,
                        fields,
                        sha256: sha,
                    },
                );
            }
        }
    }

    // 2. Compare against baseline DataLedger for same-epoch silent structural mutation (E1601)
    if let Some(base) = baseline {
        for lr in records_by_name.values() {
            if let Some(ep) = lr.epoch {
                if let Some(base_entry) = base.entries.get(&(lr.family.clone(), ep)) {
                    if base_entry.structural_sha256 != lr.sha256 {
                        let diff = structural_diff(
                            base_entry.packed,
                            &base_entry.fields,
                            lr.rec.packed,
                            &lr.fields,
                        );
                        diag.error(
                            lr.rec.span,
                            format!(
                                "E1601: definition changed without epoch bump for '{}@v{}' ('{}') — baseline sha256:{} != live sha256:{} (diff: {}) [E1601]",
                                lr.family,
                                ep,
                                lr.rec.name,
                                base_entry.structural_sha256,
                                lr.sha256,
                                diff
                            ),
                        );
                    }
                }
            }
        }
    }

    // 3. Check all @migrate(from, to) functions for totality (E1602) & build migration graph
    let mut total_edges: HashMap<String, Vec<String>> = HashMap::new();
    for p in programs {
        for item in &p.items {
            if let Item::Fn(f) = item {
                if let Some(mig) = &f.migration {
                    let from_exists = records_by_name.contains_key(&mig.from_record);
                    let to_exists = records_by_name.contains_key(&mig.to_record);
                    if !from_exists || !to_exists {
                        diag.error(
                            f.span,
                            format!(
                                "E1613: migration '{}' references unknown epoch record ('{}' -> '{}') [E1613]",
                                f.name, mig.from_record, mig.to_record
                            ),
                        );
                        continue;
                    }
                    let is_total =
                        verify_migration_totality(f, &mig.from_record, &mig.to_record, diag);
                    if is_total {
                        let from_ep = records_by_name[&mig.from_record].epoch;
                        let to_ep = records_by_name[&mig.to_record].epoch;
                        if let (Some(fe), Some(te)) = (from_ep, to_ep) {
                            if fe < te {
                                total_edges
                                    .entry(mig.from_record.clone())
                                    .or_default()
                                    .push(mig.to_record.clone());
                            }
                        } else {
                            total_edges
                                .entry(mig.from_record.clone())
                                .or_default()
                                .push(mig.to_record.clone());
                        }
                    }
                }

                // 4. Check @schema_boundary(...) pins (E1615 — both fingerprints + structural diff)
                for bnd in &f.schema_boundaries {
                    let Some(lr) = records_by_name.get(&bnd.record_name) else {
                        diag.error(
                            f.span,
                            format!(
                                "E1615: boundary refusal in '{}' — record '{}' is not declared [E1615]",
                                f.name, bnd.record_name
                            ),
                        );
                        continue;
                    };
                    match parse_sha256_pin(&bnd.expected_sha256) {
                        Err(msg) => {
                            diag.error(
                                f.span,
                                format!(
                                    "E1615: boundary refusal in '{}' for '{}' — {} [E1615]",
                                    f.name, bnd.record_name, msg
                                ),
                            );
                        }
                        Ok(expected_hex) => {
                            if expected_hex != lr.sha256 {
                                // Compute structural diff against baseline or expected_fields if available
                                let diff = if let Some(ef) = &bnd.expected_fields {
                                    let exp_fields = parse_fields_sig(ef);
                                    structural_diff(false, &exp_fields, lr.rec.packed, &lr.fields)
                                } else if let Some(base) = baseline {
                                    if let Some(be) = base
                                        .entries
                                        .values()
                                        .find(|e| e.record_name == lr.rec.name || e.structural_sha256 == expected_hex)
                                    {
                                        structural_diff(
                                            be.packed,
                                            &be.fields,
                                            lr.rec.packed,
                                            &lr.fields,
                                        )
                                    } else {
                                        format!("live fields: [{}]", format_fields_sig(&lr.fields))
                                    }
                                } else {
                                    format!("live fields: [{}]", format_fields_sig(&lr.fields))
                                };
                                diag.error(
                                    f.span,
                                    format!(
                                        "E1615: boundary refusal in '{}' for '{}' — expected sha256:{} != actual sha256:{} (structural diff: {}) [E1615]",
                                        f.name,
                                        bnd.record_name,
                                        expected_hex,
                                        lr.sha256,
                                        diff
                                    ),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // 5. Reverse BFS reachability per family to detect orphan epochs (E1613)
    for (family, epochs) in &families {
        if epochs.len() <= 1 {
            continue;
        }
        let (&head_ver, head_rec) = epochs.iter().next_back().unwrap();
        // Build reverse adjacency for total edges
        let mut rev: HashMap<&str, Vec<&str>> = HashMap::new();
        for (u, vs) in &total_edges {
            for v in vs {
                rev.entry(v.as_str()).or_default().push(u.as_str());
            }
        }
        let mut reachable: HashSet<&str> = HashSet::new();
        let mut q: VecDeque<&str> = VecDeque::new();
        reachable.insert(head_rec.as_str());
        q.push_back(head_rec.as_str());
        while let Some(cur) = q.pop_front() {
            if let Some(preds) = rev.get(cur) {
                for &p in preds {
                    if reachable.insert(p) {
                        q.push_back(p);
                    }
                }
            }
        }
        for (&ver, rec_name) in epochs {
            if ver < head_ver && !reachable.contains(rec_name.as_str()) {
                let span = records_by_name
                    .get(rec_name)
                    .map(|lr| lr.rec.span)
                    .unwrap_or_else(Span::dummy);
                diag.error(
                    span,
                    format!(
                        "E1613: orphan epoch '{}@v{}' ('{}') — no total migration path reaches head epoch '{}@v{}' ('{}') [E1613]",
                        family, ver, rec_name, family, head_ver, head_rec
                    ),
                );
            }
        }
    }
}

/// Entry point invoked from `check_programs_opts`.
/// Loads `SN_DATA_LEDGER_BASELINE` if set in the environment.
pub fn verify_programs_default(programs: &[Program], diag: &mut Diagnostics) {
    #[cfg(not(target_arch = "wasm32"))]
    let env_baseline: Option<DataLedger> = std::env::var("SN_DATA_LEDGER_BASELINE")
        .ok()
        .and_then(|path| {
            if path.is_empty() {
                return None;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => match DataLedger::parse(&text) {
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
                            "E1615: failed to read data ledger baseline '{}': {} [E1615]",
                            path, e
                        ),
                    );
                    None
                }
            }
        });
    #[cfg(target_arch = "wasm32")]
    let env_baseline: Option<DataLedger> = None;

    verify_programs(programs, env_baseline.as_ref(), diag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_ledger_render_parse_tamper_and_diff() {
        let f1 = vec![
            ("id".into(), "i64".into()),
            ("name".into(), "str".into()),
        ];
        let f2 = vec![
            ("id".into(), "i64".into()),
            ("name".into(), "str".into()),
            ("email".into(), "str".into()),
        ];
        let (_, sha1) = compute_structural_fingerprint(false, &f1);
        let mut ledger = DataLedger::default();
        ledger.entries.insert(
            ("User".into(), 1),
            DataLedgerEntry {
                family: "User".into(),
                epoch: 1,
                record_name: "UserV1".into(),
                packed: false,
                fields: f1.clone(),
                structural_sha256: sha1,
            },
        );
        let rendered = ledger.render();
        let parsed = DataLedger::parse(&rendered).expect("valid data ledger");
        assert_eq!(parsed, ledger);

        // Tamper fields without updating digest -> E1615
        let tampered = rendered.replace("name:str", "name:i64");
        assert!(DataLedger::parse(&tampered).unwrap_err().contains("E1615"));

        // Structural diff detects added field cleanly
        let diff = structural_diff(false, &f1, false, &f2);
        assert_eq!(diff, "+email:str");
    }
}
