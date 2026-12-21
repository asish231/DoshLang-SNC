# CONTEXT_MAP — Phase B implementation (persistent-code run 2)

**Goal (verbatim):** "complete it all which are not done yet and well fully implement it all"

Repo: /Users/asishsharma/programming/assembly (snc 0.3.1). Everything below is
verified from this session's probes unless marked otherwise; the scout's
report covers the five unknown areas (file: `SCOUT2.md` when it lands).

## Compiler touch points (all verified by probes this session)

| Mechanism | Where | Shape |
|---|---|---|
| String escapes | lexer.rs lex_string | `\xHH` (≤0x7F), `\u{XXXX}` — A1 shipped |
| Extern block parsing | parser.rs parse_extern | funcs + `struct` (ident) + `const` — A3 shipped |
| Record layout | check.rs layout_record | packed → `abi_align` per field, size rounded to max align — #[repr(C)] verified |
| FFI marshalling | ir.rs ffi_call / ffi_param_ty / ffi_ret_ty / as_ptr | narrow returns sext/zext (A2), narrow args trunc (ffi_arg_narrow), records pass storage to `ptr` params, `own<T>` unwraps |
| Runtime builtins | check.rs gate list (~7370) + ident_call ret table (~8720) + ir.rs lowering (~4974) + llvm.rs declares | the 3-table mechanism for `set_*`-style builtins |
| Method dispatch | check.rs method_ret (10725 big match) + member-style table (~11160) + ir.rs method_call match (~5982) | all three must get new methods; the IR fallthrough is a silent `("0", Void)` — any checker/IR asymmetry = silent no-op (the map.insert bug) |
| Type extensions | types.rs Type enum + Display/to_type_ast/ast_to_type/abi_size/abi_align/is_ptr + ir.rs llty + lsp.rs type_name/type_ast_name | adding Own/Array required exactly: types.rs (5 fns), lsp.rs (2), check.rs resolve/substitute/infer, parser branch — exhaustive matches fail loudly at build |
| Move bookkeeping | check.rs self.moved (insert on own assign/decl, remove on assign revive, error on Ident read with own-specific message) | reuse of the link/chan moved machinery |
| Decl lowering | ir.rs Stmt::Decl: alloca via llty, zero-store defaults, my Array zero-init + list-literal stores + value-copy guard | |
| Index read | ir.rs expr() Index arm (~2872+): bounds-check branch + gep + load (Array arm FIRST in the match) | NOTE: ir.rs has multiple Index arms — expr (read), lvalue_addr, the assign path (~1455); putting code in the wrong one was a real bug this session |
| Defer/spawn captures | ir.rs lower_closure + spawn env boxing | ptr-valued captures need `t.is_ptr()` — Own delegates via is_ptr (fixed) |
| runtime.c additions this session | sn_str_width/sn_str_char_count (UTF-8 + 204-range table), sn_map_remove (backward-shift), sn_set_* (map reuse) | C additions must be defined AFTER their dependencies (forward-decl discipline) |
| stdlib module pattern | stdlib/std/*.sn: doc header + blueprint{ptr raw} + static new + methods + factory fns | ZSet/Pool precedent; generic blueprint methods DON'T keep T abstract (gap 3.11 — Set/StrSet workaround) |

## Phase A shipped surface (all regression-tested, 20/20 in tests/upgrade_a.rs)

Escapes; FFI sign-extension (`-> i32` etc.); extern struct/const (#[repr(C)]
ABI byte-exact vs C); own<T> (adopt/move/revive/FFI unwrap/defer release);
str.width()/char_count(); map.remove + std.set (Set/StrSet + algebra);
map.insert silent-no-op fix; int grid[N] (zero-init, bounds-checked, literal
init, value-copy, .length()).

## What Phase B needs (the not-done list)

1. std.sys: libc bindings via `extern "c"` (works TODAY with A2/A3: isatty,
   tcgetattr/tcsetattr via extern struct Termios + consts, ioctl TIOCGWINSZ
   via PollFd-style struct, poll via pollfd struct, read/write). Signal
   surface: runtime flag-setting handler (sigaction in C, poll from .sn) —
   no user callbacks in v1 (SN fns aren't signal-safe; the honest design).
2. std.term: raw_on/raw_off (termios), size, is_tty, read_key(timeout_ms)
   with Esc-window/SGR mouse/bracketed-paste decode — pure .sn over std.sys
   + A1 ANSI + A6 buffers + A5 width.
3. std.process: live child, pipes, timeout, kill — runtime sn_proc_* shim
   (thin C: posix_spawn/fork+exec discipline TBD by scout) + .sn module.
4. std.stream: streaming reads over std.process (poll-driven) — .sn policy.
5. A7 graphemes: cluster walks (base + combining/VS16/ZWJ + RI pairs) over
   the existing cp table machinery in runtime.c.
6. A8 generic Set<T>: attempt the checker fix (scout question 1).
7. A10 C callbacks: trampoline design (scout question 2).
8. own<T> auto-release: needs a destructor convention = NEW SYNTAX →
   ask user at the end (P5), do not invent silently.

## Conventions & gates

- Tests: compiler/tests/upgrade_a.rs pattern (binary via CARGO_BIN_EXE_snc,
  temp dirs, build_and_run, compile_error_contains); full suite must stay
  green (284 tests baseline); example sweep baseline 225 ok/105 fail
  (identical failure set rule); release ./snc rebuilt via cargo build
  --release + cp; wasm32 --lib check must stay clean.
- Every feature lands with: runnable example + regression test(s) whose
  expected values are hand-computed (or C-computed for ABI).
- No md files committed (user rule); no commits unless asked.
