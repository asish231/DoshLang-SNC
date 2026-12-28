//! Integration tests for T1 Octagon Abstract Domain + Proof-Guided LLVM IR
//! Divisor Check Elision.
//!
//! Verifies both performance (native `sdiv`/`srem` emitted when proven safe)
//! AND soundness (mutated params and unproven dynamic divisors still call
//! `@sn_div_i64`/`@sn_mod_i64` and trap cleanly on divide-by-zero).

use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_snc"))
}

fn tmp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("sn_oct_elide_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn octagon_proves_safe_divisor_and_elides_ir_checks() {
    let dir = tmp_dir("oct_ir");
    let src = dir.join("oct_div.sn");
    std::fs::write(
        &src,
        r#"
fn oct_safe(int x, int y, int n) -> int
    requires(x + y >= 10)
    requires(x <= 5)
{
    return (n / y) + (n % y)
}

fn const_safe(int n) -> int {
    return (n / 7) + (n % 13) + (n % -1)
}

fn main() -> int {
    let a = oct_safe(3, 13, 100)
    let b = const_safe(100)
    if (a != 16) { return 1 }
    if (b != 23) { return 2 }
    return 0
}
"#,
    )
    .unwrap();

    // Check emitted LLVM IR contains native sdiv/srem and NO @sn_div_i64/@sn_mod_i64 calls
    let ir_out = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "--emit-llvm"])
        .current_dir(&dir)
        .output()
        .expect("snc --emit-llvm");
    assert!(
        ir_out.status.success(),
        "snc --emit-llvm failed: {}",
        String::from_utf8_lossy(&ir_out.stderr)
    );
    let ir = String::from_utf8_lossy(&ir_out.stdout);
    assert!(ir.contains("sdiv i64"), "expected native sdiv i64 in IR");
    assert!(ir.contains("srem i64"), "expected native srem i64 in IR");
    assert!(
        !ir.contains("call i64 @sn_div_i64("),
        "proven-safe divisions must not call @sn_div_i64"
    );
    assert!(
        !ir.contains("call i64 @sn_mod_i64("),
        "proven-safe modulos must not call @sn_mod_i64"
    );

    // Compile and run the native binary
    let bin = dir.join("oct_div_bin");
    let build = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "-O", "2", "-o", bin.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .expect("snc compile");
    assert!(
        build.status.success(),
        "snc compile failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&bin).output().expect("run binary");
    assert!(run.status.success(), "oct_div_bin exited with {:?}", run.status);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unproven_and_mutated_divisors_remain_runtime_checked() {
    let dir = tmp_dir("oct_sound");
    let src = dir.join("sound.sn");
    std::fs::write(
        &src,
        r#"
fn mutated_param(int y, int n) -> int
    requires(y >= 5)
{
    y = y - 5
    return n / y
}

fn unproven_div(int y, int n) -> int {
    return n / y
}

fn main() -> int {
    return mutated_param(5, 100) + unproven_div(0, 10)
}
"#,
    )
    .unwrap();

    // Both mutated_param and unproven_div MUST still call @sn_div_i64
    let ir_out = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "--emit-llvm"])
        .current_dir(&dir)
        .output()
        .expect("snc --emit-llvm");
    assert!(ir_out.status.success());
    let ir = String::from_utf8_lossy(&ir_out.stdout);
    let div_calls = ir.matches("call i64 @sn_div_i64(").count();
    assert!(
        div_calls >= 2,
        "expected >= 2 checked @sn_div_i64 calls for mutated & unproven divisors, found {div_calls}"
    );

    // Executing must trap cleanly (non-zero exit) rather than UB
    let bin = dir.join("sound_bin");
    let build = Command::new(snc_bin())
        .args([src.to_str().unwrap(), "-O", "2", "-o", bin.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .expect("snc compile");
    assert!(build.status.success());
    let run = Command::new(&bin).output().expect("run binary");
    assert!(
        !run.status.success(),
        "mutated divisor becoming 0 must trap at runtime"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
