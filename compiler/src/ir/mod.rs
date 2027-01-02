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

    /// S4 (ARCH v4 §9/F12): finish a PER-MODULE file table — register
    /// `files[idx]` for every file index the lowered subprograms actually
    /// reference (first-use order), and point `file_map` at them. The
    /// whole-program pass pre-registers every file; a module unit carries
    /// only its own references so its `.ll` is a function of its content.
    pub fn finish_module_files(&mut self, files: &[SourceFile]) {
        let root_dir = files
            .first()
            .and_then(|f| {
                std::path::Path::new(&f.path)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
            })
            .unwrap_or_default();
        let mut referenced: Vec<u32> = Vec::new();
        for (_, _, file, _, _) in &self.subs {
            if !referenced.contains(file) {
                referenced.push(*file);
            }
        }
        let mut map = vec![0u32; files.len()];
        for idx in &referenced {
            let Some(sf) = files.get(*idx as usize) else {
                continue;
            };
            let id = self.file_id(&sf.path, &root_dir);
            map[*idx as usize] = id;
        }
        // Un-referenced indexes fall back to the first registered file
        // (DbgInfo::file_id_of's `.get(idx)` hit must never return 0 — a
        // bare `!0` reference would point at the module-flags node).
        let first = self.files.first().map(|(id, _)| *id).unwrap_or(0);
        for m in map.iter_mut() {
            if *m == 0 {
                *m = first;
            }
        }
        self.file_map = map;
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

/// Wave B (Track 5): content-addressed immortal `.rodata` `Str` object
/// (`{ i64 rc = -1, i64 kind = KIND_STR (1), i64 len, [N+1 x i8] data }`).
pub fn str_obj_global(s: &str) -> String {
    format!(".snstr.{}_{}", crate::cache::fnv1a64(s.as_bytes()), s.len())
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

/// S4 (ARCH v4 §7): the monomorphized instances ONE module lowers. The
/// derivation (`check::mono_set_for`) is a superset of the instances the
/// module's emitted code references; instances are `linkonce_odr`, so
/// over-inclusion is CORRECT (just larger) — the linker dedups identical
/// definitions. Under-inclusion would be a link error, never silent.
#[derive(Default, Debug)]
pub struct MonoSet {
    /// Keys of `db.instantiated` (monomorphized blueprints), sorted.
    pub bps: std::collections::BTreeSet<String>,
    /// Keys of `db.instantiated_funcs` (monomorphized generic fns), sorted.
    pub funcs: std::collections::BTreeSet<String>,
}

/// S4 (F4): the lowering gates are thread-locals (`COV`, `LANE_INLINE`,
/// `LANE_POISON`, `DBG_INFO`, `ALGEBRAIC_ENUMS`) — the `snc test -j`
/// worker-isolation precedent. Parallel per-module lowering captures this
/// snapshot on the main thread and every spawned worker applies it BEFORE
/// its first `lower_module` call, so a module's `.mo` is keyed by exactly
/// the gates it was lowered under.
pub struct LowerGates {
    pub cov: bool,
    pub lane_inline: bool,
    pub lane_poison: bool,
    pub dbg: bool,
    /// The algebraic enums (`db.enums` with `is_algebraic_enum`), cloned
    /// once by the driver — `lower_module` re-installs them per worker.
    pub alg: std::collections::HashSet<String>,
}

impl LowerGates {
    /// Install this snapshot on the CURRENT thread's gates (F4).
    pub fn apply(&self) {
        cov_collect(self.cov);
        lane_inline(self.lane_inline);
        lane_poison(self.lane_poison);
        emit_debug_info_enabled(self.dbg);
        set_algebraic_enums(self.alg.clone());
    }
}

/// The algebraic-enum set `lower`/`lower_glue`/`lower_module` install into
/// the thread-local gate (S4: captured once by the driver for the
/// `LowerGates` snapshot).
pub fn algebraic_enum_set(db: &CheckDb) -> std::collections::HashSet<String> {
    let mut alg = std::collections::HashSet::new();
    for (en, _) in &db.enums {
        if db.is_algebraic_enum(en) {
            alg.insert(en.clone());
        }
    }
    alg
}

/// S4 (ARCH v4 §1): a program's canonical module-path symbol component —
/// the EMPTY path (the root entry file) is `root`, matching
/// `llvm_fn_name`'s `NameCtx::Module` arm.
pub fn modpath_of(p: &Program) -> String {
    if p.module_path.is_empty() {
        "root".to_string()
    } else {
        p.module_path.join("_")
    }
}

/// S4 (ARCH v4 §8/F24): the db-typed lines of a unit's EXTERNAL block —
/// for every referenced-but-undefined `@name` (the caller scanned the
/// emitted texts, `emit_module_llvm`), the declaration the LINK needs:
/// * `db.funcs` reverse-mapped by llvm symbol → `declare {rty} @name(...)`
///   (mirroring `lower_extern`'s marshalled shapes);
/// * `@sn_g_{name}` → `@name = external global {exact slot type}` (the
///   same `global_slot` the glue's storage emission uses);
/// * `@vtab_{x}` → `@name = external constant [{g} x ptr]` with
///   `g = db.vtable_methods.len()` (every vtable array is g-wide);
/// * the glue entries (`sn_init_globals`, `sn_init_mod_*`,
///   `sn_init_pools_*`) → `declare void @name()`.
///
/// Names with no db identity are skipped: an unresolved `@name` fails at
/// link in the whole-program path too, so this never turns a broken
/// build into a wrong one.
pub fn external_block_lines(names: &[&str], db: &CheckDb) -> Vec<String> {
    // F36: build the reverse map over SORTED db.funcs keys — first-wins
    // over HashMap iteration order would make the picked sig (and the
    // emitted declare text) run-to-run nondeterministic for duplicate
    // llvm names (e.g. two externs binding the same @symbol).
    let mut sigs: Vec<(&String, &FuncSig)> = db.funcs.iter().collect();
    sigs.sort_by(|a, b| a.0.cmp(b.0));
    let mut sig_by_llvm: HashMap<&str, &FuncSig> = HashMap::new();
    for (_, sig) in sigs {
        sig_by_llvm.entry(sig.llvm.as_str()).or_insert(sig);
    }
    let g = db.vtable_methods.len();
    let mut out = Vec::new();
    for &name in names {
        if name == "sn_init_globals"
            || name.starts_with("sn_init_mod_")
            || name.starts_with("sn_init_pools_")
        {
            out.push(format!("declare void @{name}()"));
            continue;
        }
        if let Some(sig) = sig_by_llvm.get(name) {
            let rty = ffi_ret_ty(&sig.ret);
            let params: Vec<String> = sig.params.iter().map(|(_, t, _)| ffi_param_ty(t)).collect();
            out.push(format!("declare {rty} @{name}({})", params.join(", ")));
            continue;
        }
        if let Some(gname) = name.strip_prefix("sn_g_") {
            if let Some(t) = db.globals.get(gname) {
                let (ty, _) = global_slot(db, t);
                out.push(format!("@{name} = external global {ty}"));
                continue;
            }
        }
        if name.starts_with("vtab_") {
            out.push(format!("@{name} = external constant [{g} x ptr]"));
            continue;
        }
    }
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
    contract_key: String,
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
    /// True when this function body explicitly invokes `gc_collect()`.
    /// Call sites to user helpers emit `noinline` so dead callee locals
    /// cannot linger in caller callee-saved registers across collection.
    has_gc_collect: bool,
    current_nursery: Option<String>,
    spawn_parent_nursery: Option<String>,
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
mod merge;

pub use lanes::{cov_collect, emit_debug_info_enabled, lane_inline, lane_poison};
pub use merge::parse_module_ll;
use ffi::*;
use fn_lower::*;
use lanes::*;

/// S4 (ARCH v4 §8): a global's EXACT storage-slot type + initializer —
/// the one source of truth shared by the whole-program `@sn_g_*`
/// emission (`internal`), the glue unit's storage (external visibility)
/// and the per-module external block's `@sn_g_x = external global {ty}`
/// declares. Record globals live INLINE at the slot (see the comment in
/// `lower()`'s globals loop — the doshvibe Termios port found the 8-byte
/// ptr slot smashing its neighbors).
pub(crate) fn global_slot(db: &CheckDb, t: &Type) -> (String, String) {
    if let Type::Record(rn) = t {
        let size = db.records.get(rn).map(|r| r.size).unwrap_or(8).max(8);
        return (format!("[{size} x i8]"), "zeroinitializer".to_string());
    }
    let lt = llty(t);
    let init = match lt.as_str() {
        "ptr" => "null",
        "double" => "0.0",
        s if s.starts_with('{') || s.starts_with('[') => "zeroinitializer",
        _ => "0",
    };
    (lt, init.to_string())
}

pub fn lower(programs: &[Program], db: &CheckDb, files: &[SourceFile]) -> IrModule {
    set_algebraic_enums(algebraic_enum_set(db));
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
                        TypeAst::Named(n) => {
                            let ty = if db.records.contains_key(n) {
                                Type::Record(n.clone())
                            } else if db.enums.contains_key(n) {
                                Type::Enum(n.clone())
                            } else if db.blueprints.contains_key(n) {
                                Type::Blueprint(n.clone())
                            } else {
                                Type::Named(n.clone())
                            };
                            (n.as_str(), ty)
                        }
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
    // S4 (ARCH v4 §4, CONTEXT_MAP §3): sorted blueprint emission — the
    // HashMap iteration order made the `@vtab_*` global order vary run to
    // run. The slots themselves are already canonical (post-collect sort).
    let mut vtab_classes: Vec<&String> = db
        .blueprints
        .iter()
        .filter(|(_, info)| !info.is_generic && info.size > 0)
        .map(|(name, _)| name)
        .collect();
    vtab_classes.sort();
    for name in vtab_classes {
        globals.push(build_vtable(db, name, "internal"));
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
                // S4: the (type, init) pair now comes from the shared
                // `global_slot` helper — the glue unit and the per-module
                // external block must agree on the EXACT slot type.
                let (lt, init) = global_slot(db, t);
                globals.push(format!("@sn_g_{name} = internal global {lt} {init}"));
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

/// S4 (ARCH v4 §14): lower ONE program into its own IR module — exactly
/// `lower()`'s per-program loop (externs, free fns under
/// `NameCtx::Module`, blueprint methods, extension fns) plus the per-module
/// init pair (`@sn_init_pools_{mod}` / `@sn_init_mod_{mod}`), the
/// `@vtab_{mono}` arrays + instance bodies for the module's MonoSet
/// (`linkonce_odr` — identical instances emitted by multiple referrer
/// modules dedup at link), the module's OWN content-addressed strings and
/// a per-module `DbgInfo` (§9/F12: only the files its subprograms
/// reference, first-use order). `has_main` is set only for the ROOT file's
/// non-generic `main`.
pub fn lower_module(
    program: &Program,
    db: &CheckDb,
    files: &[SourceFile],
    mono: &MonoSet,
    gates: &LowerGates,
) -> IrModule {
    // F4: the worker applies the snapshot before its first lower call; the
    // re-apply here makes lower_module safe on any thread, same values.
    gates.apply();
    let modpath = modpath_of(program);
    let mut strings = Vec::new();
    let mut functions = Vec::new();
    let mut extra: Vec<String> = Vec::new();
    let mut has_main = false;
    let mut main_ret_void = true;
    let mut wasm_exports: Vec<(String, String)> = Vec::new();
    let mut wasm_imports: Vec<(String, String, String)> = Vec::new();
    let mut dbg = DbgInfo::new();
    let mut module_stmts = Vec::new();
    for item in &program.items {
        if let Item::Stmt(s) = item {
            module_stmts.push(s.clone());
        }
    }
    for item in &program.items {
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
                if program.file == 0 && f.name == "main" {
                    has_main = true;
                    main_ret_void = f.ret.is_none();
                }
                // S4: the ONE canonical naming site — in lockstep with
                // check::fn_sig by construction.
                let llvm_sym = llvm_fn_name(f, None, &NameCtx::Module(&program.module_path));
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
                    &NameCtx::Module(&program.module_path),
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
                    TypeAst::Named(n) => {
                            let ty = if db.records.contains_key(n) {
                                Type::Record(n.clone())
                            } else if db.enums.contains_key(n) {
                                Type::Enum(n.clone())
                            } else if db.blueprints.contains_key(n) {
                                Type::Blueprint(n.clone())
                            } else {
                                Type::Named(n.clone())
                            };
                            (n.as_str(), ty)
                        }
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
    // S4 (ARCH v4 §7): the module's MonoSet instances, sorted, linkonce_odr
    // on EVERY define line — the same instance emitted by two referrer
    // modules is two identical linkonce_odr definitions, deduped at link.
    for mono_name in &mono.bps {
        let Some(inst) = db.instantiated.get(mono_name) else {
            continue;
        };
        for m in &inst.methods {
            let pre = extra.len();
            functions.push(lower_fn(
                m,
                db,
                Some(inst.name.clone()),
                &mut strings,
                &mut extra,
                files,
                &mut dbg,
                &[],
                &NameCtx::Mono(mono_name),
            ));
            make_linkonce(functions.last_mut().expect("just pushed"));
            linkonce_children(&mut extra, pre);
        }
    }
    for mono_name in &mono.funcs {
        let Some(inst) = db.instantiated_funcs.get(mono_name) else {
            continue;
        };
        let pre = extra.len();
        functions.push(lower_fn(
            inst,
            db,
            None,
            &mut strings,
            &mut extra,
            files,
            &mut dbg,
            &[],
            &NameCtx::Mono(mono_name),
        ));
        make_linkonce(functions.last_mut().expect("just pushed"));
        linkonce_children(&mut extra, pre);
    }
    // S4 (ARCH v4 §5/F23): the module's init pair.
    functions.push(lower_init_pools_mod(
        db,
        program,
        &modpath,
        &mut strings,
        &mut extra,
        files,
        &mut dbg,
    ));
    functions.push(lower_init_mod(
        db,
        program,
        &modpath,
        &module_stmts,
        &mut strings,
        &mut extra,
        files,
        &mut dbg,
    ));
    functions.extend(extra);
    let mut globals = Vec::new();
    globals.push(format!("@sn_ginit_done_{modpath} = internal global i1 false"));
    // S4 (ARCH v4 §4): the MONO vtables for this module's instances,
    // linkonce_odr (declared-class vtables live in the glue unit).
    for mono_name in &mono.bps {
        let skip = db
            .blueprints
            .get(mono_name)
            .map(|info| info.is_generic || info.size == 0)
            .unwrap_or(true);
        if skip {
            continue;
        }
        globals.push(build_vtable(db, mono_name, "linkonce_odr"));
    }
    dbg.finish_module_files(files);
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

/// S4 (ARCH v4 §6): a monomorphized instance's `define` line gets
/// `linkonce_odr` (skipping `private` definitions — F26: asclos wrappers
/// are private, PERIOD, and never inherit linkonce_odr).
fn make_linkonce(text: &mut String) {
    if text.starts_with("define private ") {
        return;
    }
    if text.starts_with("define ") {
        *text = text.replacen("define ", "define linkonce_odr ", 1);
    }
}

/// The child fns (lambda/spawn/owndrop closures) an instance's lowering
/// pushed into `extra` since `pre` — they inherit linkonce_odr (F5: their
/// names derive from the instance's owner-keyed symbol, so copies dedup).
fn linkonce_children(extra: &mut [String], pre: usize) {
    for t in extra.iter_mut().skip(pre) {
        make_linkonce(t);
    }
}

/// S4 (ARCH v4 §5/F23): the glue unit — everything the link needs that no
/// single module can own:
///
/// * `@sn_init_globals()` — the N1 once-guard on `@sn_globals_inited`,
///   then PHASE 1: every module's `@sn_init_pools_{mod}()` in program
///   order, then PHASE 2: every `@sn_init_mod_{mod}()` in program order
///   (preserving the whole-program pass's pools-before-any-statement
///   semantics exactly);
/// * the `@main` C entry wrapper (the `.mo` objects carry no other entry
///   point; `emit_llvm` skips its own wrapper when the merge already
///   defines `@main`);
/// * the `@vtab_{cls}` arrays for every DECLARED non-generic size>0
///   blueprint (sorted, EXTERNAL visibility — ARCH §8: glue globals drop
///   `internal` so referrer modules' external declares resolve);
/// * the `@sn_g_{name}` STORAGE for ALL globals (sorted, exact slot
///   types, external visibility).
pub fn lower_glue(programs: &[Program], db: &CheckDb, files: &[SourceFile]) -> IrModule {
    set_algebraic_enums(algebraic_enum_set(db));
    let mut strings = Vec::new();
    let mut functions = Vec::new();
    let mut extra: Vec<String> = Vec::new();
    let mut dbg = DbgInfo::new();
    // Root main's shape — the same rule `lower()`/`lower_module` apply.
    let mut has_main = false;
    let mut main_ret_void = true;
    for p in programs {
        if p.file != 0 {
            continue;
        }
        for item in &p.items {
            if let Item::Fn(f) = item {
                if f.type_params.is_empty() && f.name == "main" {
                    has_main = true;
                    main_ret_void = f.ret.is_none();
                }
            }
        }
    }
    functions.push(lower_init_globals_glue(
        programs,
        db,
        &mut strings,
        &mut extra,
        files,
        &mut dbg,
    ));
    // The `@main` wrapper — byte-identical to emit_llvm's, with the two
    // `defined.contains(...)` checks resolved statically: glue always
    // defines `sn_init_globals`, and `sn_rt_init` is always a runtime
    // declare (never defined by lowered code), so the i32-argc form holds.
    if has_main {
        let mut w = String::from("define i32 @main(i32 %argc, ptr %argv) {\n");
        w.push_str("  call void @sn_rt_init(i32 %argc, ptr %argv)\n");
        w.push_str("  call void @sn_init_globals()\n");
        if main_ret_void {
            w.push_str("  call void @sn_fn_main()\n");
            w.push_str("  call void @sn_rt_shutdown(i64 0)\n");
            w.push_str("  ret i32 0\n");
        } else {
            w.push_str("  %rc = call i64 @sn_fn_main()\n");
            w.push_str("  call void @sn_rt_shutdown(i64 %rc)\n");
            w.push_str("  %rc32 = trunc i64 %rc to i32\n");
            w.push_str("  ret i32 %rc32\n");
        }
        w.push_str("}\n");
        functions.push(w);
    }
    functions.extend(extra);
    let mut globals = Vec::new();
    globals.push("@sn_globals_inited = internal global i1 false".to_string());
    {
        let mut vtabs: Vec<&String> = db
            .blueprints
            .iter()
            .filter(|(_, info)| !info.is_generic && info.size > 0)
            .map(|(name, _)| name)
            .collect();
        vtabs.sort();
        for name in vtabs {
            // ARCH §8: glue globals drop `internal` — the array is a
            // load-bearing cross-module definition.
            globals.push(build_vtable(db, name, ""));
        }
    }
    {
        let mut names: Vec<&String> = db.globals.keys().collect();
        names.sort();
        for name in names {
            if db.global_pools.contains_key(name) || db.lcell_globals.contains_key(name) {
                globals.push(format!("@sn_g_{name} = global ptr null"));
            } else if let Some(t) = db.globals.get(name) {
                let (lt, init) = global_slot(db, t);
                globals.push(format!("@sn_g_{name} = global {lt} {init}"));
            }
        }
    }
    dbg.finish_module_files(files);
    IrModule {
        strings,
        functions,
        has_main,
        main_ret_void,
        globals,
        wasm_exports: Vec::new(),
        wasm_imports: Vec::new(),
        cov: cov_collect(false),
        dbg,
    }
}

/// Emit the per-class vtable constant. Slot i in the emitted array MUST match
/// db.method_slots[db.vtable_methods[i]] so runtime load indices from dispatch
/// agree with the emitted layout for every class.
///
/// S4: `linkage` selects the definition's visibility — `internal` in the
/// whole-program unit, `linkonce_odr` for a module's monomorphized
/// instances (dedup at link), plain `constant` in the glue unit (external
/// visibility: referrer modules declare it and link against glue's copy).
fn build_vtable(db: &CheckDb, cls: &str, linkage: &str) -> String {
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
    let link = if linkage.is_empty() {
        String::new()
    } else {
        format!(" {linkage}")
    };
    format!(
        "@vtab_{} ={link} constant [{} x ptr] [{}]",
        cls,
        g,
        entries.join(", ")
    )
}

/// Returns true if any subclass of `bp` overrides `method`.
/// If false, any call to `method` on an instance of `bp` or its subclasses
/// will execute the exact same implementation, allowing direct call devirtualization.
pub(crate) fn has_overriding_subclasses(db: &CheckDb, bp: &str, method: &str) -> bool {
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
fn list_elem_kind(elem: &Type, db: &CheckDb) -> i64 {
    if matches!(elem, Type::Ref(_) | Type::Mut(_) | Type::Ptr) {
        2
    } else if let Type::Record(rn) = elem {
        let sz = db.records.get(rn).map(|r| r.size).unwrap_or(8).max(8);
        -(sz as i64)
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
        _ if llty(t) == "ptr" => ("ptr", false),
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
