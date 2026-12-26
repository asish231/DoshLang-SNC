# SNlang Production-Ready Upgrade — Inverting the C Ratio

**Written:** 2026-12-21 · **Asked:** make SN production-ready by reducing the C dependency, the way Rust's std is Rust and Java's stdlib is Java — the language-limitation root causes that forced `doshvibe/native/term.c`, and the better approach so the C files can be replaced with SNlang's own.

**Scope: language + stdlib limitations only.** Compiler self-hosting is a separate track that already has its own doc (`SELF_HOSTING_GAP_ANALYSIS.md`) — this plan merges with it at Phase D, not before.

---

## 1. The honest Rust/Java comparison

"Rust is fully in Rust" does not mean zero C. It means the **ratio is inverted**:

| | Policy (collections, JSON, HTTP, crypto, terminal logic) | Syscall boundary |
|---|---|---|
| Rust | in Rust (`std`, `core`) | thin `std::sys` → libc (~the only C) |
| Java | in Java (`java.*`) | JVM (C++) + JNI boundary |
| **SNlang today** | **in C** — `runtime.c` is 10,254 lines of policy (JSON parser, HTTP/TCP, crypto, morton/hilbert, lanes, lcell, waves, tapes, links, pools, chans) linked into **every** binary; `stdlib/std/*.sn` is a 2,047-line facade | also C — and apps needing anything it lacks write **more** C (`doshvibe/native/term.c`, 1,738 lines, 67 shims) |
| **SNlang target** | in `.sn` | `sn_sys.c`: a thin, audited syscall shim (~1–1.5k lines) — the only C |

`term.c` was not an accident — it is the direct product of the current architecture: runtime.c can't be extended per-app (PLAN.md: "keeps doshvibe buildable against a **stock** snc"), so every gap becomes a private C island. The fix is not "patch runtime.c per need" and not "everyone ships a shim" — it is to give the language the surface it was missing, then move the policy up.

## 2. What SNlang already has (verified today — several docs are stale)

The blocker list is shorter than the old prose claims. Verified against the tree:

- **ADTs**: `enum Token { Ident(...), ... }` with payloads — `examples/algebraic_enums.sn`
- **Pattern matching with destructuring** — `examples/enum_match_exhaustive_return_ok.sn`
- **Generic functions** — `fn identity<T>(T val) -> T` — `examples/generic_fn.sn`
- **Inline asm** — `asm "nop"` lowers to LLVM `call asm sideeffect` (spec §1517) — `examples/inline_asm.sn`
- **StringBuilder** — `blueprint StringBuilder` + `static fn create(int cap)` in `stdlib/std/string.sn` (the self-hosting checklist's "In Progress" is stale; shipped and regression-tested)
- **exec/system**, file I/O, `spawn`/`nursery`/`chan`, ARC, blueprints, contracts/DBM, lanes/regions/waves

That means the *only* missing pieces are the ones below — and none of them is a research problem.

## 3. The root causes (language limitations) and their fixes

Each row is a limitation that made C the only option, the fix, and what it unlocks. Tactics live in `docs/GAPS.md` (its §"Suggested order" is compatible with the phases here); the FFI/ABI findings are in `docs/C_DEPENDENCY.md`.

| # | Limitation (verified) | Fix | Unlocks (kills which `dv_*` family) |
|---|---|---|---|
| L1 | Lexer has no `\x1b`/`\u` escapes — ANSI cannot be written in a `.sn` literal at all | `\xHH`, `\u{XXXX}` in lexer + fmt + LSP | all style/colour constants (`style-20..51` in term.c) |
| L2 | No `extern struct` — `termios`, `pollfd`, `sigaction` are hand-offset C; **and the FFI zero-extends negative returns from extern `.o`** (`-1` → `4294967295`, documented in doshvibe NOTES) | `extern struct` with `#[repr(C)]` layout + `extern const`; fix sign-extension in the FFI lowering | raw mode, poll, signal bindings written **in `.sn`** |
| L3 | No owned handle for values that outlive the stack (`own<T>`); OS resources ride on `int`/`ptr` | `own<T>` moved on assignment, released by `defer`/scope exit | raw-mode restore-on-exit, termios copies, stream handles |
| L4 | No terminal surface at all: zero `termios`/`isatty`/`SIGWINCH` in runtime.c; `std.io` is a 3-line `println` | `std.sys` + `std.term` (see §4) | `dv_raw_*`, `dv_is_tty`, `dv_term_*`, `dv_alt_*`, `dv_cursor_*`, `dv_watch_signals`, `dv_take_resize` |
| L5 | No timed/non-blocking input; no key decode (Esc window, SGR mouse, bracketed paste) | `read_key(timeout_ms)` primitive in the syscall shim; decode as `.sn` logic (ADTs + match already exist) | `dv_read_key`, `dv_read_byte`, `dv_peek_ready`, `dv_mouse_*`, `dv_paste_*` |
| L6 | No Unicode display width / graphemes; strings are byte-sliced | `str.width()`, grapheme iteration, codepoint-aware slicing in `std.string`/`std.utf8` | `dv_cols_of`, `dv_prev/next_char_len`, `dv_align_char`, `dv_wrap` |
| L7 | `std.process` is run-to-completion: no pipes, no timeout, no live child, no kill | live child (spawn + stdin write + poll stdout + wait/kill), env set/list, cwd get/set | `dv_exec*`, `dv_mcp_start/send/close` |
| L8 | `std.http` is buffered one-shot; no streaming/SSE; green tasks can't yield through blocking C | readiness-based streaming (`poll`-driven reads over `std.sys`), integrate with the green scheduler so `await` can yield | `dv_stream_*`, `dv_tune_http` |
| L9 | No fixed-size arrays (`[T; N]`) — the natural type for the cell grid, buffers, hash tables | `[T; N]` with bounds checks the checker can discharge | the 512×512 cell grid + diff renderer as `.sn` |
| L10 | No `set<T>` / compound map keys (hash/eq contract) | `set<T>`, two-part + user-defined keys | stdlib internals, checkpoint stores |
| L11 | Errors carry one string | error kinds + payload + cause (ties into the E-code registry from `ecodes.rs`) | honest stdlib error surfaces |

## 4. Target architecture (the better approach)

```
L4  apps                      doshvibe .sn, user programs
L3  stdlib in .sn             std.term std.process std.stream std.utf8 std.io
                             std.json std.http std.crypto std.set
                             (collections: list/map — later lanes/lcell/morton)
L2  OS bindings in .sn        extern struct termios/pollfd/sigaction, extern const,
                             own<T> handles, signal surface (constrained like irq fn)
L1  sn_sys.c  — THE ONLY C    ~1–1.5k lines: termios, poll/signal, fork/exec/pipes,
                             sockets, read/write, clock. Audited once, fingerprinted,
                             shipped with every binary — like Rust's std::sys.
```

Rules that make this hold:

1. **One C file, not one per app.** `sn_sys.c` is the single syscall shim; nothing else in userspace links C. `term.c`-style private shims become impossible because the surface exists above them.
2. **Policy moves up, syscalls stay down.** A JSON parser, an SSE reader, a key decoder, a cell-grid diff renderer are *logic* — they belong in `.sn` where the checker, contracts, and the E-code registry can see them. `poll()`, `tcsetattr()`, `sigaction()` are *syscalls* — they stay in L1, like every serious language's runtime.
3. **Inline asm is the freestanding escape hatch, not the default.** `asm { ... }` already lowers to LLVM `call asm sideeffect` — for `--freestanding` targets `std.sys` can be backed by raw syscall stubs instead of libc, Go-style. Hosted builds keep libc for portability (it handles the platform quirks Rust also delegates to it).
4. **The FFI boundary becomes type-safe.** `extern struct` + fixed sign extension means doshvibe's `shim.sn`-style hand-rolled ABI discipline (sentinel codes 1001+, index+1 returns) is no longer needed — the compiler checks it.

## 5. Phased plan with gates

Every phase lands with regression tests in `compiler/tests/` and must keep the golden suite (214) + fixes suite green and the example sweep at 220/105-or-better. Bench parity is measured with `bench/` (BENCH discipline: name the gate, keep the measurement).

### Phase A — Unlock the boundary (compiler work, no behavior change to apps)
- **A1:** `\xHH` / `\u{XXXX}` escapes in lexer + fmt + LSP (GAPS 1.2; small).
- **A2:** FFI sign-extension fix — extern returns must sign-extend (doshvibe's sentinel workaround documents the bug; add a regression test with a C fn returning `-1`).
- **A3:** `extern struct` + `extern const` + C callbacks (GAPS 1.3).
- **A4:** `own<T>` + generic `defer` (GAPS 1.4).
- **A5:** `str.width()` + graphemes (GAPS 1.1 item 4); `[T; N]` fixed arrays (GAPS 3.6); `set<T>` (GAPS 2.5).
- Gate: golden suite green; new features each have a failing-then-passing test.

### Phase B — `std.sys` + `std.term`; replace `term.c`
- **B1:** `sn_sys.c` syscall shim in the compiler tree (replaces the syscall-shaped part of `runtime.c`'s surface; runtime.c keeps its policy until Phase C).
- **B2:** `std.term` in `.sn`: `is_tty()`, `size()`, `raw_on/off()` (restore via `defer` + `own<T>`), `read_key(timeout_ms)`, alt screen, cursor; Esc/mouse/paste decode as `.sn` over ADTs; signal surface (`on_signal("winch", fn)` constrained like `irq fn`).
- **B3:** Port `doshvibe/src/tui.sn` + `shim.sn` to `std.term`/`std.process`/`std.stream`; delete `native/term.c`.
- Gate: doshvibe's full PTY suite (`pty_edit`, `pty_panel`, `pty_select`, `pty_frame`, `pty_stream`, `tui_new`, `wf_panel`, `think_stream`) green **on the `.sn` implementation**, with the measured frame-diff numbers preserved (54 B/keypress class parity). `term.c`'s nine audited bugs become impossible-by-construction (checker-visible code).

### Phase C — The runtime diet (move `runtime.c` policy to `.sn`)
Order by (pure logic first, perf-critical last):
- **C1:** `std.json` (the 20 C fns → `.sn` over `StringBuilder` + ADT values). Gate: golden JSON tests byte-identical.
- **C2:** `std.process`/`std.stream`/`std.http`/`std.net` (7 HTTP + 8 TCP C fns → `.sn` over `std.sys` sockets + poll; streaming + green-scheduler yield = the L8 fix, which also un-does doshvibe's "council/ultra run sequentially" limitation).
- **C3:** `std.crypto` (sha256/md5/hmac are pure logic; measure — keep C only if `.sn` is meaningfully slower on `bench/`).
- **C4:** the perf-critical USP collections (lanes, lcell, morton/hilbert, tapes, links, pools). **Honest rule:** move only where `bench/` shows parity; where `.sn` loses, keep the C and *say so* in the module header — same discipline as `dbm.rs`' "named, not claimed".
- Gate per subsystem: golden suite green + bench delta reported. `runtime.c` shrinks subsystem by subsystem toward `sn_sys.c`.

### Phase D — Merge with the self-hosting track
- With L1–L11 in place, `SELF_HOSTING_GAP_ANALYSIS.md`'s remaining ⚠ items (set/compound keys — done in A5) close; the self-hosted lexer (already done) gets its parser on the same stdlib. Not this plan's critical path.

## 6. What stays C, and why (the honest boundary)

- `sn_sys.c` syscalls + libc: portability and correctness of platform quirks (the same reason Rust links libc). Optionally replaced by inline-asm syscall stubs for freestanding builds, where the platform list is fixed and small.
- `runtime.c` subsystems that lose their bench gate (if any) — documented per module, not silent.
- snc itself (Rust + LLVM/clang) — the compiler is already another language's problem; that track is `SELF_HOSTING_GAP_ANALYSIS.md`, Phase D.

## 7. Risks

- **Perf regressions in C4** are the real risk (ARC + bounds-checked `.sn` vs hand-tuned C). Mitigation: bench gate per subsystem, keep-and-document rule.
- **Green-scheduler integration (L8)** is the deepest change (touches the runtime's blocking-call discipline). Do it last in Phase C, after streaming exists.
- **Scope creep**: this plan deliberately does NOT include operator overloading, macros/comptime, or the compiler self-host (GAPS 3.9/3.10 and Phase D respectively).

## 8. Doc hygiene (do while landing Phase A)

- `SELF_HOSTING_GAP_ANALYSIS.md`: the checklist says ADTs/match/generics "Ready" while the prose sections still describe them as missing, and StringBuilder shipped — reconcile prose to the checklist.
- `docs/GAPS.md` §1.1/§1.2 should link here for the strategy behind the tactics.

---

**The one-line answer:** the better approach is to stop extending C and start *binding* it — one thin audited `sn_sys.c`, `extern struct` so OS types are checkable from `.sn`, and every `dv_*` family promoted into a real `std.*` module — so `term.c` dies by replacement, not by patch, and `runtime.c` shrinks by migration with bench parity gates.

---

## 9. The term.c port map (2026-12-21 — Phase B shipped)

Every `doshvibe/native/term.c` family and its std.* replacement. This is
the checklist for the port that deletes term.c.

| term.c family | Replacement | Status |
|---|---|---|
| `dv_is_tty`, `dv_raw_on/off` | `std.term.raw_on/raw_off` + `is_tty` (termios via A3 structs; cfmakeraw) | ✅ shipped |
| `dv_term_rows/cols`, `dv_take_resize` | `std.term.size()` + `std.sys.watch_sig(SIGWINCH)/took_sig` | ✅ shipped |
| `dv_read_key`, `dv_read_byte`, `dv_peek_ready` | `std.term.read_key(timeout)` — the full Esc-window/CSI/SS3/SGR-mouse/paste decoder in `.sn` over poll | ✅ shipped |
| `dv_mouse_*`, `dv_paste_on/off` | the decoder emits raw SGR/paste sequences; mouse-on/off are ANSI literals via `emit` | ✅ shipped |
| `dv_puts/puts_c/hrule/clear_rows/frame_flush` | `emit` (unbuffered write) + `cursor(r,c)` + `print_at`; the cell grid is `byte[N x M]` (A6 packed arrays) | ✅ primitives shipped |
| `dv_cols_of`, `dv_prev/next_char_len`, `dv_align_char`, `dv_wrap` | `str.width()` (A5a) + `grapheme_count` (A7) + fixed arrays for buffers | ✅ shipped |
| `dv_alt_screen_*`, `dv_cursor_*` | `std.term.alt_on/alt_off/cursor_show/cursor_hide/cursor/clear` | ✅ shipped |
| `dv_exec` (+out), `dv_mcp_start/send/close` | `std.process` (`Proc`: pipes, timeout reads, SIGKILL-budget waits) + `std.stream` (`LineStream`) | ✅ shipped |
| `dv_stream_*` (curl -sN SSE) | `std.stream` over a `Proc` curl child (policy in `.sn`) | ✅ shipped |
| `dv_watch_signals`, SIGTERM/SIGHUP teardown | `std.sys.watch_sig/take_sig` + `defer` blocks | ✅ shipped |
| `dv_chr`, `dv_str_find`, `dv_is_digits`, `dv_parse_int` | `chr_byte` (std.term) / `str.find` (exists) / `.sn` helpers | ✅ shipped |
| `dv_chmod`, `dv_mkdir`, `dv_file_size`, `dv_cwd`, `dv_hostname` | shim externs over libc (chmod/mkdir/getcwd/gethostname/lseek) | ✅ ported |
| `dv_clipboard_copy/image` | `std.process` children (`pbcopy`, `pbpaste`, `osascript`) — policy in `.sn` | ✅ ported |
| `dv_sleep_ms`, `dv_timer_*`, `dv_tune_http` | usleep extern + time_now_ms timers + the shim's http timeout knob | ✅ ported |

**The port itself is DONE (2026-12-22):** doshvibe's shim.sn is pure
SNlang, `native/term.c` is deleted, and its PTY gate (pty_edit 7/7,
pty_panel 12/12, pty_select 3/3) plus `make check` pass with zero C.
See VERIFIED_USAGE_NOTES sixth pass for the four compiler bugs the
port flushed out.

## 10. Phase B evidence (2026-12-21)

- `compiler/tests/upgrade_b.rs` — PTY-driven (python pty module, the
  doshvibe-test pattern): raw mode/geometry/key decode under a real
  pty; non-tty fallbacks; signal flags.
- `examples/term_tui_demo.sn` — a working TUI in pure `.sn` (alt
  screen, checker grid, arrow-key cursor, defer restore).
- Full suite 287/287; sweep 226/105 with the failure set identical to
  baseline; release `./snc` rebuilt.

## 11. A11 — own<T> auto-release (2026-12-21, user-approved follow-on)

The destructor convention shipped with **no new syntax**: `fn drop()` on a
blueprint is the release hook (a naming convention, exactly like `create`
factories and `main`).

```sn
blueprint Handle {
    ptr raw

    fn drop() {
        close_handle(self.raw)
    }
}

fn main() {
    own<Handle> h = open()   // adopt: scope exit calls Handle.drop exactly once
    own<Handle> h2 = h        // move: h's slot is nulled — h's release is a no-op
}                            // exit: ONE drop (h2's), never two
```

Mechanics: the decl arms a defer whose closure captures the binding's
ALLOCA ADDRESS (re-loaded at exit — not a by-value copy), null-checks,
calls the drop method, and re-nulls (idempotent). Moves null the moved-from
slot at the copy site (Decl and Assign paths). Functions with synthesized
releases get the defer machinery armed even without a literal `defer`
statement. Release granularity is function exit — the same granularity as
`defer` itself; block-level scopes are the honest future work.
