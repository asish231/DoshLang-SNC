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

#[test]
fn fuzz_contracts_passes_coupled_octagon_requires() {
    let dir = tmp_dir("fuzz_pass");
    let src = dir.join("coupled.sn");
    std::fs::write(
        &src,
        r#"fn coupled_sum(int x, int y) -> int
    requires (x >= 0 && y >= 0 && x + y <= 20 && x - y <= 5)
    ensures (result >= 0 && result <= 25)
{
    return x + y
}

fn main() {
    print(coupled_sum(3, 4))
}
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["fuzz-contracts", src.to_str().unwrap(), "--samples", "32", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fuzz-contracts should pass:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["passed"], true);
    assert_eq!(v["failed"], 0);
    assert_eq!(v["functions"][0]["name"], "coupled_sum");
    assert_eq!(v["functions"][0]["status"], "passed");
    assert!(v["functions"][0]["samples_run"].as_u64().unwrap() >= 10);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuzz_contracts_finds_boundary_counterexample() {
    let dir = tmp_dir("fuzz_cx");
    let src = dir.join("buggy.sn");
    std::fs::write(
        &src,
        r#"fn buggy_clamp(int x) -> int
    requires (x >= -10 && x <= 10)
    ensures (result >= 0)
{
    if (x == -10) {
        return -1
    }
    if (x < 0) {
        return -x
    }
    return x
}

fn main() {}
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["fuzz-contracts", src.to_str().unwrap(), "--samples", "32", "--json"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "fuzz-contracts must fail on buggy_clamp:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["passed"], false);
    assert_eq!(v["failed"], 1);
    assert_eq!(v["functions"][0]["name"], "buggy_clamp");
    assert_eq!(v["functions"][0]["status"], "failed");
    assert_eq!(v["functions"][0]["counterexample"]["args"]["x"], -10);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuzz_contracts_isolates_crash_via_posix_fork() {
    let dir = tmp_dir("fuzz_fork");
    let src = dir.join("crash_then_ok.sn");
    std::fs::write(
        &src,
        r#"fn div_zero_crash(int x) -> int
    requires (x >= 0 && x <= 5)
    ensures (result >= 0)
{
    return 100 / x
}

fn safe_after_crash(int a) -> int
    requires (a >= 1 && a <= 10)
    ensures (result >= 2)
{
    return a + 1
}

fn main() {}
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["fuzz-contracts", src.to_str().unwrap(), "--samples", "24", "--json"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "fuzz-contracts must exit non-zero when div_zero_crash fails"
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["failed"], 1);
    let fns = v["functions"].as_array().unwrap();
    let f_crash = fns.iter().find(|f| f["name"] == "div_zero_crash").unwrap();
    let f_safe = fns.iter().find(|f| f["name"] == "safe_after_crash").unwrap();
    assert_eq!(f_crash["status"], "failed");
    assert_eq!(f_crash["counterexample"]["args"]["x"], 0);
    // Parent survived the child's SIGFPE/exit via POSIX fork() and completed the next function!
    assert_eq!(f_safe["status"], "passed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuzz_contracts_enforces_purity_gate_and_unsat_detection() {
    let dir = tmp_dir("fuzz_purity");
    let src = dir.join("purity_and_unsat.sn");
    std::fs::write(
        &src,
        r#"@unpure
fn tagged_impure(int x) -> int
    requires (x >= 0 && x <= 10)
    ensures (result >= 0)
{
    return x
}

fn io_impure(int x) -> int
    requires (x >= 0 && x <= 10)
    ensures (result >= 0)
{
    print(x)
    return x
}

fn impossible(int x) -> int
    requires (x >= 10 && x <= 5)
    ensures (result == 0)
{
    return 0
}

fn pure_ok(int x) -> int
    requires (x >= 0 && x <= 10)
    ensures (result >= 0)
{
    return x * 2
}

fn main() {}
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["fuzz-contracts", src.to_str().unwrap(), "--samples", "16", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "skipped/unsat + pure_ok must exit 0:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let fns = v["functions"].as_array().unwrap();
    let tagged = fns.iter().find(|f| f["name"] == "tagged_impure").unwrap();
    let io = fns.iter().find(|f| f["name"] == "io_impure").unwrap();
    let unsat = fns.iter().find(|f| f["name"] == "impossible").unwrap();
    let ok = fns.iter().find(|f| f["name"] == "pure_ok").unwrap();

    assert_eq!(tagged["status"], "skipped");
    assert!(tagged["reason"].as_str().unwrap().contains("purity gate"));
    assert_eq!(io["status"], "skipped");
    assert!(io["reason"].as_str().unwrap().contains("purity gate"));
    assert_eq!(unsat["status"], "unsat");
    assert_eq!(unsat["samples_run"], 0);
    assert_eq!(ok["status"], "passed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snc_test_fuzz_contracts_flag_end_to_end() {
    let dir = tmp_dir("test_fuzz_flag");
    let src = dir.join("math_test.sn");
    std::fs::write(
        &src,
        r#"fn abs_val(int x) -> int
    requires (x >= -50 && x <= 50)
    ensures (result >= 0)
{
    if (x < 0) {
        return -x
    }
    return x
}

fn main() {
    if (abs_val(-5) != 5) { os_exit(1) }
    if (abs_val(7) != 7) { os_exit(1) }
}
"#,
    )
    .unwrap();

    let ok = Command::new(snc_bin())
        .args([
            "test",
            "--root",
            dir.to_str().unwrap(),
            "--fuzz-contracts",
            "--fuzz-samples",
            "16",
        ])
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "snc test --fuzz-contracts should pass:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&ok.stdout),
        String::from_utf8_lossy(&ok.stderr)
    );
    let out_str = String::from_utf8_lossy(&ok.stdout);
    assert!(out_str.contains("PASS  abs_val"), "missing fuzz report in stdout:\n{out_str}");

    // Now add a buggy contract and confirm `snc test --fuzz-contracts` exits non-zero
    std::fs::write(
        dir.join("bad_contract.sn"),
        r#"fn broken_nonneg(int x) -> int
    requires (x >= -5 && x <= 5)
    ensures (result >= 0)
{
    return x
}
"#,
    )
    .unwrap();

    let bad = Command::new(snc_bin())
        .args([
            "test",
            "--root",
            dir.to_str().unwrap(),
            "--fuzz-contracts",
            "--fuzz-samples",
            "16",
        ])
        .output()
        .unwrap();
    assert!(
        !bad.status.success(),
        "snc test --fuzz-contracts must fail when a contract counterexample is found"
    );
    let bad_out = String::from_utf8_lossy(&bad.stdout);
    assert!(bad_out.contains("FAIL  broken_nonneg"), "missing FAIL in stdout:\n{bad_out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn derive_json_and_record_enum_derives_end_to_end() {
    let dir = tmp_dir("derive_json_rec_enum");
    let src = dir.join("derives_all.sn");
    let bin = dir.join("derives_all");
    std::fs::write(
        &src,
        r#"@derive(Eq, Debug, Json)
blueprint Metric {
    open int id
    open float score
    open bool active
    open str name
}

@derive(Eq, Debug, Json)
record Pair {
    int a
    int b
}

@derive(Eq, Debug)
enum Color {
    Red
    Green
    Blue
}

fn main() {
    new Metric m(7, 9.5, true, "latency")
    json jm = m.to_json()
    print(jm.get("id").as_int())
    print(jm.get("score").as_float())
    print(jm.get("active").as_bool())
    print(jm.get("name").as_str())

    Pair p1
    p1.a = 3
    p1.b = 4
    Pair p2
    p2.a = 3
    p2.b = 4
    Pair p3
    p3.a = 3
    p3.b = 9
    print(p1.equals(p2))
    print(p1.equals(p3))
    print(p1.debug_str())
    json jp = p1.to_json()
    print(jp.get("a").as_int())
    print(jp.get("b").as_int())

    Color c1 = Color.Green
    Color c2 = Color.Green
    Color c3 = Color.Blue
    print(c1.equals(c2))
    print(c1.equals(c3))
    print(c1.debug_str())
}
"#,
    )
    .unwrap();

    let build = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "-o", bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success());
    let out = String::from_utf8_lossy(&run.stdout);
    assert_eq!(
        out,
        "7\n9.5\ntrue\nlatency\ntrue\nfalse\nPair(a=3, b=4)\n3\n4\ntrue\nfalse\nColor::Green\n"
    );

    // Verify E1702 on unsupported field type (`ptr`) in @derive(Json)
    let bad = dir.join("bad_json.sn");
    std::fs::write(&bad, "@derive(Json)\nblueprint Bad { open ptr raw }\nfn main() {}\n").unwrap();
    let bad_out = Command::new(snc_bin())
        .args([bad.to_str().unwrap(), "-o", dir.join("bad_json").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!bad_out.status.success());
    assert!(String::from_utf8_lossy(&bad_out.stderr).contains("E1702"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prop_annotation_shrink_and_replay_token_e2e() {
    let dir = tmp_dir("prop_shrink_replay");
    let src = dir.join("prop.sn");
    std::fs::write(
        &src,
        r#"@prop(cases=32)
fn prop_threshold(int x) -> int
    requires (x >= 0 && x <= 100)
    ensures (result == 0)
{
    if (x >= 7) {
        return 1
    }
    return 0
}

fn main() {}
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["fuzz-contracts", src.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "prop_threshold must fail");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let cx = &v["functions"][0]["counterexample"];
    // Shrinker must minimize counterexample down to exact threshold x = 7!
    assert_eq!(cx["args"]["x"], 7, "expected shrunk x=7, got {cx}");
    let tok = cx["replay_token"].as_str().unwrap();
    assert!(tok.starts_with("sn-replay-v1:prop_threshold:"), "bad token: {tok}");

    // Replay the exact token and confirm it reproduces FAIL with x = 7
    let rep = Command::new(snc_bin())
        .args(["fuzz-contracts", src.to_str().unwrap(), "--replay", tok, "--json"])
        .output()
        .unwrap();
    assert!(!rep.status.success(), "replayed counterexample must fail");
    let rv: serde_json::Value = serde_json::from_slice(&rep.stdout).unwrap();
    assert_eq!(rv["functions"][0]["status"], "failed");
    assert_eq!(rv["functions"][0]["counterexample"]["args"]["x"], 7);

    // Malformed replay token must be rejected cleanly
    let bad = Command::new(snc_bin())
        .args(["fuzz-contracts", src.to_str().unwrap(), "--replay", "bogus-token"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("malformed replay token"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn errdefer_rejected_in_non_error_fn_and_own_overwrite_drops() {
    let dir = tmp_dir("errdefer_and_own");

    // 1. errdefer in non-error function must fail typecheck
    let bad = dir.join("bad_errdefer.sn");
    std::fs::write(
        &bad,
        r#"fn not_fallible() -> int {
    errdefer {
        print("never")
    }
    return 1
}
fn main() { print(not_fallible()) }
"#,
    )
    .unwrap();
    let bad_out = Command::new(snc_bin())
        .args([bad.to_str().unwrap(), "-o", dir.join("bad_err").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!bad_out.status.success());
    let err_str = String::from_utf8_lossy(&bad_out.stderr);
    assert!(
        err_str.contains("errdefer is only valid inside a function whose return type includes 'error'"),
        "unexpected stderr: {err_str}"
    );

    // 2. own<Bp> overwrite-drop invokes drop() on overwritten value before scope exit
    let own_src = dir.join("own_overwrite.sn");
    let own_bin = dir.join("own_overwrite");
    std::fs::write(
        &own_src,
        r#"blueprint Res {
    open int id
    open fn drop() {
        print("drop:{self.id}")
    }
}

fn work() {
    new Res r1(1)
    own<Res> h = r1
    new Res r2(2)
    h = r2
    print("after_overwrite")
}

fn main() {
    work()
}
"#,
    )
    .unwrap();
    let ok_build = Command::new(snc_bin())
        .args([own_src.to_str().unwrap(), "-o", own_bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        ok_build.status.success(),
        "own overwrite build failed:\n{}",
        String::from_utf8_lossy(&ok_build.stderr)
    );
    let run = Command::new(&own_bin).output().unwrap();
    assert!(run.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "drop:1\nafter_overwrite\ndrop:2\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn chronicle_else_ifs_and_caps_unification_caught() {
    let dir = tmp_dir("chronicle_else_if");
    let src = dir.join("sneaky.sn");
    std::fs::write(
        &src,
        r#"@pure
fn sneaky(int x) -> int {
    if (x == 1) {
        return 1
    } else if (x == 2) {
        str _ = file_read("secret.txt")
        return 2
    } else {
        return 3
    }
}
fn main() { print(sneaky(1)) }
"#,
    )
    .unwrap();
    let out = Command::new(snc_bin())
        .args(["llm-dump", src.to_str().unwrap(), "--no-catalog", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("E1506"),
        "expected Chronicle purity violation on file_read inside else-if:\n{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_and_verify_json_parity_and_real_receipt_sha256() {
    let dir = tmp_dir("json_and_receipt");
    let tfile = dir.join("basic_test.sn");
    let receipt = dir.join("receipt.txt");
    std::fs::write(
        &tfile,
        "fn main() {\n    int x = 2 + 2\n    if (x != 4) { os_exit(1) }\n}\n",
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args([
            "test",
            "--root",
            dir.to_str().unwrap(),
            "--json",
            "--emit-receipt",
            receipt.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "snc test --json failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["passed"], 1);
    assert_eq!(v["failed"], 0);

    let rtxt = std::fs::read_to_string(&receipt).unwrap();
    assert!(!rtxt.contains("source_sha256=*"), "receipt must not use wildcard:\n{rtxt}");
    assert!(rtxt.contains("source_sha256="), "receipt missing source_sha256:\n{rtxt}");

    // snc verify --json on file without sn.proof.toml returns valid JSON error payload
    let ver = Command::new(snc_bin())
        .args(["verify", tfile.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    let vv: serde_json::Value = serde_json::from_slice(&ver.stdout).unwrap();
    assert!(vv.get("ok").is_some(), "verify --json must emit JSON object: {vv}");
    let _ = std::fs::remove_dir_all(&dir);
}
