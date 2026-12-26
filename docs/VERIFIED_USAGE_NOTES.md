# SNlang: Verified Usage Notes

Ground truth established by compiling and running probes against `snc 0.3.1`
(Apple clang 21, arm64). Everything here was executed, not read.

**Re-verified 2026-12-19 (third pass).** Every bug claim was re-tested against
the compiler source, reproduced, fixed in `compiler/src`, rebuilt, and
re-tested. This pass also corrected two wrong root-cause diagnoses from the
second pass (see "What was actually wrong" below) and found one more
compiler bug while building a real CLI tool (`doshvibe`): the build cache
ignored the contents of linked `.o` shim files.

---

## What was actually wrong (and is now fixed)

| # | Symptom | Real root cause | Fix |
|---|---|---|---|
| 1 | `return super.m()` fails with `return type void does not match str` | `parser.rs::starts_expr()` did not list `TokenKind::Super`, so `return super.d()` parsed as a bare `return` (void) followed by a dropped expression statement. `check.rs` typed `SuperCall` correctly all along. | Added `TokenKind::Super` to `starts_expr()`. A second latent bug this exposed — `return super.v()` in a **void** method emitted `ret i64 0` in a void function — is fixed in `ir.rs` (`Stmt::Return` with a value in a void function now runs exit checks and emits `ret void`). |
| 2 | Contract clauses corrupt another function with the same name | Contract tables (`fn_contracts`, `fn_contract_ctx`, `contract_entry_checks`, `contract_exit_checks`) were keyed by the **bare function name**. `fn_summary_key` only qualifies blueprint methods, not modules. | New `check::contract_key(file, bp, name)` → `{Blueprint}::{method}` or `__mod_{file}::{name}` (the same key `db.funcs` / `resolved_calls` already use). All contract lookups/inserts and the IR lowering use it; messages still print `sig.name`. |
| 3 | `new StringBuilder sb(64)` emits `store ptr 64`; `new User(...)` prints `Hi, I'm ` / `false` | A broken constructor model, not one codegen bug: (a) positional args were stored into fields by declaration order with **no type check**, (b) extra positional args were silently ignored, (c) `create` was always called with only `self` — arguments were never forwarded. | Constructor model rewritten in `check_ctor_args` + `ir.rs::Stmt::New`: named args bind fields by name and/or `create` params by name; positional args are `create` arguments when the blueprint declares one (instance `create` runs on the new object; static `create` is a factory whose result is bound, invoked only when args are supplied so `new T t()` cannot recurse); without a `create`, positional args initialize fields in order. Every argument is type-checked and evaluated once; arity is checked against `create`. |
| 4 | `defer` runs when the statement was never executed; a loop defer runs once | `defer`/`errdefer` bodies were collected **statically during codegen** (`self.defers.push(...)`) and emitted at every return. `defer` is function-scoped (like Go) per spec §25 — that part of the spec was right. | Dynamic, function-scoped defer stack (`sn_defer_mark/push/unwind` in `runtime.c`): a `defer` statement pushes a closure capturing referenced locals by value at the point control reaches it; every exit unwinds to the frame's mark, LIFO; `errdefer` entries run only when the frame exits with an error. `if (false) { defer ... }` is now a no-op and a loop defer runs once per iteration with that iteration's values. Also fixed `walk_expr` ignoring `Interpolate`/`List`/`Map`/`Tuple` (closure capture missed idents inside `"{x}"`) and lambda symbol names colliding across functions (`sn_lambda_lam1`). |
| 5 | Editing a native shim (`extern "native/build/term.o"`) and rebuilding served the **old** binary | `cache::fingerprint` hashed only the library *names*, not the linked object's bytes, so the incremental build cache returned a stale executable after the shim was rebuilt. | Fingerprint now folds in the bytes of every linked file that exists. Unit test `fingerprint_covers_linked_object_contents`. |

### Bug 2 detail — broader than "std.math collision"

The collision needs two definitions with the same bare name (any modules),
not `std.*` specifically:

- `use std.math` + user `fn clamp(int x)` with a contract + only `clamp(50)`:
  compiles, but `std.math.clamp`'s IR (`sn_fn_m1_clamp`) receives the user's
  `ensures` assertions and references an undeclared `x` → clang rejects.
- User `fn clamp(int n, int lo, int hi)` whose contract uses matching param
  names: compiles, then `math.clamp(-5, -10, 10)` aborts at runtime with the
  user's `[E-0702]` assertion.
- Two user modules `a.sn` / `b.sn` defining `helper` (one with a contract, one
  without) made the second inherit the first's contract.
- The claimed arity symptom (`'clamp' expects 3..3 args, got 1`) did **not**
  reproduce in any variant — `clamp(50)` always resolved the user function.

### Bug 4 detail — defer semantics

`defer` is function-scoped (spec §25), not block-scoped. After the fix:

```sn
fn main() {
    if (true) { defer { print("d") } print("body") }   // body, then d at exit
    if (false) { defer { print("never") } }            // never runs
    for (int i = 0, i < 3, i += 1) { defer { print("i={i}") } }
    print("after")
}
// body / after / i=2 / i=1 / i=0   (LIFO, per-iteration values)
```

### Constructor model — examples that now work

```sn
new User alice(name: "Alice", email: "alice@mail.com", age: 25)
// greet() -> "Hi, I'm Alice", isAdult() -> true   (args forwarded to create)

new Node a(10)          // Node.create(int data) runs -> a.data == 10
new StringBuilder sb(64) // static create(int cap) -> StringBuilder factory
new StringBuilder sb2()  // no args: fresh object + field defaults (no recursion)
new Box b(v: 5, mul: 3)  // named create params, defaults fill the rest
new P p("wrong", 99)     // compile error: field type mismatch
new P p(1, 2, 3)         // compile error: too many constructor arguments
```

---

## 1. The core rules

- **No semicolons.** Ever. `;` is a lexer error.
- **Braces are mandatory** on every block. No unbraced single-line bodies.
- **Indentation is meaningless.** Whitespace only separates identifiers.
- **Types are declared first:** `int x = 5`, `list<int> xs`, `map<str, int> m`.
- **`let` also works** for inferred locals: `let x = 5`.
- **Every function needs a return on all paths.** `[E-MISSING-RETURN]` is a hard
  error — an empty body, an `if` with no `else`, or a `match` with no `default`
  all get rejected.

## 2. Loops — the #1 tripwire

Counted loops use **commas**, not semicolons:

```sn
for (int i = 0, i < 10, i += 1) {
    print(i)
}
```

For-in loops **require parentheses**:

```sn
for (fruit in fruits) {   // parens MANDATORY
    print(fruit)
}
```

Loop control is `stop` (break) and `skip` (continue).

## 3. Types and casting

- Casting is **always explicit**: `cast(x, str)`, `cast(x, dec(2))`.
- **`byte` has no implicit literal in declarations or assignments**:
  `byte b = 255`, `byte b = 0xFF`, `byte b = 0` are rejected — use
  `byte b = cast(0xFF, byte)`. Nuance: function **arguments** accept int
  literals — `fn takes(byte b)` accepts `takes(1)` and even `takes(256)`
  (prints 256).
- `dec(X)` is exact fixed point. Mixed scales are rejected: `dec(2) + dec(3)`
  is an error. Mul/div rescale automatically.
- `float` works: `float f = 3.14`.

## 4. Functions

Parameters are **`Type name`**:

```sn
fn take(list<int> xs) -> int      // RIGHT
fn take(xs list<int>) -> int      // REJECTED: expected identifier, found 'list'
fn take(xs: list<int>) -> int     // REJECTED: expected identifier (near ':')
```

Default params work: `fn connect(str host, int port = 8080)`.

> Correction: the "docs use `name: Type`" claim is **false for `docs/`**:
> `docs/BAREMETAL_QEMU_SPEC.md` has colon-form signatures
> (`fn vga_cell_addr(row: int, col: int) -> u64`) and `@entry fn kernel_main(...)`.
> That file is a *planned, unimplemented* slice spec (the compiler rejects
> `@entry` as an unknown attribute), so it is aspirational syntax rather than
> current usage. `docs/LANGUAGE.md` and `SNLANG_SPEC.md` use `Type name`.

### Multiple returns — both halves must match

```sn
fn go() -> (int, error) {
    return (1, none)            // parens REQUIRED around the tuple
}

fn main() {
    int r = 0                   // declare first
    error e = none
    r, e = go()                 // then destructure-assign
    if (e != none) { print(e.message()) }
}
```

`return 1, none` (no parens) → `expected expression (near ',')`.

### `try` and `errdefer`

`int v = try f()` unwraps or early-returns the error. `errdefer` fires on the
error path only; `defer` is **function-scoped and dynamic** (see above).

### `super.m()` in return position — fixed

`return super.d()`, `return super.d() + "-X"`, and `return super.v()` in a
void method all work now. The spec's own example (`SNLANG_SPEC.md:667`,
`docs/LANGUAGE.md:397`) compiles and prints `Animal with 4 legs (Labrador)`.

## 5. Objects

`new` is a **statement**, not an expression. Declare and bind separately:

```sn
new Dog rex(species: "Canine", legs: 4, breed: "Lab")
Animal a = rex          // bind to a typed variable
Drawable d = rex        // contract-typed polymorphism works
```

Inheritance (`from`), contracts (`follows`), `abstract fn`, and access control
(`open`/`closed`/`guarded`) all work as documented. Contract conformance is
checked at compile time in both directions.

### Lists of objects

```sn
list<Animal> zoo = []
new Dog d()
new Cat c()
zoo.push(d)
zoo.push(c)
for (a in zoo) { print(a.speak()) }
```

Invariance is enforced: passing `list<Cat>` where `list<Animal>` is expected is
a compile error.

### Records

`record` is **module-scope only** — declaring one inside a function body fails
to parse. Fields are newline-separated, no semicolons.

## 6. Memory safety — the strongest part

All nine documented rules fire correctly:

| Attempt | Diagnostic |
|---|---|
| two `mut` borrows of `x` | `'x' is already mutably borrowed by 'm1'` |
| `mut` + `ref` of `x` | `'x' is already borrowed by 'm1'` |
| `mut` borrow of a `const` | `cannot mutably borrow const 'K'` |
| returning a ref to a local | `cannot return 'r': it borrows 'local'` |
| mutating a list while borrowed | `cannot mutate 'xs' while borrowed by 'f'` |
| write after `free` | `use of freed pointer 'p'` |
| double `free` | `double free of 'p'` |
| `mut<T>` from `ref<T>` | `cannot assign ref<int> to mut<int>` |
| `list<Cat>` → `list<Animal>` | `expected list<Animal>, got list<Cat>` |

`ptr_alloc` / `free_checked` / `check_live` / `alloc_size` give guarded manual
memory with quarantine.

## 7. Concurrency

- `spawn` + `nursery { }` — the closing brace joins all children. Works.
- `chan<T>` with move-on-send. `str v, bool ok = ch.receive()` works.
- **Locks must be module-scope, and the guarded state too.**

```sn
lock counterLock     // module scope
int total = 0        // module scope

fn bump() {
    lock(counterLock) { total += 1 }
}
```

## 8. Contracts (`requires` / `ensures`)

These work, and the diagnostics are honest — unprovable atoms degrade to typed
runtime assertions with a `W-CONTRACT` warning that names the atom and the tier.
`verified fn` turns the same case into a hard `E0701`. Contracts are keyed per
function definition (`__mod_{file}::{name}`), so a user function may share a
name with a stdlib function without corrupting either.

```sn
fn get(list<int> xs, int i) -> int requires(0 <= i and i < xs.length()) {
    return xs[i]
}
fn my_clamp(int x) -> int
    requires(0 <= x and x <= 100)
    ensures(0 <= result and result <= 100) {
    return x
}
```

Use `and` in chains — the parser is left-associative, so `0 <= i < n` is not the
mathematical chain.

## 9. Systems features

- **Waves (`wave { }`)** work, but captured cells must be **module-scope `ptr`
  declared with an `lcell_new` initializer**.
- **Morton / Hilbert** layouts work; `morton_index` is the pure interleave.
- **Pools**: `pool<int> gcache = pool_new<int>(8)` at module scope, frozen by
  default, mutated inside `unfrozen (gcache) { ... }`.

## 10. Stdlib notes

- `use std.math` → `abs, max, min, pow, clamp, sign`.
- `use std.string` → `isEmpty, repeat`, and the `StringBuilder` blueprint.
- `use std.test` → `assert_true, assert_false, assert_eq_int, assert_eq_str,
  assert_neq_int`.
- `print` takes **one interpolated string**. `print("a", 1)` compiles and
  prints `a` (the extra argument is ignored). `print("a={}", 1)` fails because
  `{}` is an empty interpolation, not because of arity — use `print("a={x}")`.
- Legacy `file_read` still works, but prefer `use std.file`.

### `new StringBuilder sb(64)` — fixed

Works now (static `create(int cap)` factory). `new StringBuilder sb()` and
`StringBuilder sb = string_builder(64)` also work.

---

## Sweep baseline (2026-12-19, after the fixes)

- Top-level `examples/*.sn`: **325** files (370 recursive, 83 `*_fail.sn`).
- **218 compile, 107 fail** — identical before and after the fixes (no
  regressions). All 218 compiled binaries run; only 7 exit non-zero, all
  intentional trap demos (`contract_degrade_fail`, `contract_ensures_degrade_fail`,
  `contract_nonlinear_fail`, `hilbert_insert_order_fail`,
  `link_relocate_overflow_fail`, `link_to_bytes_fail`, `morton_oob_fail`).
- Of the 107 failures: **75** are `*_fail.sn`; **15** are `fn_*.sn` diagnostic
  probes with no `main`; **6** `decimals_invalid_*` negative tests (no `_fail`
  suffix, no `main`); **3** stale/no-main files (`legacy_let`, `math`, `maths`);
  **8** with `main` (`binary_search`, `debug_and`, `debug_simple`,
  `ffi_extern`, `main_use_maths`, `match_incomplete`, `spec_batch`,
  `tape_extern_delta`).
- `*_fail.sn`: 83 total — 75 fail compile, 8 compile (7 die intentionally at
  runtime; `tier4_freestanding_new_fail` only fails under `--freestanding`).

## Doc drift fixed (2026-12-19)

| Doc location | Was | Now |
|---|---|---|
| `docs/LANGUAGE.md:88` | for-in parens optional | mandatory, example updated |
| `SNLANG_SPEC.md:37` | `byte flag = 0xFF` | `byte flag = cast(0xFF, byte)` |
| `SNLANG_SPEC.md:54` | `record Point { int x; int y }` | newline-separated fields, no semicolons |
| `SNLANG_SPEC.md:530` | `object a = Node(10)` | `new Node a(10)` + index-linked list that compiles |
| `SNLANG_SPEC.md:1238` | `thread fn work()` | `spawn { work() }` |
| `SNLANG_SPEC.md:1288` | defer function-scoped | kept — and now true (dynamic, per-iteration) |
| `SNLANG_SPEC.md:1292` | "no borrow checker" | green tasks + static borrow checker documented |

## Remaining limitations (not bugs)

- Contract clauses on blueprint methods and generic functions are rejected in
  this slice (explicit compile error, not silent).
- `docs/BAREMETAL_QEMU_SPEC.md` describes unimplemented planned syntax
  (colon-form parameters, `@entry`, `-> !`) — keep it marked as a plan.
- The example sweep still contains the stale examples listed above; they are
  left as-is in this pass.

## Second pass (2026-12-19): red-team audit of the first pass

An independent audit of the first fix pass found nine defects — four of them
regressions introduced by that pass. All are fixed; each has a regression test
in `compiler/tests/fixes.rs`.

| # | Defect | Symptom | Fix |
|---|---|---|---|
| D1 | `runtime_freestanding.c` had no `sn_defer_*` / `sn_clos_*` | every `--freestanding` program using `defer` (or a lambda) failed to link — a regression from making defer dynamic | closure trio + defer stack added to the freestanding runtime |
| D2 | defer-mark alloca was the hardcoded name `%v_dmark` | a parameter named `dmark` gave `multiple definition of local value 'v_dmark'` | mark alloca now uses a unique temp name |
| D3 | `create` arity was checked by *counting* arguments | `new T t(y: 9)` silently zero-filled the required `x` | per-parameter binding tracked; unbound required params are an error |
| D4 | mixed positional + named args overwrote each other | `new T t(1, x: 2)` bound `x` twice and zero-filled `y` | double-binding is now a diagnostic |
| D5 | a named arg matching both a field and a `create` param was type-checked as the field only | ill-typed `create` argument reached clang as a hard type error | both types are checked; both bindings applied |
| D6 | `inout` params on `create` were passed as values | `call void @create(ptr %t, i64 %v)` into a `ptr` param → SIGSEGV | constructor args for `inout` params are evaluated as lvalue addresses |
| D7 | `super.m()` emitted only the written arguments | a parent method with a defaulted param got a short call and returned garbage | `super` now binds by position/name, materialises defaults, coerces, honours `inout` |
| D8 | cache fingerprint called `std::fs::read` on any linked lib | a FIFO `extern` lib blocked the build forever | only regular files are hashed |
| D9 | spawn-body symbols used a per-function counter | two functions each with a `spawn` emitted `sn_spawn_sp1` twice | module-global `SPAWN_SEQ`, same as lambdas |

Verification after the second pass: 14 lib unit tests, 213 golden tests and
15 regression tests pass; a 415-file `examples/` + `tests/` sweep produces
byte-identical results to the pre-fix compiler apart from ASLR pointer values.

### Constructor model, stated precisely

- A **named** argument binds a field if a field of that name exists, **and** a
  `create` parameter if one of that name exists. Both bindings apply, and the
  value must type-check against both.
- A **positional** argument binds `create` parameter *i* when the blueprint
  declares a `create`, otherwise field *i* in declaration order.
- Every `create` parameter without a default must receive a value; no parameter
  may be bound twice; positional arguments may not run past the parameter list.
- A **static** `create` is a factory and is invoked only when at least one
  argument binds one of its parameters — so `new T t()` never recurses into the
  factory that builds the `T`.
- Arguments are evaluated exactly once, in source order; an argument bound to
  an `inout` `create` parameter is evaluated as an lvalue address.

---

## Third pass (2026-12-21): the P1 beachhead ships — stable E-code registry + `snc llm-dump`

Executed per `HANDOFF_RATTLE_SNC_UPGRADE.md` §5/§6 (Rattle comparison handoff):
the highest-value move was to stop producing theory and ship the beachhead.

**New compiler surface:**

- `compiler/src/ecodes.rs` — the stable diagnostic-code registry P1 owns, per the
  binding ruling `approch/innovation_lab/rulings/E_CODE_ALLOCATION.md`: all 22
  codes emitted today — 16 compile-time (14 E-codes plus the `W-CONTRACT` and
  `W-SFC-T5B` warnings), the `[E-0702]` runtime-assertion code the compiler
  bakes into degraded assertions, and the 5 runtime-only codes
  `E-LKIND`/`E-SFC-ORDER`/`E-SFC-PATH`/`E-SFC-DUP`/`E-SFC-KEYX` — each with a
  fixed meaning + remedy, stamped `stable_since 0.3.1`, registry version 1;
  the ruling's allocated bands (E03xx–E06xx re-coding, E0712/E0750, E09xx,
  E10xx, E11xx, E12xx, E13xx, E15xx, E16xx, E90xx) listed as **not yet
  emitted** so agents cannot hallucinate meanings. `E0810` stays unregistered
  (prose-only).
- `snc llm-dump [file.sn] [--json] [--freestanding]` — the agent primer: parses
  + checks a file (no codegen), prints each diagnostic annotated with its
  registry entry (meaning + remedy), then the full catalog. Exit 1 iff the
  file has errors; warnings never gate. `--json` emits the same payload
  machine-readable. 6 integration tests in `compiler/tests/llm_dump.rs` +
  3 registry unit tests; the check-only front half lives in
  `driver::check_only`.

**Docs shipped in the same pass:** `skills/snlang-contracts/SKILL.md` (the
checker-driven contract loop for agents; source: §8 here + `SNLANG_SPEC.md`
§29), `docs/THREAT_MODEL.md` (TCB inventory; findings incl. the
`snlang.pem` private key file sitting untracked-but-present in the repo root —
gitignored, never committed, but worth relocating), and the README
status-matrix fix
("Contract-Driven Verification" now honestly **Stable (sound, not complete)**,
matching §29; §4's "zero runtime cost" scoped to discharged atoms).

**Sweep correction (2026-12-21, measured):** with the current tree the sweep is
**220 compile / 105 fail** — not the 218/107 recorded above. The delta is
exactly `ffi_extern` and `tape_extern_delta`, which now compile; the 2026-12-19
sweep numbers were taken before those fixes landed in the binary. The
failure set is otherwise byte-identical. This 220/105 was re-measured after
the registry/llm-dump changes with the rebuilt `./snc`: identical — no
regressions. `cargo test`: 264 tests, 0 failed (was 255; +9 new). The wasm32
**lib** check is clean; `cargo check --target wasm32-unknown-unknown` on all
targets still fails on the `snc` **bin** (clap is non-wasm32-gated) —
pre-existing, the cdylib is the wasm artifact.

**Left for the next pass (per the handoff's own ordering):** FFI Belt
per-call-site manifest, WARRANT's watched spine (`sn.proof.toml`), P2 tape
substrate, TOLL Stage −1 watchdog, LEDGER CHECK — then the Phase 2 certificate
kernel. `lexer.rs:404` has a pre-existing unused-variable warning.

---

## Fourth pass (2026-12-21): Phase A of the production-ready upgrade — language limitations, implemented

Executed in persistent mode per `docs/PRODUCTION_READY_UPGRADE.md` Phase A,
with the new syntax proposed in snc's existing style and approved by the
user before landing. Every feature landed with failing-then-passing
regression tests in `compiler/tests/upgrade_a.rs` (20 tests) and a runnable
example; all values below were verified against hand-computed expectations.

| Item | What shipped | Proof |
|---|---|---|
| A1 `\xHH`/`\u{XXXX}` | lexer escapes (Rust semantics: `\xHH` capped 0x7F; surrogates/>U+10FFFF rejected) | `examples/string_escapes.sn` prints real ANSI; 5 tests |
| A2 FFI sign extension | `-> i32/u32/i16/...` externs extend into the in-language i64 (`-1` is `-1`, not 4294967295 — the bug behind doshvibe's sentinel workaround); narrow args truncate; `-> int` stays the runtime's int64_t ABI (136 sn_* fns unaffected) | C-shim tests: neg returns, wide i64 passthrough |
| A5a display metrics | `str.width()` (wcwidth-style 204-range table: wide CJK/emoji=2, combining=0) + `str.char_count()`; TUI column padding now writable in `.sn` | `examples/string_width.sn` |
| A5b map.remove + std.set | exact removal (backward-shift hash delete mirroring the proven ZSet removal, ARC-aware) + `Set`/`StrSet` with union/intersect/diff/subset/copy in SNlang; **also fixed a real pre-existing bug: `map.insert(k,v)` type-checked but silently emitted no code** | stress tests (200 insert/remove/re-add), `examples/set_collections.sn` |
| A3 extern struct + const | `extern "c" { struct Name { fields } const NAME = value }` — #[repr(C)] alignment computed and checked; verified byte-exact against C's own `sizeof`/`offsetof` on a mixed-width struct, field read/write both directions | `examples/extern_struct.sn` (live libc binding); ABI-pinning test |
| A4 `own<T>` | owned handles: adopt, MOVE on assignment (checked error on use-after-move; re-assignment revives), unwrap at the FFI boundary, release via `defer`; fixed `llty`/`is_ptr`/`as_ptr` to delegate `Own` to the inner type | adopt/move/defer/revive tests |
| A6 fixed arrays | `int grid[16]` (C-style, user-approved): zero-initialized, bounds-checked every index (out-of-bounds = fail-fast panic), list-literal init, whole-array value copies, `.length()` in the type | `examples/fixed_array.sn`; OOB-trap test |

Checker gap found and recorded (GAPS 3.11): blueprint type params do not stay
abstract inside method bodies at declaration-check time — `stdlib/std/set.sn`
ships `Set`/`StrSet` as two concrete blueprints (the std.pool/std.delta
precedent) until that closes.

Verification after this pass: full `cargo test` green (see below), the
example sweep re-run with the five new examples, release `./snc` rebuilt.

---

## Fifth pass (2026-12-21): Phase B of the production-ready upgrade — term.c's wall, down

Executed in persistent-code mode per `docs/PRODUCTION_READY_UPGRADE.md`
Phase B, with the runtime-adaptation workflow (no Claude Code Workflow
tool; scouts/verifiers via subagents, sequential role passes otherwise).
Every feature landed with PTY-driven or child-process-driven regression
tests; all expected values hand- or C-computed.

| Item | What shipped | Proof |
|---|---|---|
| B1 `std.sys` | libc bindings via `extern "c"` declarations — isatty, tcgetattr/tcsetattr/cfmakeraw, ioctl TIOCGWINSZ, poll, read/write; #[repr(C)] structs Termios/Winsize/PollFd verified against C's own sizeof/offsetof; signal-flag surface (runtime sigaction shim + `.sn` polls — never user handlers) | PTY test: is_tty true, real geometry, raw mode held (c_lflag 1483→65), SIGWINCH flags |
| B2 `std.term` | raw_on/raw_off, size, read_key(timeout) with the 30ms Esc window decoding CSI (arrows), SS3, SGR mouse payloads, bracketed paste; ANSI helpers (alt screen, cursor, clear) over unbuffered write; `examples/term_tui_demo.sn` is a working TUI — grid, arrow-key cursor, defer-based restore | PTY-driven: "\x1b[A" decodes to Up, chars read, timeout returns "", restore clean, exit 0 |
| B3 `std.process` | live children: posix_spawn (never fork — the runtime has threads) with stdin/stdout pipes (CLOEXEC on all four ends), poll-driven reads with timeout, wait with SIGKILL budget, kill; `Proc` blueprint | cat round-trips through the pipe; `sleep 30` killed at 300ms budget (exit 137); bad path returns failure honestly |
| B4 `std.stream` | `LineStream` over a Proc — poll-driven incremental line reads (the dv_stream_* layering, policy in `.sn`) | child prints two lines with a 1s gap; line 1 arrives before the child exits |
| A7 graphemes | `str.grapheme_count()` — clusters: combining marks, VS16, ZWJ emoji chains (GB11), regional-indicator flags | "é"=1, "❤️"=1, family-emoji ZWJ chain=1, "🇺🇸"=1, "ab"=2 |
| A8 generic `Set<T>` | GAPS 3.11 CLOSED: instantiate_blueprint substitutes method bodies (the generic-fn strategy); IR cross-instance expr_ty contamination fixed in the Ident lowering (local alloca decides ptr-ness) | ONE generic `Set<T>` in stdlib (was Set/StrSet); Set<int> + Set<str> in one program |
| A10 C callbacks | the closure object IS the C callback shape (`ret fn(ptr env, args...)`); `sn_clos_fn`/`sn_clos_env` builtins hand C the pair; fn-compat in the extern arg checker | C shim calls back into `.sn`: closure with captured `base=100` answers 42+100=142 |

| A11 `own<T>` auto-release | the `fn drop()` blueprint convention (no new syntax — a naming convention like `create`): a decl of `own<Handle>` where Handle has `fn drop()` arms a scope-exit release (address-capture defer, null-guarded, re-nulls after); MOVES null the source's slot so a moved-from binding's release is a no-op; functions with synthesized releases get the defer machinery armed even without a literal `defer` | `adopted/moved/dropped` — exactly ONE drop after a move; `own<ptr>` without drop stays explicit-defer |

Two pre-existing bugs found and fixed by the probes: lambda captures in
`return` statements were never collected (the raw name leaked into IR —
`walk_stmt` had no `Stmt::Return` arm), and 64-bit libc types were
declared 32-bit in early drafts (`nfds_t`, `size_t` — the A2 lesson, caught
by the PTY harness).

Verification after this pass: **cargo test 289/289** (17 lib + 1 + 15
fixes + 214 golden + 6 llm-dump + 9 lsp + 20 upgrade_a + 3 upgrade_b + 2
wasm); the example sweep **226 ok / 105 fail — failure set identical to
the baseline plus zero** (226 = 225 baseline + fixed_array example);
wasm32 lib check clean; release `./snc` rebuilt and shipped.

The term.c port map (every dv_* family → its std.* replacement) is in
`docs/PRODUCTION_READY_UPGRADE.md`. The honest remainder: own<T>
auto-release needs a destructor convention (new syntax — needs your
call), and doshvibe's tui.sn port is the follow-on project.

---

## Sixth pass (2026-12-22): the doshvibe port — native/term.c deleted

Executed per `docs/PRODUCTION_READY_UPGRADE.md` §9's port map: doshvibe's
`src/shim.sn` now implements the full term.c surface (all 67 dv_* wrappers,
byte-identical public API) in pure SNlang over the Phase B stdlib;
`native/` (1,738 lines of C) is deleted and the Makefile has no CC step.

Acceptance — doshvibe's own gates, green with zero C:
- `make check` PASS (boot + provider discovery)
- `make pty`: pty_edit 7/7 (incl. "help wraps at 40 cols"),
  pty_panel 12/12 (mouse + revert panel), pty_select 3/3 (SGR drag
  selection). pty_stream stays out of the gate (needs the live bridge).

Four real compiler bugs the port found and fixed (snc suite stayed green
throughout; final: 289/289, upgrade_a 22/22, upgrade_b 3/3, sweep
226 ok / 105 fail identical to baseline):

| Bug | Fix |
|---|---|
| Record-typed globals got 8-byte slots; `sn_record_copy` wrote the full record into them and smashed adjacent globals (`Termios g_saved`, 72B, clobbered `g_seg_row` → SIGSEGV at first render) | record globals alloca their full size inline (ir.rs global emission) |
| `@symbol("name")` on extern fn declarations was ignored — renamed FFI bindings linked against the declared name, not the real symbol | check.rs (sig.llvm) + ir.rs (declare) honor `symbol_name` |
| TIOCGWINSZ mistyped in std.sys (1073922168 vs the real 1074295912) — every `size()` fell back to 24x80, nothing wrapped, invisible because every test pty defaulted to 24x80 too | corrected; the verification pty uses a distinctive 33x77 |
| `ioctl` is C-variadic and Apple arm64 passes varargs ON THE STACK; a plain extern call leaves arg3 in x2 where the real ioctl never looks (rc=0, payload written elsewhere) | `sn_sys_ioctl` in the runtime syscall shim (the honest L1); the variadic-extern compiler gap recorded in GAPS |

The shim's frame buffer is a segment list rendered per-row and diffed
against the previous frame — the same observable behavior as term.c's
4MB cell grid (DEC-2026 sync, only changed rows emitted). `dv_wrap` is an
exact port of term.c's hard character wrap; the mouse decoder uses
term.c's exact bit tests (drag = b & 32, btn = b & 3, press on 'M').
