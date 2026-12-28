//! End-to-end test for the incremental build cache: compiling the same
//! program twice must reuse the cached binary on the second build.

use snc::driver::{compile, CompileOptions};
use std::process::Command;
use std::sync::Mutex;

// The library reads SNC_CACHE_DIR from the process environment, so tests
// that set it must not race each other.
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn incremental_cache_reuses_identical_builds() {
    let _env = ENV_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("snc-cache-e2e-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("SNC_CACHE_DIR", dir.join("cache"));
    let src = dir.join("hello_cache.sn");
    std::fs::write(&src, "fn main() {\n    print(\"cached hello\")\n}\n").unwrap();
    let opts = |out: &str| CompileOptions {
        input: src.clone(),
        output: Some(dir.join(out)),
        emit_llvm: false,
        target: None,
        clang: "clang".into(),
        opt: "2".into(),
        poison: false,
        libs: Vec::new(),
        coverage: false,
        freestanding: false,
        no_runtime: false,
        wasm_initial_memory: None,
        debug_info: false,
        certify: false,
                ratchet: false,
    };

    let first = compile(&opts("a.bin")).expect("cold build");
    assert!(!first.cached, "cold cache must do a real build");
    let second = compile(&opts("b.bin")).expect("warm build");
    assert!(second.cached, "identical rebuild must hit the cache");
    assert_eq!(first.llvm_ir, second.llvm_ir);

    for res in [&first, &second] {
        let out = Command::new(res.binary.as_ref().unwrap())
            .output()
            .expect("run cached binary");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "cached hello\n");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// S3a: the `.deps` pre-check manifest. An unchanged rebuild must be served
/// without the front half; a content edit must force a real rebuild; and a
/// same-content touch (mtime moves, bytes identical) must miss the
/// manifest — then re-arm it — never silently serve stale stats.
#[test]
fn deps_manifest_serves_warm_rebuilds_and_misses_on_edit() {
    let _env = ENV_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("snc-deps-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let cache_dir = dir.join("cache");
    std::env::set_var("SNC_CACHE_DIR", &cache_dir);
    let src = dir.join("deps.sn");
    std::fs::write(&src, "fn main() {\n    print(\"one\")\n}\n").unwrap();
    let opts = |out: &str| CompileOptions {
        input: src.clone(),
        output: Some(dir.join(out)),
        emit_llvm: false,
        target: None,
        clang: "clang".into(),
        opt: "2".into(),
        poison: false,
        libs: Vec::new(),
        coverage: false,
        freestanding: false,
        no_runtime: false,
        wasm_initial_memory: None,
        debug_info: false,
        certify: false,
                ratchet: false,
    };
    let deps_files = || -> Vec<std::path::PathBuf> {
        std::fs::read_dir(&cache_dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("deps"))
                    .collect()
            })
            .unwrap_or_default()
    };
    let src_stat = |deps: &std::path::Path| -> (u64, u32) {
        let txt = std::fs::read_to_string(deps).unwrap();
        let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
        let files = v["files"].as_array().unwrap();
        let me = files
            .iter()
            .find(|f| f["p"].as_str().unwrap().ends_with("deps.sn"))
            .expect("manifest lists the source");
        (me["s"].as_u64().unwrap(), me["n"].as_u64().unwrap() as u32)
    };

    // Cold: real build, manifest written after the binary is cached.
    let b1 = compile(&opts("a.bin")).expect("cold build");
    assert!(!b1.cached);
    assert_eq!(deps_files().len(), 1, "exactly one .deps manifest");
    let stamp1 = src_stat(&deps_files()[0]);

    // Warm: served entirely from the manifest + build cache.
    let b2 = compile(&opts("b.bin")).expect("warm build");
    assert!(b2.cached);
    assert_eq!(b1.llvm_ir, b2.llvm_ir);
    assert_eq!(src_stat(&deps_files()[0]), stamp1, "fast path must not rewrite the manifest");

    // Edit: the stat check must miss; a real rebuild runs and refreshes
    // the manifest (new fp, new stats).
    std::fs::write(&src, "fn main() {\n    print(\"two\")\n}\n").unwrap();
    let b3 = compile(&opts("c.bin")).expect("rebuild after edit");
    assert!(!b3.cached, "an edit must force a real rebuild");
    let b4 = compile(&opts("d.bin")).expect("warm build after edit");
    assert!(b4.cached);
    assert_eq!(b3.llvm_ir, b4.llvm_ir);
    let stamp3 = src_stat(&deps_files()[0]);
    assert_ne!(stamp3, stamp1, "edited source must have new stats in the manifest");

    // Same-content touch: bytes identical, mtime moves — the manifest must
    // miss (stats differ), the content cache still hits (same fp), and the
    // refreshed manifest re-arms the fast path with the new stats.
    std::fs::write(&src, "fn main() {\n    print(\"two\")\n}\n").unwrap();
    let b5 = compile(&opts("e.bin")).expect("touch rebuild");
    assert!(b5.cached, "same bytes still hit the content cache");
    let stamp5 = src_stat(&deps_files()[0]);
    assert_ne!(stamp5, stamp3, "a touch must refresh the recorded stats");
    let b6 = compile(&opts("f.bin")).expect("warm build after touch");
    assert!(b6.cached, "refreshed manifest re-arms the fast path");
    assert_eq!(src_stat(&deps_files()[0]), stamp5);

    for res in [&b1, &b3] {
        let out = Command::new(res.binary.as_ref().unwrap())
            .output()
            .expect("run binary");
        assert!(out.status.success());
    }
    let out = Command::new(b6.binary.as_ref().unwrap()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "two\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// S3a: a warm rebuild must replay the SAME rendered warnings (e.g.
/// W-CONTRACT) that the cold build printed — the manifest carries them so
/// the front half can be skipped without losing output.
#[test]
fn deps_manifest_replays_warnings_on_warm_rebuild() {
    let dir = std::env::temp_dir().join(format!("snc-deps-warn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let cache_dir = dir.join("cache");
    let src = dir.join("warn.sn");
    // A contract the DBM engine REFUTED: degraded to a W-CONTRACT warning
    // on a successful build.
    std::fs::write(
        &src,
        "fn bad(int x) -> int\n    ensures(result > x) {\n    return x\n}\n\nfn main() {\n    print(bad(1))\n}\n",
    )
    .unwrap();
    let snc = env!("CARGO_BIN_EXE_snc");
    let run = |out: &str| {
        Command::new(snc)
            .arg(&src)
            .arg("-o")
            .arg(dir.join(out))
            .env("SNC_CACHE_DIR", &cache_dir)
            .output()
            .expect("run snc")
    };
    let cold = run("cold.bin");
    assert!(cold.status.success(), "degraded contract builds with a warning");
    let cold_err = String::from_utf8_lossy(&cold.stderr);
    assert!(cold_err.contains("W-CONTRACT"), "cold build prints the warning: {cold_err}");

    let warm = run("warm.bin");
    assert!(warm.status.success());
    let warm_err = String::from_utf8_lossy(&warm.stderr);
    assert!(
        warm_err.contains("W-CONTRACT"),
        "warm .deps rebuild must replay the warning: {warm_err}"
    );
    // The replayed text is the rendered warning, identical class.
    assert!(warm_err.contains("REFUTED"), "replay keeps the verdict: {warm_err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The audit's false-hit class: flags that change the emitted IR or the
/// CHECK must ride the option key — `--debug-info` alters the IR and
/// `--freestanding` alters the check (even under `--no-runtime`, where the
/// runtime bytes are identical for both). Toggling them used to serve the
/// other variant straight from the content cache.
#[test]
fn flag_toggles_invalidate_the_cache_key() {
    let _env = ENV_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("snc-toggle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let cache_dir = dir.join("cache");
    std::env::set_var("SNC_CACHE_DIR", &cache_dir);
    let src = dir.join("toggle.sn");
    std::fs::write(&src, "fn main() {\n    print(\"ok\")\n}\n").unwrap();
    let opts = |debug_info: bool, freestanding: bool| CompileOptions {
        input: src.clone(),
        output: Some(dir.join("out.ll")),
        emit_llvm: true,
        target: None,
        clang: "clang".into(),
        opt: "2".into(),
        poison: false,
        libs: Vec::new(),
        coverage: false,
        freestanding,
        no_runtime: true,
        wasm_initial_memory: None,
        debug_info,
        certify: false,
                ratchet: false,
    };

    // -O2 default: real build, IR carries no !dbg.
    let a = compile(&opts(false, false)).expect("plain build");
    assert!(!a.cached, "cold build must be real");
    assert!(!a.llvm_ir.contains("!dbg"), "default -O2 IR has no debug info");

    // -O2 --debug-info: MUST rebuild (was a false cache hit) and carry !dbg.
    let b = compile(&opts(true, false)).expect("debug-info build");
    assert!(!b.cached, "--debug-info must not reuse the no-dbg artifact");
    assert!(b.llvm_ir.contains("!dbg"), "--debug-info IR carries DWARF");

    // Back to default: warm hit under its own key, and the RIGHT variant.
    let c = compile(&opts(false, false)).expect("plain again");
    assert!(c.cached, "same-key rebuild still hits");
    assert!(!c.llvm_ir.contains("!dbg"), "the hit must serve the no-dbg variant");

    // --freestanding under --no-runtime: identical runtime bytes, a
    // different CHECK — must rebuild rather than hit the plain entry.
    let d = compile(&opts(false, true)).expect("freestanding build");
    assert!(!d.cached, "--freestanding must not reuse the hosted-check artifact");
    let e = compile(&opts(false, true)).expect("freestanding again");
    assert!(e.cached, "freestanding has its own warm key now");
    std::env::remove_var("SNC_CACHE_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}
