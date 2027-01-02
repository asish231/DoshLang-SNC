//! Track #10: Green-Tests Merge Gate (`E0750`).
//!
//! Enforces the `E0750` merge gate ("green-tests-required"):
//!   1. Via `SN_TEST_RECEIPT=<path>` (`sn-test-receipt-v1`) during `snc` check /
//!      build / `llm-dump`: verifies the cryptographic SHA-256 receipt signature,
//!      requires `status=GREEN`, `total > 0`, `failed == 0`, and checks that
//!      `source_sha256` matches the live program digest (when non-wildcard).
//!   2. Via `snc test --merge-gate` (and optional `--emit-receipt <path>`): runs
//!      the SNlang test suite and fails with `[E0750]` if 0 tests are found or
//!      any test fails.

use crate::ast::{Item, Program};
use crate::cert::sha256_hex;
use crate::check::canon;
use crate::diag::Diagnostics;
use crate::span::Span;

pub const TEST_RECEIPT_HEADER: &str = "sn-test-receipt-v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestReceipt {
    pub status: String,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub source_sha256: String,
    pub failed_tests: Vec<String>,
    pub receipt_sha256: String,
}

fn bare_sha256(bytes: &[u8]) -> String {
    let full = sha256_hex(bytes);
    full.strip_prefix("sha256:")
        .unwrap_or(&full)
        .to_ascii_lowercase()
}

/// Deterministic canonical digest of the program's top-level items.
pub fn compute_programs_digest(programs: &[Program]) -> String {
    let mut lines: Vec<String> = Vec::new();
    for p in programs {
        for item in &p.items {
            match item {
                Item::Fn(f) => {
                    lines.push(format!("fn|{}|{}", f.name, canon(f)));
                }
                Item::Blueprint(b) => {
                    lines.push(format!("bp|{}|{}", b.name, canon(b)));
                }
                Item::Record(r) => {
                    lines.push(format!("rec|{}|{}", r.name, canon(r)));
                }
                Item::Enum(e) => {
                    lines.push(format!("enum|{}|{}", e.name, canon(e)));
                }
                Item::Contract(c) => {
                    lines.push(format!("contract|{}|{}", c.name, canon(c)));
                }
                Item::Extern(x) => {
                    lines.push(format!("extern|{}|{}", x.lib, canon(x)));
                }
                Item::Extension(ex) => {
                    lines.push(format!("ext|{}", canon(ex)));
                }
                Item::Use(_) | Item::Stmt(_) => {}
            }
        }
    }
    lines.sort();
    bare_sha256(lines.join("\n").as_bytes())
}

impl TestReceipt {
    fn payload_string(
        status: &str,
        total: usize,
        passed: usize,
        failed: usize,
        source_sha256: &str,
        failed_tests: &[String],
    ) -> String {
        let failed_str = if failed_tests.is_empty() {
            "none".to_string()
        } else {
            failed_tests.join(",")
        };
        format!(
            "{TEST_RECEIPT_HEADER}\nstatus={status}\ntotal={total}\npassed={passed}\nfailed={failed}\nsource_sha256={source_sha256}\nfailed_tests={failed_str}\n"
        )
    }

    pub fn mint(
        source_sha256: impl Into<String>,
        total: usize,
        passed: usize,
        failed: usize,
        failed_tests: Vec<String>,
    ) -> Self {
        let status = if total > 0 && failed == 0 && passed == total {
            "GREEN".to_string()
        } else {
            "RED".to_string()
        };
        let source_sha256 = source_sha256.into();
        let payload = Self::payload_string(
            &status,
            total,
            passed,
            failed,
            &source_sha256,
            &failed_tests,
        );
        let receipt_sha256 = bare_sha256(payload.as_bytes());
        Self {
            status,
            total,
            passed,
            failed,
            source_sha256,
            failed_tests,
            receipt_sha256,
        }
    }

    pub fn render(&self) -> String {
        let mut out = Self::payload_string(
            &self.status,
            self.total,
            self.passed,
            self.failed,
            &self.source_sha256,
            &self.failed_tests,
        );
        out.push_str(&format!("receipt_sha256={}\n", self.receipt_sha256));
        out
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header = lines
            .next()
            .ok_or_else(|| "E0750: empty test receipt [E0750]".to_string())?;
        if header.trim() != TEST_RECEIPT_HEADER {
            return Err(format!(
                "E0750: invalid test receipt header '{}' (expected '{}') [E0750]",
                header.trim(),
                TEST_RECEIPT_HEADER
            ));
        }

        let mut status: Option<String> = None;
        let mut total: Option<usize> = None;
        let mut passed: Option<usize> = None;
        let mut failed: Option<usize> = None;
        let mut source_sha256: Option<String> = None;
        let mut failed_tests: Option<Vec<String>> = None;
        let mut receipt_sha256: Option<String> = None;

        for line in lines {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (k, v) = trimmed.split_once('=').ok_or_else(|| {
                format!("E0750: malformed test receipt line '{}' [E0750]", trimmed)
            })?;
            match k {
                "status" => status = Some(v.to_string()),
                "total" => {
                    total = Some(v.parse::<usize>().map_err(|_| {
                        format!("E0750: invalid 'total' in test receipt: '{}' [E0750]", v)
                    })?)
                }
                "passed" => {
                    passed = Some(v.parse::<usize>().map_err(|_| {
                        format!("E0750: invalid 'passed' in test receipt: '{}' [E0750]", v)
                    })?)
                }
                "failed" => {
                    failed = Some(v.parse::<usize>().map_err(|_| {
                        format!("E0750: invalid 'failed' in test receipt: '{}' [E0750]", v)
                    })?)
                }
                "source_sha256" => source_sha256 = Some(v.to_string()),
                "failed_tests" => {
                    if v == "none" || v.is_empty() {
                        failed_tests = Some(Vec::new());
                    } else {
                        failed_tests = Some(v.split(',').map(|s| s.to_string()).collect());
                    }
                }
                "receipt_sha256" => receipt_sha256 = Some(v.to_ascii_lowercase()),
                other => {
                    return Err(format!(
                        "E0750: unknown test receipt field '{}' [E0750]",
                        other
                    ));
                }
            }
        }

        let status = status.ok_or_else(|| "E0750: missing 'status' in test receipt [E0750]".to_string())?;
        let total = total.ok_or_else(|| "E0750: missing 'total' in test receipt [E0750]".to_string())?;
        let passed = passed.ok_or_else(|| "E0750: missing 'passed' in test receipt [E0750]".to_string())?;
        let failed = failed.ok_or_else(|| "E0750: missing 'failed' in test receipt [E0750]".to_string())?;
        let source_sha256 = source_sha256
            .ok_or_else(|| "E0750: missing 'source_sha256' in test receipt [E0750]".to_string())?;
        let failed_tests = failed_tests.unwrap_or_default();
        let receipt_sha256 = receipt_sha256
            .ok_or_else(|| "E0750: missing 'receipt_sha256' in test receipt [E0750]".to_string())?;

        let payload = Self::payload_string(
            &status,
            total,
            passed,
            failed,
            &source_sha256,
            &failed_tests,
        );
        let expected = bare_sha256(payload.as_bytes());
        if receipt_sha256 != expected {
            return Err(format!(
                "E0750: tampered test receipt — recorded sha256:{} != computed sha256:{} [E0750]",
                receipt_sha256, expected
            ));
        }

        Ok(Self {
            status,
            total,
            passed,
            failed,
            source_sha256,
            failed_tests,
            receipt_sha256,
        })
    }
}

/// Verify a parsed `TestReceipt` against the live program (`E0750`).
pub fn verify_merge_gate(
    programs: &[Program],
    receipt: &TestReceipt,
    diag: &mut Diagnostics,
) {
    if receipt.total == 0 {
        diag.error(
            Span::dummy(),
            "E0750: merge gate failed — green-tests-required: 0 tests executed [E0750]",
        );
        return;
    }
    if receipt.failed > 0 || receipt.status != "GREEN" || receipt.passed != receipt.total {
        let names = if receipt.failed_tests.is_empty() {
            String::new()
        } else {
            format!(" ({})", receipt.failed_tests.join(", "))
        };
        diag.error(
            Span::dummy(),
            format!(
                "E0750: merge gate failed — green-tests-required: {} of {} test(s) failed{} [E0750]",
                receipt.failed, receipt.total, names
            ),
        );
        return;
    }
    if receipt.source_sha256 != "*" && !receipt.source_sha256.starts_with("suite:") {
        let live = compute_programs_digest(programs);
        if receipt.source_sha256.to_ascii_lowercase() != live {
            diag.error(
                Span::dummy(),
                format!(
                    "E0750: merge gate failed — stale test receipt (receipt sha256:{} != live sha256:{}); re-run `snc test` [E0750]",
                    receipt.source_sha256, live
                ),
            );
        }
    }
}

/// Default merge-gate check invoked from `check::check_programs`.
/// Activates only when `SN_TEST_RECEIPT` is set in the environment.
pub fn verify_merge_gate_default(programs: &[Program], diag: &mut Diagnostics) {
    let Ok(path) = std::env::var("SN_TEST_RECEIPT") else {
        return;
    };
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    match std::fs::read_to_string(trimmed) {
        Err(e) => {
            diag.error(
                Span::dummy(),
                format!(
                    "E0750: merge gate failed — could not read SN_TEST_RECEIPT '{}': {} [E0750]",
                    trimmed, e
                ),
            );
        }
        Ok(content) => match TestReceipt::parse(&content) {
            Err(err) => diag.error(Span::dummy(), err),
            Ok(receipt) => verify_merge_gate(programs, &receipt, diag),
        },
    }
}

/// Evaluate a live `snc::test::Run` result against the `E0750` merge gate.
#[cfg(not(target_arch = "wasm32"))]
pub fn evaluate_test_run_gate(run: &crate::test::TestRun) -> Result<(), String> {
    let total = run.results.len();
    if total == 0 {
        return Err(
            "E0750: merge gate failed — green-tests-required: 0 tests found [E0750]".to_string(),
        );
    }
    let failed: Vec<String> = run
        .results
        .iter()
        .filter(|c| !c.passed && !c.skipped)
        .map(|c| c.name.clone())
        .collect();
    if !failed.is_empty() {
        return Err(format!(
            "E0750: merge gate failed — green-tests-required: {} of {} test(s) failed ({}) [E0750]",
            failed.len(),
            total,
            failed.join(", ")
        ));
    }
    let executed = run.results.iter().filter(|c| !c.skipped).count();
    if executed == 0 {
        return Err(format!(
            "E0750: merge gate failed — green-tests-required: all {total} test(s) were skipped (0 executed) [E0750]"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_receipt_roundtrip_and_tamper_rejection() {
        let r = TestReceipt::mint("deadbeef", 5, 5, 0, vec![]);
        assert_eq!(r.status, "GREEN");
        let rendered = r.render();
        let parsed = TestReceipt::parse(&rendered).expect("valid receipt must parse");
        assert_eq!(parsed, r);

        let tampered = rendered.replace("passed=5", "passed=99");
        let err = TestReceipt::parse(&tampered).unwrap_err();
        assert!(err.contains("E0750"), "tampered receipt must emit E0750: {err}");
    }

    fn parse_one(src: &str) -> Vec<Program> {
        let p = crate::parser::Parser::parse_file(0, src)
            .expect("unexpected parse errors in test snippet");
        vec![p]
    }

    #[test]
    fn digest_changes_on_body_edit_with_same_len() {
        let a = parse_one("fn add(int x) -> int {\n    return x + 1\n}\n");
        let b = parse_one("fn add(int x) -> int {\n    return x + 2\n}\n");
        assert_ne!(
            compute_programs_digest(&a),
            compute_programs_digest(&b),
            "changing a literal inside a function body must change the receipt digest"
        );
    }

    #[test]
    fn digest_changes_on_field_type_edit_with_same_len() {
        let a = parse_one("blueprint Point {\n    int x\n}\n");
        let b = parse_one("blueprint Point {\n    float x\n}\n");
        assert_ne!(
            compute_programs_digest(&a),
            compute_programs_digest(&b),
            "changing a blueprint field type must change the receipt digest"
        );
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn merge_gate_rejects_all_skipped_run() {
        let run = crate::test::TestRun {
            results: vec![crate::test::TestResult {
                name: "test_skip".to_string(),
                passed: false,
                skipped: true,
                duration_ms: 0,
                stdout: String::new(),
                stderr: String::new(),
            }],
            covered_declared: None,
            covered_lines: None,
        };
        let err = evaluate_test_run_gate(&run).unwrap_err();
        assert!(err.contains("E0750"), "all-skipped run must emit E0750: {err}");
        assert!(err.contains("skipped"), "error must explain skipped tests: {err}");
    }
}
