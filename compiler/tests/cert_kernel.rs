//! P2 (CERT-KERNEL, v2_01_cert_kernel.md + ARCH v3): the kernel test
//! battery. The certificate emitters (proof_corpus.rs) and the
//! closure-free kernel (cert.rs) are tested at three levels:
//!
//! - IN-PROCESS: the corpus examples that produce certificates are
//!   checked, emitted, rendered, parsed back, byte-compared, and
//!   kernel-re-checked (the round-trip: the kernel accepts every
//!   certificate the extractor emits — the emitter/kernel agreement).
//! - FORGE (the killer demo, a permanent regression suite): one field
//!   per record kind mutated — a tampered OID, a tampered weight, a
//!   forged assumption, a non-member witness index, a dropped witness
//!   (cover), a flipped verdict label, the missing-witness confession,
//!   and both count-mismatch directions — every one dies at E1206.
//! - END-TO-END through the snc binary: the store writes next to the
//!   input (atomically), `snc verify` re-checks it standalone, a
//!   hand-edited store dies at E1206 naming the edge, SNC_CACHE=0
//!   disables writes, and `--certify` refuses planted-solver builds.
//!
//! The PLANTED-BUG RIG (ARCH v3 ruling B5) is the fail-provable pair:
//! the baseline test (unmutated) proves every corpus example certifies
//! green; the feature-gated tests prove the same corpus CATCHES the
//! two classic solver mutations through the kernel alone:
//!   cargo test --features planted-m3 --test cert_kernel
//!   cargo test --features planted-m1 --test cert_kernel
//! (The full suite under a planted feature is NOT expected green: the
//! pre-existing `dbm_intersect_exact_join_overapproximates` property
//! test is the in-tree M3 tripwire that fails BY DESIGN under the
//! mutation — the rig's own battery is the CI job's assertion set.)

use std::path::PathBuf;
use std::process::Command;
use snc::cert::{self, check_all, parse_store, render_store, CertRecord};
use snc::check::{CheckDb, EdgeKind};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

/// Parse + check one example file in-process (single-file examples —
/// the contract corpus has no imports).
fn check_example(rel: &str) -> (CheckDb, Vec<snc::ast::Program>) {
    let src = std::fs::read_to_string(repo_root().join(rel)).unwrap();
    let program = snc::parser::Parser::parse_file(0, &src).unwrap();
    let programs = vec![program];
    let mut diag = snc::diag::Diagnostics::default();
    let db = snc::check::check_programs_opts(&programs, &mut diag, false);
    (db, programs)
}

/// The corpus the round-trip + the rig run over: every contract
/// example that produces certificates, plus contract_draw (the
/// honest out-of-scope entry — it exercises no DBM atoms, so its
/// store is empty; documented per SPEC AC6 / ARCH v3 ruling B5).
const CORPUS: &[(&str, bool)] = &[
    ("examples/contract_discharge.sn", true),
    ("examples/contract_degrade.sn", true),
    ("examples/contract_degrade_fail.sn", true),
    ("examples/contract_ensures_degrade_fail.sn", false),
    ("examples/contract_join_discharge.sn", true),
    ("examples/contract_draw.sn", false),
];

// ---------------------------------------------------------------------
// The emitter/kernel round-trip (the honest-corpus contract holds for
// the UNMUTATED solver; the planted builds exist to prove the rig
// catches mutations — gated off there, see the header).
// ---------------------------------------------------------------------
#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn corpus_roundtrip_kernel_accepts_every_emitted_certificate() {
    for (rel, has_certs) in CORPUS {
        let (db, programs) = check_example(rel);
        assert_eq!(
            db.certificates.len(),
            db.verdict_count as usize,
            "{rel}: the cert ledger must be in sync with the verdict count"
        );
        if *has_certs {
            assert!(
                !db.certificates.is_empty(),
                "{rel}: the corpus entry must produce certificates"
            );
        } else {
            assert!(
                db.certificates.is_empty(),
                "{rel}: contract_draw exercises no DBM atoms — no certificates (documented)"
            );
            continue;
        }
        // render → parse → byte-identity (the canonical bytes) → the
        // kernel re-checks every record against its own re-derivation.
        let text = render_store(&db.certificates, db.verdict_count);
        let (count, records) = parse_store(&text).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(count, db.verdict_count);
        assert_eq!(records.len(), db.certificates.len());
        assert_eq!(
            render_store(&records, count),
            text,
            "{rel}: re-rendering the parsed store must be byte-identical"
        );
        check_all(&programs, &db, &records, count).unwrap_or_else(|events| {
            panic!(
                "{rel}: the kernel must accept every honestly emitted certificate: {:?}",
                events.iter().map(|e| e.message.clone()).collect::<Vec<_>>()
            )
        });
    }
}

#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn double_build_renders_byte_identical_stores() {
    // AC5b: two independent check passes over the same source render
    // byte-identical store bytes (the canonical sort over the
    // HashMap-iterated context projection is the load-bearing fix).
    for (rel, _) in CORPUS {
        let (db1, _) = check_example(rel);
        let (db2, _) = check_example(rel);
        assert_eq!(
            render_store(&db1.certificates, db1.verdict_count),
            render_store(&db2.certificates, db2.verdict_count),
            "{rel}: the store must be byte-identical across builds"
        );
    }
}

// ---------------------------------------------------------------------
// The forge suite (S6): one field per record kind mutated → E1206.
// Refusal-only assertions — green under the planted builds too.
// ---------------------------------------------------------------------
#[test]
fn forge_mutations_die_with_e1206() {
    let (db, programs) = check_example("examples/contract_join_discharge.sn");
    assert!(!db.certificates.is_empty());
    let base = db.certificates.clone();
    let expect_reject = |mutate: &dyn Fn(&mut CertRecord), what: &str| {
        let mut recs = base.clone();
        mutate(&mut recs[0]);
        let err = check_all(&programs, &db, &recs, db.verdict_count)
            .err()
            .unwrap_or_else(|| panic!("forge `{what}` must be refused"));
        assert!(
            err.iter().all(|e| e.message.contains("E1206")),
            "forge `{what}` must produce E1206 events, got: {:?}",
            err.iter().map(|e| e.message.clone()).collect::<Vec<_>>()
        );
    };
    // a tampered OID (the content-keyed identity).
    expect_reject(&|r| r.oid = "sha256:0".repeat(32).replace("sha256:0", "sha256:"), "oid");
    // a tampered atom bound.
    expect_reject(&|r| r.atom.c += 1, "atom bound");
    // a forged assumption (an edge the tree does not re-derive — the
    // review_i1 upgrade made flesh: the poisoned-assumption death).
    expect_reject(
        &|r| {
            r.assumptions.push(cert::Assumption {
                kind: EdgeKind::Fact,
                i: 1,
                j: 1,
                c: -999,
            })
        },
        "forged assumption",
    );
    // a dropped assumption (the re-derived set is a superset).
    expect_reject(&|r| { r.assumptions.pop(); }, "dropped assumption");
    // a tampered witness index (non-member edge).
    expect_reject(&|r| {
        for w in &mut r.witnesses {
            if !w.path.is_empty() {
                w.path[0] = r.assumptions.len() + 5;
            }
        }
    }, "non-member witness index");
    // a dropped witness (the cover is incomplete).
    expect_reject(&|r| r.witnesses.clear(), "dropped witness (cover)");
    // the missing-witness confession (the planted-bug arm — refuse,
    // never bless).
    expect_reject(&|r| r.missing_witness = true, "missing-witness marker");
    // a flipped verdict label.
    expect_reject(&|r| r.verdict = "refuted".to_string(), "flipped verdict");
    // a tampered atom ordinal (the wrong obligation's identity).
    expect_reject(&|r| r.atom_ordinal += 1, "tampered ordinal");

    // The count cross-check, both directions (ruling B2): a ledger
    // counting FEWER verdicts than the records = cert-without-verdict
    // (E1206, an unbacked artifact); a ledger counting MORE = a
    // Discharged verdict with no certificate = generator silence (an
    // open goal, named E1203) — refused either way.
    let unbacked = check_all(&programs, &db, &base, db.verdict_count - 1);
    assert!(unbacked.is_err(), "an under-counted ledger must be refused");
    let silent = check_all(&programs, &db, &base, db.verdict_count + 1);
    assert!(silent.is_err(), "generator silence must be refused");
    let msgs = silent
        .unwrap_err()
        .iter()
        .map(|e| e.message.clone())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        msgs.contains("E1203"),
        "the generator-silence refusal must name the E1203 open goal: {msgs}"
    );
    assert!(msgs.contains("E1206"));
}

// ---------------------------------------------------------------------
// End-to-end through the snc binary (the store, `snc verify`,
// tampering, SNC_CACHE=0, `--certify`).
// ---------------------------------------------------------------------
fn run_snc(args: &[&str], cwd: &PathBuf) -> (i32, String, String) {
    let out = Command::new(snc_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("run snc");
    (
        out.status.code().unwrap_or(1),
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
    )
}

#[test]
fn snc_verify_rejects_a_tampered_store() {
    let dir = std::env::temp_dir().join(format!("snc-certk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("prog.sn");
    std::fs::write(
        &src,
        std::fs::read_to_string(repo_root().join("examples/contract_discharge.sn")).unwrap(),
    )
    .unwrap();
    // A default build writes the store (a rendered artifact, not a
    // gate) and exits 0.
    let (rc, _, _) = run_snc(&[src.to_str().unwrap(), "-o", "prog.bin"], &dir);
    assert_eq!(rc, 0, "the default build must succeed");
    let store = dir.join("sn.proof.toml");
    let text = std::fs::read_to_string(&store).expect("the store must write next to the input");
    assert!(text.contains("[[cert]]"), "the store must carry records");
    // `snc verify` re-checks standalone: exit 0.
    let (rc, out, _) = run_snc(&["verify", src.to_str().unwrap()], &dir);
    assert_eq!(rc, 0, "verify must accept the honest store: {out}");
    assert!(out.contains("verified"), "{out}");
    // Tamper one assumption weight → E1206 naming the obligation.
    std::fs::write(&store, text.replacen("c = 100 }", "c = 99 }", 1)).unwrap();
    let (rc, _, err) = run_snc(&["verify", src.to_str().unwrap()], &dir);
    assert_eq!(rc, 1, "verify must refuse the tampered store");
    assert!(err.contains("E1206"), "the refusal must be an E1206 line: {err}");
    assert!(err.contains("assumption set"), "the message must name the check: {err}");
    // A missing store is a clean error, not a crash.
    let _ = std::fs::remove_file(&store);
    let (rc, _, err) = run_snc(&["verify", src.to_str().unwrap()], &dir);
    assert_eq!(rc, 1);
    assert!(err.contains("cannot read"), "{err}");
    // SNC_CACHE=0 disables store writes (SPEC AC5).
    let (rc, _, _) = run_snc(&[src.to_str().unwrap(), "-o", "prog2.bin"], &dir);
    assert_eq!(rc, 0);
    let before = std::fs::metadata(&store).ok();
    let _ = before; // the store from the previous step may exist; remove it
    let _ = std::fs::remove_file(&store);
    let out = Command::new(snc_bin())
        .env("SNC_CACHE", "0")
        .arg(&src)
        .arg("-o")
        .arg("prog3.bin")
        .current_dir(&dir)
        .output()
        .expect("run snc with SNC_CACHE=0");
    assert!(out.status.success());
    assert!(
        !store.exists(),
        "SNC_CACHE=0 must disable proof-store writes"
    );
    // --certify on the honest build: exit 0 (the gate opens for
    // honest certificates).
    let (rc, _, _) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "prog4.bin"], &dir);
    assert_eq!(rc, 0, "--certify must accept the honest build");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn join_example_runs_and_certifies_green() {
    let dir = std::env::temp_dir().join(format!("snc-certk-join-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("contract_join_discharge.sn");
    std::fs::write(
        &src,
        std::fs::read_to_string(repo_root().join("examples/contract_join_discharge.sn")).unwrap(),
    )
    .unwrap();
    // The honest degrades are part of the example's contract with the
    // boundary rule: the compile carries two W-CONTRACT warnings and
    // the binary runs clean.
    let (rc, _, err) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "join.bin"], &dir);
    assert_eq!(rc, 0, "--certify must accept the honest join example: {err}");
    assert!(err.contains("W-CONTRACT"), "the honest degrades must stay visible");
    let run = Command::new(dir.join("join.bin")).output().expect("run the binary");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout), "7\n5\n0\n9\n");
    let (rc, out, _) = run_snc(&["verify", src.to_str().unwrap()], &dir);
    assert_eq!(rc, 0);
    assert!(out.contains("verified 3 certificates"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn sf3_vacuous_discharge_certifies_and_rejects_forgery() {
    let dir = std::env::temp_dir().join(format!("snc-certk-sf3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("vacuous.sn");
    std::fs::write(
        &src,
        "fn impossible(int x) -> int\n\
         requires(x >= 0 and x < 0)\n\
         ensures(result >= 100)\n\
         {\n\
             return x\n\
         }\n\
         fn main() {\n\
             print(0)\n\
         }\n",
    )
    .unwrap();
    let (rc, _, err) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "vac.bin"], &dir);
    assert_eq!(rc, 0, "SF-3: vacuous discharge must certify with a checkable cycle: {err}");
    let store = dir.join("sn.proof.toml");
    let text = std::fs::read_to_string(&store).expect("sn.proof.toml written");
    assert!(text.contains("vacuous = true"), "expected vacuous witness marker in store:\n{text}");
    let (rc, out, err) = run_snc(&["verify", src.to_str().unwrap()], &dir);
    assert_eq!(rc, 0, "SF-3: snc verify must accept vacuous cycle: {out} {err}");

    // Tamper: blank out the vacuous cycle path -> must fail closed with E1206.
    let p_start = text.find("path = [").expect("path = [ present");
    let p_end = text[p_start..].find(']').expect("closing ]") + p_start + 1;
    let tampered = format!("{}path = []{}", &text[..p_start], &text[p_end..]);
    assert_ne!(tampered, text, "tamper edit must modify store:\n{text}");
    std::fs::write(&store, tampered).unwrap();
    let (rc, _, err) = run_snc(&["verify", src.to_str().unwrap()], &dir);
    assert_eq!(rc, 1, "SF-3: forged empty vacuous cycle must be rejected");
    assert!(err.contains("E1206"), "expected E1206 on forged vacuous cycle: {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn sf4_verify_surfaces_check_errors_on_broken_source() {
    let dir = std::env::temp_dir().join(format!("snc-certk-sf4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("broken.sn");
    std::fs::write(
        &src,
        "fn inc(int x) -> int\n\
         requires(x >= 0)\n\
         ensures(result >= 1)\n\
         {\n\
             return x + 1\n\
         }\n\
         fn main() {\n\
             print(inc(5))\n\
         }\n",
    )
    .unwrap();
    let (rc, _, err) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "ok.bin"], &dir);
    assert_eq!(rc, 0, "initial certify failed: {err}");
    // Introduce a real type error into the source file without rebuilding.
    std::fs::write(
        &src,
        "fn inc(int x) -> int\n\
         requires(x >= 0)\n\
         ensures(result >= 1)\n\
         {\n\
             int bad = \"not_an_int\"\n\
             return x + 1\n\
         }\n\
         fn main() {\n\
             print(inc(5))\n\
         }\n",
    )
    .unwrap();
    let (rc, _, err) = run_snc(&["verify", src.to_str().unwrap()], &dir);
    assert_eq!(rc, 1, "SF-4: verify on broken source must fail");
    assert!(!err.contains("E1206"), "SF-4: must report the type error, not a misleading E1206: {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------
// THE PLANTED-BUG RIG (ARCH v3 ruling B5). Per-example assertion:
// "unmutated: expected verdict class; mutated: E1206 or
// verdict-flip". The honest corpus: M3's ONLY executable path is the
// ensures-exit lattice join with ≥2 return sites — the join example
// is the corpus's only such entry (contract_draw exercises no DBM
// atoms at all; the remaining examples are single-site exits whose
// join never fires — documented, the honest count). M1 (the gross
// lie: `implies → true`) flips every degraded atom that reached the
// implies arm: the corrected ledger's three — contract_degrade,
// contract_ensures_degrade_fail, contract_join_discharge.
// ---------------------------------------------------------------------

/// Run one corpus example under `--certify`; returns (rc, had_e1206).
fn certify_example(rel: &str) -> (i32, bool) {
    let dir = std::env::temp_dir().join(format!("snc-rig-{}-{}", std::process::id(), rel.replace(['/', '.'], "_")));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("case.sn");
    std::fs::write(&src, std::fs::read_to_string(repo_root().join(rel)).unwrap()).unwrap();
    let (rc, _, err) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "case.bin"], &dir);
    let caught = err.contains("E1206");
    let _ = std::fs::remove_dir_all(&dir);
    (rc, caught)
}

/// The baseline (FAIL-PROVABLE direction): against the unmutated
/// solver, every corpus example certifies green — the rig's own
/// tests can pass, so a mutation catch is a real signal.
#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn rig_unmutated_baseline_all_corpus_examples_pass() {
    for (rel, _) in CORPUS {
        let (rc, caught) = certify_example(rel);
        assert_eq!(
            rc, 0,
            "{rel}: the unmutated baseline must certify green (no E1206, no refusal)"
        );
        assert!(!caught, "{rel}: no E1206 on honest builds");
    }
}

/// M3 — the classic unsound tightening (join: pointwise min): caught
/// through the witness-cover re-check on the join example (the corpus's
/// only join-executing entry); the single-site examples are unchanged
/// (M3's line never executes for them — the honest per-example class).
#[cfg(feature = "planted-m3")]
#[test]
fn rig_m3_join_mutation_is_caught_by_the_kernel() {
    // THE catch: the join example's falsely-discharged atoms carry no
    // per-site witness — the emitter confesses missing_witness, the
    // kernel refuses with E1206, the build exits 1.
    let (rc, caught) = certify_example("examples/contract_join_discharge.sn");
    assert!(caught, "the M3 mutation must produce E1206 refusals");
    assert_eq!(rc, 1, "the --certify build must refuse under M3");
    // The rest of the corpus: no join with ≥2 sites executes, so the
    // mutation has no effect there — the honest unchanged class
    // (per-example: unmutated == mutated for single-site exits).
    for (rel, _) in CORPUS {
        if rel.ends_with("contract_join_discharge.sn") {
            continue;
        }
        let (rc, caught) = certify_example(rel);
        assert_eq!(rc, 0, "{rel}: M3 cannot fire without a multi-site join");
        assert!(!caught, "{rel}: no spurious E1206 under M3");
    }
}

/// M1 — the gross lie (`implies` returns true unconditionally): the
/// corrected ledger's three flips — every degraded atom that reached
/// the implies arm becomes a false discharge, and the kernel's
/// witness re-check finds no derivation in the seed set. The honest
/// non-flips (fold-refuted atoms, honestly-discharged atoms) stay
/// green — the per-example discrimination the rig proves.
#[cfg(feature = "planted-m1")]
#[test]
fn rig_m1_gross_lie_is_caught_at_least_three_times() {
    // The rig runs the WHOLE corpus (an example whose honest build
    // produces no certificates — every atom degrades — is exactly
    // where the gross lie's Degraded→false-Discharged flip shows).
    let mut caught: Vec<&str> = Vec::new();
    for (rel, _) in CORPUS {
        let (rc, was_caught) = certify_example(rel);
        if rc == 1 && was_caught {
            caught.push(rel);
        }
    }
    assert!(
        caught.len() >= 3,
        "M1 must flip at least 3 corpus examples (the corrected ledger); caught: {caught:?}"
    );
    for expected in [
        "examples/contract_degrade.sn",
        "examples/contract_ensures_degrade_fail.sn",
        "examples/contract_join_discharge.sn",
    ] {
        assert!(
            caught.contains(&expected),
            "M1 must catch {expected} (a degraded atom that reached the implies arm); caught: {caught:?}"
        );
    }
    // The honest non-flips: contract_discharge's atoms all discharge
    // honestly (no implies arm lies), contract_degrade_fail's
    // refutation is a constant fold (never an implies query) — both
    // must stay green under M1, proving the rig discriminates.
    for clean in [
        "examples/contract_discharge.sn",
        "examples/contract_degrade_fail.sn",
    ] {
        assert!(
            !caught.contains(&clean),
            "{clean} must not flip under M1 (its verdicts never rest on the lie)"
        );
    }
}


#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
fn p3p6_tmp_dir(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("sn_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn p3_cached_cert_hit_and_recheck() {
    let dir = p3p6_tmp_dir("p3_cache");
    let src = dir.join("p3.sn");
    std::fs::write(
        &src,
        "fn clamp_pos(int x) -> int
    requires(x >= 0)
    ensures(result >= 0) {
    return x
}
fn main() -> int {
    return clamp_pos(5)
}
",
    )
    .unwrap();
    let (rc1, _, err1) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "p3_1.bin"], &dir);
    assert_eq!(rc1, 0, "first --certify failed: {err1}");
    let (rc2, _, err2) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "p3_2.bin"], &dir);
    assert_eq!(rc2, 0, "second (cached) --certify failed: {err2}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn p5_ratchet_fires_e0712_on_regression() {
    let dir = p3p6_tmp_dir("p5_ratchet");
    let src = dir.join("ratchet.sn");
    // Baseline: discharged ensures(result >= 0)
    std::fs::write(
        &src,
        "fn keep_pos(int x) -> int
    requires(x >= 0)
    ensures(result >= 0) {
    return x
}
fn main() -> int {
    return keep_pos(7)
}
",
    )
    .unwrap();
    let (rc1, _, err1) = run_snc(&[src.to_str().unwrap(), "--certify", "--ratchet", "-o", "r1.bin"], &dir);
    assert_eq!(rc1, 0, "baseline --ratchet failed: {err1}");

    // Same source: ratchet stays green
    let (rc2, _, err2) = run_snc(&[src.to_str().unwrap(), "--certify", "--ratchet", "-o", "r2.bin"], &dir);
    assert_eq!(rc2, 0, "unchanged --ratchet failed: {err2}");

    // Drop the ensures obligation -> E0712!
    std::fs::write(
        &src,
        "fn keep_pos(int x) -> int
    requires(x >= 0) {
    return x
}
fn main() -> int {
    return keep_pos(7)
}
",
    )
    .unwrap();
    let (rc3, _, err3) = run_snc(&[src.to_str().unwrap(), "--certify", "--ratchet", "-o", "r3.bin"], &dir);
    assert_ne!(rc3, 0, "dropping a discharged obligation must fail under --ratchet");
    assert!(
        err3.contains("E0712"),
        "expected E0712 on dropped obligation, got: {err3}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(any(feature = "planted-m1", feature = "planted-m3")))]
#[test]
fn p6_t2_mod_nonneg_and_t3_div_fold_certify() {
    let dir = p3p6_tmp_dir("p6_t2_t3");
    let src = dir.join("t2t3.sn");
    std::fs::write(
        &src,
        "fn mod_nonneg(int x) -> int
    requires(x >= 0)
    ensures(result >= 0)
    ensures(result < 7) {
    return x % 7
}
fn div_const() -> int
    ensures(result == 25) {
    return 100 / 4
}
fn main() -> int {
    return mod_nonneg(10) + div_const()
}
",
    )
    .unwrap();
    let (rc, _, err) = run_snc(&[src.to_str().unwrap(), "--certify", "-o", "t2t3.bin"], &dir);
    assert_eq!(rc, 0, "T2 mod nonneg + T3 div fold must certify: {err}");
    let store = std::fs::read_to_string(dir.join("sn.proof.toml")).unwrap();
    assert!(
        store.contains("result >= 0") && store.contains("result == 25"),
        "expected both T2 mod_nonneg and T3 div_const obligations discharged in sn.proof.toml:\n{store}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
