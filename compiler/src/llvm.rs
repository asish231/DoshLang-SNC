use crate::check::CheckDb;
use crate::ir::{llvm_str, IrModule};
use std::collections::{HashMap, HashSet};

/// S4: pub(crate) so `ir::merge` can collect defined/declared names out of
/// part texts with the same parser `emit_llvm` uses.
pub(crate) fn defined_fn_name(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with("define ") && !trimmed.starts_with("declare ") {
        return None;
    }
    let at = trimmed.find('@')?;
    let rest = &trimmed[at + 1..];
    let end = rest.find('(')?;
    Some(&rest[..end])
}

/// S4: the fixed runtime-declare block as a line set — `parse_module_ll`
/// skips these lines when splitting a `.moll` back into IrModule pieces
/// (the emitter re-emits the block itself).
pub(crate) fn decls_line_set() -> &'static std::collections::HashSet<&'static str> {
    static SET: std::sync::OnceLock<std::collections::HashSet<&'static str>> =
        std::sync::OnceLock::new();
    SET.get_or_init(|| DECLS.lines().collect())
}

/// S4: every function name the fixed declare block declares —
/// `IrModule::merge` drops a module's external declare when the name is
/// already declared here (the merged `.ll` must not repeat a declare).
pub(crate) fn decls_declared_names() -> &'static std::collections::HashSet<&'static str> {
    static SET: std::sync::OnceLock<std::collections::HashSet<&'static str>> =
        std::sync::OnceLock::new();
    SET.get_or_init(|| {
        DECLS
            .lines()
            .filter_map(|l| defined_fn_name(l))
            .collect()
    })
}

/// Scan one function text for every `@name` reference (LLVM identifier
/// chars only — the `@` of a call target, a global operand, a vtable gep).
fn scan_referenced(text: &str, out: &mut HashSet<String>) {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'@' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut j = start;
        while j < b.len()
            && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b'$' || b[j] == b'.' || b[j] == b'_')
        {
            j += 1;
        }
        if j > start {
            out.insert(text[start..j].to_string());
        }
        i = j.max(i + 1);
    }
}

/// S4 (ARCH v4 §8/F24): emit ONE lowered unit (a module, or the glue) as a
/// self-contained `.ll` — `emit_llvm` WITHOUT the `@main` wrapper (glue
/// carries the wrapper as one of its own functions so the linked `.mo`
/// set has an entry point; `emit_llvm` skips its wrapper when the merge
/// already defines `@main`), PLUS the per-module EXTERNAL block: a scan
/// of the emitted function texts enumerates every referenced-but-undefined
/// `@name`, and each gets its db-typed line — `db.funcs` (declare,
/// mirroring `lower_extern`'s shape), `db.globals`/`db.records`
/// (`@name = external global {exact slot type}`), `@vtab_x = external
/// constant [{g} x ptr]` with `g = db.vtable_methods.len()`, and the
/// `sn_init_*` glue-entry declares.
pub fn emit_module_llvm(module: &IrModule, triple: &str, db: &CheckDb) -> String {
    let is_wasm = triple.starts_with("wasm");
    let mut defined: HashSet<String> = HashSet::new();
    for f in &module.functions {
        for line in f.lines() {
            if line.trim_start().starts_with("define ") {
                if let Some(name) = defined_fn_name(line) {
                    defined.insert(name.to_string());
                }
            }
        }
    }
    // Names the unit's text already declares: the fixed runtime block
    // (always emitted below) plus the module's own extern bindings.
    let mut declared: HashSet<String> = crate::llvm::decls_declared_names()
        .iter()
        .map(|n| n.to_string())
        .collect();
    let mut g_defined: HashSet<String> = HashSet::new();
    let mut g_declared: HashSet<String> = HashSet::new();
    for f in &module.functions {
        for line in f.lines() {
            if line.trim_start().starts_with("declare ") {
                if let Some(name) = defined_fn_name(line) {
                    declared.insert(name.to_string());
                }
            }
        }
    }
    for g in &module.globals {
        if g.contains(" = external ") {
            if let Some(name) = g.strip_prefix('@').and_then(|r| r.split(' ').next()) {
                g_declared.insert(name.to_string());
            }
        } else if let Some(name) = g.strip_prefix('@').and_then(|r| r.split(' ').next()) {
            g_defined.insert(name.to_string());
        }
    }
    // The unit's own content-addressed string globals are definitions.
    for lit in &module.strings {
        g_defined.insert(crate::ir::str_global(lit));
        g_defined.insert(crate::ir::str_obj_global(lit));
    }
    let mut referenced: HashSet<String> = HashSet::new();
    for f in &module.functions {
        scan_referenced(f, &mut referenced);
    }
    // Globals too: a vtable array's entries (`ptr @sn_m_{owner}_{m}`) are
    // symbol REFERENCES living in a global line — glue's `@vtab_{cls}`
    // arrays point at method definitions in the DECLARING module's unit,
    // so glue's external block must declare them (F28's "vtab entries are
    // live references" — at link AND in the merged `.ll`).
    for g in &module.globals {
        scan_referenced(g, &mut referenced);
    }
    let mut undefined: Vec<&str> = referenced
        .iter()
        .map(|n| n.as_str())
        .filter(|n| {
            !defined.contains(*n)
                && !declared.contains(*n)
                && !g_defined.contains(*n)
                && !g_declared.contains(*n)
        })
        .collect();
    undefined.sort();
    let ext = crate::ir::external_block_lines(&undefined, db);

    let mut s = String::new();
    s.push_str(&format!("target triple = \"{triple}\"\n\n"));
    if !module.dbg.subs.is_empty() {
        // Without the Debug Info Version module flag LLVM discards `!dbg`.
        s.push_str(
            "\n!llvm.module.flags = !{!0, !1}\n\
             !0 = !{i32 2, !\"Debug Info Version\", i32 3}\n\
             !1 = !{i32 2, !\"Dwarf Version\", i32 5}\n",
        );
    }
    for line in DECLS.lines() {
        if line.trim_start().starts_with("declare ") {
            if let Some(name) = defined_fn_name(line) {
                if defined.contains(name) {
                    continue;
                }
            }
        }
        if is_wasm && line.starts_with("@g_tls_lanes =") {
            s.push_str("@g_tls_lanes = internal global [8 x %sn_lane_t] zeroinitializer\n");
            continue;
        }
        s.push_str(line);
        s.push('\n');
    }
    for e in &ext {
        s.push_str(e);
        s.push('\n');
    }
    s.push('\n');
    let mut lits: Vec<&String> = module.strings.iter().collect();
    lits.sort();
    for lit in lits {
        let (esc, n) = llvm_escape(lit);
        let byte_len = lit.len();
        s.push_str(&format!(
            "@{} = linkonce_odr unnamed_addr constant [{n} x i8] c\"{esc}\"\n",
            crate::ir::str_global(lit)
        ));
        s.push_str(&format!(
            "@{} = linkonce_odr unnamed_addr constant {{ i64, i64, i64, [{n} x i8] }} {{ i64 -1, i64 1, i64 {byte_len}, [{n} x i8] c\"{esc}\" }}, align 8\n",
            crate::ir::str_obj_global(lit)
        ));
    }
    s.push('\n');
    for g in &module.globals {
        s.push_str(g);
        s.push('\n');
    }
    s.push('\n');
    for f in &module.functions {
        s.push_str(f);
        s.push('\n');
    }
    s.push_str(&emit_debug_info(module));
    s
}

/// Strip unused `@sn_gc_*` declarations from freestanding LLVM IR while
/// preserving any declaration that the module body actually references.
pub fn strip_unused_gc_decls(llvm_ir: String) -> String {
    let mut referenced: HashSet<String> = HashSet::new();
    for line in llvm_ir.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("declare ") {
            continue;
        }
        if trimmed.contains("@sn_gc_") {
            scan_referenced(trimmed, &mut referenced);
        }
    }
    let mut out = String::with_capacity(llvm_ir.len());
    for line in llvm_ir.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("declare ") {
            if let Some(name) = defined_fn_name(trimmed) {
                if name.starts_with("sn_gc_") && !referenced.contains(name) {
                    continue;
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub fn emit_llvm(module: &IrModule, triple: &str) -> String {
    let is_wasm = triple.starts_with("wasm");
    let mut defined: HashSet<String> = HashSet::new();
    for f in &module.functions {
        for line in f.lines() {
            if line.trim_start().starts_with("define ") {
                if let Some(name) = defined_fn_name(line) {
                    defined.insert(name.to_string());
                }
            }
        }
    }

    let mut s = String::new();
    s.push_str(&format!("target triple = \"{triple}\"\n\n"));
    if !module.dbg.subs.is_empty() {
        // Without the Debug Info Version module flag LLVM discards `!dbg`.
        s.push_str(
            "\n!llvm.module.flags = !{!0, !1}\n\
             !0 = !{i32 2, !\"Debug Info Version\", i32 3}\n\
             !1 = !{i32 2, !\"Dwarf Version\", i32 5}\n",
        );
    }
    for line in DECLS.lines() {
        if line.trim_start().starts_with("declare ") {
            if let Some(name) = defined_fn_name(line) {
                if defined.contains(name) {
                    continue;
                }
            }
        }
        if is_wasm && line.starts_with("@g_tls_lanes =") {
            s.push_str("@g_tls_lanes = internal global [8 x %sn_lane_t] zeroinitializer\n");
            continue;
        }
        s.push_str(line);
        s.push('\n');
    }
    if is_wasm {
        s.push_str("@__heap_base = external global i8\n");
        s.push_str("declare i32 @llvm.wasm.memory.size.i32(i32)\n");
        s.push_str("declare i32 @llvm.wasm.memory.grow.i32(i32, i32)\n");
    }
    s.push('\n');
    // S4 (ARCH v4 §2): content-addressed string globals — the name is a
    // pure function of the bytes (same content => one global; identical
    // literals across per-module objects dedup at link via linkonce_odr),
    // and emission is sorted so a module's `.ll` is byte-identical
    // across runs. The length suffix (bytes, no NUL) hardens against a
    // 64-bit hash collision merging two different literals.
    let mut lits: Vec<&String> = module.strings.iter().collect();
    lits.sort();
    for lit in lits {
        let (esc, n) = llvm_escape(lit);
        let byte_len = lit.len();
        s.push_str(&format!(
            "@{} = linkonce_odr unnamed_addr constant [{n} x i8] c\"{esc}\"\n",
            crate::ir::str_global(lit)
        ));
        s.push_str(&format!(
            "@{} = linkonce_odr unnamed_addr constant {{ i64, i64, i64, [{n} x i8] }} {{ i64 -1, i64 1, i64 {byte_len}, [{n} x i8] c\"{esc}\" }}, align 8\n",
            crate::ir::str_obj_global(lit)
        ));
    }
    s.push('\n');
    for g in &module.globals {
        s.push_str(g);
        s.push('\n');
    }

    let mut attr_groups: Vec<String> = Vec::new();
    let mut export_attrs: HashMap<&str, usize> = HashMap::new();
    let mut import_attrs: HashMap<&str, usize> = HashMap::new();
    if is_wasm {
        for (llvm_sym, exp_name) in &module.wasm_exports {
            let idx = attr_groups.len();
            attr_groups.push(format!(
                "attributes #{idx} = {{ \"wasm-export-name\"=\"{exp_name}\" }}"
            ));
            export_attrs.insert(llvm_sym.as_str(), idx);
        }
        for (llvm_sym, mod_name, imp_name) in &module.wasm_imports {
            let idx = attr_groups.len();
            attr_groups.push(format!(
                "attributes #{idx} = {{ \"wasm-import-module\"=\"{mod_name}\" \"wasm-import-name\"=\"{imp_name}\" }}"
            ));
            import_attrs.insert(llvm_sym.as_str(), idx);
        }
    }

    for f in &module.functions {
        if is_wasm {
            if let Some(first_line) = f.lines().next() {
                if first_line.trim_start().starts_with("declare ") {
                    if let Some(sym) = defined_fn_name(first_line) {
                        if let Some(&idx) = import_attrs.get(sym) {
                            s.push_str(&format!("{first_line} #{idx}\n"));
                            continue;
                        }
                    }
                } else if first_line.trim_start().starts_with("define ") {
                    if let Some(sym) = defined_fn_name(first_line) {
                        if let Some(&idx) = export_attrs.get(sym) {
                            let patched = if let Some(pos) = first_line.find(" !dbg ") {
                                format!("{} #{idx}{}", &first_line[..pos], &first_line[pos..])
                            } else if let Some(pos) = first_line.rfind(" {") {
                                format!("{} #{idx}{}", &first_line[..pos], &first_line[pos..])
                            } else {
                                first_line.to_string()
                            };
                            let rest = &f[first_line.len()..];
                            s.push_str(&patched);
                            s.push_str(rest);
                            s.push('\n');
                            continue;
                        }
                    }
                }
            }
        }
        s.push_str(f);
        s.push('\n');
    }
    if module.has_main && !defined.contains("main") {
        // S4 (§13/F21): when the merge already carries glue's `@main`
        // wrapper (a plain define in glue's functions), a second one here
        // would be a duplicate definition; the whole-program path never
        // defines `@main` itself, so its wrapper is emitted as before.
        s.push_str("define i32 @main(i32 %argc, ptr %argv) {\n");
        if defined.contains("sn_rt_init") {
            s.push_str("  %argc64 = sext i32 %argc to i64\n");
            s.push_str("  call void @sn_rt_init(i64 %argc64, ptr %argv)\n");
        } else {
            s.push_str("  call void @sn_rt_init(i32 %argc, ptr %argv)\n");
        }
        if defined.contains("sn_init_globals") {
            s.push_str("  call void @sn_init_globals()\n");
        }
        // Z0.7: the exit code of `fn main() -> int` is the process exit
        // code — the old wrapper dropped the i64 and hardcoded
        // `ret i32 0`. The code also rides into sn_rt_shutdown so the
        // runtime's teardown sees it.
        if module.main_ret_void {
            s.push_str("  call void @sn_fn_main()\n");
            s.push_str("  call void @sn_rt_shutdown(i64 0)\n");
            s.push_str("  ret i32 0\n");
        } else {
            s.push_str("  %rc = call i64 @sn_fn_main()\n");
            s.push_str("  call void @sn_rt_shutdown(i64 %rc)\n");
            s.push_str("  %rc32 = trunc i64 %rc to i32\n");
            s.push_str("  ret i32 %rc32\n");
        }
        s.push_str("}\n");
    }
    for grp in &attr_groups {
        s.push_str(grp);
        s.push('\n');
    }
    s.push_str(&emit_debug_info(module));
    s
}

/// Emit `!llvm.dbg.cu` plus every `DIFile` / `DISubprogram` /
/// `!DISubroutineType` / `!DILocation` referenced by the `!dbg` attachments
/// already written into the body.
///
/// Ids come from the shared counter in `DbgInfo`, so this only prints each
/// node under the id it was allocated — the numbering in the body and the
/// table can never disagree.
fn emit_debug_info(module: &IrModule) -> String {
    let d = &module.dbg;
    if d.subs.is_empty() || d.files.is_empty() {
        return String::new();
    }
    let mut nodes: Vec<(u32, String)> = Vec::new();
    nodes.extend(d.files.iter().map(|(id, b)| (*id, b.clone())));

    let ty_of: std::collections::HashMap<u32, u32> =
        d.tys.iter().map(|(tid, sid)| (*sid, *tid)).collect();

    // A DICompileUnit needs a DIFile; reuse file 0 for the module.
    let cu_file = d.files[0].0;
    let cu_id = d.cu;
    nodes.push((
        cu_id,
        format!(
            "distinct !DICompileUnit(language: DW_LANG_C_plus_plus, file: !{cu_file}, producer: \"snc\", isOptimized: false, emissionKind: FullDebug)"
        ),
    ));

    // Subroutine types reference a shared null type list, exactly like clang.
    // It takes the first free id after every other node was allocated.
    let max_used = nodes
        .iter()
        .map(|(id, _)| *id)
        .chain(d.tys.iter().map(|(tid, _)| *tid))
        .chain(d.subs.iter().map(|(id, _, _, _, _)| *id))
        .chain(d.lines.iter().map(|(id, _, _, _, _)| *id))
        .max()
        .unwrap_or(2);
    let null_ty = max_used + 1;
    nodes.push((null_ty, "!{null}".to_string()));
    for (tid, _) in &d.tys {
        nodes.push((*tid, format!("!DISubroutineType(types: !{null_ty})")));
    }
    for (id, name, file, line, llvm_name) in &d.subs {
        let f = d.file_id_of(*file);
        let ty = ty_of.get(id).copied().unwrap_or(*id);
        nodes.push((
            *id,
            format!(
                "distinct !DISubprogram(name: {}, linkageName: {}, scope: !{cu_id}, file: !{f}, line: {line}, scopeLine: {line}, type: !{ty}, flags: DIFlagPrototyped, spFlags: DISPFlagDefinition | DISPFlagLocalToUnit | DISPFlagOptimized, unit: !{cu_id})",
                llvm_str(name),
                llvm_str(llvm_name)
            ),
        ));
    }
    for (id, scope, _file, line, col) in &d.lines {
        nodes.push((
            *id,
            format!("!DILocation(line: {line}, column: {col}, scope: !{scope})"),
        ));
    }
    nodes.sort_by_key(|(id, _)| *id);

    let mut out = format!("\n!llvm.dbg.cu = !{{!{cu_id}}}\n");
    for (id, body) in nodes {
        out.push_str(&format!("!{id} = {body}\n"));
    }
    out
}

fn llvm_escape(s: &str) -> (String, usize) {
    let mut out = String::new();
    let mut n = 0usize;
    for b in s.as_bytes() {
        match *b {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\22"),
            0..=31 | 127..=255 => out.push_str(&format!("\\{b:02X}")),
            c => out.push(c as char),
        }
        n += 1;
    }
    out.push_str("\\00");
    n += 1;
    (out, n)
}

const DECLS: &str = r#"
declare void @sn_cov_hit(i64)
declare ptr @sn_str_new(ptr, i64)
declare ptr @sn_str_from_cstr(ptr)
declare i64 @sn_str_len(ptr)
declare ptr @sn_str_cstr(ptr)
declare ptr @sn_str_concat(ptr, ptr)
declare i64 @sn_str_eq(ptr, ptr)
declare i64 @sn_str_cmp(ptr, ptr)
declare ptr @sn_str_slice(ptr, i64, i64)
declare i64 @sn_str_contains(ptr, ptr)
declare i64 @sn_str_find(ptr, ptr)
declare i64 @sn_str_find_from(ptr, ptr, i64)
declare ptr @sn_str_split(ptr, ptr)
declare ptr @sn_str_replace(ptr, ptr, ptr)
declare ptr @sn_str_upper(ptr)
declare ptr @sn_str_lower(ptr)
declare i64 @sn_str_width(ptr)
declare i64 @sn_str_char_count(ptr)
declare i64 @sn_str_grapheme_count(ptr)
declare ptr @sn_str_from_f64(double)
declare double @sn_f64_from_str(ptr)
declare void @sn_print_f64(double)
declare void @sn_printn_f64(double)
declare ptr @sn_str_from_i64(i64)
declare ptr @sn_str_from_bool(i64)
declare ptr @sn_str_from_dec(i64, i64)
declare i64 @sn_i64_from_str(ptr)
declare void @sn_print_i64(i64)
declare void @sn_printn_i64(i64)
declare void @sn_print_bool(i64)
declare void @sn_printn_bool(i64)
declare void @sn_print_str(ptr)
declare void @sn_printn_str(ptr)
declare void @sn_print_none()
declare void @sn_printn_none()
declare ptr @sn_list_new(i64)
; SWARM RABBIT HOLE — Wave 8 (Impl-I), DIFF-1 Rule 1b: pinned-lane list
; construction for pre-colored scc_accum accumulator allocation sites
; (CheckDb.lane_assignment → ir.rs Decl lowering → sn_list_new_lane).
declare ptr @sn_list_new_lane(i64, i64)
declare void @sn_list_push_i64(ptr, i64)
declare void @sn_list_push_ptr(ptr, ptr)
declare i64 @sn_list_len(ptr)
declare ptr @sn_list_data(ptr)
declare i64 @sn_list_get_i64(ptr, i64)
declare ptr @sn_list_get_ptr(ptr, i64)
declare void @sn_list_set_i64(ptr, i64, i64)
declare void @sn_list_set_ptr(ptr, i64, ptr)
declare ptr @sn_map_new(i64, i64)
declare void @sn_map_set(ptr, i64, i64)
declare i64 @sn_map_get(ptr, i64)
declare i64 @sn_map_has(ptr, i64)
declare i64 @sn_map_remove(ptr, i64)
declare ptr @sn_set_new(i64)
declare void @sn_set_add(ptr, i64)
declare i64 @sn_set_has(ptr, i64)
declare i64 @sn_set_remove(ptr, i64)
declare i64 @sn_set_len(ptr)
declare ptr @sn_set_keys(ptr)
declare i64 @sn_map_len(ptr)
declare ptr @sn_map_keys(ptr)
declare ptr @sn_map_values(ptr)
declare ptr @sn_input(ptr)
declare ptr @sn_file_read(ptr)
declare i64 @sn_file_write(ptr, ptr)
declare void @sn_file_read_ex(ptr, ptr, ptr)
declare ptr @sn_file_write_ex(ptr, ptr)
declare ptr @sn_file_append(ptr, ptr)
declare i64 @sn_file_exists(ptr)
declare ptr @sn_file_delete(ptr)
declare ptr @sn_file_copy(ptr, ptr)
declare ptr @sn_file_move(ptr, ptr)
declare ptr @sn_file_mkdir(ptr)
declare ptr @sn_file_rmdir(ptr)
declare void @sn_file_list(ptr, ptr, ptr)
declare ptr @sn_path_join(ptr, ptr)
declare ptr @sn_path_base(ptr)
declare ptr @sn_path_dir(ptr)
declare ptr @sn_path_ext(ptr)
declare ptr @sn_os_getenv(ptr)
declare void @sn_os_exit(i64)
declare ptr @sn_os_args()
declare void @sn_os_system(ptr, ptr, ptr, ptr)
declare void @sn_os_exec(ptr, ptr, ptr, ptr, ptr)
declare i64 @sn_list_contains_i64(ptr, i64)
declare i64 @sn_list_contains_ptr(ptr, ptr)
declare i64 @sn_list_contains_str(ptr, ptr)
declare ptr @sn_error_new(ptr)
declare ptr @sn_error_msg(ptr)
declare void @sn_panic(ptr)
declare void @sn_well_trap(ptr, ptr)
; SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε — the
; numeric contract layer's degraded runtime assertion (the boundary
; rule's fail-fast; the compile-time DBM engine never reaches the
; runtime — only the atoms it could not discharge do). The message is
; the raw @.str global (already NUL-terminated for the fprintf).
declare void @sn_contract_assert(i64, ptr)
; Function-scoped dynamic defer stack (runtime.c): mark on frame entry,
; push a closure when a defer/errdefer statement is reached, unwind to
; the mark on every exit path (LIFO; errdefer only when err != 0).
declare i64 @sn_defer_mark()
declare void @sn_defer_push(ptr, i64)
declare void @sn_defer_unwind(i64, i64)
declare ptr @sn_alloc(i64)
declare ptr @sn_spawn_env_alloc(i64)
declare void @sn_spawn_env_free(ptr)
declare void @sn_free(ptr)
declare ptr @sn_box_i64(i64)
declare i64 @sn_unbox_i64(ptr)
declare ptr @sn_box_f64(double)
declare double @sn_unbox_f64(ptr)
declare i64 @sn_pow_i64(i64, i64)
declare i64 @sn_div_i64(i64, i64)
declare i64 @sn_mod_i64(i64, i64)
declare ptr @sn_obj_new(i64, i64, ptr)
declare i64 @sn_enum_eq(ptr, ptr)
; SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the self-relative link
; system's runtime surface (kills G1 §1 A2 → S4). sn_relocate_node /
; sn_relocate_range re-encode every link delta against the new field
; address (|δ'| ≤ 32767 else the E0801 (relocate) fail-fast);
; sn_link_to_bytes runs the O(N) sender-side self-containedness scan
; before packing (raw=1 is the bench-only comparator that prices the
; scan); the block/encode/decode helpers carry the contiguous link
; carriers the discipline's tests and benchmarks drive.
declare ptr @sn_link_block_new(i64, i64)
declare void @sn_link_set(ptr, i64, i64, ptr, i64, i64, ptr, ptr)
declare i64 @sn_link_get(ptr, i64, i64, i64)
declare ptr @sn_link_elem(ptr, i64, i64)
declare void @sn_relocate_node(ptr, i64, ptr, i64, i64, i64, i64, i64, i64, i64, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr)
declare void @sn_relocate_range(ptr, ptr, i64, i64, i64, i64, i64, i64, i64, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr)
declare ptr @sn_link_to_bytes(ptr, i64, i64, i64, i64, i64, i64, i64, i64, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr, ptr, i64)
declare ptr @sn_chan_new()
declare void @sn_chan_send(ptr, i64)
declare i64 @sn_chan_recv(ptr)
declare i64 @sn_chan_recv_ok(ptr, ptr)
declare void @sn_chan_close(ptr)
declare i64 @sn_chan_open(ptr)
declare i64 @sn_chan_select(i64, ptr, i64)
declare ptr @sn_nursery_new()
declare void @sn_nursery_enter_task(ptr)
declare void @sn_nursery_leave_task(ptr)
declare void @sn_nursery_wait(ptr)
declare ptr @sn_lock_new()
declare void @sn_lock_acq(ptr)
declare void @sn_lock_rel(ptr)
declare void @sn_spawn(ptr, ptr)
declare void @sn_go_spawn(ptr, ptr)
declare void @sn_rt_init(i32, ptr)
declare void @sn_rt_shutdown(i64)
declare void @sn_retain(ptr)
declare void @sn_release(ptr)
declare ptr @sn_clos_new(ptr, ptr)
declare ptr @sn_clos_new_env(ptr, ptr, i64)
declare ptr @sn_clos_fn(ptr)
declare ptr @sn_clos_env(ptr)
declare void @sn_json_parse(ptr, ptr, ptr)
declare ptr @sn_json_object()
declare ptr @sn_json_array()
declare ptr @sn_json_string(ptr)
declare ptr @sn_json_int(i64)
declare ptr @sn_json_float(double)
declare ptr @sn_json_bool(i64)
declare ptr @sn_json_null()
declare void @sn_json_set(ptr, ptr, ptr)
declare void @sn_json_push(ptr, ptr)
declare ptr @sn_json_encode(ptr)
declare ptr @sn_json_as_str(ptr)
declare i64 @sn_json_as_int(ptr)
declare double @sn_json_as_float(ptr)
declare i64 @sn_json_as_bool(ptr)
declare i64 @sn_json_is_null(ptr)
declare i64 @sn_json_is_object(ptr)
declare i64 @sn_json_is_list(ptr)
declare i64 @sn_json_is_int(ptr)
declare i64 @sn_json_is_float(ptr)
declare i64 @sn_json_len(ptr)
declare ptr @sn_json_get(ptr, ptr)
declare ptr @sn_json_at(ptr, i64)
declare ptr @sn_json_keys(ptr)
declare void @sn_http_request(ptr, ptr, ptr, ptr, ptr)
declare void @sn_http_request_ex(ptr, ptr, ptr, ptr, ptr, ptr)
declare ptr @sn_http_serve_once(i64, ptr)
declare i64 @sn_obj_type_id(ptr)
declare void @sn_record_copy(ptr, ptr, i64)
declare ptr @sn_any_box_i64(i64)
declare i64 @sn_any_as_int(ptr)
declare ptr @sn_any_as_str(ptr)
declare i64 @sn_any_as_bool(ptr)
declare ptr @sn_any_type_name(ptr)
declare ptr @sn_async_sleep(i64)
declare ptr @sn_async_http_get(ptr)
declare i64 @sn_hton16(i64)
declare i64 @sn_ntoh16(i64)
declare i64 @sn_hton32(i64)
declare i64 @sn_ntoh32(i64)
declare i64 @sn_hton64(i64)
declare i64 @sn_ntoh64(i64)
declare i64 @sn_swap16_i64(i64)
declare i64 @sn_swap32_i64(i64)
declare i64 @sn_swap64_i64(i64)
declare i64 @sn_future_await(ptr)
declare ptr @sn_future_data(ptr)
declare i64 @sn_tcp_listen(i64)
declare i64 @sn_tcp_listen_any(i64)
declare i64 @sn_tcp_local_port(i64)
declare i64 @sn_tcp_connect(ptr, i64, i64)
declare i64 @sn_tcp_accept(i64)
declare i64 @sn_tcp_read(i64)
declare i64 @sn_tcp_write(i64, ptr, i64)
declare void @sn_tcp_close(i64)
declare i64 @sn_select_read(i64, ptr, i64)
declare i64 @sn_ptr_load(ptr, i64)
declare void @sn_ptr_store(ptr, i64, i64)
declare i64 @sn_ptr_load_byte(ptr, i64)
declare void @sn_ptr_store_byte(ptr, i64, i64)
declare double @sn_ptr_load_f64(ptr, i64)
declare void @sn_ptr_store_f64(ptr, i64, double)
declare void @sn_gemm_f64(ptr, ptr, ptr, i64, i64, i64)
declare void @sn_fwht_f64(ptr, i64)
declare void @sn_tmac_pack_ternary(ptr, ptr, i64, i64)
declare void @sn_tmac_gemv_f64(ptr, ptr, ptr, i64, i64, double)
declare void @sn_ntt_conv_i64(ptr, ptr, ptr, i64, i64, i64)
declare ptr @sn_ptr_load_str(ptr, i64)
declare void @sn_ptr_store_str(ptr, i64, ptr, i64)
declare ptr @sn_ptr_alloc(i64)
declare ptr @sn_bytearray_new(i64)
declare ptr @sn_sb_new(i64)
declare void @sn_sb_append_str(ptr, ptr)
declare void @sn_sb_append_cstr(ptr, ptr, i64)
declare void @sn_sb_append_i64(ptr, i64)
declare void @sn_sb_append_byte(ptr, i64)
declare ptr @sn_sb_to_str(ptr)
declare i64 @sn_sb_len(ptr)
declare void @sn_sb_clear(ptr)
declare i64 @sn_bytearray_len(ptr)
declare void @sn_bytearray_reserve(ptr, i64)
declare i64 @sn_bytearray_push(ptr, i64)
declare i64 @sn_bytearray_get(ptr, i64)
declare void @sn_bytearray_set(ptr, i64, i64)
declare void @sn_bytearray_append_bytes(ptr, ptr, i64)
declare void @sn_bytearray_append_str(ptr, ptr)
declare ptr @sn_bytearray_slice(ptr, i64, i64)
declare i64 @sn_bytearray_write_at(ptr, i64, ptr, i64)
declare i64 @sn_bytearray_find(ptr, i64, i64)
declare i64 @sn_bytearray_rfind(ptr, i64)
declare void @sn_bytearray_truncate(ptr, i64)
declare void @sn_bytearray_set_len(ptr, i64)
declare void @sn_bytearray_clear(ptr)
declare ptr @sn_bytearray_data(ptr)
declare void @sn_bytearray_fill(ptr, i64, i64)
declare void @sn_bytearray_sha256(ptr, i64, ptr)
declare void @sn_bytearray_md5(ptr, i64, ptr)
declare void @sn_bytearray_sha512(ptr, i64, ptr)
declare void @sn_bytearray_hmac_sha256(ptr, i64, ptr, i64, ptr)
declare i64 @sn_crc32(ptr, i64)
declare i64 @sn_crc32_update(i64, ptr, i64)
declare i64 @sn_consttime_eq(ptr, ptr, i64)
declare void @sn_secure_zero(ptr, i64)
declare i64 @sn_gc_object_count()
declare void @sn_gc_collect()
declare void @sn_gc_root_push(ptr)
declare void @sn_gc_collect_roots()
declare void @sn_gc_set_threshold(i64)
declare void @sn_sha256(ptr, i64, ptr)
declare void @sn_sha512(ptr, i64, ptr)
declare void @sn_md5(ptr, i64, ptr)
declare void @sn_hmac_sha256(ptr, i64, ptr, i64, ptr)
declare void @sn_ptr_free(ptr)
declare i64 @sn_free_checked(ptr)
declare i64 @sn_check_live(ptr)
declare i64 @sn_alloc_size(ptr)
declare i64 @sn_alloc_live_count()
declare i64 @sn_alloc_freed_count()
declare void @sn_alloc_guard(i64)
declare i64 @sn_time_now_ms()
declare void @sn_time_sleep_ms(i64)
declare ptr @sn_time_format(i64)
declare ptr @sn_list_elem_addr(ptr, i64)
declare i64 @sn_list_pop_i64(ptr)
declare ptr @sn_list_pop_ptr(ptr)
declare void @sn_list_clear(ptr)
declare ptr @sn_lane_save(i64)
declare void @sn_lane_restore(i64, ptr)
declare ptr @sn_lane_alloc(i64, i64)
declare i64 @sn_lane_used(i64)
declare void @sn_lane_freeze(i64)
declare void @sn_lane_unfreeze(i64)
; SWARM RABBIT HOLE, Wave 6 (Impl-D): compile-time T-FIBR poison emission
; (W4A repair 2). In poison mode (-O0, `snc debug`, --poison) every lane
; allocation lowered by ir.rs fills 0xAA itself — including the inline bump
; fast path, which never enters the runtime and therefore ignored SN_POISON
; (bench/RESULTS.md §5). Unused in release builds; LLVM drops the declare.
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)
; SWARM RABBIT HOLE — D0 gap #2 (Impl-B, Wave 5): the TLS lane array exposed
; to IR for the inline bump/reset fast path (W2F §1(b): the TLS-reloaded
; model — no hidden-arg ABI). %sn_lane_t mirrors runtime.c's SnLane; the gep
; field indices used by ir.rs are 1 = top, 3 = limit, 4 = initialized,
; 5 = frozen_depth, and runtime.c's _Static_asserts pin the offsets this
; mirror depends on.
%sn_lane_t = type { ptr, ptr, ptr, ptr, i32, i32, ptr }
@g_tls_lanes = external thread_local global [8 x %sn_lane_t]
declare ptr @sn_pool_new(i64, i64)
declare i64 @sn_pool_insert_i64(ptr, i64)
declare i64 @sn_pool_insert_rec(ptr, ptr, i64)
declare i64 @sn_pool_is_valid(ptr, i64)
declare i64 @sn_pool_get_i64(ptr, i64)
declare void @sn_pool_set_i64(ptr, i64, i64)
declare ptr @sn_pool_get_ptr(ptr, i64)
declare void @sn_pool_remove(ptr, i64)
declare i64 @sn_pool_len(ptr)
; SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the global-pool
; discipline's runtime surface (kills G1 §1 A6c). The mode-aware
; construction (`pool<T> thread_local` / `synchronized` decls) and
; the `unfrozen (P) { ... }` window's freeze discipline (SnLane's
; frozen_depth twin on SnPool).
declare ptr @sn_pool_new_mode(i64, i64, i64)
declare void @sn_pool_unfreeze(ptr)
declare void @sn_pool_freeze(ptr)
; DIFF-4 (Impl-O): a global pool's permanent-GC-root registration
; (the pool is gc_track'd; the module-scope object is immortal).
declare void @sn_gc_register_global(ptr)
; Tier-G Z-set engine (SWARM RABBIT HOLE, P5 slice 1; W2C §1.1)
declare ptr @sn_zset_new(i64)
declare void @sn_zset_add(ptr, i64, i64)
declare void @sn_zset_remove(ptr, i64, i64)
declare void @sn_zset_merge(ptr, ptr)
declare ptr @sn_zset_delta(ptr, ptr)
declare ptr @sn_zset_apply(ptr, ptr)
declare ptr @sn_zset_copy(ptr)
declare i64 @sn_zset_count(ptr, i64)
declare i64 @sn_zset_total(ptr)
declare i64 @sn_zset_len(ptr)
declare ptr @sn_zset_keys(ptr)
declare void @sn_zset_set_prune(ptr, i64)
declare ptr @sn_lcell_new(i64)
declare void @sn_lcell_inflate(ptr, i64, i64)
declare void @sn_lcell_merge(ptr, ptr)
declare ptr @sn_lcell_delta(ptr, ptr)
declare ptr @sn_lcell_apply(ptr, ptr)
declare i64 @sn_lcell_len(ptr)
declare i64 @sn_lcell_value(ptr)
declare i64 @sn_lcell_has(ptr, i64)
declare i64 @sn_lcell_carrier(ptr)
; SWARM RABBIT HOLE — Wave 13 (Impl-R): the wave region context
; (W2B §4 — Thm WS made executable; the J2 batched canonical fold).
declare ptr @sn_wave_new(i64)
declare void @sn_wave_capture(ptr, i64, ptr)
declare i64 @sn_wave_read_w(ptr, ptr)
declare void @sn_wave_contrib(ptr, ptr, i64, i64)
declare void @sn_wave_join(ptr)
declare void @sn_wave_run_tiles(ptr, i64, ptr, ptr)
declare ptr @sn_wave_stream_new(i64)
declare void @sn_wave_emit(ptr, i64, i64, i64, i64)
declare void @sn_wave_stream_drain(ptr, ptr, ptr)
declare void @sn_wave_stream_free(ptr)
declare i64 @sn_wave_stream_len(ptr)
declare ptr @sn_wave_stream_drain_a(ptr)
declare ptr @sn_wave_stream_drain_b(ptr)
; SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the SFC
; layouts — A2's space-filling-geometry decision table executable
; (morton list = tensor iteration; hilbert map = range queries).
; The interleave/deinterleave is FEATURE-DISPATCHED once per process
; inside the runtime (C2.8: PDEP/PEXT on x86-64 with BMI2, the
; software shift-or path elsewhere — SN_SFC_FORCE_PATH forces the
; software path for the equivalence probes).
declare ptr @sn_morton_new(i64, i64)
declare ptr @sn_morton_from_lex(ptr, i64, i64)
declare ptr @sn_morton_from_bytes(ptr, i64, i64)
declare i64 @sn_morton_get(ptr, i64, i64)
declare void @sn_morton_set(ptr, i64, i64, i64)
declare i64 @sn_morton_index(i64, i64)
declare i64 @sn_morton_x(i64)
declare i64 @sn_morton_y(i64)
declare i64 @sn_morton_len(ptr)
declare i64 @sn_morton_scan_get(ptr, i64)
declare ptr @sn_morton_to_bytes(ptr)
declare ptr @sn_hilbert_new(i64)
declare i64 @sn_hilbert_code(i64, i64, i64)
declare i64 @sn_hilbert_dx(i64, i64)
declare i64 @sn_hilbert_dy(i64, i64)
declare void @sn_hilbert_insert(ptr, i64, i64, i64)
declare i64 @sn_hilbert_get(ptr, i64, i64)
declare i64 @sn_hilbert_has(ptr, i64, i64)
declare i64 @sn_hilbert_len(ptr)
declare i64 @sn_hilbert_entry_key(ptr, i64)
declare i64 @sn_hilbert_entry_x(ptr, i64)
declare i64 @sn_hilbert_entry_y(ptr, i64)
declare i64 @sn_hilbert_entry_val(ptr, i64)
declare i64 @sn_hilbert_box_first(ptr, i64, i64, i64, i64)
declare i64 @sn_hilbert_box_next(ptr, i64, i64, i64, i64, i64)
declare ptr @sn_morton_new_padded(i64, i64)
declare ptr @sn_morton_from_lex_padded(ptr, i64, i64)
declare ptr @sn_morton_from_bytes_padded(ptr, i64, i64)
declare i64 @sn_morton_logical_len(ptr)
declare void @sn_hilbert_insert_unordered(ptr, i64, i64, i64)
declare i64 @sn_hilbert_rebuild(ptr)
declare i64 @sn_hilbert_is_dirty(ptr)
declare i64 @sn_hilbert_epoch(ptr)
declare i64 @sn_sfc_path()
declare i64 @sn_morton3_index(i64, i64, i64)
declare i64 @sn_morton3_x(i64)
declare i64 @sn_morton3_y(i64)
declare i64 @sn_morton3_z(i64)
declare ptr @sn_morton3_new(i64, i64, i64)
declare i64 @sn_morton3_get(ptr, i64, i64, i64)
declare void @sn_morton3_set(ptr, i64, i64, i64, i64)
declare i64 @sn_morton3_len(ptr)
declare i64 @sn_morton3_logical_len(ptr)
declare i64 @sn_morton3_scan_get(ptr, i64)
declare i64 @sn_hilbert_nd_code(ptr, i64)
declare ptr @sn_hilbert_nd_decode(i64, i64, i64)
declare i64 @sn_hilbert3_code(i64, i64, i64, i64)
declare i64 @sn_hilbert3_dx(i64, i64)
declare i64 @sn_hilbert3_dy(i64, i64)
declare i64 @sn_hilbert3_dz(i64, i64)
declare ptr @sn_hilbert3_new(i64)
declare void @sn_hilbert3_insert(ptr, i64, i64, i64, i64)
declare void @sn_hilbert3_insert_unordered(ptr, i64, i64, i64, i64)
declare i64 @sn_hilbert3_rebuild(ptr)
declare i64 @sn_hilbert3_is_dirty(ptr)
declare i64 @sn_hilbert3_epoch(ptr)
declare i64 @sn_hilbert3_get(ptr, i64, i64, i64)
declare i64 @sn_hilbert3_has(ptr, i64, i64, i64)
declare i64 @sn_hilbert3_len(ptr)
declare i64 @sn_hilbert3_entry_key(ptr, i64)
declare i64 @sn_hilbert3_entry_x(ptr, i64)
declare i64 @sn_hilbert3_entry_y(ptr, i64)
declare i64 @sn_hilbert3_entry_z(ptr, i64)
declare i64 @sn_hilbert3_entry_val(ptr, i64)
declare i64 @sn_hilbert3_box_first(ptr, i64, i64, i64, i64, i64, i64)
declare i64 @sn_hilbert3_box_next(ptr, i64, i64, i64, i64, i64, i64, i64)
; SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the tape —
; W2C's P5↔P2 elevation plan executable (§36–§38, §48 item 4). The
; lane-backed chronicle header + the three record kinds; the two
; record ABIs split by kind (kind 0's int payload vs kinds 1/2's
; carrier pointers — the checker guarantees the kind literal). The
; law checks (ILC on Tier-G triples, the mutator law on Tier-L
; pairs) run inside sn_tape_record_p at the effect boundary.
declare ptr @sn_tape_new(ptr)
declare void @sn_tape_record_i(ptr, i64, i64)
declare void @sn_tape_record_p(ptr, i64, ptr, ptr)
declare void @sn_tape_replay(ptr, ptr)
declare i64 @sn_tape_len(ptr)
declare i64 @sn_tape_rec_kind(ptr, i64)
declare i64 @sn_tape_rec_payload(ptr, i64)
; Salt ζ — the fixpoint-bracket engine (SWARM RABBIT HOLE, Wave 9, Impl-N;
; W2C §3.3–§3.5). No sn_zfix_count / sn_zfix_negate exist at runtime: the
; admission checker ALWAYS rejects the two named divergence classes with
; E-ZADM at compile time — refusals are compile-time errors, never silent
; divergence.
declare ptr @sn_zfix_new(ptr, ptr)
declare ptr @sn_zfix_new_l(ptr, ptr)
declare i64 @sn_zfix_round(ptr)
declare i64 @sn_zfix_run(ptr)
declare i64 @sn_zfix_rounds(ptr)
declare i64 @sn_zfix_len(ptr)
declare i64 @sn_zfix_has(ptr, i64)
declare i64 @sn_zfix_probes(ptr)
declare ptr @sn_zfix_state(ptr)
declare i64 @sn_zfix_quiescent_g(ptr)
declare i64 @sn_zfix_quiescent_l(ptr)
declare i64 @sn_euclid_mod_i64(i64, i64)
declare void @sn_rf_trigger(i64, i64, i64)
declare i64 @sn_rf_active()
declare i64 @sn_rf_consume_val0()
declare i64 @sn_rf_consume_val1()
"#;
