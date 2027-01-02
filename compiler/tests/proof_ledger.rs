//! Integration tests for Track #6: Proof Ledger, Counterexample Synthesis &
//! Hole-Budget Gate (`E1202`, `E1203`, `E1204`, `E1205`).

use std::path::PathBuf;
use std::process::Command;

use snc::check::check_programs;
use snc::diag::Diagnostics;
use snc::parser::Parser;
use snc::proof_ledger::{verify_programs, ProofLedger};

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
fn proof_ledger_e1202_counterexample_straight_line_and_branching() {
    let src = r#"
@proof_gate(counterexample = true)
fn off_by_one(int x) -> int
    requires(x >= 0)
    ensures(result >= 1)
{
    return x
}

@proof_gate(counterexample = true)
fn bad_else_branch(int x) -> int
    requires(x >= 0)
    ensures(result >= 0)
{
    if (x > 5) {
        return x
    } else {
        int y = x - 1
        return y
    }
}

@proof_gate(strict)
fn clean_discharged(int x) -> int
    requires(x >= 1)
    ensures(result >= 2)
{
    int y = x + 1
    return y
}
"#;
    let (errs, _) = check_src(src);
    let e1202: Vec<&String> = errs.iter().filter(|e| e.contains("E1202")).collect();
    assert_eq!(
        e1202.len(),
        2,
        "expected exactly 2 E1202 counterexamples (off_by_one and bad_else_branch), got: {errs:?}"
    );
    assert!(
        e1202.iter().any(|e| e.contains("off_by_one") && e.contains("x = 0") && e.contains("result = 0")),
        "expected concrete witness x = 0, result = 0 for off_by_one, got: {e1202:?}"
    );
    assert!(
        e1202.iter().any(|e| e.contains("bad_else_branch") && e.contains("x = 0") && e.contains("result = -1")),
        "expected concrete witness x = 0, result = -1 for bad_else_branch, got: {e1202:?}"
    );
    assert!(
        !errs.iter().any(|e| e.contains("clean_discharged")),
        "clean_discharged should have 0 errors, got: {errs:?}"
    );
}

#[test]
fn proof_ledger_e1204_and_e1205_hole_budgets_and_assume() {
    let src = r#"
@assume("verified by hardware datasheet")
@proof_gate(max_holes = 1)
fn allowed_single_assume(int x) -> int {
    return x + 1
}

@assume("unchecked external invariant")
@proof_gate(max_holes = 0)
fn forbidden_assume(int x) -> int {
    return x + 1
}

@proof_gate(max_holes = 0)
fn unproven_fallback_exceeds_zero_budget(int x) -> int
    ensures(result >= 1)
{
    return x
}
"#;
    let (errs, warns) = check_src(src);

    // Every @assume and degraded fallback emits E1204 warning
    let e1204: Vec<&String> = warns.iter().filter(|w| w.contains("E1204")).collect();
    assert!(
        e1204.len() >= 3,
        "expected at least 3 E1204 counted-hole warnings, got: {warns:?}"
    );

    // allowed_single_assume fits within max_holes = 1 => no E1205
    assert!(
        !errs.iter().any(|e| e.contains("allowed_single_assume")),
        "allowed_single_assume should NOT error, got: {errs:?}"
    );

    // forbidden_assume and unproven_fallback_exceeds_zero_budget both exceed max_holes = 0 => E1205
    let e1205: Vec<&String> = errs.iter().filter(|e| e.contains("E1205")).collect();
    assert_eq!(
        e1205.len(),
        2,
        "expected 2 E1205 hole-budget errors, got: {errs:?}"
    );
    assert!(e1205.iter().any(|e| e.contains("forbidden_assume")));
    assert!(e1205.iter().any(|e| e.contains("unproven_fallback_exceeds_zero_budget")));
}

#[test]
fn proof_ledger_e1205_pinned_backstop_checks() {
    let src = r#"
@proof_gate(pin = "x >= 1", pin = "result >= 2")
fn backstops_intact(int x) -> int
    requires(x >= 1)
    ensures(result >= 2)
{
    return x + 1
}

@proof_gate(pin = "x >= 1", pin = "result >= 2")
fn backstop_dropped(int x) -> int
    ensures(result >= 2)
{
    return x + 1
}
"#;
    let (errs, _) = check_src(src);
    let e1205: Vec<&String> = errs.iter().filter(|e| e.contains("E1205")).collect();
    assert_eq!(
        e1205.len(),
        1,
        "expected 1 E1205 for dropped pinned backstop 'x >= 1', got: {errs:?}"
    );
    assert!(
        e1205[0].contains("backstop_dropped") && e1205[0].contains("x >= 1"),
        "unexpected E1205 message: {}",
        e1205[0]
    );
    assert!(
        !errs.iter().any(|e| e.contains("backstops_intact")),
        "backstops_intact should have 0 errors, got: {errs:?}"
    );
}

#[test]
fn proof_ledger_e1203_demotion_in_memory() {
    let v1_src = r#"
fn safe_inc(int x) -> int
    requires(x >= 1)
    ensures(result >= 2)
{
    return x + 1
}
"#;
    let p1 = Parser::parse_file(0, v1_src).expect("parse v1");
    let mut d1 = Diagnostics::default();
    let db1 = check_programs(&[p1], &mut d1);
    assert!(d1.errors.is_empty(), "v1 errors: {:?}", d1.errors);
    let baseline = ProofLedger::from_certs(&db1.certificates);
    assert!(
        baseline.entries.values().any(|e| e.fn_key.ends_with("safe_inc") && e.verdict == "discharged"),
        "expected discharged entry for safe_inc in baseline: {:?}",
        baseline.entries
    );

    // v2 weakens `requires(x >= 1` -> `requires x >= 0`, demoting `ensures result >= 2` from discharged -> fallback!)
    let v2_src = r#"
fn safe_inc(int x) -> int
    requires(x >= 0)
    ensures(result >= 2)
{
    return x + 1
}
"#;
    let p2 = Parser::parse_file(0, v2_src).expect("parse v2");
    let mut d2 = Diagnostics::default();
    let db2 = check_programs(&[p2.clone()], &mut d2);
    let mut d_demote = Diagnostics::default();
    verify_programs(&[p2], &db2, Some(&baseline), &mut d_demote);
    assert!(
        d_demote.errors.iter().any(|e| e.message.contains("E1203") && e.message.contains("safe_inc")),
        "expected E1203 demotion error when safe_inc degrades from discharged to fallback, got: {:?}",
        d_demote.errors
    );
}

#[test]
fn proof_ledger_end_to_end_env_baseline_compile_and_run() {
    let snc_bin = PathBuf::from(env!("CARGO_BIN_EXE_snc"));
    let tmp = std::env::temp_dir().join(format!("sn_proof_ledger_e2e_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);

    let sn_path = tmp.join("ledger_demo.sn");
    let ledger_path = tmp.join("ledger_demo.sn.ledger");
    let bad_ledger_path = tmp.join("ledger_demo_tampered.sn.ledger");
    let bin_path = tmp.join("ledger_demo_bin");

    let v1_src = r#"
@proof_gate(strict, pin = "x >= 1", pin = "result >= 2")
fn safe_inc(int x) -> int
    requires(x >= 1)
    ensures(result >= 2)
{
    return x + 1
}

fn main() {
    int v = safe_inc(42)
    print(v)
}
"#;
    std::fs::write(&sn_path, v1_src).expect("write v1");

    // Mint baseline proof ledger from v1
    let prog = Parser::parse_file(0, v1_src).expect("parse v1");
    let mut d = Diagnostics::default();
    let db = check_programs(&[prog], &mut d);
    assert!(d.errors.is_empty(), "v1 check errors: {:?}", d.errors);
    let ledger = ProofLedger::from_certs(&db.certificates);
    let rendered = ledger.render();
    std::fs::write(&ledger_path, &rendered).expect("write ledger");

    // 1. Compile & run with valid SN_PROOF_LEDGER_BASELINE -> prints 43
    let compile = Command::new(&snc_bin)
        .env("SN_PROOF_LEDGER_BASELINE", &ledger_path)
        .arg(&sn_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile");
    assert!(
        compile.status.success(),
        "expected snc compile with valid baseline to succeed.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run binary");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "43");

    // 2. Tamper with baseline ledger on unchanged source rebuild -> must bypass .deps cache & fail E1203!
    let tampered = rendered.replace("\tdischarged\t", "\tfallback\t");
    std::fs::write(&bad_ledger_path, &tampered).expect("write tampered ledger");
    let compile_tampered = Command::new(&snc_bin)
        .env("SN_PROOF_LEDGER_BASELINE", &bad_ledger_path)
        .arg(&sn_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile with tampered ledger");
    assert!(
        !compile_tampered.status.success(),
        "expected tampered proof ledger to fail compilation"
    );
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&compile_tampered.stdout),
        String::from_utf8_lossy(&compile_tampered.stderr)
    );
    assert!(
        combined.contains("E1203"),
        "expected E1203 on tampered ledger, got: {combined}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
