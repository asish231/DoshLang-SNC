# SNlang — What the Language Is Missing

**Written:** 2026-12-19, against the working tree of this repo (`snc 0.3.1`).

The goal of this file is to be a backlog of things SNlang cannot do today, ordered so you can work through it from top to bottom. Each item was checked against the compiler source (`compiler/src/`), the runtime (`compiler/runtime.c`), the standard library (`stdlib/std/`) and the spec (`SNLANG_SPEC.md`), not against the README or the design notes under `approch/`.

**How to read the status column**

| Mark | Meaning |
|---|---|
| Missing | There is no syntax and no runtime support. |
| Partial | Something exists, but it stops short in a way that forces workarounds. |
| Doc gap | The feature works; the spec or docs describe it wrongly or not at all. |
| Trap | A rule that looks like one thing and behaves like another. |

Items are grouped by how much they block real programs. Items inside a group are not ranked.

---

## 1. What real programs hit first

These are the gaps that `doshvibe` (your SNlang command-line app) had to work around by writing C.

### 1.1 No terminal or console support — Missing

This is the single largest gap for command-line programs. `compiler/runtime.c` contains zero references to `termios`, `isatty` or `SIGWINCH`, and `stdlib/std/io.sn` is one three-line function (`println`).

What does not exist:

| Need | Today |
|---|---|
| Raw mode on / off (`tcsetattr`, `ICANON`, `ECHO`) | Nothing. Requires C. |
| Detect whether stdout is a terminal (`isatty`) | Nothing. Requires C. |
| Terminal size, rows and columns (`ioctl TIOCGWINSZ`) | Nothing. Requires C. |
| Resize notification (`SIGWINCH`) | Nothing. Requires C. |
| Mouse reporting, alt screen, cursor show / hide | Nothing. Requires C. |
| Unicode character width (east-asian wide, combining marks) | Nothing. Requires C. |
| Reading one key press without waiting for Enter | Nothing. Requires C. |
| Clean shutdown on `Ctrl-C`, `SIGTERM`, `SIGHUP` | Nothing. Requires C. |
| ANSI colour and styles | Nothing usable from SNlang. See 1.2. |

The only console input is `input(prompt)` in the runtime (`sn_input`), which reads one line.

**What to build**

1. A `std.term` module: `is_tty()`, `size() -> (int, int)`, `raw_on()`, `raw_off()`, `read_key(timeout_ms)`, and restore-on-exit through `defer`.
2. Escape-sequence decoding in the runtime: arrow keys, function keys, mouse events, the resize key.
3. A signal surface: `on_signal("winch", handler)` with the handler constrained the same way `irq fn` already constrains interrupt handlers.
4. Cell width: `str.width()` and a grapheme iterator, so `len()` (bytes) is no longer the only measure.

**Payoff:** `doshvibe/native/term.c` is 1,738 lines of C that exists mostly because of this gap, and `doshvibe/src/shim.sn` declares 67 functions from it. Every one of its documented bugs (cursor hidden, rows past 256 never drawn, dropped combining marks, resize read as a bare Esc) was a bug in code your compiler cannot check. The measured findings for this file are in `docs/C_DEPENDENCY.md`.

### 1.2 String escapes — DONE (2026-12-21, A1)

`\xHH` (0x00..=0x7F, Rust semantics — the ANSI control range) and `\u{XXXX}`
(surrogates and >U+10FFFF rejected at lex time) shipped in the lexer.
Regression tests in `compiler/tests/upgrade_a.rs`; `examples/string_escapes.sn`
prints real ANSI. The formatter is line-based (never rewrites string
contents) and the LSP renders decoded text, so no further sync was needed.
### 1.3 C interop: struct + const DONE (2026-12-21, A3) — callbacks Partial

`extern "c" { struct Name { fields } const NAME = value }` shipped inside
the extern block (the user-approved form): #[repr(C)] alignment computed and
checked by the compiler (verified byte-exact against C's own sizeof/offsetof
on a mixed-width struct, both directions), constants folded at every use,
records pass to extern `ptr` params. `examples/extern_struct.sn` is a live
libc binding (PollFd + POLLIN/POLLOUT + getpid); regression tests pin the
ABI. Still open: C callbacks (passing an SNlang fn to C) and `extern const`
for non-int values.

`extern "lib" { ... }` works for flat functions, and `ptr` with `ptr_load` / `ptr_store` covers raw memory. But a C struct such as `struct termios` has no SNlang side, so every field is an offset loaded by hand. That is the same class of bug as the pointer arithmetic the language is designed to remove.

**What to build**

1. `extern struct termios { c_iflag: u32, ... }` with `#[repr(C)]` layout, so `termios ptr` field access lowers to a real load.
2. C enum constants and `#define` constants imported from headers, or at least an `extern const`.
3. Passing an SNlang function to C as a callback (today only a narrow case works, if any).

**Confirmed syntax:** the accepted form is `extern "c" { fn getpid() -> int }`, and it also accepts an absolute path to a `.o`, `.a` or `.dylib`. Tested in `docs/C_DEPENDENCY.md`.

### 1.4 Owned handles — DONE including auto-release (2026-12-21, A4+A11)

`own<T>` shipped COMPLETE including auto-release (A11): adopt, MOVE on
assignment (checked error; re-assignment revives), unwrap at the FFI
boundary, and — the `fn drop()` blueprint convention — automatic scope-exit
release for `own<Blueprint>` where the blueprint declares `fn drop()`
(address-capture defer, null-guarded; moves null the source slot, so a
moved-from binding releases nothing). `own<ptr>` and friends without a drop
convention stay explicit-defer by design. Automatic release runs at
FUNCTION exit (the defer machinery's granularity — same as `defer`).

**What to build:** an owned handle type (`own<T>`, moved on assignment, released by `defer` or scope exit), plus a generic `defer` that works for any value.

---

## 2. Standard library

The standard library is 2,047 lines across 19 modules. `io.sn` has 3 lines, `time.sn` 11, `json.sn` 17, `path.sn` 15.

### 2.1 `std.io` — Missing

`print` and `println` only.

| Need | Status |
|---|---|
| `read_line()` without a prompt | Missing (`input(prompt)` always prints something) |
| Formatted output with width, padding, alignment | Missing |
| Number formatting (grouping, fixed decimals, hex, binary) | Missing |
| `eprint` / printing to stderr | Missing |
| Writing to a file or socket through one interface | Missing |
| Reading all of stdin | Missing |

### 2.2 `std.math` — Partial

Six integer functions: `abs`, `max`, `min`, `pow`, `clamp`, `sign`.

| Need | Status |
|---|---|
| `sqrt`, `sin`, `cos`, `tan`, `log`, `exp` | Missing |
| `floor`, `ceil`, `round`, `trunc` | Missing |
| `PI`, `E` constants | Missing |
| Integer division and remainder helpers, `gcd`, `lcm` | Missing |
| Saturating and wrapping arithmetic | Missing |
| Random numbers | Missing (nothing in the stdlib) |
| Bit operations exposed as functions (`popcount`, `clz`, `rotl`) | Missing as functions |

### 2.3 `std.time` — Partial

`now_ms()`, `sleep_ms(ms)`, `format(ms)`.

| Need | Status |
|---|---|
| A monotonic clock and a high-resolution timer | Missing (`now_ms` is the only clock) |
| Calendar types: year, month, day, weekday, hour | Missing (no date type at all) |
| Time zones and UTC conversion | Missing |
| Duration arithmetic and timers | Missing |
| Parsing a timestamp | Missing |

### 2.4 `std.str` — Partial

`isEmpty`, `repeat` and `StringBuilder` (`append`, `append_int`, `append_byte`, `to_str`, `len`, `clear`). String *methods* such as `.find`, `.length()` and slices exist as built-ins; the gaps below are the string operations that exist neither as methods nor as functions.

| Need | Status |
|---|---|
| Split and join | Split exists as a built-in; `join` needs checking |
| Trim, `to_upper`, `to_lower` | Verify as methods; not in `string.sn` |
| `starts_with`, `ends_with`, `contains` | Verify as methods; not in `string.sn` |
| `replace` | Not confirmed |
| Parsing numbers from text (`parse_int`, `parse_float`) | Not confirmed |
| Unicode: iterate characters, normalise, case-fold | Missing |
| `StringBuilder` for floats and with a `fmt` method | Missing |

**First step here:** many of these are probably built-in methods that were never listed in one place. Write one program that tries each of them, then turn the result into a method table in `docs/LANGUAGE.md` before adding anything.

### 2.5 `set<T>` — DONE (2026-12-21, A5b)

Shipped as `stdlib/std/set.sn` (`Set` + `StrSet`, the std.pool/std.delta
concrete-blueprint precedent): exact removal, union/intersect/difference/
subset/copy written in SNlang, over the runtime map table reused with a
unit value (CPython's set shape — reuse, not a second hash table).
`map.remove(k) -> bool` is the new primitive (backward-shift delete,
mirroring the proven ZSet removal); regression tests in
`compiler/tests/upgrade_a.rs`. A single generic `Set<T>` is blocked by the
checker gap recorded in 3.11.

There is no set type in the checker or the runtime. The only way to get one today is `map<T, bool>`.

**What to build:** `set<T>` backed by the map's hash table: `add`, `has`, `remove`, `len`, `union`, `intersect`, `difference`, `in`.

### 2.6 Map keys — Partial

`sn_map_new(key_kind, val_kind)` stores a single `int64_t` per key with a stored hash. `docs/LANGUAGE.md` says composite keys (`record`, `blueprint`) are rejected at compile time.

| Key type | Status |
|---|---|
| `int`, `str`, `bool`, enum values | Works |
| Two strings, a string and a number | Not possible without a C shim. `doshvibe` needed one. |
| `record` as a key | Rejected |
| User-defined hash and equality | Missing |

**What to build:** key kinds for `(int, int)`, `(int, str)`, `(str, str)` in the runtime, then a `hash()` + `equals()` contract that lets a `record` be a key.

### 2.7 `std.json` — Partial

17 lines of wrappers. Confirm before relying on it: nested objects and arrays, encoding a blueprint or record, number precision, error positions.

### 2.8 `std.net` — Partial

TCP only: `listen`, `connect`, `accept`, `read`, `write`, `close`, `wait_read`, and HTTP `get`.

| Need | Status |
|---|---|
| TLS | Not in the library; HTTPS behaviour of `get` unverified |
| HTTP: headers, POST, status codes, streaming | Missing |
| JSON Web Tokens and sessions | Missing |
| DNS and host lookup | Missing |
| UDP | Missing |
| WebSocket | Missing |

### 2.9 `std.file` and `std.path` — Partial

`read`, `write`, `exists`, `list_dir`, and a 15-line path module.

| Need | Status |
|---|---|
| Metadata: size, modified time, is directory | Not confirmed |
| Delete, rename, copy | Not confirmed |
| Recursive listing and walking | Missing (confirm) |
| Temp files and directories | Missing |
| Watching a file for changes | Missing (the LSP has no way to see edits on disk) |
| Path: extension, stem, join, relative, home directory | Partial; confirm each |

### 2.10 `std.process` — Partial

`getenv`, `exit`, `args`, `exec(cmd, args)`, `system(cmd)`.

| Need | Status |
|---|---|
| A live child process: write to its stdin, read its stdout while it runs, wait, kill | Missing (`exec` runs to completion) |
| Environment: `setenv`, list all variables | Missing |
| Working directory: get and set | Missing |
| Exit status decoding: signal versus code | Not confirmed |
| Pipes | Missing |

**Payoff:** a live child process is needed for the LSP to drive `clang` with progress, and for any tool that shells out.

---

## 3. Types and data modelling

### 3.1 Closures cannot change what they capture — Partial

`docs/LANGUAGE.md`: closures capture "by immutable snapshot", and assigning to a captured variable inside the closure is a compile error. The same page calls this a strength. It rules out counters, accumulators, caches and most callbacks that keep state.

**What to build:** explicit mutable capture (`fn mut (…) { }` or a `capture mut x` clause), checked by the borrow checker so a mutable capture cannot escape into `spawn`.

### 3.2 Contracts have no default methods — Missing

A `contract` holds signatures only. Every blueprint that `follows` it repeats the same body for any shared method.

**What to build:** a method with a body inside `contract`, inherited by every conforming blueprint, overridable.

### 3.3 Contracts as values are limited — Unverified

Spec §15 gives `follows A, B`. Not confirmed in this pass: whether a function parameter can take two contracts at once, whether a value of contract type can be tested for its concrete blueprint, and whether a contract can refer to another contract (`follows` inside a contract).

### 3.4 No destructuring assignment — Missing

`int x, int y = point()` style multiple returns exist for calls. There is no `a, b = b, a` swap confirmed, no record destructuring (`int x, int y = p`), and no nested patterns in `match` (matching a variant inside a variant).

### 3.5 Sized integers and fixed-width behaviour — Doc gap

The checker knows `i8`, `i16`, `i32`, `u8`, `u32` (and others), but `SNLANG_SPEC.md` §2 lists only `int`, `dec(X)`, `str`, `bool` and `byte`. The spec should state the full set, the range of each, and what happens on overflow (wrap, saturate, or error).

### 3.6 Fixed-size arrays — DONE (2026-12-21, A6)

`int grid[16]` shipped (the user-approved C-style form): zero-initialized at
declaration, bounds-checked at every index (out-of-bounds is a fail-fast
panic), list-literal init, whole-array value copies, `.length()` in the
type. The check's compile-time elimination for provably-in-range indices is
the contracts integration (future).

There is `list<T>` (heap) and `ptr` (a growable byte buffer in `std.bytes`). There is no `[T; N]` stack array with a length known at compile time. That is the natural type for a lookup table, a 16-byte hash, or the terminal cell grid.

**What to build:** `[T; N]` with bounds checking that the compiler can remove when the index is provably in range.

### 3.7 `float` is under-specified — Partial

`float` exists in the grammar and the checker (a `double`). The spec gives it no section: no literal rules, no math functions (see 2.2), no statement on whether `dec(X)` or `float` is the recommended type for money and measurement.

### 3.8 `any` is an MVP — Partial

The spec says: boxed `int` / `str` / `bool` only. It cannot hold a blueprint value, a list, a record or an enum.

### 3.9 No operator overloading — Missing

A search of the parser found no `operator` keyword or dunder methods. `record Point` cannot define `+` or `==`. In particular, `==` on records and lists compares in whatever way the runtime chooses, and the user cannot define it. Confirm what `==` does for `record` values today and document it.

### 3.10 No macros or compile-time evaluation — Missing

There is no `comptime`, no constant functions usable in array sizes or `requires` clauses, and no macro or code generation. `const` exists but is limited to simple values.

---

### 3.11 Blueprint type params in method bodies — CLOSED (2026-12-21, A8)

Fixed: `instantiate_blueprint` now substitutes METHOD BODIES exactly like
generic functions always did (`instantiate_fn`'s `substitute_stmts`), so a
generic blueprint's own T stays honest inside its methods. The IR half —
two instances sharing the template body's expr spans, so `expr_ty`'s want
could be the other instance's type — is fixed in the Ident lowering: the
LOCAL's alloca decides representation; a ptr-ness disagreement between
want and local is cross-instance contamination and the local wins.
`stdlib/std/set.sn` is now ONE generic `Set<T>` (was Set/StrSet).
---

### 3.12 Variadic C functions cannot be called via extern — Missing (found 2026-12-22)

`ioctl(2)` (and friends like `open` with mode) are variadic in C, and
Apple's arm64 varargs ABI passes variadic arguments ON THE STACK — a
plain `extern` declaration passes arg3 in x2, where the real callee never
looks: the call "succeeds" (rc=0) while writing its payload to whatever
address the stack slot happens to hold. Found by the doshvibe port
(TIOCGWINSZ wrote the winsize elsewhere; rc=0 lied).
**Current honest workaround:** `sn_sys_ioctl` in the runtime syscall shim
(std.sys routes through it). **What to build:** a `@variadic(n)` extern
attribute so ffi_call emits the varargs stack-passing sequence for the
args past n; until then, variadic syscalls stay in the runtime layer.

---

## 4. Errors

### 4.1 Errors carry one string — Partial

`error("text")`, `.message()`, `try`, `errdefer`, and `match` on `T?`. There is no error kind, no attached payload, no source position, and no chaining of a cause.

**What to build, in order:**

1. Error kinds (a string or enum code) so callers can branch on the cause instead of comparing message text.
2. A payload: `error.not_found(path)`.
3. A cause chain: `wrap(err, "while loading config")` and `err.cause`.
4. Automatic capture of file and line at the `error(...)` site.
5. Backtraces on panic (check whether a panic today shows any location).

### 4.2 Errors and contracts on more items — Partial

From `docs/VERIFIED_USAGE_NOTES.md`: contract clauses (`requires` / `ensures`) are rejected on blueprint methods, on nested functions, on abstract functions and on generic functions. Each is an explicit error today.

---

## 5. Concurrency

`spawn`, `nursery`, `chan<T>`, locks and `async`/`await` exist.

| Need | Status |
|---|---|
| Awaiting several futures together | Not confirmed |
| Selecting across channels (wait on the first of several) | Not confirmed |
| Cancellation and timeouts on `await` | Not confirmed |
| Atomic counters and flags as language values | Partial: atomics exist in the runtime (35 uses) but are not exposed as a type |
| Task-local storage | Missing |
| Real `async` on the network functions | `std.net` is blocking; confirm whether `await` runs a function on the scheduler or only returns immediately |

---

## 6. Modules, packages and tooling

| Need | Status |
|---|---|
| Renaming an import (`use std.string as str`) | Not confirmed |
| Importing one item (`use std.string.StringBuilder`) | Not confirmed |
| Circular imports between modules | Not confirmed |
| Compile-time feature flags and conditional compilation | Missing |
| Build scripts and workspace of several packages | `sn.toml` is 78 bytes; confirm what it supports |
| A test runner that reports failures with file and line | `snc test` exists; output quality not reviewed |
| A debugger story (DWARF line tables, `snc debug` is listed in the handoff) | Not reviewed |
| A formatter check mode for CI (`snc fmt --check`) | Not confirmed |
| Doc comments and generated documentation | Missing |
| Attribute or decorator syntax | Missing |
| Standard error codes with a lookup (`snc explain E0701`) | Missing; the handoff lists `llm-dump` as a planned command |

---

## 7. Spec and documentation gaps

The spec describes things that are not true of the compiler. Each of these misleads a reader or a model.

1. **`async fn slowTask() -> int` with camelCase (spec §18).** Check whether the formatter or a lint rejects that name; the examples use snake_case.
2. **`sn.toml` field names.** `sn.lock.toml` exists; the fields it declares are not described anywhere.
3. **`docs/BAREMETAL_QEMU_SPEC.md`** describes unimplemented syntax (colon-form parameters, `@entry`, `-> !`). `VERIFIED_USAGE_NOTES.md` already says to keep it marked as a plan.
4. **`SELF_HOSTING_GAP_ANALYSIS.md`** is stale: its summary table marks pattern matching, algebraic enums and generic functions as "Ready", and those are implemented; its status is now history, not a backlog.
5. **Method reference.** There is no single table of string, list and map methods. `sweep` numbers in `VERIFIED_USAGE_NOTES.md` (325 files, 218 / 107) imply a large set of examples that do not compile; the list of which ones is not in the docs.
6. **Self-hosting status.** `SELF_HOSTING_GAP_ANALYSIS.md` planned `examples/selfhost_lexer.sn`. Confirm whether it exists and update the file.

---

## 7.1 Traps for users

These are not missing features. They are places where the language does something a new user will not expect, and each one deserves a line in the quick reference.

1. **String escapes** — `\x1b` does not work (see 1.2).
2. **Closures copy their captures** (see 3.1).
3. **`defer` is function-scoped and runs only if it was executed** (spec §25). A `defer` in a loop runs once per iteration.
4. **Map keys** must be a single integer-sized value (see 2.6).
5. **Constructors** — the rule for `new X(field: value)` binding both a field and a `create` parameter is written in `VERIFIED_USAGE_NOTES.md` only.
6. **Composite keys** are rejected in `map`.

---

## Summary table

| # | Gap | Status | Size |
|---|---|---|---|
| 1.1 | Terminal, console, signals, Unicode width | Missing | Large |
| 1.2 | `\x` and `\u` string escapes | **Done (A1)** | Small |
| 1.3 | C structs, constants | **Done (A3)**; callbacks open | Medium |
| 1.4 | Owned handles | **Done (A4+A11, move-checked + auto-drop)** | Medium |
| 2.1 | `std.io` formatting, stderr, stdin | Missing | Small |
| 2.1 | `read_line` without prompt | Missing | Small |
| 2.2 | Float math, random, bit functions | Partial | Small |
| 2.3 | Date, calendar, monotonic clock | Partial | Medium |
| 2.4 | String helpers | Partial | Small |
| 2.5 | `set<T>` | **Done (A5b)** | Small |
| 2.6 | Map with two-part and user-defined keys | Partial | Medium |
| 2.7 | JSON depth | Partial | Medium |
| 2.8 | HTTP headers and methods, TLS, UDP | Partial | Large |
| 2.9 | File metadata, delete, temp files, watching | Partial | Small |
| 2.10 | Live child process, pipes, environment | Partial | Medium |
| 3.1 | Mutable closure captures | Partial | Medium |
| 3.2 | Default methods in contracts | Missing | Medium |
| 3.4 | Destructuring and nested patterns | Missing | Medium |
| 3.5 | Sized integers in the spec | Doc gap | Small |
| 3.7 | `float` section in the spec | Doc gap | Small |
| 3.8 | `any` for all values | Partial | Medium |
| 3.9 | Operator overloading | Missing | Large |
| 3.10 | Compile-time evaluation | Missing | Large |
| 4.1 | Error kinds, payload, cause, position | Partial | Medium |
| 5 | Atomics as a type, task-local storage | Partial | Medium |
| 6 | Feature flags, doc comments, `snc explain` | Missing | Mixed |
| 7 | Stale and incorrect docs | Doc gap | Small |

---

## Suggested order

An order that front-loads the items which are small and unblock the most.

| Step | Task | Why first |
|---|---|---|
| 1 | `\xHH` and `\u{..}` escapes (1.2) | Small lexer change. Makes ANSI output possible from SNlang. |
| 2 | `std.io`: `read_line`, `eprint`, number and padding formatting (2.1) | Pure stdlib work, no compiler change. |
| 3 | Probe every string method and write the method table (2.4, 7.5) | You need to know what exists before adding to it. |
| 4 | `std.term` with raw mode, size, `is_tty`, key reading (1.1) | Removes most of `term.c`. Needs a signal surface. |
| 5 | `set<T>` and two-part map keys (2.5, 2.6) | Runtime work that `doshvibe` already needed. |
| 6 | `std.math`, `std.time` (2.2, 2.3) | Independent of the compiler. Can run alongside steps 4 and 5. |
| 7 | Error kinds and payloads (4.1) | Touches the checker; do it once the stdlib above is stable. |
| 8 | Mutable captures, then contract default methods (3.1, 3.2) | Touch the borrow checker. |
| 9 | C structs in `extern` (1.3) | Needed for a `termios` binding written in SNlang. |
| 10 | Fixed-size arrays, operator overloading, compile-time evaluation (3.6, 3.9, 3.10) | Large language changes. Plan these separately. |

**Rule of thumb:** steps 2, 3 and 6 need no compiler change. Steps 1, 4 and 5 need the lexer, the runtime, or both. Steps 7 to 10 change the type checker and should each get a regression test in `compiler/tests/fixes.rs` before the feature lands.
