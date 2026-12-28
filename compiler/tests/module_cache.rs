//! S4.3: the per-module `.mo` cutoff (ARCH v4 §10-§12, AC5) — a body-only
//! edit in one imported module recompiles EXACTLY that one `.mo` (plus a
//! relink); an ABI edit recompiles the module AND its dependents; a
//! bare-name cross-module surface edit (F31: the owner's global TYPE)
//! recompiles the referrer with NO use edge to the owner; the merged
//! whole-program `.ll` is byte-identical across cold builds (at `-O2`,
//! and at `-O0` where the DWARF merge/renumber machinery runs), declares
//! each global storage exactly once and parses under `clang -c` (F32);
//! and two files reachable under the same dotted path are a hard error
//! (F34).
//!
//! FAIL-PROVABLE against the pre-S4 binary: S4.1's compiler emits no
//! `.mo` files at all (there was no per-module object store), so the
//! "exactly one fresh `.mo`" assertion counts zero where one is required
//! and fails — the cutoff test cannot pass without the cutoff. An
//! implementation without the ABI cutoff fails the same count on the
//! ABI edit (it recompiles nothing); a broken body cutoff fails the
//! body-edit count (it recompiles every module); a missing F31 fold
//! fails the bare-global edit (the referrer stays cached and the binary
//! still runs the OLD type).

use snc::driver::{compile, CompileOptions};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::SystemTime;

// The library reads SNC_CACHE_DIR from the process environment, so tests
// that set it must not race each other (the tests/cache.rs precedent).
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn opts(input: &Path, out: &Path, emit_llvm: bool, opt: &str) -> CompileOptions {
    CompileOptions {
        input: input.to_path_buf(),
        output: Some(out.to_path_buf()),
        emit_llvm,
        target: None,
        clang: "clang".into(),
        // -O2 (default): no DWARF, so merged `.ll`s carry no absolute file
        // paths. -O0 is used explicitly by the DWARF determinism pair.
        opt: opt.into(),
        poison: false,
        libs: Vec::new(),
        coverage: false,
        freestanding: false,
        no_runtime: false,
        wasm_initial_memory: None,
        debug_info: false,
        certify: false,
                ratchet: false,
    }
}

/// Run a built binary and return its stdout.
fn run_bin(bin: &Path) -> String {
    let out = Command::new(bin).output().expect("run binary");
    assert!(
        out.status.success(),
        "binary failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `{name}.mo` files in the cache dir with their mtimes.
fn mo_snapshot(cache: &Path) -> HashMap<String, SystemTime> {
    let mut out = HashMap::new();
    for e in std::fs::read_dir(cache).expect("cache dir").flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("mo") {
            let mtime = e.metadata().and_then(|m| m.modified()).expect("mo mtime");
            out.insert(p.file_name().unwrap().to_string_lossy().into_owned(), mtime);
        }
    }
    out
}

/// The FRESH unit names: present after, absent before (a NAME-SET diff —
/// mtime-strictness comparisons flake on coarse-granularity CI filesystems;
/// a rebuilt unit always lands under its new content hash's name).
fn fresh_units(before: &HashMap<String, SystemTime>, after: &HashMap<String, SystemTime>) -> Vec<String> {
    let mut v: Vec<String> = after.keys().filter(|n| !before.contains_key(*n)).cloned().collect();
    v.sort();
    v
}

/// The CACHED unit names (kept from before) — asserted untouched: the same
/// file, same mtime (an equality check, not a strictness one).
fn cached_units_untouched(
    before: &HashMap<String, SystemTime>,
    after: &HashMap<String, SystemTime>,
) -> bool {
    before
        .iter()
        .all(|(n, t)| after.get(n).map(|t2| t2 == t).unwrap_or(true))
}

/// One scratch program directory + its `.mo` cache.
struct Prog {
    dir: PathBuf,
    cache: PathBuf,
}

impl Prog {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("snc-mo-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::env::set_var("SNC_CACHE_DIR", &cache);
        Self { dir, cache }
    }

    /// The rich program: global + blueprint + generic + spawn (F33a) —
    /// `m1` carries the body/ABI-edit target fn plus a bare-name global,
    /// a blueprint and a generic fn; root uses m1+m2 and spawns a task
    /// over a global chan.
    fn write_rich(&self, plus_one_body: &str) {
        std::fs::write(
            self.dir.join("m1.sn"),
            format!(
                "fn plusOne(int x) -> int {{ return {plus_one_body} }}\n\n\
                 int g_count = 5\n\n\
                 blueprint Counter {{\n    int n\n    fn get() -> int {{ return self.n }}\n}}\n\n\
                 fn twice<T>(T v) -> T {{\n    list<T> one = [v]\n    return one[0]\n}}\n"
            ),
        )
        .unwrap();
        std::fs::write(self.dir.join("m2.sn"), "fn double(int x) -> int { return x * 2 }\n").unwrap();
        std::fs::write(
            self.dir.join("main.sn"),
            "use m1\nuse m2\n\nchan<int> done\n\nfn main() {\n    print(m1.plusOne(1))\n    print(g_count)\n    new Counter c(n: 5)\n    print(c.get())\n    print(twice(21))\n    spawn {\n        done.send(m2.double(50))\n    }\n    print(done.receive())\n}\n",
        )
        .unwrap();
    }

    /// The F31 program: `m1` OWNS a global; `m2` READS it by bare name
    /// with NO use edge to m1 (the checker's `lookup` falls through to
    /// `db.globals`); root uses both.
    fn write_bare_global(&self, g_decl: &str) {
        std::fs::write(self.dir.join("m1.sn"), format!("{g_decl}\n")).unwrap();
        std::fs::write(self.dir.join("m2.sn"), "fn show() { print(g) }\n").unwrap();
        std::fs::write(
            self.dir.join("main.sn"),
            "use m1\nuse m2\n\nfn main() { m2.show() }\n",
        )
        .unwrap();
    }

    fn entry(&self) -> PathBuf {
        self.dir.join("main.sn")
    }

    fn build(&self, out: &str, opt: &str) -> snc::driver::CompileResult {
        let bin = self.dir.join(out);
        compile(&opts(&self.entry(), &bin, false, opt)).expect("compile")
    }

    /// The merged whole-program `.ll`: the native `.mo` build stores it
    /// under the content fp; an `--emit-llvm` request with the same
    /// sources/options serves it (F30's documented consequence).
    fn build_ll(&self, out: &str, opt: &str) -> String {
        let ll = self.dir.join(out);
        compile(&opts(&self.entry(), &ll, true, opt))
            .expect("compile --emit-llvm")
            .llvm_ir
    }

    fn cleanup(&self) {
        std::env::remove_var("SNC_CACHE_DIR");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn mo_cutoff_body_edit_recompiles_exactly_one_module() {
    let _env = ENV_LOCK.lock().unwrap();
    let p = Prog::new("body");
    p.write_rich("x + 1");

    // Cold build: root + m1 + m2 + glue — EXACTLY four .mo units.
    let b1 = p.build("b1.bin", "2");
    assert!(!b1.cached, "cold build must be real");
    let snap1 = mo_snapshot(&p.cache);
    assert_eq!(snap1.len(), 4, "root + m1 + m2 + glue");
    assert_eq!(run_bin(b1.binary.as_ref().unwrap()), "2\n5\n5\n21\n100\n");

    // Body-only edit in m1 (same ABI): only m1's .mo may be fresh.
    std::fs::write(p.dir.join("m1.sn"), std::fs::read_to_string(p.dir.join("m1.sn")).unwrap().replacen("x + 1", "x + 2", 1)).unwrap();
    let before = mo_snapshot(&p.cache);
    let b2 = p.build("b2.bin", "2");
    assert!(!b2.cached, "an edit must force a real rebuild");
    let after = mo_snapshot(&p.cache);
    let fresh = fresh_units(&before, &after);
    assert_eq!(
        fresh.len(),
        1,
        "a body-only edit recompiles EXACTLY one .mo (got {fresh:?} of {})",
        after.len()
    );
    assert_eq!(run_bin(b2.binary.as_ref().unwrap()), "3\n5\n5\n21\n100\n");
    assert!(
        cached_units_untouched(&before, &after),
        "cached sibling units must not be recompiled"
    );

    // ABI edit in m1 (a defaulted param — root's source stays valid and
    // UNCHANGED, so root's recompile can only come from the ABI chain):
    // m1 AND its dependents recompile (glue's hash folds m1's ABI too).
    std::fs::write(p.dir.join("m1.sn"), std::fs::read_to_string(p.dir.join("m1.sn")).unwrap().replacen("fn plusOne(int x) -> int", "fn plusOne(int x, int y = 10) -> int", 1).replacen("x + 2", "x + y", 1)).unwrap();
    let before3 = mo_snapshot(&p.cache);
    let b3 = p.build("b3.bin", "2");
    assert!(!b3.cached);
    let fresh3 = fresh_units(&before3, &mo_snapshot(&p.cache));
    assert!(
        fresh3.len() >= 2,
        "an ABI edit recompiles the module AND its dependents (got {fresh3:?})"
    );
    assert_eq!(run_bin(b3.binary.as_ref().unwrap()), "11\n5\n5\n21\n100\n");

    p.cleanup();
}

/// F31: a bare-name cross-module global — the OWNER module's global TYPE
/// edit must recompile the REFERRER (which has NO use edge to the owner),
/// and the program must run with the new type. Without the globals
/// surface in the ABI hash, m2's cached `.mo` would still emit the old
/// `i64` load/store next to glue's new `double` storage.
#[test]
fn mo_bare_name_global_type_edit_recompiles_the_referrer() {
    let _env = ENV_LOCK.lock().unwrap();
    let p = Prog::new("bare");
    p.write_bare_global("int g = 7");
    let b1 = p.build("b1.bin", "2");
    assert!(!b1.cached);
    assert_eq!(run_bin(b1.binary.as_ref().unwrap()), "7\n");
    assert_eq!(mo_snapshot(&p.cache).len(), 4);

    // TYPE edit in the owner (int -> float; m2's `print(g)` checks under
    // both, but its lowered code differs: i64 vs double).
    p.write_bare_global("float g = 7.5");
    let before = mo_snapshot(&p.cache);
    let b2 = p.build("b2.bin", "2");
    assert!(!b2.cached);
    let after = mo_snapshot(&p.cache);
    let fresh = fresh_units(&before, &after);
    // m1 (its own item) + m2 (the F31 globals surface — no use edge) +
    // root (dep chain) + glue (m1's ABI in the module-list fold).
    assert_eq!(fresh.len(), 4, "every unit's ABI saw the surface change: {fresh:?}");
    assert_eq!(run_bin(b2.binary.as_ref().unwrap()), "7.5\n");

    p.cleanup();
}

#[test]
fn mo_merged_ll_is_deterministic_across_cold_builds() {
    let _env = ENV_LOCK.lock().unwrap();
    let mut texts = Vec::new();
    for tag in ["det-a", "det-b"] {
        let p = Prog::new(tag);
        p.write_rich("x + 1");
        let b1 = p.build("b1.bin", "2");
        assert!(!b1.cached, "cold build in {tag}");
        assert_eq!(run_bin(b1.binary.as_ref().unwrap()), "2\n5\n5\n21\n100\n");
        let ll = p.build_ll("out.ll", "2");
        assert!(!ll.is_empty());
        texts.push(ll);
        p.cleanup();
    }
    // Two cold builds in two cache dirs: the merged `.ll`s are
    // byte-identical for the same sources (deterministic module units,
    // deterministic merge).
    assert_eq!(
        texts[0], texts[1],
        "merged --emit-llvm output must be byte-identical across cold builds"
    );
}

/// F33(b): at `-O0` the DWARF emission is on — the merged `.ll` carries
/// `!DIFile`/`!DISubprogram`/`!DILocation` tables renumbered by the merge.
/// Byte identity then requires IDENTICAL source paths, so both builds
/// share ONE program directory and differ only in the cache dir.
#[test]
fn mo_merged_ll_with_dwarf_is_deterministic_at_o0() {
    let _env = ENV_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("snc-mo-o0-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rich = Prog { dir: dir.clone(), cache: dir.join("cache-unused") };
    rich.write_rich("x + 1");
    let mut texts = Vec::new();
    for tag in ["a", "b"] {
        let cache = dir.join(format!("cache-{tag}"));
        std::fs::create_dir_all(&cache).unwrap();
        std::env::set_var("SNC_CACHE_DIR", &cache);
        let bin = dir.join(format!("bin{tag}"));
        let b = compile(&opts(&rich.entry(), &bin, false, "0")).expect("cold -O0 build");
        assert!(!b.cached, "cold -O0 build {tag}");
        assert_eq!(run_bin(&bin), "2\n5\n5\n21\n100\n");
        let ll = dir.join(format!("out{tag}.ll"));
        let text = compile(&opts(&rich.entry(), &ll, true, "0"))
            .expect("merged .ll")
            .llvm_ir;
        assert!(text.contains("!dbg"), "the -O0 merged .ll carries DWARF");
        texts.push(text);
    }
    std::env::remove_var("SNC_CACHE_DIR");
    assert_eq!(
        texts[0], texts[1],
        "the DWARF-merged .ll must be byte-identical across cold builds"
    );
    // The renumber machinery ran: one compile unit, many locations.
    assert_eq!(texts[0].matches("DICompileUnit").count(), 1);
    assert!(texts[0].matches("!DILocation").count() > 20);
    let _ = std::fs::remove_dir_all(&dir);
}

/// F32: the merged `.ll` must declare each global storage EXACTLY once —
/// a referrer module's `@sn_g_x = external global ...` (its own external
/// block) must be dropped next to glue's definition — and the merged
/// text must parse under `clang -c`.
#[test]
fn mo_merged_ll_declares_each_global_once_and_parses() {
    let _env = ENV_LOCK.lock().unwrap();
    let p = Prog::new("f32");
    p.write_rich("x + 1");
    let b1 = p.build("b1.bin", "2");
    assert!(!b1.cached);
    assert_eq!(run_bin(b1.binary.as_ref().unwrap()), "2\n5\n5\n21\n100\n");
    let ll_path = p.dir.join("merged.ll");
    let text = p.build_ll("merged.ll", "2");
    assert!(!text.is_empty());

    // Every @sn_g storage has exactly ONE non-external definition line
    // and NO surviving external declare for it.
    let mut defs: HashMap<&str, usize> = HashMap::new();
    let mut externals: Vec<&str> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("@sn_g_") {
            let name = rest.split(' ').next().unwrap_or("");
            if line.contains(" = external ") {
                externals.push(name);
            } else {
                *defs.entry(name).or_default() += 1;
            }
        }
    }
    assert!(
        defs.contains_key("g_count") && defs.contains_key("done"),
        "the program's globals are declared: {defs:?}"
    );
    assert!(
        defs.values().all(|n| *n == 1),
        "exactly ONE definition per @sn_g name: {defs:?}"
    );
    assert!(
        externals.is_empty(),
        "module external-global lines must drop next to glue's definitions: {externals:?}"
    );

    // Parseability: the merged text survives clang -c.
    let tmp_o = p.dir.join("merged.o");
    let st = Command::new("clang")
        .arg(&ll_path)
        .arg("-O2")
        .arg("-c")
        .arg("-o")
        .arg(&tmp_o)
        .output()
        .expect("run clang -c on the merged .ll");
    assert!(
        st.status.success(),
        "clang -c must parse the merged .ll:\n{}\n{}",
        String::from_utf8_lossy(&st.stdout),
        String::from_utf8_lossy(&st.stderr)
    );
    p.cleanup();
}

/// F34 (ARCH v4 §1/F17): two files reachable under the same dotted path
/// collide on every canonical symbol — a hard error with a clear
/// diagnostic, not a link-time surprise.
#[test]
fn duplicate_module_path_is_a_hard_error() {
    let _env = ENV_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("snc-mo-dup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    // main uses m1 (dir/m1.sn) and sub.m2; sub/m2.sn ALSO uses m1 —
    // resolve_use_path resolves relative to the referrer's dir, so that
    // use finds sub/m1.sn: two distinct files, one dotted path.
    std::fs::write(dir.join("m1.sn"), "fn helpA() -> int { return 1 }\n").unwrap();
    std::fs::write(dir.join("sub").join("m1.sn"), "fn helpB() -> int { return 2 }\n").unwrap();
    std::fs::write(dir.join("sub").join("m2.sn"), "use m1\n\nfn x() -> int { return helpB() }\n").unwrap();
    std::fs::write(
        dir.join("main.sn"),
        "use m1\nuse sub.m2\n\nfn main() { print(1) }\n",
    )
    .unwrap();
    let res = compile(&opts(&dir.join("main.sn"), &dir.join("out.bin"), false, "2"));
    let err = match res {
        Ok(_) => panic!("the duplicate path must be a hard error"),
        Err(e) => e,
    };
    assert!(
        err.contains("duplicate module path 'm1'"),
        "clear diagnostic naming the path: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
