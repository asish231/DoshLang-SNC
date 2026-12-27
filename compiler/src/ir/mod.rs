use crate::ast::*;
use crate::check::{CheckDb, resolve_type_ast, mono_name, template_param_names, infer_type_param, NameCtx, llvm_fn_name};
use crate::span::{SourceFile, Span};
use crate::types::*;
use std::collections::HashMap;

thread_local! {
    static ALGEBRAIC_ENUMS: std::cell::RefCell<std::collections::HashSet<String>> = std::cell::RefCell::new(std::collections::HashSet::new());
}

fn set_algebraic_enums(set: std::collections::HashSet<String>) {
    ALGEBRAIC_ENUMS.with(|cell| {
        *cell.borrow_mut() = set;
    });
}

fn is_algebraic_enum_type(name: &str) -> bool {
    ALGEBRAIC_ENUMS.with(|cell| cell.borrow().contains(name))
}

pub struct IrModule {
    pub strings: Vec<String>,
    pub functions: Vec<String>,
    pub has_main: bool,
    pub main_ret_void: bool,
    pub globals: Vec<String>,
    pub wasm_exports: Vec<(String, String)>,
    pub wasm_imports: Vec<(String, String, String)>,
    /// When coverage is on, the `(file_id, byte_offset)` behind each counter
    /// slot. The driver turns offsets into line numbers using the source table.
    pub cov: Vec<(u32, u32)>,
    /// DWARF sidecar: `DIFile` / `DISubprogram` / `DILocation` nodes for the
    /// `.sn` sources, consumed by `snc debug` (lldb) via `emit_debug_info`.
    pub dbg: DbgInfo,
}

/// Debug-info sidecar for a lowered module.
///
/// Every metadata node carries the id it was assigned from one shared
/// counter, so the emitter only prints nodes sorted by id — the numbering in
/// `!dbg` attachments and the node table can never disagree.
#[derive(Default)]
pub struct DbgInfo {
    /// Next free metadata id. Ids 0 and 1 are the module flags.
    next_id: u32,
    /// `(id, body)` for `!DIFile`.
    pub files: Vec<(u32, String)>,
    /// Maps a `Span::file` index to its `!DIFile` id.
    pub file_map: Vec<u32>,
    /// `(id, scope_name, file_idx, line, llvm_name)` for `!DISubprogram`.
    pub subs: Vec<(u32, String, u32, u32, String)>,
    /// `(id, subprogram_id)` for `!DISubroutineType`.
    pub tys: Vec<(u32, u32)>,
    /// `(id, subprogram_id, file_idx, line, col)` for `!DILocation`.
    pub lines: Vec<(u32, u32, u32, u32, u32)>,
    /// `(scope, file, line, col) -> lines index` so `diloc` deduplicates in
    /// O(1) (S1b): the old linear scan re-walked every entry per emitted IR
    /// line — 7,495 entries on `project/os`, paid on each of ~60k lines.
    line_index: HashMap<(u32, u32, u32, u32), u32>,
    /// Id of the `!DICompileUnit`.
    pub cu: u32,
}

impl DbgInfo {
    /// Reserve the compile-unit id up front so it never collides.
    fn new() -> Self {
        let mut d = DbgInfo::default();
        d.cu = d.alloc();
        d
    }

    fn alloc(&mut self) -> u32 {
        // Ids 0 and 1 are taken by the Debug Info Version module flags.
        self.next_id += 1;
        if self.next_id < 2 {
            self.next_id = 2;
        }
        self.next_id
    }

    fn file_id(&mut self, path: &str, dir: &str) -> u32 {
        if let Some((id, _)) = self.files.iter().find(|(_, b)| b.contains(path)) {
            return *id;
        }
        let id = self.alloc();
        self.files.push((
            id,
            format!(
                "!DIFile(filename: {}, directory: {})",
                llvm_str(path),
                llvm_str(dir)
            ),
        ));
        id
    }

    /// The `!DIFile` id for a `Span::file` index.
    pub fn file_id_of(&self, idx: u32) -> u32 {
        self.file_map
            .get(idx as usize)
            .copied()
            .or_else(|| self.files.first().map(|(id, _)| *id))
            .unwrap_or(0)
    }

    /// Register a subprogram; returns its metadata id.
    fn sub(&mut self, name: &str, file: u32, line: u32, llvm_name: &str) -> u32 {
        let id = self.alloc();
        self.subs.push((
            id,
            name.to_string(),
            file,
            line,
            llvm_name.to_string(),
        ));
        let tid = self.alloc();
        self.tys.push((tid, id));
        id
    }

    /// Register (or reuse) a `!DILocation`, returning its metadata id.
    fn diloc(&mut self, scope: u32, file: u32, line: u32, col: u32) -> u32 {
        let key = (scope, file, line, col);
        if let Some(id) = self.line_index.get(&key) {
            return *id;
        }
        let id = self.alloc();
        self.lines.push((id, scope, file, line, col));
        self.line_index.insert(key, id);
        id
    }

    /// S1b: register a subprogram only when debug-info emission is on.
    /// Returns `(id, attach)` — `attach` is `" !dbg !{id}"` for the define
    /// line when locations will be emitted, and empty (with no node
    /// registered) when the gate is off, so the DWARF section vanishes.
    fn sub_gated(&mut self, name: &str, file: u32, line: u32, llvm_name: &str) -> (u32, String) {
        if !dbg_info_on() {
            return (0, String::new());
        }
        let id = self.sub(name, file, line, llvm_name);
        (id, format!(" !dbg !{id}"))
    }
}

/// S4 (ARCH v4 §2): the content-addressed string-global NAME — same bytes
/// always produce the same global, so identical literals dedup across
/// per-module objects at link (`linkonce_odr`). The length suffix (bytes,
/// without the NUL) hardens against a 64-bit hash collision merging two
/// different literals. Returned WITHOUT the `@` (call sites add it).
pub fn str_global(s: &str) -> String {
    format!(".str.{}_{}", crate::cache::fnv1a64(s.as_bytes()), s.len())
}

pub fn llvm_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\0A"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Cx<'a> {
    db: &'a CheckDb,
    buf: String,
    allocas: Vec<String>,
    tmp: u32,
    lbl: u32,
    locals: HashMap<String, (String, Type)>,
    concrete_types: HashMap<String, String>,
    loops: Vec<(String, String, usize)>,
    /// Locals declared inside a loop body. Their storage does not dominate
    /// code after the loop, so they must not be referenced from there.
    loop_locals: std::collections::HashSet<String>,
    strings: &'a mut Vec<String>,
    extra_fns: &'a mut Vec<String>,
    current_bp: Option<String>,
    /// SWARM RABBIT HOLE — Wave 8 (Impl-I), DIFF-1 Rule 1b: the checked
    /// function's summary key (check::fn_summary_key) — indexes
    /// CheckDb.lane_assignment, the checker's pinned-lane pre-coloring
    /// (function → local → lane L2..L6). Empty for synthetic child
    /// contexts (closures, spawn bodies, extension shims): they host no
    /// pre-colored declarations.
    fn_key: String,
    /// S4 (ARCH v4 §6): the OWNING top-level function's post-rename llvm
    /// symbol. Child-fn names (lambda/spawn/owndrop) derive from it, so
    /// two modules each defining `foo` can never collide and mono
    /// instances stay module-independent (F5).
    sym_key: String,
    /// S4 (F22): ONE ordinal counter shared by reference through the
    /// whole child-Cx subtree of the owning function — a child Cx that
    /// restarted its own counter would re-emit `sn_lambda_{owner}_0`.
    child_seq: std::rc::Rc<std::cell::Cell<u64>>,
    /// Source file table, for resolving spans to `!dbg` line locations.
    files: &'a [SourceFile],
    /// `Some((file_idx, line, col))` for the statement being lowered.
    cur_loc: Option<(u32, u32, u32)>,
    /// Active `!DISubprogram` id; `!dbg` attachments use it as the scope.
    cur_sub: u32,
    dbg: &'a mut DbgInfo,
    terminated: bool,
    cur_block: String,
    current_fn_ret: Type,
    /// Alloca holding this frame's defer-stack mark (`sn_defer_mark`),
    /// set up only when the body contains at least one defer/errdefer.
    defer_mark: Option<String>,
    current_nursery: Option<String>,
    active_locks: Vec<String>,
    active_nurseries: Vec<String>,
    active_regions: Vec<String>,
    /// Lexically open `frozen` blocks (SWARM RABBIT HOLE, D0 gap #2,
    /// Impl-B): while non-zero, the inline lane bump/reset lowering keeps
    /// the checked runtime calls, preserving the loud frozen-lane errors.
    frozen_depth: usize,
    /// SWARM RABBIT HOLE — Wave 13 (Impl-R): the lexically open wave
    /// contexts' SSA values (the SnWave* returned by sn_wave_new),
    /// innermost last. read_W/contrib lower against the innermost
    /// open wave; the checker guarantees there is exactly one (nested
    /// waves are E0812), and the stack shape keeps the lowering
    /// honest if that ever relaxes.
    wave_stack: Vec<String>,
    /// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε —
    /// this function's degraded contract atoms, cloned from the
    /// checker's tables at lower_fn entry. The DBM engine itself is
    /// compile-time only; the runtime sees JUST these typed
    /// assertions (the boundary rule's degradation, lowered through
    /// the fail-fast convention — sn_contract_assert: fprintf +
    /// exit(1), the E-LKIND/E-SFC pattern).
    contract_entry: Vec<crate::check::ContractCheck>,
    /// The degraded ensures atoms — checked at every return (and the
    /// fall-through exit, result bound to the returned value).
    contract_exit: Vec<crate::check::ContractCheck>,
}

mod call;
mod expr_stmt;
mod ffi;
mod fn_lower;
mod lanes;

pub use lanes::{cov_collect, emit_debug_info_enabled, lane_inline, lane_poison};
use ffi::*;
use fn_lower::*;
use lanes::*;

pub fn lower(programs: &[Program], db: &CheckDb, files: &[SourceFile]) -> IrModule {
    let mut alg = std::collections::HashSet::new();
    for (en, _) in &db.enums {
        if db.is_algebraic_enum(en) {
            alg.insert(en.clone());
        }
    }
    set_algebraic_enums(alg);
    let mut strings = Vec::new();
    let mut functions = Vec::new();
    let mut extra = Vec::new();
    let mut has_main = false;
    let mut main_ret_void = true;
    let mut wasm_exports: Vec<(String, String)> = Vec::new();
    let mut wasm_imports: Vec<(String, String, String)> = Vec::new();
    let mut dbg = DbgInfo::new();
    let root_dir = files
        .first()
        .and_then(|f| {
            std::path::Path::new(&f.path)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
        })
        .unwrap_or_default();
    for f in files {
        let id = dbg.file_id(&f.path, &root_dir);
        while dbg.file_map.len() <= f.id as usize {
            dbg.file_map.push(id);
        }
        dbg.file_map[f.id as usize] = id;
    }
    let mut module_stmts = Vec::new();
    for p in programs {
        for item in &p.items {
            if let Item::Stmt(s) = item {
                module_stmts.push(s.clone());
            }
        }
    }
    for p in programs {
        for item in &p.items {
            match item {
                Item::Extern(x) => {
                    for f in &x.funcs {
                        if !x.lib.is_empty() {
                            let imp_name = f.symbol_name.clone().unwrap_or_else(|| f.name.clone());
                            wasm_imports.push((f.name.clone(), x.lib.clone(), imp_name));
                        }
                        functions.push(lower_extern(f, db));
                    }
                }
                Item::Fn(f) => {
                    if !f.type_params.is_empty() {
                        continue;
                    }
                    if p.file == 0 && f.name == "main" {
                        has_main = true;
                        main_ret_void = f.ret.is_none();
                    }
                    // S4: the ONE canonical naming site — in lockstep with
                    // check::fn_sig by construction.
                    let llvm_sym = llvm_fn_name(f, None, &NameCtx::Module(&p.module_path));
                    if let Some(exp) = &f.export_name {
                        let exp_name = if exp.is_empty() { f.name.clone() } else { exp.clone() };
                        wasm_exports.push((llvm_sym, exp_name));
                    }
                    functions.push(lower_fn(
                        f,
                        db,
                        None,
                        &mut strings,
                        &mut extra,
                        files,
                        &mut dbg,
                        &module_stmts,
                        &NameCtx::Module(&p.module_path),
                    ));
                }
                Item::Blueprint(b) => {
                    if !b.type_params.is_empty() {
                        continue;
                    }
                    for m in &b.methods {
                        functions.push(lower_fn(
                            m,
                            db,
                            Some(b.name.clone()),
                            &mut strings,
                            &mut extra,
                            files,
                            &mut dbg,
                            &[],
                            &NameCtx::Module(&[]),
                        ));
                    }
                }
                Item::Extension(e) => {
                    let (key, self_ty) = match &e.ty {
                        TypeAst::Str => ("str", Type::Str),
                        TypeAst::Int => ("int", Type::Int),
                        TypeAst::Named(n) => (n.as_str(), Type::Named(n.clone())),
                        _ => ("ext", Type::Int),
                    };
                    for m in &e.methods {
                        functions.push(lower_ext_fn(
                            m,
                            db,
                            key,
                            &self_ty,
                            &mut strings,
                            &mut extra,
                            files,
                            &mut dbg,
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    // S4 (ARCH v4 §6): sorted, deterministic monomorphized-instance
    // emission — the HashMap iteration order below used to vary the
    // function definition order run to run.
    let mut mono_bps: Vec<(&String, &BlueprintItem)> =
        db.instantiated.iter().collect();
    mono_bps.sort_by(|a, b| a.0.cmp(b.0));
    for (mono, inst) in mono_bps {
        for m in &inst.methods {
            functions.push(lower_fn(
                m,
                db,
                Some(inst.name.clone()),
                &mut strings,
                &mut extra,
                files,
                &mut dbg,
                &[],
                &NameCtx::Mono(mono),
            ));
        }
    }
    let mut mono_fns: Vec<(&String, &FnItem)> = db.instantiated_funcs.iter().collect();
    mono_fns.sort_by(|a, b| a.0.cmp(b.0));
    for (mono, inst) in mono_fns {
        functions.push(lower_fn(
            inst,
            db,
            None,
            &mut strings,
            &mut extra,
            files,
            &mut dbg,
            &[],
            &NameCtx::Mono(mono),
        ));
    }
    functions.push(lower_init_globals(
        db,
        &mut strings,
        &mut extra,
        files,
        &mut dbg,
        &module_stmts,
    ));
    functions.extend(extra);
    let mut globals = Vec::new();
    globals.push("@sn_globals_inited = internal global i1 false".to_string());
    for (name, info) in &db.blueprints {
        if info.is_generic || info.size == 0 {
            continue;
        }
        globals.push(build_vtable(db, name));
    }
    // Runtime slots for all module-scope globals:
    {
        let mut names: Vec<&String> = db.globals.keys().collect();
        names.sort();
        for name in names {
            if db.global_pools.contains_key(name) || db.lcell_globals.contains_key(name) {
                globals.push(format!("@sn_g_{name} = internal global ptr null"));
            } else if let Some(t) = db.globals.get(name) {
                // Record globals live INLINE at the slot — exactly like
                // locals (`alloca i8, i64 {size}`): Ident, field access,
                // and record assignment all treat @sn_g_NAME as the
                // record's ADDRESS, so the slot must be the record's
                // full byte size. An 8-byte ptr slot let
                // sn_record_copy write {size} bytes into it and smash
                // the adjacent globals (found by the doshvibe term.c
                // port: `Termios g_saved`, 72 bytes, clobbered the
                // neighboring g_seg_row -> SIGSEGV at first use).
                if let Type::Record(rn) = t {
                    let size = db.records.get(rn).map(|r| r.size).unwrap_or(8).max(8);
                    globals.push(format!(
                        "@sn_g_{name} = internal global [{size} x i8] zeroinitializer"
                    ));
                } else {
                    let lt = llty(t);
                    let init = match lt.as_str() {
                        "ptr" => "null",
                        "double" => "0.0",
                        s if s.starts_with('{') || s.starts_with('[') => "zeroinitializer",
                        _ => "0",
                    };
                    globals.push(format!("@sn_g_{name} = internal global {lt} {init}"));
                }
            }
        }
    }
    IrModule {
        strings,
        functions,
        has_main,
        main_ret_void,
        globals,
        wasm_exports,
        wasm_imports,
        cov: cov_collect(false),
        dbg,
    }
}

/// Emit the per-class vtable constant. Slot i in the emitted array MUST match
/// db.method_slots[db.vtable_methods[i]] so runtime load indices from dispatch
/// agree with the emitted layout for every class.
fn build_vtable(db: &CheckDb, cls: &str) -> String {
    let g = db.vtable_methods.len();
    let mut entries: Vec<String> = vec!["ptr null".to_string(); g];
    let mut chain = Vec::new();
    let mut cur = Some(cls.to_string());
    while let Some(name) = cur {
        chain.push(name.clone());
        cur = db.blueprints.get(&name).and_then(|b| b.parent.clone());
    }
    // child-first: nearest-to-derive override wins the slot
    for (i, m) in db.vtable_methods.iter().enumerate() {
        for owner in &chain {
            if let Some(info) = db.blueprints.get(owner) {
                if info.methods.contains(m) {
                    entries[i] = format!("ptr @sn_m_{}_{}", owner, m);
                    break;
                }
            }
        }
    }
    format!("@vtab_{} = internal constant [{} x ptr] [{}]", cls, g, entries.join(", "))
}

/// Returns true if any subclass of `bp` overrides `method`.
/// If false, any call to `method` on an instance of `bp` or its subclasses
/// will execute the exact same implementation, allowing direct call devirtualization.
fn has_overriding_subclasses(db: &CheckDb, bp: &str, method: &str) -> bool {
    for (name, info) in &db.blueprints {
        if name != bp && blueprint_extends(&db.blueprints, name, bp) {
            if info.concrete_methods.iter().any(|m| m == method)
                || info.methods.iter().any(|m| m == method)
            {
                return true;
            }
        }
    }
    false
}

/// List element kind fed to sn_list_new / sn_list_new_lane.
/// SWARM RABBIT HOLE — Wave 12 (Impl-Q), the push_ptr pointee retention
/// fix (closing Impl-J's Wave-8 flag): 0 = i64 elements, 1 = OWNED
/// pointer elements (str/blueprint/closure/... handles — the runtime
/// ARC's them with sn_retain at push and sn_release at list death),
/// 2 = BORROW elements (ref<T>/mut<T>/raw ptr): the element is a slot
/// or lane address, not an object header — the runtime retains NOTHING
/// (the pointee of a scalar target is not an object, and a ref into an
/// object-typed binding is kept alive by the binding itself; the
/// checker's E-ESCAPE region poset owns the target's lifetime). The old
/// blind retain treated the slot as an Obj header and clobbered the
/// target local's value (list<ref<int>> of locals was broken). No
/// owned object type is assignable to ref/mut/ptr elements, so the
/// split is exhaustive.
fn list_elem_kind(elem: &Type) -> i64 {
    if matches!(elem, Type::Ref(_) | Type::Mut(_) | Type::Ptr) {
        2
    } else if elem.is_ptr() || matches!(elem, Type::Optional(_)) {
        1
    } else {
        0
    }
}

/// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): does the
/// degraded atom reference `result`? (Gates the result-binding slot.)
fn expr_refs_result(e: &Expr) -> bool {
    expr_refs_name(e, "result")
}

/// Wave 15 (Impl-T): does the atom reference the named binding
/// (directly, or as the receiver of a .length() term)?
fn expr_refs_name(e: &Expr, name: &str) -> bool {
    match &e.kind {
        ExprKind::Ident(n) => n == name,
        ExprKind::Binary { lhs, rhs, .. } => {
            expr_refs_name(lhs, name) || expr_refs_name(rhs, name)
        }
        ExprKind::Unary { expr, .. } => expr_refs_name(expr, name),
        ExprKind::Call { callee, args, .. } => {
            expr_refs_name(callee, name)
                || args.iter().any(|a| match a {
                    Arg::Pos(x) | Arg::Inout(x) => expr_refs_name(x, name),
                    Arg::Named { value, .. } => expr_refs_name(value, name),
                })
        }
        ExprKind::Member { base, .. } => expr_refs_name(base, name),
        _ => false,
    }
}

impl Cx<'_> {
    fn line(&mut self, s: &str) {
        if self.terminated {
            return;
        }
        self.buf.push_str("  ");
        self.buf.push_str(s);
        if dbg_info_on() {
            if let Some((file, ln, col)) = self.cur_loc {
                let id = self.dbg.diloc(self.cur_sub, file, ln, col);
                self.buf.push_str(&format!(", !dbg !{id}"));
            }
        }
        self.buf.push('\n');
        if s.starts_with("ret ") || s.starts_with("br ") {
            self.terminated = true;
        }
    }
    fn raw(&mut self, s: &str) {
        if s.ends_with(':') {
            self.terminated = false;
            self.cur_block = s.trim_end_matches(':').to_string();
            self.buf.push_str(s);
            self.buf.push('\n');
            return;
        }
        if s.trim() == "}" {
            self.buf.push_str(s);
            self.buf.push('\n');
            return;
        }
        if self.terminated {
            return;
        }
        self.buf.push_str(s);
        self.buf.push('\n');
    }
    /// Emit a side-effect LLVM inline-assembly call. Clobbers are
    /// rendered as `~{name}` in the constraint string so LLVM knows which
    /// CPU state the assembly may clobber.
    fn emit_asm(&mut self, template: &str, clobbers: &[String]) {
        let esc = template.replace('\\', "\\\\").replace('"', "\\22");
        let constr = if clobbers.is_empty() {
            "\"\"".to_string()
        } else {
            let mut c = String::from("\"");
            for (i, cl) in clobbers.iter().enumerate() {
                if i > 0 {
                    c.push(',');
                }
                c.push_str(&format!("~ {{{}}}", cl.trim_matches('{').trim_matches('}')).replace(' ', ""));
            }
            c.push('"');
            c
        };
        self.line(&format!("call void asm sideeffect \"{}\", {}()", esc, constr));
    }

    fn emit_alloca(&mut self, s: &str) {
        let mut line = format!("  {s}");
        if dbg_info_on() {
            if let Some((file, ln, col)) = self.cur_loc {
                let id = self.dbg.diloc(self.cur_sub, file, ln, col);
                line.push_str(&format!(", !dbg !{id}"));
            }
        }
        self.allocas.push(line);
    }

    fn t(&mut self) -> String {
        self.tmp += 1;
        format!("%t{}", self.tmp)
    }
    fn l(&mut self, p: &str) -> String {
        self.lbl += 1;
        format!("{p}{}", self.lbl)
    }
}

fn ll_field_ty(t: &Type) -> (&'static str, bool) {
    match t {
        Type::Float => ("double", false),
        Type::U8 | Type::Byte | Type::Bool | Type::I8 => ("i8", matches!(t, Type::I8)),
        Type::U16 | Type::I16 => ("i16", matches!(t, Type::I16)),
        Type::U32 | Type::I32 => ("i32", matches!(t, Type::I32)),
        _ => ("i64", false),
    }
}

/// SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the label of a link
/// intrinsic's argument expression — the {src}/{dst}/{xs} fills of the
/// verbatim E0801 diagnostics carry the call site's own names
/// (`a[0]`, `b[0]`, `xs`).
fn link_arg_label(args: &[Arg], k: usize) -> String {
    fn go(e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Ident(s) => s.clone(),
            ExprKind::Index { base, index } => format!("{}[{}]", go(base), go(index)),
            ExprKind::Member { base, name } => format!("{}.{}", go(base), name),
            _ => "expr".to_string(),
        }
    }
    match args.get(k) {
        Some(Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. }) => go(e),
        None => "expr".to_string(),
    }
}

/// B2 (PRODUCTION_READY_UPGRADE.md): the PACKED representation for a
/// fixed array's inline elements — `byte b[8]` really is `[8 x i8]` at
/// the ABI (FFI byte buffers), unlike locals where narrow ints live
/// i64-resident. Loads extend to the in-language i64 form; stores
/// truncate down — the boundaries are explicit and checked.
fn llty_packed(t: &Type) -> String {
    match t {
        Type::I8 | Type::U8 | Type::Byte | Type::Bool => "i8".into(),
        Type::I16 | Type::U16 => "i16".into(),
        Type::I32 | Type::U32 => "i32".into(),
        _ => llty(t),
    }
}

/// Extend a packed-array load to the in-language i64 form (narrow ints
/// are i64-resident: signed narrow sext, unsigned narrow zext).
fn packed_extend(cmp: &str, pty: &str, t: &Type) -> String {
    match t {
        Type::I8 | Type::I16 | Type::I32 => format!("sext {pty} {cmp} to i64"),
        Type::U8 | Type::Byte | Type::U16 | Type::U32 => format!("zext {pty} {cmp} to i64"),
        _ => cmp.to_string(),
    }
}

fn llty(t: &Type) -> String {
    match t {
        // A4 (PRODUCTION_READY_UPGRADE.md): an own<T> has the inner
        // type's representation — the ownership is a compile-time
        // discipline, not a runtime wrapper.
        Type::Own(inner) => llty(inner),
        Type::Array(el, n) => format!("[{n} x {}]", llty_packed(el)),
        Type::Record(_) => "ptr".into(),
        Type::Named(n) if n == "future" => "ptr".into(),
        Type::Float => "double".into(),
        Type::Enum(en) if is_algebraic_enum_type(en) => "ptr".into(),
        // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): link<T, u16> is
        // the 2-byte delta field itself.
        Type::Link(_) => "i16".into(),
        Type::Tuple(ts) => tuple_ll(ts),
        _ if t.is_ptr() || matches!(t, Type::Optional(_) | Type::None | Type::Any) => "ptr".into(),
        _ => "i64".into(),
    }
}

fn llty_ret(t: &Type) -> String {
    match t {
        Type::Void => "void".into(),
        _ => llty(t),
    }
}

fn tuple_ll(ts: &[Type]) -> String {
    let parts: Vec<_> = ts.iter().map(llty).collect();
    format!("{{ {} }}", parts.join(", "))
}

fn assign_bin(op: AssignOp) -> BinOp {
    match op {
        AssignOp::PlusEq => BinOp::Add,
        AssignOp::MinusEq => BinOp::Sub,
        AssignOp::StarEq => BinOp::Mul,
        AssignOp::SlashEq => BinOp::Div,
        AssignOp::PercentEq => BinOp::Mod,
        AssignOp::AmpEq => BinOp::BitAnd,
        AssignOp::PipeEq => BinOp::BitOr,
        AssignOp::CaretEq => BinOp::BitXor,
        AssignOp::ShlEq => BinOp::Shl,
        AssignOp::ShrEq => BinOp::Shr,
        AssignOp::Eq => BinOp::Add,
    }
}

fn collect_idents(body: &[Stmt], out: &mut Vec<String>) {
    for s in body {
        walk_stmt(s, out);
    }
}

fn walk_stmt(s: &Stmt, out: &mut Vec<String>) {
    match s {
        Stmt::Expr(e) => walk_expr(e, out),
        Stmt::Decl { value, .. } => {
            if let Some(v) = value {
                walk_expr(v, out);
            }
        }
        Stmt::Assign { target, value, .. } => {
            walk_expr(target, out);
            walk_expr(value, out);
        }
        // Fixed (2026-12-21, found by the A10 callback work): RETURN
        // was never walked, so an identifier used only in a lambda's
        // `return expr` was never captured — its raw name leaked into
        // the lambda body (invalid IR). Every other value-bearing
        // statement shape was covered but this one.
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                walk_expr(v, out);
            }
        }
        Stmt::If {
            cond,
            then_body,
            else_ifs,
            else_body,
            ..
        } => {
            walk_expr(cond, out);
            collect_idents(then_body, out);
            for (c, b) in else_ifs {
                walk_expr(c, out);
                collect_idents(b, out);
            }
            if let Some(b) = else_body {
                collect_idents(b, out);
            }
        }
        Stmt::While { cond, body, .. } => {
            walk_expr(cond, out);
            collect_idents(body, out);
        }
        Stmt::ForCount {
            init,
            cond,
            step,
            body,
            ..
        } => {
            walk_stmt(init, out);
            walk_expr(cond, out);
            walk_stmt(step, out);
            collect_idents(body, out);
        }
        Stmt::ForIn { iter, body, .. } => {
            walk_expr(iter, out);
            collect_idents(body, out);
        }
        Stmt::Match {
            expr,
            arms,
            default,
            ..
        } => {
            walk_expr(expr, out);
            for (p, b) in arms {
                walk_expr(p, out);
                collect_idents(b, out);
            }
            if let Some(b) = default {
                collect_idents(b, out);
            }
        }
        Stmt::Defer { body, .. }
        | Stmt::ErrDefer { body, .. }
        | Stmt::Region { body, .. }
        | Stmt::NurseryBlock { body, .. }
        | Stmt::Frozen { body, .. }
        // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the window
        // body's idents are captured (the pool itself is a global —
        // not in `locals`, so spawn_block never boxes it; the body's
        // locals are).
        | Stmt::Unfrozen { body, .. }
        | Stmt::SpawnBlock { body, .. } => collect_idents(body, out),
        Stmt::Guard { cond, else_body, .. } => {
            walk_expr(cond, out);
            collect_idents(else_body, out);
        }
        Stmt::Asm { .. } => {},
        Stmt::SpawnExpr { expr, .. } => walk_expr(expr, out),
        Stmt::NestedFn(f) => collect_idents(&f.body, out),
        Stmt::LockBlock { name, body, .. } => {
            out.push(name.clone());
            collect_idents(body, out);
        }
        _ => {}
    }
}

fn walk_expr(e: &Expr, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Ident(n) => out.push(n.clone()),
        ExprKind::Self_ => out.push("self".into()),
        ExprKind::Binary { lhs, rhs, .. } => {
            walk_expr(lhs, out);
            walk_expr(rhs, out);
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Await(expr)
        | ExprKind::Cast { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::OptionalChain(expr)
        | ExprKind::ForceUnwrap(expr) => walk_expr(expr, out),
        ExprKind::Lambda { body, .. } => collect_idents(body, out),
        ExprKind::Call { callee, args, .. } => {
            walk_expr(callee, out);
            for a in args {
                match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => walk_expr(e, out),
                }
            }
        }
        ExprKind::Index { base, index } => {
            walk_expr(base, out);
            walk_expr(index, out);
        }
        ExprKind::Member { base, .. } => walk_expr(base, out),
        ExprKind::Interpolate { parts } => {
            for p in parts {
                if let crate::ast::InterpPart::Expr(e) = p {
                    walk_expr(e, out);
                }
            }
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                walk_expr(x, out);
            }
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                walk_expr(k, out);
                walk_expr(v, out);
            }
        }
        ExprKind::SuperCall { args, .. } => {
            for a in args {
                match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => walk_expr(e, out),
                }
            }
        }
        _ => {}
    }
}
