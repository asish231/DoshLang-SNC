//! Phase B regressions (docs/PRODUCTION_READY_UPGRADE.md) — the term.c
//! replacement, verified under a real PTY:
//!   * B1 std.sys: is_tty, ioctl TIOCGWINSZ size, raw mode (tcgetattr/
//!     cfmakeraw/tcsetattr), poll readiness, signal flags
//!   * B2 std.term: read_key decode with the Esc window ("\x1b[A" = Up,
//!     plain chars, timeout = ""), alt-screen/ANSI via unbuffered write
//!
//! The PTY driver is the doshvibe tests' pattern: python3 pty module,
//! keystrokes written to the master at controlled times, output captured.
use std::path::PathBuf;
use std::process::Command;

fn snc_bin() -> PathBuf {
    env!("CARGO_BIN_EXE_snc").into()
}

fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("snc-upb-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const PTY_DRIVER: &str = r#"
import pty, os, time, subprocess, select, sys
prog = sys.argv[1]
keys = sys.argv[2:] if len(sys.argv) > 2 else []
master, slave = pty.openpty()
p = subprocess.Popen([prog], stdin=slave, stdout=slave, stderr=slave, close_fds=True)
os.close(slave)
time.sleep(0.4)
for k in keys:
    os.write(master, k.encode().decode('unicode_escape').encode('latin1'))
    time.sleep(0.35)
out = b''
deadline = time.time() + 8
while time.time() < deadline:
    r, _, _ = select.select([master], [], [], 0.4)
    if r:
        try:
            out += os.read(master, 4096)
        except OSError:
            break
    if p.poll() is not None:
        break
try:
    p.wait(timeout=5)
except subprocess.TimeoutExpired:
    p.kill()
sys.stdout.write(out.decode(errors='replace'))
sys.stdout.write("\n[exit=%d]\n" % p.returncode)
"#;

/// Run the compiled program under a PTY, feeding keys; returns (stdout, exit).
fn run_pty(prog: &PathBuf, keys: &[&str]) -> (String, i32) {
    let dir = workdir("pty");
    let driver = dir.join("driver.py");
    std::fs::write(&driver, PTY_DRIVER).unwrap();
    let mut cmd = Command::new("python3");
    cmd.arg(&driver).arg(prog);
    for k in keys {
        cmd.arg(k);
    }
    let out = cmd.output().expect("run pty driver");
    let text: String = String::from_utf8_lossy(&out.stdout).into();
    let exit_line = text.lines().last().unwrap_or("");
    let code = exit_line
        .strip_prefix("[exit=")
        .and_then(|s| s.strip_suffix("]"))
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(-999);
    (text, code)
}

fn compile(dir: &PathBuf, name: &str, src: &str) -> PathBuf {
    std::fs::write(dir.join(format!("{name}.sn")), src).unwrap();
    let out = dir.join(name);
    let c = Command::new(snc_bin())
        .arg(dir.join(format!("{name}.sn")))
        .arg("-o")
        .arg(&out)
        .current_dir(dir)
        .output()
        .expect("run snc");
    assert!(
        c.status.success(),
        "compile failed: {}{}",
        String::from_utf8_lossy(&c.stdout),
        String::from_utf8_lossy(&c.stderr)
    );
    out
}

#[test]
fn std_term_raw_mode_size_and_key_decode_in_pty() {
    let dir = workdir("term_pty");
    let prog = compile(
        &dir,
        "ptytest",
        r#"use std.sys
use std.term

fn main() {
    if (!is_tty(0)) {
        print("NOT A TTY")
        return
    }
    int rows = 0
    int cols = 0
    rows, cols = size()
    print("rows>0:")
    print(rows > 0)
    print("cols>0:")
    print(cols > 0)

    Termios saved = raw_on()
    print("raw took hold:")
    print(saved.c_lflag != 0)

    str k1 = read_key(2000)
    print("k1 is up:")
    print(key_up(k1))

    str k2 = read_key(2000)
    print("k2 is q:")
    print(k2 == "q")

    str k3 = read_key(300)
    print("timeout empty:")
    print(k3.length() == 0)

    raw_off(saved)
    print("done")
}"#,
    );
    let (out, code) = run_pty(&prog, &["\\x1b[A", "q"]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "pty run failed: {out}");
    // A real PTY: is_tty, real geometry, raw mode held, the arrow
    // decoded through the Esc window, the char read, timeout empty,
    // clean restore + exit.
    for needle in [
        "rows>0:",
        "true",
        "cols>0:",
        "raw took hold:",
        "k1 is up:",
        "k2 is q:",
        "timeout empty:",
        "done",
    ] {
        assert!(out.contains(needle), "missing {needle:?} in: {out}");
    }
    assert!(!out.contains("false"), "a check failed: {out}");
    assert!(!out.contains("NOT A TTY"), "pty not provided: {out}");
}

#[test]
fn std_term_non_tty_graceful() {
    let dir = workdir("term_notty");
    let prog = compile(
        &dir,
        "notty",
        r#"use std.sys
use std.term

fn main() {
    print(is_tty(0))
    int rows = 0
    int cols = 0
    rows, cols = size()
    print(rows)
    print(cols)
    Termios saved = raw_on()
    print(saved.c_lflag != 0)
    str k = read_key(50)
    print(k.length() == 0)
    raw_off(saved)
    print("notty ok")
}"#,
    );
    let c = Command::new(&prog).output().expect("run binary");
    let _ = std::fs::remove_dir_all(&dir);
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&c.stdout),
        String::from_utf8_lossy(&c.stderr)
    );
    assert!(c.status.success(), "run failed: {out}");
    // Not a tty: the honest fallbacks — false, (24, 80), raw failed,
    // timeout, no crash from raw_off on the zeroed state.
    assert_eq!(out, "false\n24\n80\nfalse\ntrue\nnotty ok\n");
}

#[test]
fn std_sys_winsize_and_signal_flags() {
    let dir = workdir("sys_flags");
    let prog = compile(
        &dir,
        "sigtest",
        r#"use std.sys

fn main() {
    print(watch_sig(SIGWINCH))
    print(took_sig(SIGWINCH))
    print(watch_sig(15))
    print(took_sig(15))
    print(took_sig(15))
    print(watch_sig(0))
    print("sig ok")
}"#,
    );
    let c = Command::new(&prog).output().expect("run binary");
    let _ = std::fs::remove_dir_all(&dir);
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&c.stdout),
        String::from_utf8_lossy(&c.stderr)
    );
    assert!(c.status.success(), "run failed: {out}");
    // watch installs (true), the flag starts clear, polling clears it,
    // and out-of-range signals are refused (0).
    assert_eq!(out, "true\nfalse\ntrue\nfalse\nfalse\nfalse\nsig ok\n");
}
