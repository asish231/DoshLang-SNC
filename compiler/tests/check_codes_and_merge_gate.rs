//! Track #10 integration tests:
//!   - Checker diagnostic re-coding (`E0301`–`E0303`, `E0401`–`E0403`,
//!     `E0501`–`E0503`, `E0601`–`E0603`) verified end-to-end through `snc` and
//!     `snc llm-dump --json`.
//!   - Green-Tests Merge Gate (`E0750`) verified end-to-end via `snc test
//!     --merge-gate`, `--emit-receipt`, and `SN_TEST_RECEIPT` (green, red,
//!     0-test, tampered, and stale-source rejection).

use std::path::PathBuf;
use std::process::Command;

use snc::check::check_programs;
use snc::diag::Diagnostics;
use snc::ecodes;
use snc::merge_gate::{compute_programs_digest, verify_merge_gate, TestReceipt};
use snc::parser::Parser;

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "snc-track10-{}-{}",
        name,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn check_src(src: &str) -> Diagnostics {
    let mut diag = Diagnostics::default();
    let prog = Parser::parse_file(0, src).expect("test source must parse cleanly");
    let _ = check_programs(&[prog], &mut diag);
    diag
}

fn assert_has_code(src: &str, expected_code: &str) {
    let diag = check_src(src);
    assert!(
        !diag.errors.is_empty(),
        "expected error [{expected_code}], but program checked clean:\n{src}"
    );
    let found = diag.errors.iter().any(|d| {
        ecodes::find_in_message(&d.message)
            .map(|e| e.code == expected_code)
            .unwrap_or(false)
    });
    assert!(
        found,
        "expected [{expected_code}], got:\n{:#?}",
        diag.errors.iter().map(|e| &e.message).collect::<Vec<_>>()
    );
}

#[test]
fn e03xx_name_scope_and_declaration_codes() {
    // E0301: unknown name
    assert_has_code(
        r#"fn main() -> int {
    return nonexistent_var
}
"#,
        "E0301",
    );

    // E0302: duplicate function
    assert_has_code(
        r#"fn dup() -> int { return 1 }
fn dup() -> int { return 2 }
fn main() -> int { return dup() }
"#,
        "E0302",
    );

    // E0303: self outside method
    assert_has_code(
        r#"fn main() -> int {
    let x = self
    return 0
}
"#,
        "E0303",
    );

    // Verify `snc llm-dump --json` annotates E0301 with full registry metadata
    let dir = workdir("e0301_json");
    let file = dir.join("bad.sn");
    std::fs::write(&file, "fn main() -> int {\n    return missing_sym\n}\n").unwrap();
    let out = Command::new(snc_bin())
        .args(["llm-dump", "--json", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["diagnostics"][0]["code"]["code"], "E0301");
    assert!(!v["diagnostics"][0]["code"]["remedy"].as_str().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e04xx_type_operator_and_generic_codes() {
    // E0401: type mismatch
    assert_has_code(
        r#"fn main() -> int {
    int x = "hello"
    return x
}
"#,
        "E0401",
    );

    // E0402: invalid list index type
    assert_has_code(
        r#"fn main() -> int {
    list<int> xs = [1, 2, 3]
    return xs["zero"]
}
"#,
        "E0402",
    );

    // E0403: generic type-argument count mismatch
    assert_has_code(
        r#"blueprint Box<T> {
    T val
}
fn main() {
    Box<int, str> b = Box(1)
}
"#,
        "E0403",
    );
}

#[test]
fn e05xx_call_member_and_control_flow_codes() {
    // E0501: call arity mismatch
    assert_has_code(
        r#"fn add(int a, int b) -> int { return a + b }
fn main() -> int {
    return add(1)
}
"#,
        "E0501",
    );

    // E0502: unknown method on receiver
    assert_has_code(
        r#"fn main() {
    int x = 10
    x.no_such_method()
}
"#,
        "E0502",
    );

    // E0503: assign to const
    assert_has_code(
        r#"fn main() {
    const int LIMIT = 10
    LIMIT = 20
}
"#,
        "E0503",
    );
}

#[test]
fn e06xx_ownership_borrow_and_capture_codes() {
    // E0601: use of moved own<T> value
    assert_has_code(
        r#"fn main() {
    own<int> a = 5
    own<int> b = a
    print(a)
}
"#,
        "E0601",
    );

    // E0602: mutably borrowing a const binding
    assert_has_code(
        r#"fn bump(inout int v) {
    v = v + 1
}
fn main() {
    const int x = 1
    bump(inout x)
}
"#,
        "E0602",
    );

    // E0603: mutating captured outer variable in closure
    assert_has_code(
        r#"fn main() {
    int count = 0
    let bump = fn() {
        count = count + 1
    }
    bump()
}
"#,
        "E0603",
    );
}

#[test]
fn e0750_merge_gate_receipt_and_cli_e2e() {
    let dir = workdir("e0750");

    // 1. Empty directory: `snc test --merge-gate` fails with E0750 (0 tests)
    let empty_dir = dir.join("empty");
    std::fs::create_dir_all(&empty_dir).unwrap();
    let out_empty = Command::new(snc_bin())
        .args(["test", "--root", empty_dir.to_str().unwrap(), "--merge-gate"])
        .output()
        .unwrap();
    assert!(!out_empty.status.success(), "0 tests must fail merge gate");
    let stderr_empty = String::from_utf8_lossy(&out_empty.stderr);
    assert!(
        stderr_empty.contains("E0750"),
        "expected E0750 for 0 tests, got stderr: {stderr_empty}"
    );

    // 2. Failing test: `snc test --merge-gate` fails with E0750
    let fail_dir = dir.join("failing");
    std::fs::create_dir_all(&fail_dir).unwrap();
    std::fs::write(
        fail_dir.join("math_test.sn"),
        r#"fn main() {
    if (1 + 1 != 3) {
        panic("math broken")
    }
}
"#,
    )
    .unwrap();
    let out_fail = Command::new(snc_bin())
        .args(["test", "--root", fail_dir.to_str().unwrap(), "--merge-gate"])
        .output()
        .unwrap();
    assert!(!out_fail.status.success(), "failing test must fail merge gate");
    let stderr_fail = String::from_utf8_lossy(&out_fail.stderr);
    assert!(
        stderr_fail.contains("E0750"),
        "expected E0750 for failing test, got stderr: {stderr_fail}"
    );

    // 3. Passing test: `snc test --merge-gate --emit-receipt` succeeds and emits valid receipt
    let pass_dir = dir.join("passing");
    std::fs::create_dir_all(&pass_dir).unwrap();
    std::fs::write(
        pass_dir.join("math_test.sn"),
        r#"fn main() {
    if (2 + 2 != 4) {
        panic("math broken")
    }
}
"#,
    )
    .unwrap();
    let receipt_path = dir.join("test.receipt");
    let out_pass = Command::new(snc_bin())
        .args([
            "test",
            "--root",
            pass_dir.to_str().unwrap(),
            "--merge-gate",
            "--emit-receipt",
            receipt_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out_pass.status.success(),
        "passing test must pass merge gate: stdout={} stderr={}",
        String::from_utf8_lossy(&out_pass.stdout),
        String::from_utf8_lossy(&out_pass.stderr)
    );
    assert!(receipt_path.exists(), "receipt file must be written");

    // 4. Compile with valid SN_TEST_RECEIPT -> succeeds
    let app_file = dir.join("app.sn");
    let app_src = "fn compute(int x) -> int {\n    return x + 1\n}\nfn main() -> int {\n    return compute(41)\n}\n";
    std::fs::write(&app_file, app_src).unwrap();
    let out_ok = Command::new(snc_bin())
        .args(["--emit-llvm", app_file.to_str().unwrap()])
        .env("SN_TEST_RECEIPT", &receipt_path)
        .output()
        .unwrap();
    assert!(
        out_ok.status.success(),
        "valid GREEN receipt must pass compile: {}",
        String::from_utf8_lossy(&out_ok.stderr)
    );

    // 5. Tampered SN_TEST_RECEIPT -> rejected with E0750
    let tampered_path = dir.join("tampered.receipt");
    let orig = std::fs::read_to_string(&receipt_path).unwrap();
    std::fs::write(&tampered_path, orig.replace("passed=1", "passed=99")).unwrap();
    let out_tamper = Command::new(snc_bin())
        .args(["--emit-llvm", app_file.to_str().unwrap()])
        .env("SN_TEST_RECEIPT", &tampered_path)
        .output()
        .unwrap();
    assert!(!out_tamper.status.success(), "tampered receipt must fail");
    let stderr_tamper = String::from_utf8_lossy(&out_tamper.stderr);
    assert!(
        stderr_tamper.contains("E0750"),
        "tampered receipt must emit E0750, got: {stderr_tamper}"
    );

    // 6. Source-pinned receipt passes for matching program and fails E0750 after source drift
    let p1 = Parser::parse_file(0, app_src).unwrap();
    let digest1 = compute_programs_digest(&[p1.clone()]);
    let pinned = TestReceipt::mint(digest1, 3, 3, 0, vec![]);
    let mut d_ok = Diagnostics::default();
    verify_merge_gate(&[p1], &pinned, &mut d_ok);
    assert!(d_ok.is_empty(), "matching source digest must pass: {:?}", d_ok.errors);

    let drifted_src = "fn compute(int x, int y) -> int {\n    return x + y\n}\nfn main() -> int {\n    return compute(40, 2)\n}\n";
    let p2 = Parser::parse_file(0, drifted_src).unwrap();
    let mut d_stale = Diagnostics::default();
    verify_merge_gate(&[p2], &pinned, &mut d_stale);
    assert!(
        d_stale.errors.iter().any(|e| e.message.contains("E0750")),
        "drifted source must emit stale E0750: {:?}",
        d_stale.errors
    );

    let _ = std::fs::remove_dir_all(&dir);
}
