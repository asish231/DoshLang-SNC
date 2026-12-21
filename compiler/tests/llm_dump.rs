//! `snc llm-dump` — the P1 agent primer: the stable E-code registry plus
//! per-file annotated diagnostics. Drives the built binary the same way
//! `tests/fixes.rs` does, and pins:
//!   * the catalog lists every live code with meaning + remedy, and the
//!     ruling's allocated bands as explicitly not-yet-emitted
//!   * a failing file's diagnostics carry the registry annotation (E0701)
//!   * a clean file passes; a warning-only file passes (warnings never gate)
//!   * --json emits parseable JSON with the same catalog
use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("snc-llmdump-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_llm_dump(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(snc_bin())
        .args(args)
        .output()
        .expect("run snc llm-dump");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
    )
}

fn write_sn(dir: &PathBuf, name: &str, src: &str) -> PathBuf {
    let p = dir.join(format!("{name}.sn"));
    std::fs::write(&p, src).unwrap();
    p
}

#[test]
fn catalog_lists_every_live_code() {
    let (ok, stdout, stderr) = run_llm_dump(&["llm-dump"]);
    assert!(ok, "catalog-only dump must succeed: {stderr}");
    for marker in [
        "registry version: 1",
        "E0701",           // verified fn hard error
        "E-0702",          // degraded runtime assertion
        "E0803",           // pool handle discipline
        "E-TAPE-WAVE",     // named code
        "E-NO-GC-IN-FREESTANDING",
        "W-CONTRACT",      // contract degrade warning
        "W-SFC-T5B",       // SFC advisory
        "stable since 0.3.1",
        "E1205",           // allocated: proof-gate failure (must be listed as NOT emitted)
        "Allocated",
    ] {
        assert!(stdout.contains(marker), "catalog must mention {marker}:\n{stdout}");
    }
}

#[test]
fn annotates_e0701_with_the_registry_entry() {
    let dir = workdir("e0701");
    let src = r#"verified fn area(int w, int h) -> int requires(w * h > 0) {
    return w * h
}

fn main() {
    print(area(3, 4))
}
"#;
    let file = write_sn(&dir, "area", src);
    let (ok, stdout, stderr) = run_llm_dump(&["llm-dump", file.to_str().unwrap()]);
    assert!(!ok, "a file with E0701 must exit non-zero: {stderr}");
    assert!(stdout.contains("check: FAILED"), "must report FAILED:\n{stdout}");
    assert!(stdout.contains("E0701"), "must surface the code:\n{stdout}");
    assert!(stdout.contains("meaning:"), "must annotate the meaning:\n{stdout}");
    assert!(stdout.contains("remedy:"), "must annotate the remedy:\n{stdout}");
    assert!(
        stdout.contains("all-or-nothing"),
        "must carry the E0701 registry meaning (the verified tier is all-or-nothing):\n{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clean_file_passes_with_no_diagnostics() {
    let dir = workdir("clean");
    let src = r#"fn get(list<int> xs, int i) -> int requires(0 <= i and i < xs.length()) {
    return xs[i]
}

fn main() {
    list<int> xs = [10, 20, 30]
    print(get(xs, 1))
}
"#;
    let file = write_sn(&dir, "get", src);
    let (ok, stdout, stderr) = run_llm_dump(&["llm-dump", file.to_str().unwrap()]);
    assert!(ok, "a clean file must exit 0: {stderr}\n{stdout}");
    assert!(stdout.contains("check: PASSED"), "must report PASSED:\n{stdout}");
    assert!(stdout.contains("None — the file checks clean."), "no diagnostics:\n{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn warning_only_file_passes_and_annotates_w_contract() {
    let dir = workdir("warn");
    // Coefficient-2 binding: the ensures atom degrades to a runtime
    // assertion (W-CONTRACT) — a warning, never a gate.
    let src = r#"fn double(int x) -> int ensures(result <= 100) {
    return x * 2
}

fn main() {
    print(double(60))
}
"#;
    let file = write_sn(&dir, "double", src);
    let (ok, stdout, stderr) = run_llm_dump(&["llm-dump", file.to_str().unwrap()]);
    assert!(ok, "warnings never gate the build: {stderr}\n{stdout}");
    assert!(stdout.contains("W-CONTRACT"), "must surface the warning code:\n{stdout}");
    assert!(stdout.contains("remedy:"), "must annotate the remedy:\n{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_output_is_machine_readable() {
    let dir = workdir("json");
    let src = r#"verified fn quot(int x, int y) -> int requires(x / y >= 0) {
    return x / y
}

fn main() {
    print(quot(8, 2))
}
"#;
    let file = write_sn(&dir, "quot", src);
    let (ok, stdout, stderr) = run_llm_dump(&["llm-dump", "--json", file.to_str().unwrap()]);
    assert!(!ok, "errors must still fail the exit code in JSON mode: {stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("--json must emit parseable JSON ({e}):\n{stdout}"));
    assert_eq!(v["registry_version"], "1");
    assert_eq!(v["check"]["passed"], false);
    assert_eq!(v["check"]["errors"], 1);
    assert_eq!(v["diagnostics"][0]["code"]["code"], "E0701");
    assert_eq!(v["diagnostics"][0]["code"]["kind"], "error");
    assert!(!v["diagnostics"][0]["code"]["remedy"].as_str().unwrap().is_empty());

    // Catalog-only JSON: same table, machine-shaped.
    let (ok2, stdout2, stderr2) = run_llm_dump(&["llm-dump", "--json"]);
    assert!(ok2, "catalog-only JSON must succeed: {stderr2}");
    let c: serde_json::Value = serde_json::from_str(&stdout2).unwrap();
    assert!(c["catalog"]["emitted"].as_array().unwrap().len() >= 20);
    assert!(c["catalog"]["allocated"].as_array().unwrap().len() >= 25);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn freestanding_flag_matches_the_compiler_mode() {
    let dir = workdir("freestanding");
    // `new T()` is forbidden under --freestanding (Stmt::New is the trigger,
    // per check.rs and examples/tier4_freestanding_new_fail.sn): the same
    // file must pass the default check and fail the freestanding one.
    let src = r#"blueprint Box {
    int val = 0
}

fn main() {
    new Box b()
    b.val = 42
    print(b.val)
}
"#;
    let file = write_sn(&dir, "plain", src);
    let (ok, stdout, _) = run_llm_dump(&["llm-dump", file.to_str().unwrap()]);
    assert!(ok, "default mode accepts it:\n{stdout}");
    let (ok2, stdout2, _) = run_llm_dump(&["llm-dump", "--freestanding", file.to_str().unwrap()]);
    assert!(!ok2, "freestanding mode must reject GC heap use:\n{stdout2}");
    assert!(stdout2.contains("E-NO-GC-IN-FREESTANDING"), "must name the code:\n{stdout2}");
    let _ = std::fs::remove_dir_all(&dir);
}
