//! Integration tests for Wave B:
//! 1. `.rodata` immortal `Str` literals (zero `sn_str_new`, zero GC objects).
//! 2. Full `J_FLOAT` JSON support (`json_parse`, `json_float_new`, `as_float`,
//!    `is_float`, `is_int`, `json_encode` round-trip).
//! 3. `snc llm-dump --no-catalog` and `--code <CODE>`.
//! 4. Lexer-aware `snc fmt --check`.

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
        "snc_wave_b_{}_{}",
        tag,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn rodata_immortal_str_literals_allocate_zero_gc_objects() {
    let dir = tmp_dir("rodata_str");
    let src = dir.join("str_lit.sn");
    let ll = dir.join("str_lit.ll");
    let bin = dir.join("str_lit");
    std::fs::write(
        &src,
        "fn main() {\n    str a = \"hello\"\n    str b = \"world\"\n    print(gc_count())\n    print(a + \" \" + b)\n}\n",
    )
    .unwrap();

    let emit = Command::new(snc_bin())
        .args(["--emit-llvm", src.to_str().unwrap(), "-o", ll.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(emit.status.success(), "emit-llvm failed: {}", String::from_utf8_lossy(&emit.stderr));
    let ir = std::fs::read_to_string(&ll).unwrap();
    assert!(ir.contains("@.snstr."), "expected @.snstr. immortal constant in IR");
    assert!(
        !ir.contains("call ptr @sn_str_new"),
        "string literals must not call @sn_str_new in IR"
    );

    let build = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "-o", bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(build.status.success(), "build failed: {}", String::from_utf8_lossy(&build.stderr));

    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "run failed");
    let out = String::from_utf8_lossy(&run.stdout);
    assert_eq!(out, "0\nhello world\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_j_float_parse_construct_and_encode_e2e() {
    let dir = tmp_dir("j_float");
    let src = dir.join("jfloat.sn");
    let bin = dir.join("jfloat");
    std::fs::write(
        &src,
        r#"fn main() {
    json doc, error err = json_parse("\{\"pi\":3.14159,\"neg\":-0.5,\"sci\":1.5e2,\"whole\":42\}")
    json pi = doc.get("pi")
    json neg = doc.get("neg")
    json sci = doc.get("sci")
    json whole = doc.get("whole")
    print(pi.is_float())
    print(whole.is_int())
    print(whole.is_float())
    print(pi.as_float())
    print(neg.as_float())
    print(sci.as_float())
    json f = json_float_new(2.5)
    print(f.is_float())
    print(json_encode(f))
    json whole_f = json_float_new(3.0)
    print(json_encode(whole_f))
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
        "true\ntrue\nfalse\n3.14159\n-0.5\n150\ntrue\n2.5\n3.0\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn llm_dump_no_catalog_and_code_lookup() {
    let dir = tmp_dir("llm_dump");
    let src = dir.join("ok.sn");
    std::fs::write(&src, "fn main() {\n    print(1)\n}\n").unwrap();

    let code_ok = Command::new(snc_bin())
        .args(["llm-dump", "--code", "e0750", "--json"])
        .output()
        .unwrap();
    assert!(code_ok.status.success());
    let v: serde_json::Value = serde_json::from_slice(&code_ok.stdout).unwrap();
    assert_eq!(v["code"]["code"], "E0750");

    let code_bad = Command::new(snc_bin())
        .args(["llm-dump", "--code", "E99999"])
        .output()
        .unwrap();
    assert!(!code_bad.status.success());

    let no_cat = Command::new(snc_bin())
        .args(["llm-dump", src.to_str().unwrap(), "--no-catalog", "--json"])
        .output()
        .unwrap();
    assert!(no_cat.status.success());
    let v2: serde_json::Value = serde_json::from_slice(&no_cat.stdout).unwrap();
    assert!(v2["catalog"].is_null(), "--no-catalog must set catalog to null");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_check_is_lexer_aware_and_non_mutating() {
    let dir = tmp_dir("fmt_check");
    let src = dir.join("bad.sn");
    let unformatted = "fn main() {\nstr s = \"a { b }\"\n// {\nint x = 1\n}\n";
    std::fs::write(&src, unformatted).unwrap();

    let check1 = Command::new(snc_bin())
        .args(["fmt", "--check", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!check1.status.success(), "fmt --check must fail on unformatted file");
    assert_eq!(
        std::fs::read_to_string(&src).unwrap(),
        unformatted,
        "fmt --check must not modify the file"
    );

    let fix = Command::new(snc_bin())
        .args(["fmt", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(fix.status.success());

    let check2 = Command::new(snc_bin())
        .args(["fmt", "--check", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(check2.status.success(), "fmt --check must pass after formatting");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_object_survives_gc_collect_with_rodata_strings() {
    let dir = tmp_dir("json_gc");
    let src = dir.join("json_gc.sn");
    let bin = dir.join("json_gc");
    std::fs::write(
        &src,
        r#"fn main() {
    json obj = json_object_new()
    json_set(obj, "greeting", json_string_new("hello"))
    json_set(obj, "target", json_string_new("world"))
    gc_collect()
    gc_collect()
    print(json_encode(obj))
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
    assert!(run.status.success(), "run failed: {:?}", run.status);
    let out = String::from_utf8_lossy(&run.stdout);
    assert!(out.contains(r#""greeting":"hello""#) && out.contains(r#""target":"world""#), "unexpected output: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}
