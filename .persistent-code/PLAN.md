# PLAN — Phase B waves (single-writer per wave: main agent implements; scouts/verifiers via subagents)

## Wave B1 — std.sys (runtime flags + libc bindings)
Files owned: `compiler/runtime.c` (signal flags only), `stdlib/std/sys.sn` (new), `examples/term_sys_probe.sn` (new), tests in `compiler/tests/upgrade_b.rs` (new).
1. runtime.c: `sn_sys_watch_sig(sig) -> i64`, `sn_sys_took_sig(sig) -> i64` — sigaction with a flag handler (SA_RESTART), flags cleared on read. Compile probe.
2. stdlib/std/sys.sn: extern "c" bindings — isatty/tcgetattr/tcsetattr/cfmakeraw/ioctl/poll/read/write + structs Termios (10 u32 = ABI-exact 56 bytes incl. cc blob)/Winsize/PollFd + consts (TCSANOW=0, TIOCGWINSZ, POLLIN). ABI-checked against a C sizeof probe before use.
3. Gate: examples/term_sys_probe.sn — in a PTY: is_tty true, size > 0, raw on/off verified by `stty`-equivalent (tcgetattr echo flag comparison before/after), SIGWINCH flag via pty resize (script-driven test).

## Wave B2 — std.term (the term.c core, pure .sn)
Files owned: `stdlib/std/term.sn` (new), `examples/term_tui_demo.sn` (new), tests appended to upgrade_b.rs.
1. raw_on/raw_off (tcgetattr + cfmakeraw + tcsetattr, TCSANOW), is_tty, size() -> (int, int).
2. read_byte_timeout(fd, timeout_ms) via PollFd + poll + read; read_key(timeout_ms) with the 30ms Esc window; decode arrows/paste/SGR-mouse into raw sequences; str_from_bytes for keys.
3. ANSI surface: alt_screen, cursor move/hide/show, clear, flush — write(1) direct (unbuffered).
4. Gate: PTY test drives the demo (arrow keys move a cursor; resize repaints; exit restores raw mode — verified by flags comparison + clean exit).

## Wave B3 — std.process (runtime shim + .sn)
Files owned: runtime.c (sn_proc_* block), stdlib/std/process.sn (new), examples + tests.
Runtime (thin C, the L1 policy): sn_proc_start(cmd, argv list) -> handle {pid, stdin_w, stdout_r}, sn_proc_write(h, buf, n), sn_proc_read(h, buf, n, timeout_ms) — poll on the pipe, sn_proc_wait(h, timeout_ms) -> exit status, sn_proc_kill(h). Child: posix_spawn with pipes (no fork-with-threads hazard), stdio wired. Gate: spawn `/bin/sh -c '...'` echo tests: write->read round trip, timeout kill, EOF handling.

## Wave B4 — std.stream (over B3, .sn policy)
stdlib/std/stream.sn: LineStream over a std.process child (curl) with poll-driven line reads + timeout. Gate: child printing incrementally with sleeps; read lines as they arrive (test asserts arrival before process exit).

## Wave A7 — graphemes
runtime.c: cluster classification next to the width table (Extend/ZWJ/VS/RI via the zero-width table + RI ranges 1F1E6-1F1FF); sn_str_grapheme_count. Checker+IR: str.grapheme_count() method. Gate: "é"=1, "❤️"=1, "漢字"=2, family-emoji-with-ZWJ=1.

## Wave A8 — generic Set<T> (attempt; scout-informed)
Try: keep blueprint type params abstract in method-body checking (the scout's pipeline report decides the exact change). If the surgery exceeds a safe scope: document the precise blocker, keep Set/StrSet. Gate: set tests pass through one generic Set<T> OR blocker documented with file:line.

## Wave A10 — C callbacks (attempt; scout-informed)
Trampoline: emit a C-ABI wrapper per closure (i64(i64,i64) shape) + a way to obtain its address; runtime registry maps the C context back to the closure. If unsound/incomplete: document blocker. Gate: C shim invokes the callback; .sn sees the call — or blocker documented.

## Wave P4 — verification
Full suite; upgrade_b.rs PTY tests (script-command driven); sweep (225+new ok / 105 fail, identical set); release build; wasm32 lib; adversarial subagent verifier pass over the new code (refuter per dimension).

## Wave P5 — report
REPORT.md/EVIDENCE.md; term.c -> std.* port map; batch the own<T> destructor-syntax question to the user.
