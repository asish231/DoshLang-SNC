//! Integration tests for Track #4: WARRANT Static Origin, Taint, Exfiltration,
//! Grant, and Implicit-Flow Verifier (`E0901`, `E0902`, `E0903`, `E0904`).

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
fn warrant_e0901_direct_interprocedural_and_loop_taint_to_sink() {
    let src = r#"
@sink("sql")
fn run_sql(str q) {
    int _ = q.length()
}

fn pass_through(str s) -> str {
    return s
}

@taint(raw, "user")
fn bad_direct(str raw) {
    str q = "SELECT * FROM t WHERE id={raw}"
    run_sql(q)
}

@taint(raw, "net")
fn bad_interproc(str raw) {
    str forwarded = pass_through(raw)
    run_sql(forwarded)
}

@taint(raw, "file")
fn bad_loop(str raw) {
    str acc = "init"
    int i = 0
    while (i < 3) {
        if (i == 2) {
            acc = raw
        }
        i = i + 1
    }
    run_sql(acc)
}
"#;
    let (errs, _) = check_src(src);
    let e0901_count = errs.iter().filter(|e| e.contains("E0901")).count();
    assert_eq!(
        e0901_count, 3,
        "expected 3 E0901 origin-flow violations (direct, interproc, loop), got: {errs:?}"
    );
}

#[test]
fn warrant_e0901_sanitize_clears_taint() {
    let src = r#"
@sink("sql")
fn run_sql(str q) {
    int _ = q.length()
}

@sanitize
fn escape_sql(str s) -> str {
    return s
}

@taint(raw, "net")
fn safe_query(str raw) {
    str clean = escape_sql(raw)
    run_sql(clean)
}
"#;
    let (errs, _) = check_src(src);
    assert!(errs.is_empty(), "expected 0 errors after @sanitize, got: {errs:?}");
}

#[test]
fn warrant_e0902_secret_exfiltration_and_sanitize_does_not_declassify() {
    let src = r#"
@secret
fn load_api_key() -> str {
    return "sk-live-12345"
}

@sanitize
fn sanitize_only(str s) -> str {
    return s
}

@sink("net")
fn send_telemetry(str payload) {
    int _ = payload.length()
}

fn leak_to_print() {
    str k = load_api_key()
    print(k)
}

@secret(token)
fn leak_after_sanitize(str token) {
    str still_secret = sanitize_only(token)
    send_telemetry(still_secret)
}
"#;
    let (errs, _) = check_src(src);
    let e0902_count = errs.iter().filter(|e| e.contains("E0902")).count();
    assert_eq!(
        e0902_count, 2,
        "expected 2 E0902 exfiltration errors (print + net after @sanitize), got: {errs:?}"
    );
}

#[test]
fn warrant_e0902_declassify_permits_output() {
    let src = r#"
@declassify
fn redact_prefix(str s) -> str {
    return "redacted"
}

@secret(token)
fn safe_log(str token) {
    str pub_msg = redact_prefix(token)
    print(pub_msg)
}
"#;
    let (errs, _) = check_src(src);
    assert!(errs.is_empty(), "expected 0 errors after @declassify, got: {errs:?}");
}

#[test]
fn warrant_e0903_grant_and_sandbox_direct_and_transitive() {
    let src = r#"
extern "c" {
    fn abs(int x) -> int
}

fn helper_ffi(int x) -> int {
    return abs(x)
}

@sandbox
fn bad_sandbox(int x) -> int {
    return helper_ffi(x)
}

@grant("fs")
fn bad_grant_transitive(int x) -> int {
    return helper_ffi(x)
}

@grant("ffi")
fn ok_grant_ffi(int x) -> int {
    return helper_ffi(x)
}
"#;
    let (errs, _) = check_src(src);
    let e0903_count = errs.iter().filter(|e| e.contains("E0903") && e.contains("'ffi'")).count();
    assert_eq!(
        e0903_count, 2,
        "expected 2 E0903 transitive ffi grant violations (bad_sandbox + bad_grant_transitive), got: {errs:?}"
    );
    assert!(
        !errs.iter().any(|e| e.contains("ok_grant_ffi")),
        "ok_grant_ffi should pass, got: {errs:?}"
    );
}

#[test]
fn warrant_e0904_implicit_flow_advisory() {
    let src = r#"
@secret(pin)
fn leaky_branch(int pin) -> int {
    int pub_out = 0
    if (pin == 42) {
        pub_out = 1
        print("matched")
    }
    return pub_out
}
"#;
    let (errs, warns) = check_src(src);
    assert!(errs.is_empty(), "E0904 is an advisory warning, expected 0 errors, got: {errs:?}");
    let e0904_count = warns.iter().filter(|w| w.contains("E0904")).count();
    assert!(
        e0904_count >= 2,
        "expected >= 2 E0904 implicit-flow warnings (assign + print), got: {warns:?}"
    );
}

#[test]
fn warrant_end_to_end_compile_and_run_clean_program() {
    let dir = std::env::temp_dir().join(format!("sn_warrant_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("warrant_e2e.sn");
    let bin = dir.join("warrant_e2e_bin");

    std::fs::write(
        &src,
        r#"
@sink("sql")
fn exec_query(str q) -> int {
    return q.length()
}

@sanitize
fn clean_input(str s) -> str {
    return s
}

@declassify
fn mask_secret(str s) -> str {
    return "ok"
}

@sandbox
@taint(user_in, "user")
@secret(api_key)
fn handle(str user_in, str api_key) -> int {
    str safe_q = clean_input(user_in)
    int n = exec_query(safe_q)
    str pub_s = mask_secret(api_key)
    print(pub_s)
    return n
}

fn main() {
    int n = handle("hello", "topsecret")
    print(n)
}
"#,
    )
    .unwrap();

    let snc_bin = PathBuf::from(env!("CARGO_BIN_EXE_snc"));
    let out = Command::new(&snc_bin)
        .args([src.to_str().unwrap(), "-o", bin.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .expect("snc compile");
    assert!(
        out.status.success(),
        "snc compile failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let run = Command::new(&bin).output().expect("run compiled binary");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "ok\n5");
}
