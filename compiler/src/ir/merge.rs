//! S4 (ARCH v4 §13/F21): the whole-program merge. The `.mo` pipeline lowers
//! glue + every module separately; the merged whole-program `.ll` that the
//! content cache stores (and warm `--emit-llvm` serves — F30) is assembled
//! from the per-unit `.ll` texts: functions concatenated glue-first,
//! duplicate `linkonce_odr` lines deduped keep-first, module external
//! declares dropped when the name is defined anywhere in the merge, DWARF
//! ids renumbered cumulatively under ONE DICompileUnit whose file is the
//! ROOT file.

use super::*;
use std::collections::{HashMap, HashSet};

/// Parse a per-module `.ll` (the `.moll` sidecar, or a fresh
/// `emit_module_llvm` text) back into the `IrModule` shape `merge` and
/// `emit_llvm` consume.
///
/// What is recovered, and how:
/// * **function texts** — `define` blocks verbatim (through their closing
///   brace, rebuilt with the same trailing newlines `lower_fn` emits), plus
///   the module's own `declare` lines (extern bindings + the per-module
///   external block). The fixed DECLS block is skipped by exact line match
///   — `emit_llvm` re-emits it.
/// * **globals** — every other `@` line verbatim (the module's storage,
///   mono vtables, init flags, and the external block's external-global
///   declares).
/// * **strings** — the unique literals, recovered byte-exactly from the
///   content-addressed `@.str.{fnv}_{len}` globals (the declared length
///   disambiguates the NUL terminator; `llvm_escape` is inverted), so the
///   merged `.ll` prints each literal ONCE (§13: union, dedup).
/// * **DWARF** — the `!DIFile` / `!DISubprogram` / `!DILocation` nodes and
///   the compile-unit id; the module flags, the CU node and the shared
///   null-type node are skipped (they are regenerated at emit). A sub's
///   `file: !N` reference is remapped to the part-LOCAL file index, with
///   `file_map` restoring the original ids — so `DbgInfo::file_id_of`
///   resolves identically for parsed parts and fresh ones.
pub fn parse_module_ll(text: &str, has_main: bool, main_ret_void: bool) -> IrModule {
    let decls = crate::llvm::decls_line_set();
    let mut functions: Vec<String> = Vec::new();
    let mut globals: Vec<String> = Vec::new();
    let mut strings: Vec<String> = Vec::new();
    let mut files: Vec<(u32, String)> = Vec::new();
    // (id, name, file-id, line, llvm-name) — file ids convert to local
    // indexes once every DIFile is known (files get the HIGHEST ids: they
    // are registered after lowering).
    let mut raw_subs: Vec<(u32, String, u32, u32, String)> = Vec::new();
    let mut tys: Vec<(u32, u32)> = Vec::new();
    let mut lines: Vec<(u32, u32, u32, u32, u32)> = Vec::new();
    let mut cu: u32 = 0;
    let mut max_id: u32 = 2;
    let mut cur_fn: Option<Vec<String>> = None;
    for line in text.lines() {
        if let Some(fn_lines) = cur_fn.as_mut() {
            fn_lines.push(line.to_string());
            if line.trim() == "}" {
                let joined = fn_lines.join("\n");
                functions.push(format!("{joined}\n\n"));
                cur_fn = None;
            }
            continue;
        }
        if line.starts_with("target triple = ") {
            continue;
        }
        if line.starts_with("!llvm.module.flags")
            || line == "!0 = !{i32 2, !\"Debug Info Version\", i32 3}"
            || line == "!1 = !{i32 2, !\"Dwarf Version\", i32 5}"
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("!llvm.dbg.cu = !{!") {
            if let Some(id) = rest.strip_suffix('}') {
                cu = id.parse().unwrap_or(0);
                max_id = max_id.max(cu);
            }
            continue;
        }
        if line.starts_with('!') {
            if let Some((id_txt, body)) = line[1..].split_once(" = ") {
                let id: u32 = id_txt.parse().unwrap_or(0);
                max_id = max_id.max(id);
                if body.starts_with("!DIFile(") {
                    files.push((id, body.to_string()));
                } else if body.starts_with("distinct !DISubprogram(") {
                    let name = dbg_str_field(body, "name").unwrap_or_default();
                    let llvm_name = dbg_str_field(body, "linkageName").unwrap_or_default();
                    let file = dbg_ref_field(body, "file").unwrap_or(0);
                    let line_no = dbg_num_field(body, ", line: ").unwrap_or(1);
                    if let Some(ty) = dbg_ref_field(body, "type") {
                        tys.push((ty, id));
                    }
                    raw_subs.push((id, name, file, line_no, llvm_name));
                } else if body.starts_with("!DILocation(") {
                    let line_no = dbg_num_field(body, "line: ").unwrap_or(0);
                    let col = dbg_num_field(body, "column: ").unwrap_or(0);
                    let scope = dbg_ref_field(body, "scope").unwrap_or(0);
                    lines.push((id, scope, 0, line_no, col));
                }
                // !DICompileUnit / !DISubroutineType / !{null} / the module
                // flags are regenerated at emit — skipped.
            }
            continue;
        }
        if decls.contains(line) {
            continue;
        }
        if line.starts_with("define ") {
            cur_fn = Some(vec![line.to_string()]);
            continue;
        }
        if line.starts_with("declare ") {
            functions.push(line.to_string());
            continue;
        }
        if line.starts_with("@.str.") {
            if let Some(lit) = parse_str_global(line) {
                strings.push(lit);
            }
            continue;
        }
        if line.starts_with("@.snstr.") {
            continue;
        }
        if line.starts_with('@') {
            globals.push(line.to_string());
            continue;
        }
    }
    // Subprogram file references: DIFile id -> local index.
    let id_to_local: HashMap<u32, u32> = files
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (*id, i as u32))
        .collect();
    let subs = raw_subs
        .into_iter()
        .map(|(id, name, file_id, line_no, llvm_name)| {
            let local = id_to_local.get(&file_id).copied().unwrap_or(0);
            (id, name, local, line_no, llvm_name)
        })
        .collect();
    let file_map: Vec<u32> = files.iter().map(|(id, _)| *id).collect();
    let dbg = DbgInfo {
        next_id: max_id,
        files,
        file_map,
        subs,
        tys,
        lines,
        line_index: HashMap::new(),
        cu,
    };
    IrModule {
        strings,
        functions,
        has_main,
        main_ret_void,
        globals,
        wasm_exports: Vec::new(),
        wasm_imports: Vec::new(),
        cov: Vec::new(),
        dbg,
    }
}

/// `key: "..."` out of a DISubprogram body (llvm_str-escaped).
fn dbg_str_field(body: &str, key: &str) -> Option<String> {
    let pat = format!("{key}: \"");
    let start = body.find(&pat)? + pat.len();
    let rest = &body[start..];
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => return Some(out),
            },
            other => out.push(other),
        }
    }
    Some(out)
}

/// `key: !N` out of a metadata body.
fn dbg_ref_field(body: &str, key: &str) -> Option<u32> {
    let pat = format!("{key}: !");
    let at = body.find(&pat)? + pat.len();
    let digits: String = body[at..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// `key: N` out of a metadata body.
fn dbg_num_field(body: &str, key: &str) -> Option<u32> {
    let pat = format!("{key}: ");
    let at = body.find(&pat)? + pat.len();
    let digits: String = body[at..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Invert `llvm_escape` on one `@.str.{fnv}_{len} = ... c"{esc}"` global,
/// using the declared array length to strip the appended NUL terminator.
fn parse_str_global(line: &str) -> Option<String> {
    let c_at = line.find("c\"")? + 2;
    let end = line.rfind('"')?;
    if end <= c_at {
        return None;
    }
    let esc = &line[c_at..end];
    let lb = line.find("constant [")? + "constant [".len();
    let rb = line[lb..].find(" x i8]")?;
    let declared: usize = line[lb..lb + rb].parse().ok()?;
    let mut bytes: Vec<u8> = Vec::with_capacity(declared);
    let mut chars = esc.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let h1 = chars.next()?;
            let h2 = chars.next()?;
            let b = u8::from_str_radix(&format!("{h1}{h2}"), 16).ok()?;
            bytes.push(b);
        } else {
            // llvm_escape passes printable ASCII through untouched.
            bytes.push(c as u8);
        }
    }
    let lit_len = declared.checked_sub(1)?;
    if bytes.len() < lit_len {
        return None;
    }
    bytes.truncate(lit_len);
    String::from_utf8(bytes).ok()
}

/// Rewrite every `!dbg !N` attachment in a function text by `off` (the
/// part's merge base offset). Char-index based — asm templates may carry
/// arbitrary bytes.
fn renumber_dbg_refs(text: &str, off: u32) -> String {
    if off == 0 || !text.contains("!dbg !") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(pos) = rest.find("!dbg !") {
        out.push_str(&rest[..pos + "!dbg !".len()]);
        let after = &rest[pos + "!dbg !".len()..];
        let digits: usize = after.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            rest = after;
            continue;
        }
        let id: u32 = after[..digits].parse().unwrap_or(0);
        out.push_str(&(id + off).to_string());
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

impl IrModule {
    /// S4 (ARCH v4 §13/F21): merge glue (parts[0]) with the module units
    /// (program order) into ONE whole-program IrModule for the content
    /// cache's `.ll`.
    ///
    /// * functions concatenated glue-first; a `define` whose name an
    ///   earlier part already defined is dropped keep-first — two modules
    ///   whose MonoSets over-include the same `linkonce_odr` instance both
    ///   emit it (fine at link — the linker picks one; a duplicate
    ///   definition in ONE file would be invalid IR), so keep-first
    ///   mirrors the linker's pick and keeps the merged text valid;
    /// * exact-duplicate global lines deduped keep-first (the
    ///   `linkonce_odr` `@vtab_{mono}` arrays);
    /// * a module's external declare / external-global line is DROPPED when
    ///   the name is defined anywhere in the merge, already declared here,
    ///   or already declared by the fixed runtime block (glue declares
    ///   `@sn_fn_main`, the root part defines it — the declare must go);
    /// * DWARF: cumulative id renumber — each part gets a base offset
    ///   (glue keeps its ids at base 0; part k's base is the sum of the
    ///   previous parts' id spans), every `!dbg !N` in its function texts
    ///   is rewritten, and ONE DICompileUnit survives (glue's — its first
    ///   file is the ROOT file, which `emit_debug_info` uses for the CU);
    /// * `has_main` / `main_ret_void` / wasm surface from glue; strings =
    ///   the UNION of the parts' literals (dedup), so `emit_llvm` prints
    ///   each content-addressed global ONCE.
    pub fn merge(parts: Vec<IrModule>) -> IrModule {
        // Glue's shape fields — captured before the parts are consumed.
        let mut has_main = false;
        let mut main_ret_void = true;
        let mut wasm_exports: Vec<(String, String)> = Vec::new();
        let mut wasm_imports: Vec<(String, String, String)> = Vec::new();
        if let Some(glue) = parts.first() {
            has_main = glue.has_main;
            main_ret_void = glue.main_ret_void;
            wasm_exports = glue.wasm_exports.clone();
            wasm_imports = glue.wasm_imports.clone();
        }
        // Cumulative DWARF base offsets (§13: per-source base offset).
        let mut base: Vec<u32> = Vec::with_capacity(parts.len());
        let mut acc = 0u32;
        for p in &parts {
            base.push(acc);
            acc = acc.saturating_add(dbg_id_span(&p.dbg));
        }
        // Names defined anywhere in the merge (drives the external-declare
        // drop). Collected first, over every part: `define` lines AND
        // NON-external global-definition lines — glue's `@sn_g_* = global
        // ...` storage and `@vtab_*` arrays are definitions just as much
        // as functions are, so a module's `@sn_g_x = external global ...`
        // must drop next to them (F32: a duplicate global declaration
        // next to its definition is invalid `.ll`).
        let mut defined: HashSet<String> = HashSet::new();
        for p in &parts {
            for f in &p.functions {
                for line in f.lines() {
                    if line.starts_with("define ") {
                        if let Some(name) = crate::llvm::defined_fn_name(line) {
                            defined.insert(name.to_string());
                        }
                    }
                }
            }
            for g in &p.globals {
                if !g.contains(" = external ") {
                    if let Some(name) = global_line_name(g) {
                        defined.insert(name);
                    }
                }
            }
        }
        let mut functions: Vec<String> = Vec::new();
        let mut globals: Vec<String> = Vec::new();
        let mut strings: Vec<String> = Vec::new();
        let mut seen_strings: HashSet<String> = HashSet::new();
        let mut seen_global_line: HashSet<String> = HashSet::new();
        let mut seen_declare: HashSet<String> = HashSet::new();
        let mut seen_define: HashSet<String> = HashSet::new();
        let decls_declared = crate::llvm::decls_declared_names();
        let mut dbg = DbgInfo::default();
        for (k, part) in parts.into_iter().enumerate() {
            let off = base[k];
            for f in part.functions {
                if f.starts_with("declare ") {
                    if let Some(name) = crate::llvm::defined_fn_name(&f) {
                        if defined.contains(name)
                            || seen_declare.contains(name)
                            || decls_declared.contains(name)
                        {
                            continue;
                        }
                        seen_declare.insert(name.to_string());
                    }
                    functions.push(renumber_dbg_refs(&f, off));
                    continue;
                }
                if f.starts_with("define ") {
                    if let Some(name) = crate::llvm::defined_fn_name(&f) {
                        // keep-first: an earlier part already defined this
                        // name (the linkonce_odr instance copies).
                        if !seen_define.insert(name.to_string()) {
                            continue;
                        }
                    }
                }
                functions.push(renumber_dbg_refs(&f, off));
            }
            for g in part.globals {
                if g.contains(" = external ") {
                    if let Some(name) = global_line_name(&g) {
                        if defined.contains(&name) {
                            continue;
                        }
                    }
                }
                if !seen_global_line.insert(g.clone()) {
                    continue;
                }
                globals.push(g);
            }
            for s in part.strings {
                if seen_strings.insert(s.clone()) {
                    strings.push(s);
                }
            }
            merge_dbg(&part.dbg, off, &mut dbg);
        }
        // The merged file_map is the IDENTITY over the renumbered file ids:
        // merged subprograms carry a file ID (not a source index), and
        // emit_debug_info resolves them straight through file_id_of.
        let max_file = dbg.files.iter().map(|(id, _)| *id).max().unwrap_or(0);
        dbg.file_map = (0..=max_file as usize).map(|i| i as u32).collect();
        IrModule {
            strings,
            functions,
            has_main,
            main_ret_void,
            globals,
            wasm_exports,
            wasm_imports,
            cov: Vec::new(),
            dbg,
        }
    }
}

/// The part's DWARF id span: its ids occupy [2, max]; the next part's base
/// starts one past the renumbered max.
fn dbg_id_span(d: &DbgInfo) -> u32 {
    let mut max = d.next_id.max(2);
    for (id, _) in &d.files {
        max = max.max(*id);
    }
    for (id, _, _, _, _) in &d.subs {
        max = max.max(*id);
    }
    for (tid, sid) in &d.tys {
        max = max.max(*tid).max(*sid);
    }
    for (id, _, _, _, _) in &d.lines {
        max = max.max(*id);
    }
    max = max.max(d.cu);
    max - 1
}

/// Fold one part's DWARF tables into the merged DbgInfo under `off`.
fn merge_dbg(part: &DbgInfo, off: u32, dbg: &mut DbgInfo) {
    for (id, body) in &part.files {
        dbg.files.push((id + off, body.clone()));
    }
    for (id, name, file, line, llvm_name) in &part.subs {
        let file_id = part.file_id_of(*file) + off;
        dbg.subs
            .push((id + off, name.clone(), file_id, *line, llvm_name.clone()));
    }
    for (tid, sid) in &part.tys {
        dbg.tys.push((tid + off, sid + off));
    }
    for (id, scope, file, line, col) in &part.lines {
        dbg.lines.push((id + off, scope + off, *file, *line, *col));
    }
    if off == 0 {
        // Glue: its CU is THE one unified DICompileUnit.
        dbg.cu = part.cu;
        dbg.next_id = part.next_id.max(part.cu);
    }
    let max = dbg
        .files
        .iter()
        .map(|(id, _)| *id)
        .chain(dbg.subs.iter().map(|(id, ..)| *id))
        .chain(dbg.tys.iter().flat_map(|(a, b)| [*a, *b]))
        .chain(dbg.lines.iter().map(|(id, ..)| *id))
        .max()
        .unwrap_or(2);
    dbg.next_id = dbg.next_id.max(max);
}

/// The global's name out of an `@name = ...` line.
fn global_line_name(line: &str) -> Option<String> {
    let rest = line.strip_prefix('@')?;
    let end = rest.find(' ')?;
    Some(rest[..end].to_string())
}
