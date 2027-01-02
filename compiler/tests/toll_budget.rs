//! Integration tests for Track #2: TOLL Static Cost & Allocation Budget Verifier
//! (`E1001`, `E1002`, `E1003`).

use std::path::PathBuf;
use std::process::Command;

use snc::ast::TollBudget;
use snc::check::check_programs;
use snc::diag::Diagnostics;
use snc::parser::Parser;
use snc::toll::{select_variant_within_budget, CostVariant, StaticCost};

fn check_src(src: &str) -> Vec<String> {
    let mut diag = Diagnostics::default();
    let prog = match Parser::parse_file(0, src) {
        Ok(p) => p,
        Err(e) => return vec![e],
    };
    let _db = check_programs(&[prog], &mut diag);
    diag.errors.iter().map(|e| e.message.clone()).collect()
}

#[test]
fn toll_passes_constant_and_dbm_bounded_loops() {
    let src = r#"
@noalloc
@budget(ops = 500)
fn sum_bounded(int n) -> int
requires(n >= 0)
requires(n <= 50)
{
    int acc = 0
    int i = 0
    while (i < n) {
        acc = acc + i
        i = i + 1
    }
    int k = 0
    while (k < 10) {
        acc = acc + k
        k = k + 1
    }
    return acc
}

fn main() {
    print(sum_bounded(10))
}
"#;
    let errs = check_src(src);
    assert!(errs.is_empty(), "expected 0 errors, got: {errs:?}");
}

#[test]
fn toll_passes_t1_octagon_bounded_loop() {
    // DBM alone cannot deduce `b <= 54` from `a + b <= 64` and `a >= 10`.
    // T1 Octagon tight-closure deduces `2*b <= 108 => b <= 54`.
    let src = r#"
@noalloc
@budget(ops = 600)
fn oct_loop(int a, int b) -> int
requires(a + b <= 64)
requires(a >= 10)
requires(b >= 0)
{
    int acc = 0
    int i = 0
    while (i < b) {
        acc = acc + 1
        i = i + 1
    }
    return acc
}

fn main() {
    print(oct_loop(20, 30))
}
"#;
    let errs = check_src(src);
    assert!(errs.is_empty(), "expected T1 octagon bound to pass, got: {errs:?}");
}

#[test]
fn toll_passes_wave_tile_range_budget() {
    let src = r#"
@noalloc
@budget(ops = 200)
fn wave_kernel() -> int {
    int base = 7
    wave (tid in 0..8) {
        int local = tid * 2 + base
        int _ = local
    }
    return base
}

fn main() {
    print(wave_kernel())
}
"#;
    let errs = check_src(src);
    assert!(errs.is_empty(), "expected wave tile budget to pass, got: {errs:?}");
}

#[test]
fn toll_e1001_unproven_loop_trip_bound() {
    let src = r#"
@budget(ops = 1000)
fn unbounded(int n) -> int {
    int acc = 0
    int i = 0
    while (i < n) {
        acc = acc + 1
        i = i + 1
    }
    return acc
}
"#;
    let errs = check_src(src);
    assert!(
        errs.iter().any(|e| e.contains("E1001") && e.contains("unproven loop trip bound")),
        "expected E1001 unproven loop trip bound, got: {errs:?}"
    );
}

#[test]
fn toll_e1001_heap_alloc_in_noalloc_direct_and_transitive() {
    // 1. Direct list literal in @noalloc
    let src_direct = r#"
@noalloc
fn bad_direct() -> int {
    list<int> xs = [1, 2, 3]
    return xs.length()
}
"#;
    let errs1 = check_src(src_direct);
    assert!(
        errs1.iter().any(|e| e.contains("E1001") && e.contains("0-alloc")),
        "expected E1001 for direct list alloc in @noalloc, got: {errs1:?}"
    );

    // 2. Direct string interpolation in @noalloc
    let src_interp = r#"
@noalloc
fn bad_interp(int x) -> str {
    return "val={x}"
}
"#;
    let errs2 = check_src(src_interp);
    assert!(
        errs2.iter().any(|e| e.contains("E1001") && e.contains("0-alloc")),
        "expected E1001 for string interpolation in @noalloc, got: {errs2:?}"
    );

    // 3. Transitive allocation through unannotated helper
    let src_trans = r#"
fn make_list() -> list<int> {
    return [10, 20]
}

@noalloc
fn caller() -> int {
    list<int> xs = make_list()
    return xs.length()
}
"#;
    let errs3 = check_src(src_trans);
    assert!(
        errs3.iter().any(|e| e.contains("E1001") && e.contains("0-alloc")),
        "expected E1001 for transitive heap alloc in @noalloc, got: {errs3:?}"
    );
}

#[test]
fn toll_e1001_unpriced_extern_ffi() {
    let src = r#"
extern "c" {
    fn abs(int x) -> int
}

@budget(ops = 100)
fn call_ffi(int x) -> int {
    return abs(x)
}
"#;
    let errs = check_src(src);
    assert!(
        errs.iter().any(|e| e.contains("E1001") && e.contains("unpriced FFI")),
        "expected E1001 for unpriced extern FFI call, got: {errs:?}"
    );
}

#[test]
fn toll_e1001_banned_blocking_op() {
    let src = r#"
@budget(ops = 100)
fn do_sleep() {
    sleep_ms(1)
}
"#;
    let errs = check_src(src);
    assert!(
        errs.iter().any(|e| e.contains("E1001") && e.contains("blocking")),
        "expected E1001 for banned blocking op, got: {errs:?}"
    );
}

#[test]
fn toll_e1001_direct_and_mutual_recursion() {
    let src_direct = r#"
@budget(ops = 500)
fn rec(int n) -> int {
    if (n <= 0) {
        return 0
    }
    return 1 + rec(n - 1)
}
"#;
    let errs1 = check_src(src_direct);
    assert!(
        errs1.iter().any(|e| e.contains("E1001") && e.contains("recursion")),
        "expected E1001 for direct recursion, got: {errs1:?}"
    );

    let src_mutual = r#"
@budget(ops = 500)
fn ping(int n) -> int {
    if (n <= 0) { return 0 }
    return pong(n - 1)
}

fn pong(int n) -> int {
    if (n <= 0) { return 1 }
    return ping(n - 1)
}
"#;
    let errs2 = check_src(src_mutual);
    assert!(
        errs2.iter().any(|e| e.contains("E1001") && e.contains("recursion")),
        "expected E1001 for mutual recursion, got: {errs2:?}"
    );
}

#[test]
fn toll_e1002_op_and_alloc_budget_overdraft() {
    // Op overdraft: 100-trip loop far exceeds ops = 20
    let src_ops = r#"
@noalloc
@budget(ops = 20)
fn too_many_ops() -> int {
    int s = 0
    int i = 0
    while (i < 100) {
        s = s + i
        i = i + 1
    }
    return s
}
"#;
    let errs_ops = check_src(src_ops);
    assert!(
        errs_ops.iter().any(|e| e.contains("E1002") && e.contains("budget overdraft")),
        "expected E1002 op overdraft, got: {errs_ops:?}"
    );

    // Alloc overdraft: 2 list allocs exceed alloc = 1 (and NOT E1001 since alloc > 0)
    let src_alloc = r#"
@budget(ops = 100, alloc = 1)
fn too_many_allocs() -> int {
    list<int> a = [1, 2]
    list<int> b = [3, 4]
    return a.length() + b.length()
}
"#;
    let errs_alloc = check_src(src_alloc);
    assert!(
        errs_alloc.iter().any(|e| e.contains("E1002") && e.contains("allocation budget overdraft")),
        "expected E1002 alloc overdraft, got: {errs_alloc:?}"
    );
    assert!(
        !errs_alloc.iter().any(|e| e.contains("E1001")),
        "should not emit E1001 when max_allocs > 0, got: {errs_alloc:?}"
    );
}

#[test]
fn toll_e1003_no_variant_fits_and_optimal_selection() {
    let variants = vec![
        CostVariant {
            name: "naive_sort".into(),
            cost: StaticCost { ops: 1200, allocs: 2 },
        },
        CostVariant {
            name: "in_place_heapsort".into(),
            cost: StaticCost { ops: 420, allocs: 0 },
        },
        CostVariant {
            name: "radix_sort".into(),
            cost: StaticCost { ops: 200, allocs: 1 },
        },
    ];

    // Under @noalloc + ops=500, only in_place_heapsort fits
    let b1 = TollBudget {
        max_ops: Some(500),
        max_allocs: Some(0),
    };
    let chosen = select_variant_within_budget("sort_dispatch", &variants, &b1).unwrap();
    assert_eq!(chosen.name, "in_place_heapsort");

    // Under ops=500, alloc=1, radix_sort wins over in_place_heapsort (200 < 420)
    let b2 = TollBudget {
        max_ops: Some(500),
        max_allocs: Some(1),
    };
    let chosen2 = select_variant_within_budget("sort_dispatch", &variants, &b2).unwrap();
    assert_eq!(chosen2.name, "radix_sort");

    // Under ops=100, alloc=0, no variant fits -> E1003
    let b3 = TollBudget {
        max_ops: Some(100),
        max_allocs: Some(0),
    };
    let err = select_variant_within_budget("sort_dispatch", &variants, &b3).unwrap_err();
    assert!(err.contains("E1003"), "expected E1003, got: {err}");
}


#[test]
fn toll_end_to_end_compile_and_run_budgeted_program() {
    let dir = std::env::temp_dir().join(format!("sn_toll_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("toll_e2e.sn");
    let bin = dir.join("toll_e2e_bin");

    std::fs::write(
        &src,
        r#"
@noalloc
@budget(ops = 600)
fn oct_sum(int a, int b) -> int
requires(a + b <= 64)
requires(a >= 10)
requires(b >= 0)
{
    int acc = 0
    int i = 0
    while (i < b) {
        acc = acc + i
        i = i + 1
    }
    return acc
}

fn main() {
    print(oct_sum(20, 10))
}
"#,
    )
    .unwrap();

    let snc_bin = PathBuf::from(env!("CARGO_BIN_EXE_snc"));
    let out = Command::new(&snc_bin)
        .args([src.to_str().unwrap(), "-o", bin.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .expect("snc compile");
    assert!(
        out.status.success(),
        "snc compile failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let run = Command::new(&bin).output().expect("run compiled binary");
    assert!(run.status.success(), "binary exited non-zero");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "45");
    let _ = std::fs::remove_dir_all(&dir);
}
