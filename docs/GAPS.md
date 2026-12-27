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

### 1.1 No terminal or console support — DONE (2026-12-21, Phase B, macOS-first; Linux struct fork & grapheme iterator open)

*(Strategy behind these fixes: see `docs/PRODUCTION_READY_UPGRADE.md`.)*

When originally audited on 2026-12-19, `compiler/runtime.c` had zero terminal/console support, forcing `doshvibe/native/term.c` (1,738 lines, 67 shims). Phase A+B (`28a6371`) and `c45a0ab` closed this gap on macOS and deleted `doshvibe/native/term.c`:

- `stdlib/std/sys.sn`: `is_tty(fd)`, `Termios`/`Winsize`/`PollFd` C structs, `watch_sig(sig)` / `took_sig(sig)` flag polling, `ioctl` via `sn_sys_ioctl` (variadic shim; see 3.12).
- `stdlib/std/term.sn`: `raw_on()`, `raw_off()`, `size()`, `read_key(timeout_ms)` (30ms Esc window, CSI/SS3/SGR mouse/paste), `alt_on`/`off`, `cursor_*`, `emit`.
- `str.width()`, `str.char_count()`, `str.grapheme_count()` in the compiler/runtime (`A5a`, `A7`), plus `\xHH`/`\u{XXXX}` escapes (`A1`).

**Still partial:** `std.sys` struct layouts/constants are macOS-first (`Linux differences ... get their own fork when Linux builds land`, `stdlib/std/sys.sn:9-10`), `watch_sig` uses flag polling rather than user `on_signal` handlers, and a grapheme/codepoint iterator over `str` is still open.

### 1.2 String escapes — DONE (2026-12-21, A1)

*(Strategy: see `docs/PRODUCTION_READY_UPGRADE.md`.)*

`\xHH` (0x00..=0x7F, Rust semantics — the ANSI control range) and `\u{XXXX}`
(surrogates and >U+10FFFF rejected at lex time) shipped in the lexer.
Regression tests in `compiler/tests/upgrade_a.rs`; `examples/string_escapes.sn`
prints real ANSI. The formatter is line-based (never rewrites string
contents) and the LSP renders decoded text, so no further sync was needed.
### 1.3 C interop: struct + const DONE (2026-12-21, A3) — closure callbacks DONE (A10); bare fn ptrs open

`extern "c" { struct Name { fields } const NAME = value }` shipped inside
the extern block (the user-approved form): #[repr(C)] alignment computed and
checked by the compiler (verified byte-exact against C's own sizeof/offsetof
on a mixed-width struct, both directions), constants folded at every use,
records pass to extern `ptr` params. `examples/extern_struct.sn` is a live
libc binding (PollFd + POLLIN/POLLOUT + getpid); regression tests pin the
ABI. Phase A10 (`28a6371`) also shipped `sn_clos_fn` and `sn_clos_env` so C
APIs taking `(fn_ptr, env_ptr)` pairs can invoke SNlang closures.

**Still open:**
1. Bare env-less C function pointer callbacks (e.g. `qsort` taking `int (*)(const void *, const void *)`).
2. `extern const` for non-int values (floats/strings).
3. `@variadic(n)` extern attribute for variadic C functions like `ioctl`/`open` (see §3.12).

**Confirmed syntax:** the accepted form is `extern "c" { fn getpid() -> int }`, and it also accepts an absolute path to a `.o`, `.a` or `.dylib`. Tested in `docs/C_DEPENDENCY.md`.

### 1.4 Owned handles — DONE including auto-release (2026-12-21, A4+A11)

`own<T>` shipped COMPLETE including auto-release (A11): adopt, MOVE on
assignment (checked error; re-assignment revives), unwrap at the FFI
boundary, and — the `fn drop()` blueprint convention — automatic scope-exit
release for `own<Blueprint>` where the blueprint declares `fn drop()`
(address-capture defer, null-guarded; moves null the source slot, so a
moved-from binding releases nothing). `own<ptr>` and friends without a drop
convention stay explicit-defer by design. Automatic release runs at
FUNCTION exit (the defer machinery's granularity — same as `defer`);
block-level drop scopes remain future work.

---

## 2. Standard library

The standard library is 2,636 lines across 26 modules (grown from 2,047 lines across 19 modules with `sys.sn`, `term.sn`, `process.sn`, `stream.sn`, `set.sn`, etc.). `io.sn` has 3 lines, `time.sn` 11, `json.sn` 17, `path.sn` 15.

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

### 2.5 `set<T>` — DONE (2026-12-21, A5b; generic `Set<T>` A8)

Shipped as `stdlib/std/set.sn` (`Set<T>`, unified into one generic blueprint in A8 after 3.11 closed): exact removal, union/intersect/difference/subset/copy written in SNlang, over the runtime map table reused with a unit value (CPython's set shape — reuse, not a second hash table). `map.remove(k) -> bool` is the new primitive (backward-shift delete, mirroring the proven ZSet removal); regression tests in `compiler/tests/upgrade_a.rs` and `examples/set_collections.sn`. (Note: native `in` operator on `Set<T>` is not built in; callers use `s.has(k)`.)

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

### 2.10 `std.process` & `std.os` — Live Child DONE (B3); `setenv` / `cwd` Missing

`std.os`: `getenv`, `exit`, `args`, `exec(cmd, args)`, `system(cmd)`.
`std.process` (shipped Phase B3, `28a6371`): `Proc` (`start_proc`, `write_str`, `close_stdin`, `read_bytes`, `read_line`, `wait` with SIGKILL budget, `kill`) via `posix_spawn` + CLOEXEC pipes.

| Need | Status |
|---|---|
| A live child process: write to its stdin, read its stdout while it runs, wait, kill | **Done (`std.process.Proc`, B3)** |
| Environment: `setenv`, list all variables | Missing (`getenv` only in `std.os`) |
| Working directory: get and set | Missing |
| Exit status decoding: signal versus code | Partial (`wait` returns exit code / 137 on kill) |
| Pipes | **Done (`std.process.Proc` stdin/stdout pipes, B3)** |

**Payoff:** a live child process unblocked `std.stream` (`LineStream`, B4) and replaced `dv_exec`/`dv_mcp_*`.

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
type. Compile-time bounds-check elimination for provably-in-range indices
(contracts integration) remains future work.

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
| A formatter check mode for CI (`snc fmt --check`) | Missing (`main.rs:58-65, 344-351` writes files in-place only) |
| Doc comments and generated documentation | Missing |
| Attribute or decorator syntax | Missing |
| Standard error codes with a lookup (`snc explain E0701`) | `snc llm-dump` shipped (`83b749c`, `compiler/src/ecodes.rs`); `snc explain` still missing |

---

## 7. Spec and documentation gaps

The spec describes things that are not true of the compiler. Each of these misleads a reader or a model.

1. **`async fn slowTask() -> int` with camelCase (spec §18).** Check whether the formatter or a lint rejects that name; the examples use snake_case.
2. **`sn.toml` field names.** `sn.lock.toml` exists; the fields it declares are not described anywhere.
3. **`docs/BAREMETAL_QEMU_SPEC.md`** describes unimplemented syntax (colon-form parameters, `@entry`, `-> !`). `VERIFIED_USAGE_NOTES.md` already says to keep it marked as a plan.
4. **`SELF_HOSTING_GAP_ANALYSIS.md`** has been reconciled against `snc 0.3.1` (ADTs, match, generic functions, `StringBuilder`, and `std.set` shipped; compound map keys remain).
5. **Method reference.** There is no single table of string, list and map methods. `sweep` numbers in `VERIFIED_USAGE_NOTES.md` (updated to 331 top-level files: 226 ok / 105 fail at `c45a0ab`) imply a large set of examples that do not compile; the list of which ones is not in the docs.
6. **Self-hosting status.** `examples/selfhost_lexer.sn` exists, but is only a 10-line `0..9` loop stub (`README.md:209` and `SELF_HOSTING_GAP_ANALYSIS.md` updated to reflect this).

---

## 7.1 Traps for users

These are not missing features. They are places where the language does something a new user will not expect, and each one deserves a line in the quick reference.

1. **String escapes** — `\xHH` (`0x00..=0x7F`) and `\u{XXXX}` now work (shipped in A1; invalid escapes above `0x7F` or surrogates fail at lex time).
2. **Closures copy their captures** (see 3.1).
3. **`defer` is function-scoped and runs only if it was executed** (spec §25). A `defer` in a loop runs once per iteration.
4. **Map keys** must be a single integer-sized value or string (see 2.6).
5. **Constructors** — the rule for `new X(field: value)` binding both a field and a `create` parameter is written in `VERIFIED_USAGE_NOTES.md` only.
6. **Composite keys** are rejected in `map`.

---

## Summary table

| # | Gap | Status | Size |
|---|---|---|---|
| 1.1 | Terminal, console, signals, Unicode width | **Done (Phase B, macOS-first; Linux fork/iterators open)** | Large |
| 1.2 | `\x` and `\u` string escapes | **Done (A1)** | Small |
| 1.3 | C structs, constants | **Done (A3)**; closure ABI (`sn_clos_fn`/`env`, A10); bare C fn ptrs & `@variadic` open | Medium |
| 1.4 | Owned handles | **Done (A4+A11, move-checked + auto-drop)** | Medium |
| 2.1 | `std.io` formatting, stderr, stdin | Missing | Small |
| 2.1 | `read_line` without prompt | Missing | Small |
| 2.2 | Float math, random, bit functions | Partial | Small |
| 2.3 | Date, calendar, monotonic clock | Partial | Medium |
| 2.4 | String helpers | Partial | Small |
| 2.5 | `set<T>` | **Done (A5b+A8, generic `Set<T>`)** | Small |
| 2.6 | Map with two-part and user-defined keys | Partial | Medium |
| 2.7 | JSON depth | Partial | Medium |
| 2.8 | HTTP headers and methods, TLS, UDP | Partial | Large |
| 2.9 | File metadata, delete, temp files, watching | Partial | Small |
| 2.10 | Live child process, pipes, environment | **Live child + pipes Done (B3)**; `setenv`/`cwd` missing | Medium |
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
| 6 | Feature flags, doc comments, `snc explain` | Missing (`snc llm-dump` shipped) | Mixed |
| 7 | Stale and incorrect docs | Doc gap | Small |

---

## Suggested order

An order that front-loads the items which are small and unblock the most (see also `docs/ZEROTH_VERSION_UPGRADE_PLAN.md` for pre-self-hosting prioritization).

| Step | Task | Why first |
|---|---|---|
| 1 | `\xHH` and `\u{..}` escapes (1.2) | **Done (A1)** |
| 2 | `std.io`: `read_line`, `eprint`, number and padding formatting (2.1) | Pure stdlib / runtime helper work. |
| 3 | Probe every string method and write the method table (2.4, 7.5) | You need to know what exists before adding to it. |
| 4 | `std.term` with raw mode, size, `is_tty`, key reading (1.1) | **Done (Phase B, macOS-first)**; Linux struct layouts & grapheme iterator remain. |
| 5 | `set<T>` (**Done A5b+A8**) and two-part map keys (2.6) | Compound/user-defined map keys still open. |
| 6 | `std.math`, `std.time` (2.2, 2.3) | Independent of the compiler. Can run alongside step 5. |
| 7 | Error kinds and payloads (4.1) | Touches the checker; do it once the stdlib above is stable. |
| 8 | Mutable captures, then contract default methods (3.1, 3.2) | Touch the borrow checker. |
| 9 | C structs in `extern` (1.3) | **Done (A3)**; bare C fn ptrs & `@variadic(n)` (3.12) still open. |
| 10 | Fixed-size arrays (**Done A6**), operator overloading, compile-time evaluation (3.9, 3.10) | Large language changes. Plan separately. |

**Rule of thumb:** steps 2, 3 and 6 need no compiler change. Steps 1, 4 and 5 need the lexer, the runtime, or both. Steps 7 to 10 change the type checker and should each get a regression test in `compiler/tests/fixes.rs` before the feature lands.
