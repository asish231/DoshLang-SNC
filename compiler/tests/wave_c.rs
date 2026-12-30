//! Integration tests for Wave C:
//! 1. `@derive(Eq, Debug)` on `blueprint` (synthesized `equals`, `debug_str`,
//!    `to_str`, empty blueprints, user-defined override preservation, and
//!    unknown trait rejection).
//! 2. `snc map <FILE> [--json]` strict `parse_only` structural symbol mapper
//!    (succeeds even on files containing type errors).

use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    let release = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/release/snc");
    if release.exists() {
        return release;
    }
    PathBuf::from(env!("CARGO_BIN_EXE_snc"))
}

fn tmp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "snc_wave_c_{}_{}",
        tag,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn derive_eq_and_debug_end_to_end() {
    let dir = tmp_dir("derive_e2e");
    let src = dir.join("derive.sn");
    let bin = dir.join("derive");
    std::fs::write(
        &src,
        r#"@derive(Eq, Debug)
blueprint Point {
    open int x
    open int y
    open str label
}

@derive(Eq, Debug)
blueprint Empty {
}

@derive(Eq, Debug)
blueprint Custom {
    open int v
    open fn to_str() -> str {
        return "custom_override"
    }
}

fn main() {
    new Point a(10, 20, "origin")
    new Point b(10, 20, "origin")
    new Point c(10, 99, "moved")
    print(a.equals(b))
    print(a.equals(c))
    print(a.debug_str())
    print(c.to_str())
    new Empty e1()
    new Empty e2()
    print(e1.equals(e2))
    print(e1.debug_str())
    new Custom k(7)
    print(k.to_str())
    print(k.debug_str())
}
"#,
    )
    .unwrap();

    let build = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "-o", bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(build.status.success(), "build failed: {}", String::from_utf8_lossy(&build.stderr));

    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "run failed");
    let out = String::from_utf8_lossy(&run.stdout);
    assert_eq!(
        out,
        "true\nfalse\nPoint(x=10, y=20, label=origin)\nPoint(x=10, y=99, label=moved)\ntrue\nEmpty()\ncustom_override\nCustom(v=7)\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn derive_unknown_trait_is_rejected() {
    let dir = tmp_dir("derive_bad");
    let src = dir.join("bad.sn");
    std::fs::write(&src, "@derive(Bogus)\nblueprint X { open int a }\nfn main() {}\n").unwrap();

    let out = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "-o", dir.join("bad").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success(), "unknown @derive trait must fail");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unknown @derive trait 'Bogus'"), "unexpected error: {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snc_map_is_strict_parse_only_and_emits_json_and_text() {
    let dir = tmp_dir("snc_map");
    let src = dir.join("sample.sn");
    // Deliberate type error in main() — strict parse_only `snc map` must still succeed!
    std::fs::write(
        &src,
        r#"@derive(Eq, Debug)
blueprint Item {
    open int id
    open str name
}

record Header {
    int version
}

fn broken(i64 x) -> i64 {
    int bad = "not_an_int"
    return x
}
"#,
    )
    .unwrap();

    let j = Command::new(snc_bin())
        .args(["map", src.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(j.status.success(), "snc map --json failed: {}", String::from_utf8_lossy(&j.stderr));
    let v: serde_json::Value = serde_json::from_slice(&j.stdout).unwrap();
    assert_eq!(v["mode"], "parse_only");
    assert_eq!(v["blueprints"][0]["name"], "Item");
    assert_eq!(v["blueprints"][0]["derives"], serde_json::json!(["Eq", "Debug"]));
    assert_eq!(v["records"][0]["name"], "Header");
    assert_eq!(v["functions"][0]["name"], "broken");

    let t = Command::new(snc_bin())
        .args(["map", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(t.status.success());
    let text = String::from_utf8_lossy(&t.stdout);
    assert!(text.contains("blueprint Item @derive(Eq, Debug)"), "unexpected text:\n{text}");
    assert!(text.contains("record Header (1 fields)"), "unexpected text:\n{text}");
    assert!(text.contains("fn broken(i64 x) -> i64"), "unexpected text:\n{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
