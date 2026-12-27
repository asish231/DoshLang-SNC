//! Z0.7 (ZEROTH_VERSION_UPGRADE_PLAN.md Track 0): the native `@main` wrapper
//! used to discard `main() -> int`'s value and hardcode `ret i32 0` — a
//! program's exit code never reached the shell. The wrapper now captures
//! the value, passes it to `sn_rt_shutdown` and returns it.

use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

fn exit_code_of(src: &str, name: &str) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!("snc-exit-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sn = dir.join(format!("{name}.sn"));
    std::fs::write(&sn, src).unwrap();
    let out = dir.join(format!("{name}.bin"));
    let c = Command::new(snc_bin())
        .arg(&sn)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("run snc");
    assert!(
        c.status.success(),
        "compile failed:\n{}\n{}",
        String::from_utf8_lossy(&c.stdout),
        String::from_utf8_lossy(&c.stderr)
    );
    let r = Command::new(&out).output().expect("run binary");
    let _ = std::fs::remove_dir_all(&dir);
    (
        r.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&r.stdout).into(),
    )
}

#[test]
fn main_exit_code_reaches_the_shell() {
    let (code, out) = exit_code_of(
        "fn main() -> int {\n    print(\"bye\")\n    return 3\n}\n",
        "exit3",
    );
    assert_eq!(out.trim(), "bye");
    assert_eq!(code, 3, "main() -> int's value must be the exit code");

    let (code, _) = exit_code_of("fn main() -> int {\n    return 42\n}\n", "exit42");
    assert_eq!(code, 42);

    let (code, _) = exit_code_of("fn main() {\n    print(\"void\")\n}\n", "exitvoid");
    assert_eq!(code, 0, "void main still exits 0");
}
