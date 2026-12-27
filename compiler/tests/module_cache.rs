//! S4.3: the per-module `.mo` cutoff (ARCH v4 §10-§12, AC5) — a body-only
//! edit in one imported module recompiles EXACTLY that one `.mo` (plus a
//! relink); an ABI edit recompiles the module AND its dependents; two cold
//! builds produce byte-identical merged `.ll`s.
//!
//! FAIL-PROVABLE against the pre-S4 binary: S4.1's compiler emits no `.mo`
//! files at all (there was no per-module object store), so the
//! "exactly one fresh .mo" assertion counts zero fresh files where one is
//! required and fails — the cutoff test cannot pass without the cutoff.
//! An implementation with a broken ABI cutoff fails the same count in the
//! ABI-edit case (it recompiles nothing, or a broken body cutoff fails the
//! body-edit count by recompiling every module).

use snc::driver::{compile, CompileOptions};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::SystemTime;

// The library reads SNC_CACHE_DIR from the process environment, so tests
// that set it must not race each other (the tests/cache.rs precedent).
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn opts(input: &Path, out: &Path, emit_llvm: bool) -> CompileOptions {
    CompileOptions {
        input: input.to_path_buf(),
        output: Some(out.to_path_buf()),
        emit_llvm,
        target: None,
        clang: "clang".into(),
        // -O2: the default release shape — and no DWARF, so the merged
        // `.ll`s carry no absolute file paths to differ on.
        opt: "2".into(),
        poison: false,
        libs: Vec::new(),
        coverage: false,
        freestanding: false,
        no_runtime: false,
        wasm_initial_memory: None,
        debug_info: false,
    }
}

/// Run a built binary and return its stdout.
fn run_bin(bin: &Path) -> String {
    let out = Command::new(bin).output().expect("run binary");
    assert!(out.status.success(), "binary failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `{name}.mo` files in the cache dir with their mtimes.
fn mo_snapshot(cache: &Path) -> HashMap<String, SystemTime> {
    let mut out = HashMap::new();
    for e in std::fs::read_dir(cache).expect("cache dir").flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("mo") {
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .expect("mo mtime");
            out.insert(
                p.file_name().unwrap().to_string_lossy().into_owned(),
                mtime,
            );
        }
    }
    out
}

/// `.mo` files in `cache` whose mtime is strictly newer than `before` (the
/// instant captured just before the rebuild) — the fresh compilations.
fn fresh_mos_since(cache: &Path, before: SystemTime) -> Vec<String> {
    mo_snapshot(cache)
        .into_iter()
        .filter(|(_, t)| *t > before)
        .map(|(n, _)| n)
        .collect()
}

/// The three-module program: root `main.sn` uses `m1` and `m2`.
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

    fn write_sources(&self, m1: &str) {
        std::fs::write(self.dir.join("m1.sn"), m1).unwrap();
        std::fs::write(self.dir.join("m2.sn"), "fn double(int x) -> int { return x * 2 }\n").unwrap();
        std::fs::write(
            self.dir.join("main.sn"),
            "use m1\nuse m2\n\nfn main() {\n    print(m1.plusOne(1))\n    print(m2.double(21))\n}\n",
        )
        .unwrap();
    }

    fn entry(&self) -> PathBuf {
        self.dir.join("main.sn")
    }

    fn build(&self, out: &str) -> snc::driver::CompileResult {
        let bin = self.dir.join(out);
        let res = compile(&opts(&self.entry(), &bin, false)).expect("compile");
        res
    }

    fn build_ll(&self, out: &str) -> String {
        let ll = self.dir.join(out);
        compile(&opts(&self.entry(), &ll, true)).expect("compile --emit-llvm").llvm_ir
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
    p.write_sources("fn plusOne(int x) -> int { return x + 1 }\n");

    // Cold build: root + m1 + m2 + glue, four .mo units.
    let b1 = p.build("b1.bin");
    assert!(!b1.cached, "cold build must be real");
    let snap1 = mo_snapshot(&p.cache);
    assert!(
        snap1.len() >= 3,
        "cold build compiles per-module objects: got {} .mo files",
        snap1.len()
    );
    assert_eq!(run_bin(b1.binary.as_ref().unwrap()), "2\n42\n");

    // Body-only edit in m1 (same ABI): only m1's .mo may be fresh.
    std::fs::write(p.dir.join("m1.sn"), "fn plusOne(int x) -> int { return x + 2 }\n").unwrap();
    let before = SystemTime::now();
    let b2 = p.build("b2.bin");
    assert!(!b2.cached, "an edit must force a real rebuild");
    let fresh = fresh_mos_since(&p.cache, before);
    assert_eq!(
        fresh.len(),
        1,
        "a body-only edit recompiles EXACTLY one .mo (got {fresh:?} over {} total)",
        snap1.len()
    );
    // ...and the binary still runs the new body.
    assert_eq!(run_bin(b2.binary.as_ref().unwrap()), "3\n42\n");
    // The untouched sibling .mo files keep their build-1 mtimes.
    let snap2 = mo_snapshot(&p.cache);
    for (name, t) in &snap1 {
        if let Some(t2) = snap2.get(name) {
            assert_eq!(t, t2, "cached unit {name} must not be recompiled");
        }
    }

    // ABI edit in m1 (a defaulted param — root's source stays valid and
    // UNCHANGED, so root's recompile can only come from the ABI chain):
    // m1 AND its dependent root recompile (glue's hash folds m1's ABI, so
    // glue recompiles too — >= 2 fresh .mo).
    std::fs::write(
        p.dir.join("m1.sn"),
        "fn plusOne(int x, int y = 10) -> int { return x + y }\n",
    )
    .unwrap();
    let before3 = SystemTime::now();
    let b3 = p.build("b3.bin");
    assert!(!b3.cached);
    let fresh3 = fresh_mos_since(&p.cache, before3);
    assert!(
        fresh3.len() >= 2,
        "an ABI edit recompiles the module AND its dependents (got {fresh3:?})"
    );
    assert_eq!(run_bin(b3.binary.as_ref().unwrap()), "11\n42\n");

    p.cleanup();
}

#[test]
fn mo_merged_ll_is_deterministic_across_cold_builds() {
    let _env = ENV_LOCK.lock().unwrap();
    let mut texts = Vec::new();
    for tag in ["det-a", "det-b"] {
        let p = Prog::new(tag);
        p.write_sources("fn plusOne(int x) -> int { return x + 1 }\n");
        // Cold native build (its own cache dir): the merged whole-program
        // `.ll` is stored under the content fp.
        let b1 = p.build("b1.bin");
        assert!(!b1.cached, "cold build in {tag}");
        assert_eq!(run_bin(b1.binary.as_ref().unwrap()), "2\n42\n");
        // The same request under --emit-llvm: the .deps/content cache
        // serves the merged text (F30 — the documented consequence: it
        // shares the native build's content fp).
        let ll = p.build_ll("out.ll");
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
