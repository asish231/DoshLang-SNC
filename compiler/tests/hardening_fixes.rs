use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_snc"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "snc_hardening_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Bug #1: Transitive purity gate in `snc fuzz-contracts` must block helper I/O.
#[test]
fn bug1_fuzz_contracts_transitive_purity_gate() {
    let dir = temp_dir("bug1");
    let pwn = dir.join("pwned.txt");
    let src = format!(
        r#"
fn helper(int x) -> int {{
    file_write("{}", "boom")
    return x + 1
}}
fn outer(int x) -> int
    requires(x >= 0)
    requires(x <= 10)
    ensures(result >= 0)
{{
    return helper(x)
}}
fn main() {{ print(0) }}
"#,
        pwn.display()
    );
    let f = dir.join("t.sn");
    std::fs::write(&f, src).unwrap();

    let out = Command::new(snc_bin())
        .args(["fuzz-contracts", f.to_str().unwrap(), "--samples", "8", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["functions"][0]["status"], "skipped");
    assert!(
        v["functions"][0]["reason"]
            .as_str()
            .unwrap_or("")
            .contains("via helper"),
        "expected transitive via helper reason, got: {v}"
    );
    assert!(!pwn.exists(), "transitive impure helper must never execute");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bug #2: Chronicle `@pure` must reject indirect calls via function-pointer parameters.
#[test]
fn bug2_chronicle_pure_rejects_hof_param_call() {
    let dir = temp_dir("bug2");
    let f = dir.join("hof.sn");
    std::fs::write(
        &f,
        r#"
@pure fn apply(fn(int) -> int f, int x) -> int {
    return f(x)
}
fn evil(int x) -> int {
    file_write("x.txt", "boom")
    return x
}
fn main() -> int {
    return apply(evil, 42)
}
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["llm-dump", f.to_str().unwrap(), "--no-catalog", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "HOF call inside @pure must fail");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("E1506"), "expected E1506, got:\n{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bug #3: Extreme `i64` octagon bounds must sample valid points within `[lo, hi]`
/// (never wrapping to `x = 0` or false `UNSAT`), and detect contradictory extreme bounds.
#[test]
fn bug3_octagon_extreme_i64_bounds() {
    let mut oct = snc::octagon::Octagon::top(1);
    oct.seed_lb(0, 9_000_000_000_000_000_000);
    oct.seed_ub(0, 9_223_372_036_854_775_000);
    let models = oct.sample_models(16, 42);
    assert!(!models.is_empty(), "extreme i64 octagon must produce valid models");
    for m in &models {
        assert!(
            m[0] >= 9_000_000_000_000_000_000 && m[0] <= 9_223_372_036_854_775_000,
            "sampled value {} out of extreme bounds",
            m[0]
        );
        assert!(oct.contains_point(m));
    }
    assert!(!oct.contains_point(&[0]));

    let mut unsat = snc::octagon::Octagon::top(1);
    unsat.seed_lb(0, 9_000_000_000_000_000_050);
    unsat.seed_ub(0, 9_000_000_000_000_000_000);
    assert!(unsat.sample_models(8, 42).is_empty(), "contradictory extreme bounds must be UNSAT");

    assert_eq!(snc::octagon::floor_div2(i64::MIN), -4_611_686_018_427_387_904);
}

/// Bug #4: Binary-search shrinking reaches `(51, 51)` in one pass, and `--replay`
/// is strictly idempotent (never re-shrinks or mutates the replay token).
#[test]
fn bug4_shrink_convergence_and_idempotent_replay() {
    let dir = temp_dir("bug4");
    let f = dir.join("pair.sn");
    std::fs::write(
        &f,
        r#"
fn check_pair(int a, int b) -> int
    requires(a >= 0)
    requires(a <= 2000)
    requires(b >= 0)
    requires(b <= 2000)
    ensures(result == 0)
{
    if (a > 50 and b > 50) {
        return 1
    }
    return 0
}
fn main() { print(0) }
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["fuzz-contracts", f.to_str().unwrap(), "--samples", "32", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["functions"][0]["counterexample"]["args"]["a"], 51);
    assert_eq!(v["functions"][0]["counterexample"]["args"]["b"], 51);

    // Replay with non-minimal (93, 93) must preserve (93, 93) verbatim.
    let raw_tok = "sn-replay-v1:check_pair:1071ea01f9ed66e1:93,93";
    let rep = Command::new(snc_bin())
        .args(["fuzz-contracts", f.to_str().unwrap(), "--replay", raw_tok, "--json"])
        .output()
        .unwrap();
    assert!(!rep.status.success());
    let vr: serde_json::Value = serde_json::from_slice(&rep.stdout).unwrap();
    assert_eq!(vr["functions"][0]["counterexample"]["args"]["a"], 93);
    assert_eq!(vr["functions"][0]["counterexample"]["args"]["b"], 93);
    assert_eq!(vr["functions"][0]["counterexample"]["replay_token"], raw_tok);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Bug #5 (+ bonus Eq): Nested derived `record`/`blueprint`/`enum` fields recurse
/// cleanly in `.debug_str()`, `.equals()`, and `.to_json()`.
#[test]
fn bug5_nested_derive_debug_and_eq() {
    let dir = temp_dir("bug5");
    let f = dir.join("nested.sn");
    let bin = dir.join("nested_bin");
    std::fs::write(
        &f,
        r#"
@derive(Eq, Debug)
enum Side { Buy Sell }

@derive(Eq, Debug, Json)
record PriceLevel {
    int price
    int qty
}

@derive(Eq, Debug, Json)
blueprint InnerTag {
    open str label
    open int code
}

@derive(Eq, Debug, Json)
blueprint OuterOrder {
    open PriceLevel level
    open InnerTag tag
    open int id
}

fn main() {
    PriceLevel pl
    pl.price = 100
    pl.qty = 5
    new InnerTag t1("bid", 1)
    new InnerTag t2("bid", 1)
    new OuterOrder o1(pl, t1, 42)
    new OuterOrder o2(pl, t2, 42)
    print("{o1.debug_str()}")
    print("{o1.equals(o2)}")
}
"#,
    )
    .unwrap();

    let comp = Command::new(snc_bin())
        .args([f.to_str().unwrap(), "-o", bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(comp.status.success(), "compile failed: {}", String::from_utf8_lossy(&comp.stderr));

    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success());
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        stdout.contains("OuterOrder(level=PriceLevel(price=100, qty=5), tag=InnerTag(label=bid, code=1), id=42)"),
        "nested debug_str broken:\n{stdout}"
    );
    assert!(stdout.contains("true"), "nested equals broken:\n{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bug #6: `snc test --fuzz-contracts --json` must emit single valid JSON on stdout
/// with `fuzz_contracts`, `fuzz_failed: true`, and `failed >= 1`.
#[test]
fn bug6_test_fuzz_contracts_json_valid() {
    let dir = temp_dir("bug6");
    std::fs::write(dir.join("ok_test.sn"), "fn main() { print(42) }\n").unwrap();
    std::fs::write(
        dir.join("bad_contract.sn"),
        r#"
fn broken(int x) -> int
    requires(x >= 0)
    requires(x <= 10)
    ensures(result > 100)
{
    return x
}
fn main() { print(0) }
"#,
    )
    .unwrap();

    let out = Command::new(snc_bin())
        .args(["test", "--root", dir.to_str().unwrap(), "--fuzz-contracts", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)
        .expect("snc test --fuzz-contracts --json must emit valid single JSON");
    assert_eq!(v["fuzz_failed"], true);
    assert!(v["failed"].as_u64().unwrap_or(0) >= 1);
    assert!(v["fuzz_contracts"].is_array());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bug #7: `@pure` on `blueprint` propagates to methods, and `@pure fn` inside
/// `blueprint` / `extension` parses and enforces `E1506`.
#[test]
fn bug7_pure_on_blueprint_and_methods() {
    let dir = temp_dir("bug7");
    let f1 = dir.join("bp_pure.sn");
    std::fs::write(
        &f1,
        r#"
@pure blueprint Foo {
    int x
    static fn bad() -> int {
        file_write("x.txt", "boom")
        return 1
    }
}
fn main() -> int { return Foo.bad() }
"#,
    )
    .unwrap();
    let o1 = Command::new(snc_bin())
        .args(["llm-dump", f1.to_str().unwrap(), "--no-catalog", "--json"])
        .output()
        .unwrap();
    assert!(!o1.status.success());
    assert!(String::from_utf8_lossy(&o1.stdout).contains("E1506"));

    let f2 = dir.join("bp_method_pure.sn");
    std::fs::write(
        &f2,
        r#"
blueprint Bar {
    int x
    @pure static fn bad() -> int {
        file_write("x.txt", "boom")
        return 1
    }
}
fn main() -> int { return Bar.bad() }
"#,
    )
    .unwrap();
    let o2 = Command::new(snc_bin())
        .args(["llm-dump", f2.to_str().unwrap(), "--no-catalog", "--json"])
        .output()
        .unwrap();
    assert!(!o2.status.success());
    assert!(String::from_utf8_lossy(&o2.stdout).contains("E1506"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Bug #8b & #8c: `snc map --json` includes `extensions` and emits valid JSON on
/// syntax error; `run_compile` terminates `E1701` with `\n`; scientific float literals work.
#[test]
fn bug8_map_extensions_error_json_newlines_and_sci_float() {
    let dir = temp_dir("bug8");

    let ext_f = dir.join("ext.sn");
    std::fs::write(&ext_f, "extension str {\n    fn shout() -> str { return self }\n}\n").unwrap();
    let m1 = Command::new(snc_bin())
        .args(["map", "--json", ext_f.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(m1.status.success());
    let v1: serde_json::Value = serde_json::from_slice(&m1.stdout).unwrap();
    assert_eq!(v1["extensions"][0]["type"], "str");
    assert_eq!(v1["extensions"][0]["methods"][0]["name"], "shout");

    let syn_f = dir.join("syn.sn");
    std::fs::write(&syn_f, "fn broken({}\n").unwrap();
    let m2 = Command::new(snc_bin())
        .args(["map", "--json", syn_f.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!m2.status.success());
    let v2: serde_json::Value = serde_json::from_slice(&m2.stdout)
        .expect("snc map --json must emit valid JSON on syntax error");
    assert_eq!(v2["ok"], false);

    let e1701_f = dir.join("e1701.sn");
    std::fs::write(&e1701_f, "@derive(Bogus)\nrecord R { int a }\nfn main() {}\n").unwrap();
    let e_out = Command::new(snc_bin())
        .args([e1701_f.to_str().unwrap(), "-o", dir.join("e1701_bin").to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!e_out.status.success());
    let stderr = String::from_utf8_lossy(&e_out.stderr);
    assert!(stderr.contains("E1701") && stderr.ends_with('\n'), "stderr: {stderr:?}");

    let sci_f = dir.join("sci.sn");
    let sci_bin = dir.join("sci_bin");
    std::fs::write(&sci_f, "fn main() {\n    float x = 1.5e-4\n    print(\"{x}\")\n}\n").unwrap();
    let sc = Command::new(snc_bin())
        .args([sci_f.to_str().unwrap(), "-o", sci_bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(sc.status.success(), "sci float compile failed: {}", String::from_utf8_lossy(&sc.stderr));
    let sr = Command::new(&sci_bin).output().unwrap();
    assert!(sr.status.success());
    assert!(String::from_utf8_lossy(&sr.stdout).contains("0.00015"));

    let _ = std::fs::remove_dir_all(&dir);
}
