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
    assert!(c["catalog"]["emitted"].as_array().unwrap().len() >= 70);
    assert_eq!(c["catalog"]["allocated"].as_array().unwrap().len(), 0);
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

// ---------------------------------------------------------------------------
// Z0.1 / GOALBOARD: the goal board, the REFUTED exit-2 terminal signal, and
// the --gate=contracts honest-degrade gate.
// ---------------------------------------------------------------------------

fn run_llm_dump_code(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(snc_bin())
        .args(args)
        .output()
        .expect("run snc llm-dump");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
    )
}

#[test]
fn refuted_contract_exits_two_and_names_the_goal() {
    let dir = workdir("refuted");
    // Z0.1's conviction demo: the DBM engine proves the negation of
    // `result > x` from bad's own facts — previously the dump printed
    // "check: PASSED" and exited 0 while the runtime assertion was a
    // guaranteed abort.
    let src = r#"fn bad(int x) -> int
    ensures(result > x) {
    return x
}

fn main() {
    print(bad(1))
}
"#;
    let file = write_sn(&dir, "t1_refuted", src);
    let (code, stdout, stderr) = run_llm_dump_code(&["llm-dump", file.to_str().unwrap()]);
    assert_eq!(code, 2, "REFUTED must exit 2, never bless as PASSED: {stderr}\n{stdout}");
    assert!(stdout.contains("check: REFUTED"), "header must say REFUTED:\n{stdout}");
    assert!(stdout.contains("## Contract goals"), "board must render:\n{stdout}");
    assert!(
        stdout.contains("`bad::ensures#1` 'result > x'"),
        "board must name the goal:\n{stdout}"
    );
    assert!(stdout.contains("REFUTED at exit"), "the row must carry the verdict:\n{stdout}");
    assert!(
        stdout.contains("facts the engine had"),
        "the facts line must render (with its caveat):\n{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn goal_board_lists_discharged_atoms_and_stays_deterministic() {
    let dir = workdir("board");
    // A clean verified fn: both atoms DISCHARGED — the silent arm the old
    // walk discarded. The board must show them, and byte-identical output
    // across runs (names derive from code shape, not HashMap order).
    let src = r#"verified fn ok(int y) -> int
    requires(y >= 0)
    ensures(result >= 0) {
    return y + 1
}

fn main() {
    print(ok(1))
}
"#;
    let file = write_sn(&dir, "clean", src);
    let (code, stdout, stderr) = run_llm_dump_code(&["llm-dump", file.to_str().unwrap()]);
    assert_eq!(code, 0, "all-discharged exits 0: {stderr}\n{stdout}");
    assert!(stdout.contains("goals: 2 atoms — 2 discharged, 0 degraded, 0 refuted"), "header summary:\n{stdout}");
    assert!(stdout.contains("`ok::ensures#1` 'result >= 0'"), "ensures row:\n{stdout}");
    assert!(stdout.contains("`ok::requires#1` 'y >= 0'"), "requires row:\n{stdout}");
    assert!(stdout.contains("DISCHARGED at call in 'main'"), "call-site row:\n{stdout}");
    assert!(stdout.contains("· verified fn"), "verified tag:\n{stdout}");
    let (code2, stdout2, _) = run_llm_dump_code(&["llm-dump", file.to_str().unwrap()]);
    assert_eq!(code2, 0);
    assert_eq!(stdout, stdout2, "same file must render byte-identical boards");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gate_contracts_prices_degraded_atoms_by_their_owner() {
    let dir = workdir("gate");
    // Honest-degrade semantics: a DEGRADED atom inside a `verified fn`
    // fails --gate=contracts (exit 1); in a plain fn the degrade is the
    // contract layer's designed behavior (exit 0 even gated).
    let verified_src = r#"verified fn v(int y) -> int
    requires(y >= 0)
    ensures(result >= y) {
    return 0
}

fn main() {
    print(v(1))
}
"#;
    let plain_src = r#"fn double(int x) -> int ensures(result <= 100) {
    return x * 2
}

fn main() {
    print(double(60))
}
"#;
    let vfile = write_sn(&dir, "vgated", verified_src);
    let (code, stdout, stderr) = run_llm_dump_code(&["llm-dump", vfile.to_str().unwrap()]);
    assert_eq!(code, 0, "degraded-in-verified stays exit 0 ungated: {stderr}\n{stdout}");
    assert!(stdout.contains("DEGRADED (open)"), "board shows the open goal:\n{stdout}");
    let (code, stdout, stderr) = run_llm_dump_code(&["llm-dump", "--gate=contracts", vfile.to_str().unwrap()]);
    assert_eq!(code, 1, "gated: degraded-in-verified must exit 1: {stderr}\n{stdout}");
    let (code, _, stderr) = run_llm_dump_code(&["llm-dump", "--gate=bogus", vfile.to_str().unwrap()]);
    assert_eq!(code, 1, "unknown gate value is an error: {stderr}");

    let pfile = write_sn(&dir, "plain", plain_src);
    let (code, _, stderr) = run_llm_dump_code(&["llm-dump", "--gate=contracts", pfile.to_str().unwrap()]);
    assert_eq!(code, 0, "gated: plain-fn degrade is designed behavior: {stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_dump_carries_the_goal_board() {
    let dir = workdir("jsonboard");
    let src = r#"fn bad(int x) -> int
    ensures(result > x) {
    return x
}

fn main() {
    print(bad(1))
}
"#;
    let file = write_sn(&dir, "t1", src);
    let (code, stdout, stderr) = run_llm_dump_code(&["llm-dump", "--json", file.to_str().unwrap()]);
    assert_eq!(code, 2, "REFUTED exits 2 in JSON mode too: {stderr}\n{stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("parseable JSON ({e}):\n{stdout}"));
    assert_eq!(v["check"]["refuted"], true);
    assert_eq!(v["check"]["goals"]["refuted"], 1);
    assert_eq!(v["contract_goals"][0]["name"], "bad::ensures#1");
    assert_eq!(v["contract_goals"][0]["verdict"], "REFUTED");
    let _ = std::fs::remove_dir_all(&dir);
}
