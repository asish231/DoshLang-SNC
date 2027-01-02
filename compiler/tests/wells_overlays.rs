//! Integration tests for Track #9: Wells & Traps (`E9001`–`E9002`) +
//! Attempt / Patch Overlay Verifier (`E1301`–`E1303`).

use std::path::PathBuf;
use std::process::Command;

use snc::check::check_programs;
use snc::diag::Diagnostics;
use snc::parser::Parser;
use snc::wells_overlays::{verify_programs, WellsLock};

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

fn verify_with_lock(src: &str, lock: Option<&WellsLock>) -> Vec<String> {
    let prog = Parser::parse_file(0, src).expect("parse src");
    let mut diag = Diagnostics::default();
    verify_programs(&[prog], lock, &mut diag);
    diag.errors.iter().map(|e| e.message.clone()).collect()
}

#[test]
fn e1301_patch_match_failure_did_you_mean_and_arity() {
    let src = r#"
fn compute_tax(int amount) -> int {
    return amount / 10
}

@patch(target = "compuet_tax")
fn bad_typo_patch(int amount) -> int {
    return amount / 5
}

@patch(target = "compute_tax")
fn bad_arity_patch(int amount, int rate) -> int {
    return amount * rate
}

@patch("compute_tax")
fn good_patch(int amount) -> int {
    return amount / 8
}
"#;
    let (errs, _) = check_src(src);
    let e1301: Vec<&String> = errs.iter().filter(|e| e.contains("E1301")).collect();
    assert_eq!(e1301.len(), 2, "expected 2 E1301 errors, got: {errs:?}");
    assert!(
        e1301
            .iter()
            .any(|e| e.contains("bad_typo_patch") && e.contains("did you mean: 'compute_tax' (edit distance 2)")),
        "expected Levenshtein did-you-mean suggestion for 'compute_tax', got: {e1301:?}"
    );
    assert!(
        e1301
            .iter()
            .any(|e| e.contains("bad_arity_patch") && e.contains("arity mismatch")),
        "expected arity mismatch E1301, got: {e1301:?}"
    );
    assert!(!errs.iter().any(|e| e.contains("good_patch")));
}

#[test]
fn e1302_overlay_conflicts_duplicate_and_cycle() {
    let src = r#"
fn base_fn(int x) -> int {
    return x
}

@overlay(name = "ov_fast", base = "base_fn", priority = 10)
fn good_ov1(int x) -> int {
    return x + 1
}

@overlay(name = "ov_log", base = "base_fn", priority = 20)
fn good_ov2(int x) -> int {
    return x + 2
}

@overlay(name = "ov_conflict", base = "base_fn", priority = 10)
fn bad_prio_conflict(int x) -> int {
    return x + 3
}

@overlay(name = "ov_a", base = "cyc_b", priority = 1)
fn cyc_a(int x) -> int {
    return x
}

@overlay(name = "ov_b", base = "cyc_a", priority = 1)
fn cyc_b(int x) -> int {
    return x
}
"#;
    let (errs, _) = check_src(src);
    let e1302: Vec<&String> = errs.iter().filter(|e| e.contains("E1302")).collect();
    assert_eq!(
        e1302.len(),
        2,
        "expected 2 E1302 errors (priority conflict + cycle), got: {errs:?}"
    );
    assert!(e1302.iter().any(|e| e.contains("priority conflict")));
    assert!(e1302.iter().any(|e| e.contains("circular overlay dependency")));
}

#[test]
fn e1303_fork_kill_3_demotion() {
    let src = r#"
@attempt(fork = "f_ok", failures = 2)
fn ok_attempt(int x) -> int {
    return x
}

@attempt(fork = "f_dead", failures = 3)
fn bad_failures_3(int x) -> int {
    return x
}

@attempt(fork = "f_cum", failures = 0)
fn cum_1(int x) -> int {
    return x
}

@attempt(fork = "f_cum", failures = 0)
fn cum_2(int x) -> int {
    return x
}

@attempt(fork = "f_cum", failures = 0)
fn cum_3_rejected(int x) -> int {
    return x
}
"#;
    let (errs, _) = check_src(src);
    let e1303: Vec<&String> = errs.iter().filter(|e| e.contains("E1303")).collect();
    assert_eq!(
        e1303.len(),
        2,
        "expected 2 E1303 kill-3 demotions (bad_failures_3 + cum_3_rejected), got: {errs:?}"
    );
    assert!(e1303.iter().any(|e| e.contains("bad_failures_3")));
    assert!(e1303.iter().any(|e| e.contains("cum_3_rejected")));
    assert!(!errs.iter().any(|e| e.contains("ok_attempt")));
}

#[test]
fn e9002_wells_lock_stale_missing_and_removed() {
    let v1 = r#"
@well("auth")
fn check_auth(int x) -> int {
    return x + 1
}
"#;
    let p1 = Parser::parse_file(0, v1).expect("parse v1");
    let lock = WellsLock::mint(&[p1]);
    assert_eq!(lock.entries.len(), 1);
    assert!(verify_with_lock(v1, Some(&lock)).is_empty());

    // 1. Drifted signature -> E9002
    let drifted = r#"
@well("auth")
fn check_auth(float x) -> int {
    return 1
}
"#;
    let errs_drift = verify_with_lock(drifted, Some(&lock));
    assert!(
        errs_drift.iter().any(|e| e.contains("E9002") && e.contains("auth")),
        "expected E9002 on drifted well, got: {errs_drift:?}"
    );

    // 2. Added well missing from lockfile -> E9002
    let added = r#"
@well("auth")
fn check_auth(int x) -> int {
    return x + 1
}
@well("billing")
fn check_bill(int x) -> int {
    return x
}
"#;
    let errs_add = verify_with_lock(added, Some(&lock));
    assert!(
        errs_add.iter().any(|e| e.contains("E9002") && e.contains("billing")),
        "expected E9002 on unmanifested well 'billing', got: {errs_add:?}"
    );

    // 3. Removed well -> E9002
    let removed = "fn other(int x) -> int { return x }\n";
    let errs_rem = verify_with_lock(removed, Some(&lock));
    assert!(
        errs_rem.iter().any(|e| e.contains("E9002") && e.contains("no longer exists")),
        "expected E9002 on removed well, got: {errs_rem:?}"
    );
}

#[test]
fn e9001_well_trap_runtime_exit_73_and_env_wells_lock_e2e() {
    let snc_bin = PathBuf::from(env!("CARGO_BIN_EXE_snc"));
    let tmp = std::env::temp_dir().join(format!("sn_wells_e2e_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);

    let ok_sn = tmp.join("well_ok.sn");
    let trap_sn = tmp.join("well_trap.sn");
    let lock_path = tmp.join("wells.lock");
    let bad_lock_path = tmp.join("wells_tampered.lock");
    let ok_bin = tmp.join("well_ok_bin");
    let trap_bin = tmp.join("well_trap_bin");

    let common_well = r#"
@well("vault")
fn vault_op(int x) -> int {
    if (x < 0) {
        well_trap("vault", "negative balance invariant breach")
    }
    return x * 3
}
"#;
    let ok_src = format!("{common_well}\nfn main() {{\n    print(vault_op(10))\n}}\n");
    let trap_src = format!("{common_well}\nfn main() {{\n    print(vault_op(-1))\n}}\n");
    std::fs::write(&ok_sn, &ok_src).expect("write ok_sn");
    std::fs::write(&trap_sn, &trap_src).expect("write trap_sn");

    let prog = Parser::parse_file(0, &ok_src).expect("parse ok_src");
    let lock = WellsLock::mint(&[prog]);
    let rendered = lock.render();
    std::fs::write(&lock_path, &rendered).expect("write lock");

    // 1. Clean path with valid SN_WELLS_LOCK -> exit 0, stdout "30"
    let c_ok = Command::new(&snc_bin)
        .env("SN_WELLS_LOCK", &lock_path)
        .arg(&ok_sn)
        .arg("-o")
        .arg(&ok_bin)
        .output()
        .expect("compile ok");
    assert!(
        c_ok.status.success(),
        "compile ok failed: {}",
        String::from_utf8_lossy(&c_ok.stderr)
    );
    let r_ok = Command::new(&ok_bin).output().expect("run ok");
    assert!(r_ok.status.success());
    assert_eq!(String::from_utf8_lossy(&r_ok.stdout).trim(), "30");

    // 2. Trap path -> exit code 73 + [E9001] on stderr!
    let c_trap = Command::new(&snc_bin)
        .env("SN_WELLS_LOCK", &lock_path)
        .arg(&trap_sn)
        .arg("-o")
        .arg(&trap_bin)
        .output()
        .expect("compile trap");
    assert!(
        c_trap.status.success(),
        "compile trap failed: {}",
        String::from_utf8_lossy(&c_trap.stderr)
    );
    let r_trap = Command::new(&trap_bin).output().expect("run trap");
    assert_eq!(
        r_trap.status.code(),
        Some(73),
        "expected exact exit code 73 on E9001 well trap, got: {:?}",
        r_trap.status.code()
    );
    let trap_err = String::from_utf8_lossy(&r_trap.stderr);
    assert!(
        trap_err.contains("well trap 'vault'")
            && trap_err.contains("negative balance invariant breach")
            && trap_err.contains("[E9001]"),
        "unexpected E9001 stderr: {trap_err}"
    );

    // 3. Tamper with wells.lock on unchanged rebuild -> bypasses .deps cache & fails E9002!
    let tampered = rendered.replace("ret=i64", "ret=f64");
    std::fs::write(&bad_lock_path, &tampered).expect("write tampered");
    let c_bad = Command::new(&snc_bin)
        .env("SN_WELLS_LOCK", &bad_lock_path)
        .arg(&ok_sn)
        .arg("-o")
        .arg(&ok_bin)
        .output()
        .expect("compile bad lock");
    assert!(!c_bad.status.success());
    let bad_out = format!(
        "{}\n{}",
        String::from_utf8_lossy(&c_bad.stdout),
        String::from_utf8_lossy(&c_bad.stderr)
    );
    assert!(
        bad_out.contains("E9002"),
        "expected E9002 on tampered wells.lock, got: {bad_out}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
