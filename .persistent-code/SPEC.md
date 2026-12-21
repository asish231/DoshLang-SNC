# SPEC — Phase B completion run

**Goal (verbatim):** "complete it all which are not done yet and well fully implement it all"

Scope: every item on the not-done list from the Phase A audit (2026-12-21),
implemented with the same discipline as Phase A: regression tests whose
expected values are hand/C-computed, runnable examples, full suite green,
no invented syntax without user approval.

## Acceptance criteria (testable)

- [ ] AC1 (B1 std.sys): a `.sn` program can detect a tty (`is_tty()` returns
      true in a PTY), put the terminal in raw mode and restore it (verified
      by PTY-driven test: input without Enter is visible immediately; mode
      restored after exit), and read the terminal size (rows/cols > 0 in a
      PTY).
- [ ] AC2 (B1 signals): `watch_sig("winch")` + `took_sig("winch")` — sending
      SIGWINCH to the process makes the flag observable from `.sn` (tested
      by PTY resize in the test).
- [ ] AC3 (B2 std.term): `read_key(timeout_ms)` decodes arrow keys (Esc[A/B/
      C/D), plain chars, and returns 0/-1-style sentinel on timeout —
      tested in a PTY by writing bytes to the master and reading the
      program's output.
- [ ] AC4 (B2): alt-screen/cursor/ANSI helpers are one-line `.sn` calls
      (constants from A1); a demo TUI example draws a colored cell grid
      (A6 arrays), moves a cursor with arrow keys, and restores the
      terminal on exit — THE term.c proof.
- [ ] AC5 (B3 std.process): spawn a child (`/bin/cat` echo loop or
      `printf`), write to its stdin, read its stdout live, kill/wait it
      with a timeout — tested against real child processes.
- [ ] AC6 (B4 std.stream): read a streaming source line-by-line with
      timeouts (child process piping incremental output) without
      buffering the whole thing.
- [ ] AC7 (A7 graphemes): `str.grapheme_count()`/cluster walk counts "é"
      (e+U+0301) as 1, "❤️" as 1, "漢字" as 2 — regression-tested.
- [ ] AC8 (A8 generic Set): EITHER the checker keeps blueprint type params
      abstract in method bodies and stdlib set.sn collapses to one generic
      `Set<T>` (all set tests pass through it) OR the blocker is precisely
      documented with the exact checker location and the concrete pair
      stays. Attempt-first, no forced surgery.
- [ ] AC9 (A10 callbacks): EITHER an SNlang closure can be passed to C as a
      `ptr` callback (C calls back into `.sn` — tested with a C shim that
      invokes the callback) OR the precise blocker is documented.
- [ ] AC10: full suite green (284+new tests), example sweep failure set
      unchanged + new examples pass, release ./snc rebuilt, wasm32 lib
      clean.
- [ ] AC11: REPORT.md + EVIDENCE.md written; term.c → std.* port map
      written (every dv_* family → replacement); any new-syntax question
      (own<T> destructors) batched to the user at the end.

## Non-goals

- Porting doshvibe's tui.sn line-by-line or deleting native/term.c in the
  doshvibe repo (separate pass; AC11 delivers the exact port map + the
  verified primitives).
- Windows support (POSIX first; ConPTY later — the docs' own phase).
- Async/yield-through-blocking scheduler integration (GAPS 5 remains).
- Doc-only or theory work; no md commits.

## Edge cases to cover

- Raw mode restore on early exit/panic (defer-based restore; PTY test
  verifies restored flags via `stty` probing the pty after exit).
- read_key: partial escape sequences across timeout boundaries; mouse SGR
  payload decode; bracketed paste chunk.
- Child process: timeout kill (SIGKILL after SIGTERM), stdin EOF
  (child exits), large stdout (loop reads).
- Poll on fd 0 when stdin is a file (not a tty) — still works (poll is fd-
  agnostic).
