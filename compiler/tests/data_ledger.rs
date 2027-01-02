//! Integration tests for Track #7: Data Ledger v2 — Schema Epoch Evolution,
//! Graph Reachability & Total Migration Verifier (`E1601`, `E1602`, `E1613`, `E1615`).

use std::path::PathBuf;
use std::process::Command;

use snc::check::check_programs;
use snc::data_ledger::{compute_structural_fingerprint, verify_programs, DataLedger};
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

fn verify_with_baseline(src: &str, baseline: Option<&DataLedger>) -> Vec<String> {
    let prog = Parser::parse_file(0, src).expect("parse src");
    let mut diag = Diagnostics::default();
    verify_programs(&[prog], baseline, &mut diag);
    diag.errors.iter().map(|e| e.message.clone()).collect()
}

#[test]
fn data_ledger_e1601_silent_mutation_without_epoch_bump() {
    let v1_src = r#"
@epoch(family = "User", version = 1)
record UserV1 {
    int id
    str name
}
"#;
    let p1 = Parser::parse_file(0, v1_src).expect("parse v1");
    let baseline = DataLedger::mint(&[p1]);
    assert_eq!(baseline.entries.len(), 1);

    // 1. Clean verify against baseline -> 0 errors
    let errs_clean = verify_with_baseline(v1_src, Some(&baseline));
    assert!(errs_clean.is_empty(), "expected 0 errors, got: {errs_clean:?}");

    // 2. Silently add `str email` to UserV1 without bumping version -> E1601 with diff!
    let mutated_same_epoch = r#"
@epoch(family = "User", version = 1)
record UserV1 {
    int id
    str name
    str email
}
"#;
    let errs_mut = verify_with_baseline(mutated_same_epoch, Some(&baseline));
    assert_eq!(errs_mut.len(), 1, "expected 1 E1601 error, got: {errs_mut:?}");
    assert!(
        errs_mut[0].contains("E1601") && errs_mut[0].contains("+email:str"),
        "expected E1601 with '+email:str' diff, got: {}",
        errs_mut[0]
    );

    // 3. Inline @epoch pin mismatch -> E1601
    let bad_inline_pin = r#"
@epoch(family = "User", version = 1, pin = "sha256:0000000000000000000000000000000000000000000000000000000000000000")
record UserV1 {
    int id
    str name
}
"#;
    let (errs_pin, _) = check_src(bad_inline_pin);
    assert!(
        errs_pin.iter().any(|e| e.contains("E1601")),
        "expected E1601 on inline pin mismatch, got: {errs_pin:?}"
    );
}

#[test]
fn data_ledger_e1602_non_total_migrations() {
    let src = r#"
@epoch(family = "Item", version = 1)
record ItemV1 {
    int id
    int denom
}

@epoch(family = "Item", version = 2)
record ItemV2 {
    int id
    int scaled
}

@migrate(from = "ItemV1", to = "ItemV2")
fn bad_missing_return(ItemV1 old) -> ItemV2 {
    if (old.id > 0) {
        ItemV2 out
        out.id = old.id
        out.scaled = old.denom
        return out
    }
}

@migrate(from = "ItemV1", to = "ItemV2")
fn bad_while_loop(ItemV1 old) -> ItemV2 {
    int x = old.id
    while (x > 0) {
        x = x - 1
    }
    ItemV2 out
    out.id = x
    out.scaled = 1
    return out
}

@migrate(from = "ItemV1", to = "ItemV2")
fn bad_var_div(ItemV1 old) -> ItemV2 {
    int s = old.id / old.denom
    ItemV2 out
    out.id = old.id
    out.scaled = s
    return out
}

@migrate(from = "ItemV1", to = "ItemV2")
fn good_total_branching(ItemV1 old) -> ItemV2 {
    if (old.id > 0) {
        ItemV2 out
        out.id = old.id
        out.scaled = old.id / 2
        return out
    } else {
        ItemV2 out
        out.id = 0
        out.scaled = 0
        return out
    }
}
"#;
    let (errs, _) = check_src(src);
    let e1602: Vec<&String> = errs.iter().filter(|e| e.contains("E1602")).collect();
    assert_eq!(
        e1602.len(),
        3,
        "expected exactly 3 E1602 errors (missing return, while loop, var div), got: {errs:?}"
    );
    assert!(e1602.iter().any(|e| e.contains("bad_missing_return")));
    assert!(e1602.iter().any(|e| e.contains("bad_while_loop")));
    assert!(e1602.iter().any(|e| e.contains("bad_var_div")));
    assert!(
        !errs.iter().any(|e| e.contains("good_total_branching")),
        "good_total_branching must pass cleanly, got: {errs:?}"
    );
}

#[test]
fn data_ledger_e1613_orphan_epoch_and_multi_hop_reachability() {
    // 1. Multi-hop chain v1 -> v2 -> v3 passes with 0 errors
    let connected_chain = r#"
@epoch(family = "Acct", version = 1)
record AcctV1 {
    int id
}

@epoch(family = "Acct", version = 2)
record AcctV2 {
    int id
    int balance
}

@epoch(family = "Acct", version = 3)
record AcctV3 {
    int id
    int balance
    bool active
}

@migrate(from = "AcctV1", to = "AcctV2")
fn m12(AcctV1 a) -> AcctV2 {
    AcctV2 out
    out.id = a.id
    out.balance = 0
    return out
}

@migrate(from = "AcctV2", to = "AcctV3")
fn m23(AcctV2 a) -> AcctV3 {
    AcctV3 out
    out.id = a.id
    out.balance = a.balance
    out.active = true
    return out
}
"#;
    let (errs_ok, _) = check_src(connected_chain);
    assert!(
        errs_ok.is_empty(),
        "expected 0 errors for connected 3-epoch chain, got: {errs_ok:?}"
    );

    // 2. Missing v1 -> v2 leaves AcctV1 orphaned (E1613)
    let orphan_v1 = r#"
@epoch(family = "Acct", version = 1)
record AcctV1 {
    int id
}

@epoch(family = "Acct", version = 2)
record AcctV2 {
    int id
    int balance
}

@epoch(family = "Acct", version = 3)
record AcctV3 {
    int id
    int balance
    bool active
}

@migrate(from = "AcctV2", to = "AcctV3")
fn m23(AcctV2 a) -> AcctV3 {
    AcctV3 out
    out.id = a.id
    out.balance = a.balance
    out.active = true
    return out
}
"#;
    let (errs_orphan, _) = check_src(orphan_v1);
    let e1613: Vec<&String> = errs_orphan.iter().filter(|e| e.contains("E1613")).collect();
    assert_eq!(e1613.len(), 1, "expected 1 E1613 for AcctV1, got: {errs_orphan:?}");
    assert!(
        e1613[0].contains("Acct@v1") && e1613[0].contains("AcctV1"),
        "unexpected E1613 message: {}",
        e1613[0]
    );
}

#[test]
fn data_ledger_e1615_boundary_refusal_both_fingerprints_and_diff() {
    let old_fields = vec![("id".into(), "i64".into()), ("cents".into(), "i64".into())];
    let new_fields = vec![
        ("id".into(), "i64".into()),
        ("cents".into(), "i64".into()),
        ("currency".into(), "str".into()),
    ];
    let (_, old_sha) = compute_structural_fingerprint(false, &old_fields);
    let (_, new_sha) = compute_structural_fingerprint(false, &new_fields);

    let src = format!(
        r#"
@epoch(family = "Order", version = 2)
record OrderV2 {{
    int id
    int cents
    str currency
}}

@schema_boundary(record = "OrderV2", expected = "sha256:{new_sha}")
fn wire_ok(OrderV2 o) -> int {{
    return o.cents
}}

@schema_boundary(record = "OrderV2", expected = "sha256:{old_sha}", expected_fields = "id:i64,cents:i64")
fn wire_stale(OrderV2 o) -> int {{
    return o.cents
}}
"#
    );
    let (errs, _) = check_src(&src);
    let e1615: Vec<&String> = errs.iter().filter(|e| e.contains("E1615")).collect();
    assert_eq!(e1615.len(), 1, "expected 1 E1615 on wire_stale, got: {errs:?}");
    assert!(
        e1615[0].contains(&old_sha)
            && e1615[0].contains(&new_sha)
            && e1615[0].contains("+currency:str"),
        "expected E1615 with both fingerprints and '+currency:str' diff, got: {}",
        e1615[0]
    );
    assert!(
        !errs.iter().any(|e| e.contains("wire_ok")),
        "wire_ok should pass cleanly, got: {errs:?}"
    );
}

#[test]
fn data_ledger_end_to_end_env_baseline_compile_and_run() {
    let snc_bin = PathBuf::from(env!("CARGO_BIN_EXE_snc"));
    let tmp = std::env::temp_dir().join(format!("sn_data_ledger_e2e_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);

    let sn_path = tmp.join("ledger_v2.sn");
    let baseline_path = tmp.join("ledger_v2.sn.data");
    let bad_baseline_path = tmp.join("ledger_v2_tampered.sn.data");
    let bin_path = tmp.join("ledger_v2_bin");

    let v2_fields = vec![("id".into(), "i64".into()), ("bonus".into(), "i64".into())];
    let (_, v2_sha) = compute_structural_fingerprint(false, &v2_fields);

    let src = format!(
        r#"
@epoch(family = "Player", version = 1)
record PlayerV1 {{
    int id
}}

@epoch(family = "Player", version = 2)
record PlayerV2 {{
    int id
    int bonus
}}

@migrate(from = "PlayerV1", to = "PlayerV2")
fn upgrade_player(PlayerV1 p) -> PlayerV2 {{
    PlayerV2 out
    out.id = p.id
    out.bonus = 7
    return out
}}

@schema_boundary(record = "PlayerV2", expected = "sha256:{v2_sha}")
fn score_player(PlayerV2 p) -> int {{
    return p.id + p.bonus
}}

fn main() {{
    PlayerV1 p1
    p1.id = 100
    PlayerV2 p2 = upgrade_player(p1)
    print(score_player(p2))
}}
"#
    );
    std::fs::write(&sn_path, &src).expect("write sn");

    let prog = Parser::parse_file(0, &src).expect("parse e2e");
    let ledger = DataLedger::mint(&[prog]);
    let rendered = ledger.render();
    std::fs::write(&baseline_path, &rendered).expect("write baseline");

    // 1. Compile & run with valid SN_DATA_LEDGER_BASELINE -> prints 107
    let compile = Command::new(&snc_bin)
        .env("SN_DATA_LEDGER_BASELINE", &baseline_path)
        .arg(&sn_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile");
    assert!(
        compile.status.success(),
        "expected snc compile with valid data ledger to succeed.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run binary");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "107");

    // 2. Tamper baseline ledger on unchanged rebuild -> bypasses .deps cache and fails E1615!
    let tampered = rendered.replace("bonus:i64", "bonus:str");
    std::fs::write(&bad_baseline_path, &tampered).expect("write tampered");
    let compile_tampered = Command::new(&snc_bin)
        .env("SN_DATA_LEDGER_BASELINE", &bad_baseline_path)
        .arg(&sn_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("run snc compile with tampered ledger");
    assert!(!compile_tampered.status.success());
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&compile_tampered.stdout),
        String::from_utf8_lossy(&compile_tampered.stderr)
    );
    assert!(
        combined.contains("E1615"),
        "expected E1615 on tampered data ledger, got: {combined}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
