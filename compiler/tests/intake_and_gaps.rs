//! Track #11 integration tests: SN-RP Intake (`E0001`–`E0203`) & Gap Cards (`H*` / `S*`).
//!
//! Covers:
//!   - `E0001` (`H-LEX-CHAR`), `E0002` (`H-LEX-STR`), `E0003` (`H-LEX-NUM`)
//!   - `E0101` (`H-PARSE-TOKEN`), `E0102` (`H-PARSE-ATTR`), `E0103` (`H-PARSE-DECL`)
//!   - `E0201` (`S-MOD-READ`), `E0202` (`S-MOD-MISSING`), `E0203` (`S-GAP-UNHEALED`)
//!   - `snc llm-dump --json` structured annotation on lex/parse/module intake errors
//!   - `@gap(id = "S...", reason = "...", blocking = true|false)` + `SN_INTAKE_STRICT=1`

use std::path::PathBuf;
use std::process::Command;

use snc::check::check_programs;
use snc::diag::Diagnostics;
use snc::ecodes;
use snc::parser::Parser;

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "snc-track11-{}-{}",
        name,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn e00xx_lexer_intake_codes_and_healing_gap_cards() {
    // E0001 (H-LEX-CHAR): unexpected character
    let e1 = Parser::parse_file(0, "fn main() { int x = ` }\n").unwrap_err();
    assert!(e1.contains("(gap: H-LEX-CHAR)"), "expected H-LEX-CHAR: {e1}");
    assert_eq!(ecodes::find_in_message(&e1).unwrap().code, "E0001");

    // E0002 (H-LEX-STR): unterminated string
    let e2 = Parser::parse_file(0, "fn main() { str s = \"unterminated }\n").unwrap_err();
    assert!(e2.contains("(gap: H-LEX-STR)"), "expected H-LEX-STR: {e2}");
    assert_eq!(ecodes::find_in_message(&e2).unwrap().code, "E0002");

    // E0003 (H-LEX-NUM): invalid hex literal
    let e3 = Parser::parse_file(0, "fn main() { int x = 0x }\n").unwrap_err();
    assert!(e3.contains("(gap: H-LEX-NUM)"), "expected H-LEX-NUM: {e3}");
    assert_eq!(ecodes::find_in_message(&e3).unwrap().code, "E0003");
}

#[test]
fn e01xx_parser_and_attribute_intake_codes_and_llm_dump_json() {
    // E0101 (H-PARSE-TOKEN): missing paren / unexpected token
    let e1 = Parser::parse_file(0, "fn main( { return 0 }\n").unwrap_err();
    assert!(e1.contains("(gap: H-PARSE-TOKEN)"), "expected H-PARSE-TOKEN: {e1}");
    assert_eq!(ecodes::find_in_message(&e1).unwrap().code, "E0101");

    // E0102 (H-PARSE-ATTR): unknown attribute
    let e2 = Parser::parse_file(0, "@totally_unknown\nfn main() {}\n").unwrap_err();
    assert!(e2.contains("(gap: H-PARSE-ATTR)"), "expected H-PARSE-ATTR: {e2}");
    assert_eq!(ecodes::find_in_message(&e2).unwrap().code, "E0102");

    // E0103 (H-PARSE-DECL): reserved keyword in identifier position
    let e3 = Parser::parse_file(0, "fn guard() {}\n").unwrap_err();
    assert!(e3.contains("(gap: H-PARSE-DECL)"), "expected H-PARSE-DECL: {e3}");
    assert_eq!(ecodes::find_in_message(&e3).unwrap().code, "E0103");

    // End-to-end `snc llm-dump --json` on a syntax-broken file returns structured JSON with E0101!
    let dir = workdir("e0101_json");
    let bad = dir.join("broken.sn");
    std::fs::write(&bad, "fn main( { return 0 }\n").unwrap();
    let out = Command::new(snc_bin())
        .args(["llm-dump", "--json", bad.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success(), "syntax error must exit non-zero");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("llm-dump --json must emit valid JSON on parse errors ({e}):\n{}", String::from_utf8_lossy(&out.stdout)));
    assert_eq!(v["diagnostics"][0]["code"]["code"], "E0101");
    assert!(v["diagnostics"][0]["message"].as_str().unwrap().contains("H-PARSE-TOKEN"));
    assert!(!v["diagnostics"][0]["code"]["remedy"].as_str().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e0201_and_e0202_module_seam_errors_e2e() {
    let dir = workdir("e02xx_seams");

    // E0201 (S-MOD-READ): nonexistent input file
    let missing_file = dir.join("does_not_exist.sn");
    let out_read = Command::new(snc_bin())
        .args(["llm-dump", "--json", missing_file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out_read.status.success());
    let v_read: serde_json::Value = serde_json::from_slice(&out_read.stdout).unwrap();
    assert_eq!(v_read["diagnostics"][0]["code"]["code"], "E0201");
    assert!(v_read["diagnostics"][0]["message"].as_str().unwrap().contains("S-MOD-READ"));

    // E0202 (S-MOD-MISSING): unresolved `use` module
    let importer = dir.join("main.sn");
    std::fs::write(&importer, "use ghost_pkg.missing_mod\nfn main() {}\n").unwrap();
    let out_mod = Command::new(snc_bin())
        .args(["llm-dump", "--json", importer.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out_mod.status.success());
    let v_mod: serde_json::Value = serde_json::from_slice(&out_mod.stdout).unwrap();
    assert_eq!(v_mod["diagnostics"][0]["code"]["code"], "E0202");
    assert!(v_mod["diagnostics"][0]["message"].as_str().unwrap().contains("S-MOD-MISSING"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e0203_gap_cards_blocking_advisory_invalid_and_strict_mode() {
    // 1. Blocking @gap(id = "S001", reason = "missing adapter") fails with E0203
    let blocking_src = r#"@gap(id = "S001", reason = "missing adapter")
fn adapt(int x) -> int {
    return x
}
fn main() -> int {
    return adapt(1)
}
"#;
    let p1 = Parser::parse_file(0, blocking_src).unwrap();
    let mut d1 = Diagnostics::default();
    let _ = check_programs(&[p1], &mut d1);
    assert!(
        d1.errors
            .iter()
            .any(|e| e.message.contains("E0203") && e.message.contains("(gap: S001)")),
        "expected E0203 with (gap: S001), got: {:?}",
        d1.errors
    );

    // 2. Invalid @gap ID (does not start with S or H) fails with E0203
    let bad_id_src = r#"@gap(id = "X99", reason = "bad prefix", blocking = false)
fn bad_gap() {}
fn main() {}
"#;
    let p2 = Parser::parse_file(0, bad_id_src).unwrap();
    let mut d2 = Diagnostics::default();
    let _ = check_programs(&[p2], &mut d2);
    assert!(
        d2.errors.iter().any(|e| e.message.contains("E0203")),
        "invalid gap prefix must fail with E0203, got: {:?}",
        d2.errors
    );

    // 3. Advisory @gap(blocking = false) passes normally, but fails with E0203 under SN_INTAKE_STRICT=1
    let dir = workdir("e0203_strict");
    let adv_file = dir.join("adv.sn");
    std::fs::write(
        &adv_file,
        r#"@gap(id = "H042", reason = "pending optimization", blocking = false)
fn work(int x) -> int {
    return x + 1
}
fn main() -> int {
    return work(41)
}
"#,
    )
    .unwrap();

    let out_ok = Command::new(snc_bin())
        .args(["--emit-llvm", adv_file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out_ok.status.success(),
        "non-blocking @gap must pass by default: {}",
        String::from_utf8_lossy(&out_ok.stderr)
    );

    let out_strict = Command::new(snc_bin())
        .args(["--emit-llvm", adv_file.to_str().unwrap()])
        .env("SN_INTAKE_STRICT", "1")
        .output()
        .unwrap();
    assert!(
        !out_strict.status.success(),
        "SN_INTAKE_STRICT=1 must reject advisory @gap"
    );
    let stderr_strict = String::from_utf8_lossy(&out_strict.stderr);
    assert!(
        stderr_strict.contains("E0203") && stderr_strict.contains("H042"),
        "expected E0203 with H042 under SN_INTAKE_STRICT=1, got: {stderr_strict}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
