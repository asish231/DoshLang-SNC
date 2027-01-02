//! Integration tests for Track #5: FFI Belt & Gate Manifest Verifier
//! (`E1101`, `E1102`, `E1103`).

use std::path::PathBuf;
use std::process::Command;

use snc::ast::Item;
use snc::check::check_programs;
use snc::diag::Diagnostics;
use snc::ffi_belt::{compute_extern_abi, verify_programs, FfiBeltManifest};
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

fn verify_with_manifest(src: &str, manifest: Option<&FfiBeltManifest>) -> Vec<String> {
    let prog = Parser::parse_file(0, src).expect("parse source");
    let mut diag = Diagnostics::default();
    verify_programs(&[prog], manifest, &mut diag);
    diag.errors.iter().map(|e| e.message.clone()).collect()
}

#[test]
fn ffi_belt_e1101_ungated_call_and_gated_clearance() {
    let src = r#"
extern "c" {
    @belt
    fn abs(int x) -> int
    @belt(auto)
    fn labs(int x) -> int
}

fn bad_ungated(int x) -> int {
    return abs(x)
}

@ffi_gate("labs")
fn bad_wrong_gate(int x) -> int {
    if (x < 0) {
        return abs(x)
    }
    return labs(x)
}

@ffi_gate("abs")
fn good_specific_gate(int x) -> int {
    return abs(x)
}

@gate("abs", "labs")
fn good_multi_gate(int x) -> int {
    return abs(x) + labs(x)
}

@ffi_gate("*")
fn good_wildcard_gate(int x) -> int {
    return abs(x) + labs(x)
}
"#;
    let (errs, _) = check_src(src);
    let e1101: Vec<&String> = errs.iter().filter(|e| e.contains("E1101")).collect();
    assert_eq!(
        e1101.len(),
        2,
        "expected exactly 2 E1101 errors (bad_ungated and bad_wrong_gate), got: {errs:?}"
    );
    assert!(
        e1101.iter().any(|e| e.contains("bad_ungated") && e.contains("abs")),
        "expected E1101 naming bad_ungated -> abs, got: {e1101:?}"
    );
    assert!(
        e1101.iter().any(|e| e.contains("bad_wrong_gate") && e.contains("abs")),
        "expected E1101 naming bad_wrong_gate -> abs, got: {e1101:?}"
    );
}

#[test]
fn ffi_belt_e1101_gate_blocks_unbelted_extern_when_gated_fn_omits_it() {
    let src = r#"
extern "c" {
    fn abs(int x) -> int
    fn labs(int x) -> int
}

fn plain_caller(int x) -> int {
    return abs(x)
}

@ffi_gate("abs")
fn gated_caller_ok(int x) -> int {
    return abs(x)
}

@ffi_gate("abs")
fn gated_caller_violates_own_gate(int x) -> int {
    return labs(x)
}
"#;
    let (errs, _) = check_src(src);
    let e1101: Vec<&String> = errs.iter().filter(|e| e.contains("E1101")).collect();
    assert_eq!(
        e1101.len(),
        1,
        "expected 1 E1101 when @ffi_gate function calls ungranted extern 'labs', got: {errs:?}"
    );
    assert!(
        e1101[0].contains("gated_caller_violates_own_gate") && e1101[0].contains("labs"),
        "unexpected E1101 message: {}",
        e1101[0]
    );
}

#[test]
fn ffi_belt_e1103_non_c_abi_types_and_bad_pins() {
    let src = r#"
extern "c" {
    @belt
    fn bad_list(list<int> xs) -> int

    @belt
    fn bad_str(str s) -> int

    @belt("sha256:0000000000000000000000000000000000000000000000000000000000000000")
    fn bad_pin(int x) -> int

    @belt("not-a-sha256-digest")
    fn malformed_pin(int x) -> int

    @belt(version = 2)
    fn bad_version(int x) -> int
}
"#;
    let (errs, _) = check_src(src);
    let e1103: Vec<&String> = errs.iter().filter(|e| e.contains("E1103")).collect();
    assert_eq!(
        e1103.len(),
        5,
        "expected 5 E1103 errors (list, str, wrong pin, malformed pin, bad version), got: {errs:?}"
    );
    assert!(e1103.iter().any(|e| e.contains("bad_list")));
    assert!(e1103.iter().any(|e| e.contains("bad_str")));
    assert!(e1103.iter().any(|e| e.contains("bad_pin")));
    assert!(e1103.iter().any(|e| e.contains("malformed_pin")));
    assert!(e1103.iter().any(|e| e.contains("bad_version")));
}

#[test]
fn ffi_belt_exact_sha256_pin_passes_and_detects_single_type_mutation() {
    // 1. Parse baseline extern to compute its exact canonical SHA-256 ABI digest.
    let base_src = r#"
extern "c" {
    @belt
    fn abs(int x) -> int
}
"#;
    let base_prog = Parser::parse_file(0, base_src).expect("parse base");
    let ef = match &base_prog.items[0] {
        Item::Extern(eb) => &eb.funcs[0],
        _ => panic!("expected extern block"),
    };
    let (canonical, hex) = compute_extern_abi("c", ef).expect("canonical C-ABI");
    assert_eq!(canonical, "sn-ffi-abi-v1|lib=c|sym=abs|params=(i64)|ret=i64");
    assert_eq!(hex.len(), 64);

    // 2. Exact pin passes cleanly when called through @ffi_gate("abs").
    let pinned_ok = format!(
        r#"
extern "c" {{
    @belt("sha256:{hex}")
    fn abs(int x) -> int
}}

@ffi_gate("abs")
fn main() {{
    int y = abs(-7)
    print(y)
}}
"#
    );
    let (errs, _) = check_src(&pinned_ok);
    assert!(errs.is_empty(), "expected 0 errors for exact pin, got: {errs:?}");

    // 3. Mutating parameter type from int -> float breaks the pin with E1103.
    let pinned_drifted = format!(
        r#"
extern "c" {{
    @belt("sha256:{hex}")
    fn abs(float x) -> int
}}
"#
    );
    let (errs, _) = check_src(&pinned_drifted);
    assert!(
        errs.iter().any(|e| e.contains("E1103") && e.contains("does not match")),
        "expected E1103 pin mismatch after type mutation, got: {errs:?}"
    );
}

#[test]
fn ffi_belt_e1102_manifest_mint_verify_drift_removal_and_missing() {
    let prog_v1_src = r#"
extern "c" {
    @belt
    fn abs(int x) -> int
    @belt
    fn labs(int x) -> int
}

@ffi_gate("abs", "labs")
fn main() {
    int a = abs(-5)
    int b = labs(-9)
    print(a + b)
}
"#;
    let prog_v1 = Parser::parse_file(0, prog_v1_src).expect("parse v1");
    let manifest = FfiBeltManifest::mint(&[prog_v1]).expect("mint manifest");
    assert_eq!(manifest.entries.len(), 2);

    // Roundtrip render -> parse
    let text = manifest.render();
    let parsed_mf = FfiBeltManifest::parse(&text).expect("parse rendered manifest");
    assert_eq!(parsed_mf, manifest);

    // 1. Clean verify against v1 -> 0 errors
    let errs_v1 = verify_with_manifest(prog_v1_src, Some(&parsed_mf));
    assert!(errs_v1.is_empty(), "expected 0 errors for matching manifest, got: {errs_v1:?}");

    // 2. Signature drift (abs: int -> float) -> E1102 stale manifest entry
    let prog_drift = r#"
extern "c" {
    @belt
    fn abs(float x) -> int
    @belt
    fn labs(int x) -> int
}
"#;
    let errs_drift = verify_with_manifest(prog_drift, Some(&parsed_mf));
    assert!(
        errs_drift.iter().any(|e| e.contains("E1102") && e.contains("c::abs")),
        "expected E1102 stale manifest entry for c::abs drift, got: {errs_drift:?}"
    );

    // 3. Removed symbol (labs removed) -> E1102 stale manifest entry
    let prog_removed = r#"
extern "c" {
    @belt
    fn abs(int x) -> int
}
"#;
    let errs_removed = verify_with_manifest(prog_removed, Some(&parsed_mf));
    assert!(
        errs_removed.iter().any(|e| e.contains("E1102") && e.contains("c::labs")),
        "expected E1102 stale manifest entry for removed c::labs, got: {errs_removed:?}"
    );

    // 4. Added belted symbol not in manifest -> E1103 missing from manifest
    let prog_added = r#"
extern "c" {
    @belt
    fn abs(int x) -> int
    @belt
    fn labs(int x) -> int
    @belt
    fn atoi(ptr s) -> i32
}
"#;
    let errs_added = verify_with_manifest(prog_added, Some(&parsed_mf));
    assert!(
        errs_added.iter().any(|e| e.contains("E1103") && e.contains("c::atoi")),
        "expected E1103 missing manifest entry for c::atoi, got: {errs_added:?}"
    );
}

#[test]
fn ffi_belt_end_to_end_env_manifest_compile_and_run() {
    let snc_bin = PathBuf::from(env!("CARGO_BIN_EXE_snc"));
    let tmp = std::env::temp_dir().join(format!("sn_ffi_belt_e2e_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);

    let sn_path = tmp.join("belt_demo.sn");
    let mf_path = tmp.join("belt_demo.sn.belt");
    let bad_mf_path = tmp.join("belt_demo_tampered.sn.belt");
    let bin_path = tmp.join("belt_demo_bin");

    let src = r#"
extern "c" {
    @belt
    fn abs(i32 x) -> i32
}

@ffi_gate("abs")
fn compute(i32 x) -> i32 {
    return abs(x)
}

fn main() {
    i32 v = compute(-42)
    print(v)
}
"#;
    std::fs::write(&sn_path, src).expect("write sn");

    // Mint manifest from the source and write it out.
    let prog = Parser::parse_file(0, src).expect("parse e2e");
    let mf = FfiBeltManifest::mint(&[prog]).expect("mint e2e manifest");
    let rendered = mf.render();
    std::fs::write(&mf_path, &rendered).expect("write manifest");

    // 1. Compile with valid SN_FFI_BELT_MANIFEST and run binary -> prints 42.
    let compile = Command::new(&snc_bin)
        .env("SN_FFI_BELT_MANIFEST", &mf_path)
        .arg(&sn_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile");
    assert!(
        compile.status.success(),
        "expected snc compile with valid manifest to succeed.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    let run = Command::new(&bin_path).output().expect("run compiled binary");
    assert!(run.status.success(), "compiled binary failed");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");

    // 2. Tamper with the manifest digest -> snc must reject with E1102!
    let mut tampered_mf = mf.clone();
    for entry in tampered_mf.entries.values_mut() {
        entry.abi_sha256 = "f".repeat(64);
    }
    std::fs::write(&bad_mf_path, tampered_mf.render()).expect("write tampered manifest");

    let compile_bad = Command::new(&snc_bin)
        .env("SN_FFI_BELT_MANIFEST", &bad_mf_path)
        .arg(&sn_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile with tampered manifest");
    assert!(
        !compile_bad.status.success(),
        "expected snc compile with tampered manifest to fail"
    );
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&compile_bad.stdout),
        String::from_utf8_lossy(&compile_bad.stderr)
    );
    assert!(
        combined.contains("E1102"),
        "expected E1102 on tampered manifest, got: {combined}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
