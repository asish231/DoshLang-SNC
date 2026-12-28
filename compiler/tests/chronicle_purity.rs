//! Integration tests for Track #8: Chronicle / History & Purity Discipline
//! (`E1501`, `E1502`, `E1503`, `E1504`, `E1505`, `E1506`).

use std::path::PathBuf;
use std::process::Command;

use snc::check::check_programs;
use snc::diag::Diagnostics;
use snc::parser::Parser;

fn check_src(src: &str) -> (Vec<String>, Vec<String>) {
    let mut diag = Diagnostics::default();
    let prog = match Parser::parse_file(0, src) {
        Ok(p) => p,
        Err(e) => return (vec![e], Vec::new()),
    };
    let _db = check_programs(&[prog], &mut diag);
    let errs = diag.errors.iter().map(|e| e.message.clone()).collect();
    let warns = diag.warnings.iter().map(|w| w.message.clone()).collect();
    (errs, warns)
}

#[test]
fn chronicle_e1501_ghost_escape_and_safe_ghost_helper() {
    let src = r#"
@ghost
fn spec_check(int g) -> int {
    return g + 1
}

@ghost(g)
fn bad_return_ghost(int x, int g) -> int {
    int y = g + x
    return y
}

@ghost(g)
fn bad_branch_on_ghost(int x, int g) -> int {
    if (g > 0) {
        return x + 1
    }
    return x
}

@ghost(g)
fn bad_pass_ghost_to_runtime(int x, int g) -> int {
    print(g)
    return x
}

@ghost(g)
fn good_ghost_only(int x, int g) -> int {
    spec_check(g)
    return x * 2
}
"#;
    let (errs, _) = check_src(src);
    let e1501: Vec<&String> = errs.iter().filter(|e| e.contains("E1501")).collect();
    assert_eq!(
        e1501.len(),
        3,
        "expected exactly 3 E1501 ghost escape errors, got: {errs:?}"
    );
    assert!(e1501.iter().any(|e| e.contains("bad_return_ghost")));
    assert!(e1501.iter().any(|e| e.contains("bad_branch_on_ghost")));
    assert!(e1501.iter().any(|e| e.contains("bad_pass_ghost_to_runtime")));
    assert!(
        !errs.iter().any(|e| e.contains("good_ghost_only")),
        "good_ghost_only should have 0 errors, got: {errs:?}"
    );
}

#[test]
fn chronicle_e1502_tick_discipline_frozen_budget_and_loop() {
    let src = r#"
@tick_advance
fn step_tick(int x) -> int {
    return x + 1
}

@tick_frozen
fn bad_frozen(int x) -> int {
    return step_tick(x)
}

@tick_budget(max_ticks = 2)
fn bad_over_budget(int x) -> int {
    int a = step_tick(x)
    int b = step_tick(a)
    return step_tick(b)
}

@tick_budget(max_ticks = 5)
fn bad_loop_ticks(int n) -> int {
    int i = 0
    while (i < n) {
        i = step_tick(i)
    }
    return i
}

@tick_budget(max_ticks = 2)
fn good_within_budget(int x) -> int {
    int a = step_tick(x)
    return step_tick(a)
}
"#;
    let (errs, _) = check_src(src);
    let e1502: Vec<&String> = errs.iter().filter(|e| e.contains("E1502")).collect();
    assert_eq!(
        e1502.len(),
        3,
        "expected exactly 3 E1502 tick discipline errors, got: {errs:?}"
    );
    assert!(e1502.iter().any(|e| e.contains("bad_frozen")));
    assert!(e1502.iter().any(|e| e.contains("bad_over_budget")));
    assert!(e1502.iter().any(|e| e.contains("bad_loop_ticks")));
    assert!(
        !errs.iter().any(|e| e.contains("good_within_budget")),
        "good_within_budget must pass cleanly, got: {errs:?}"
    );
}

#[test]
fn chronicle_e1503_observe_cost_interprocedural_and_loop() {
    let src = r#"
@observe(cost = 6)
fn heavy_obs(int x) -> int {
    return x
}

fn wrapped_obs(int x) -> int {
    return heavy_obs(x)
}

@observe_budget(max_cost = 10)
fn bad_over_observe(int x) -> int {
    return wrapped_obs(x) + wrapped_obs(x)
}

@observe_budget(max_cost = 100)
fn bad_loop_observe(int n) -> int {
    int i = 0
    int s = 0
    while (i < n) {
        s = s + heavy_obs(i)
        i = i + 1
    }
    return s
}

@observe_budget(max_cost = 12)
fn good_observe(int x) -> int {
    return wrapped_obs(x) + wrapped_obs(x)
}
"#;
    let (errs, _) = check_src(src);
    let e1503: Vec<&String> = errs.iter().filter(|e| e.contains("E1503")).collect();
    assert_eq!(
        e1503.len(),
        2,
        "expected exactly 2 E1503 observe-cost errors, got: {errs:?}"
    );
    assert!(e1503.iter().any(|e| e.contains("bad_over_observe")));
    assert!(e1503.iter().any(|e| e.contains("bad_loop_observe")));
    assert!(
        !errs.iter().any(|e| e.contains("good_observe")),
        "good_observe must pass cleanly, got: {errs:?}"
    );
}

#[test]
fn chronicle_e1504_opaque_extern_refusal_with_fixit() {
    let src = r#"
extern "c" {
    fn abs(i32 x) -> i32
    @pure
    fn labs(int x) -> int
}

@sealed
fn bad_opaque_call(i32 x) -> i32 {
    return abs(x)
}

@sealed
@pure
fn good_pure_extern(int x) -> int {
    return labs(x)
}
"#;
    let (errs, _) = check_src(src);
    let e1504: Vec<&String> = errs.iter().filter(|e| e.contains("E1504")).collect();
    assert_eq!(e1504.len(), 1, "expected 1 E1504 opaque refusal, got: {errs:?}");
    assert!(
        e1504[0].contains("bad_opaque_call") && e1504[0].contains("fixit:"),
        "expected E1504 with actionable fixit, got: {}",
        e1504[0]
    );
    assert!(
        !errs.iter().any(|e| e.contains("good_pure_extern")),
        "good_pure_extern must pass cleanly, got: {errs:?}"
    );
}

#[test]
fn chronicle_e1505_undeclared_unpure_and_e1506_grade_downgrade() {
    let src = r#"
@sealed
fn bad_sealed_io(int x) -> int {
    print(x)
    return x
}

@sealed
@unpure
fn good_declared_unpure(int x) -> int {
    print(x)
    return x
}

@grade("delta_l")
fn leaf_delta_l(int x) -> int {
    return x + 1
}

fn mid_forward(int x) -> int {
    return leaf_delta_l(x)
}

@grade("pure")
fn bad_transitive_downgrade(int x) -> int {
    return mid_forward(x)
}

@grade("delta_g")
fn bad_g_calls_l(int x) -> int {
    return leaf_delta_l(x)
}

@grade("delta_g")
fn leaf_delta_g(int x) -> int {
    return x + 2
}

@grade("delta_l")
fn good_l_calls_g(int x) -> int {
    return leaf_delta_g(x)
}
"#;
    let (errs, _) = check_src(src);
    let e1505: Vec<&String> = errs.iter().filter(|e| e.contains("E1505")).collect();
    assert_eq!(e1505.len(), 1, "expected 1 E1505 error, got: {errs:?}");
    assert!(e1505[0].contains("bad_sealed_io"));

    let e1506: Vec<&String> = errs.iter().filter(|e| e.contains("E1506")).collect();
    assert_eq!(
        e1506.len(),
        2,
        "expected 2 E1506 grade-downgrade errors (bad_transitive_downgrade, bad_g_calls_l), got: {errs:?}"
    );
    assert!(e1506.iter().any(|e| e.contains("bad_transitive_downgrade")));
    assert!(e1506.iter().any(|e| e.contains("bad_g_calls_l")));
    assert!(!errs.iter().any(|e| e.contains("good_declared_unpure")));
    assert!(!errs.iter().any(|e| e.contains("good_l_calls_g")));
}

#[test]
fn chronicle_end_to_end_sealed_build_compile_and_run() {
    let snc_bin = PathBuf::from(env!("CARGO_BIN_EXE_snc"));
    let tmp = std::env::temp_dir().join(format!("sn_chronicle_e2e_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);

    let ok_path = tmp.join("sealed_ok.sn");
    let bad_path = tmp.join("sealed_bad.sn");
    let bin_path = tmp.join("sealed_ok_bin");

    let ok_src = r#"
@pure
fn double_val(int x) -> int {
    return x * 2
}

@unpure
fn main() {
    print(double_val(42))
}
"#;
    std::fs::write(&ok_path, ok_src).expect("write ok_src");

    // 1. Compile & run clean sealed build -> prints 84
    let compile = Command::new(&snc_bin)
        .env("SN_SEALED_BUILD", "1")
        .arg(&ok_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile");
    assert!(
        compile.status.success(),
        "expected SN_SEALED_BUILD=1 compile to succeed.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run binary");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "84");

    // 2. Same code WITHOUT `@unpure` on main() under SN_SEALED_BUILD=1 -> must fail E1505!
    let bad_src = ok_src.replace("@unpure\n", "");
    std::fs::write(&bad_path, &bad_src).expect("write bad_src");
    let compile_bad = Command::new(&snc_bin)
        .env("SN_SEALED_BUILD", "1")
        .arg(&bad_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile bad");
    assert!(!compile_bad.status.success());
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&compile_bad.stdout),
        String::from_utf8_lossy(&compile_bad.stderr)
    );
    assert!(
        combined.contains("E1505"),
        "expected E1505 under SN_SEALED_BUILD=1 for undeclared unpure main, got: {combined}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
