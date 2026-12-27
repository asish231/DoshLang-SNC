# SNlang — Where C Sits Today, and What It Takes to Remove `term.c`

**Written:** 2026-12-19, against the working tree of that day; **Updated 2026-12-27 (`HEAD c45a0ab`)** for post-Phase A+B changes (doshvibe's `term.c` was deleted on 2026-12-22, `runtime.c` is now 10,759 lines, `extern struct`/`const`/escapes/closures landed, and Bug 5's root cause in `wasm_emit.rs` was corrected). Companion to `docs/GAPS.md` and `docs/PRODUCTION_READY_UPGRADE.md`.

This file records what a research pass found by reading the compiler, runtime and standard library and by compiling test programs in temporary folders. No compiler or doshvibe source was changed. Test programs were deleted afterwards; the source and output of each is quoted below so they can be repeated.

**How reliable each part is**

| Part | How it was checked |
|---|---|
| §4 Calling C from SNlang, §6 Why `term.c` exists | 31 of 33 claims were re-checked by a second agent writing its own test programs. Two are marked otherwise. |
| §3 Build chain and runtime | Read from source and run by one agent. The second agent that was meant to re-check this part failed, so treat it as single-sourced. |
| §5 WebAssembly | Read from source and run by one agent. Same limit. |
| §8 Other languages | Recalled knowledge. Not looked up. |

---

## 1. The question

If every gap in `docs/GAPS.md` is closed, does SNlang have no C dependency? Can all user code stay 100% SNlang while calling C libraries, the way Python code stays Python while using C libraries?

---

## 2. The answer

**Your code can be 100% SNlang. That part works today for flat C functions.**

A test program written only in SNlang called `getpid`, `sqrt`, `strerror`, `setenv` with `getenv`, `tcgetattr` and `isatty` from the system library. No C was written by hand. The compiler converts strings in both directions itself.

**Closing the gaps does not remove C from the toolchain.** C stays in two places:

1. **The runtime.** Every normal build compiles and links `compiler/runtime.c`, 10,759 lines of C (10,254 lines at the 2026-12-19 snapshot). `print`, string `+`, lists, maps, file reads and threads all end in that file, which calls the system C library.
2. **The compiler.** `snc` writes LLVM IR and runs `clang`, which compiles that IR together with the C runtime and links the finished program.

**So for doshvibe the goal was reached (2026-12-22):** after Phase A+B (`28a6371`) and `c45a0ab` closed the compiler/stdlib gaps, `doshvibe/native/term.c` was replaced by pure SNlang calling the system's own C library via `std.sys` / `std.term` / `std.process` and deleted (`docs/PRODUCTION_READY_UPGRADE.md` §9).

**Removing C from SNlang's own toolchain is a different and much larger project.** It means rewriting the runtime policy in SNlang (`PRODUCTION_READY_UPGRADE.md` Phase C toward a thin `sn_sys.c` syscall shim) or compiling and linking without clang. Nothing in the repo plans dropping LLVM/clang codegen (`HANDOFF_RATTLE_SNC_UPGRADE.md:77`: "No rewrite, no self-hosting detour").

---

## 3. Where C sits in the toolchain

### 3.1 What a normal build does

`snc file.sn -o out` performs one main step:

```
clang <tmp>/file.ll compiler/runtime.c -O2 -o out -Wno-override-module -Xclang -opaque-pointers -pthread
```

`clang` compiles the SNlang program's IR and the C runtime in one command and links the executable. Before that, `snc` runs clang once or twice on a small fixed IR file to probe which flags the installed clang accepts. (`compiler/src/driver.rs:317-360`, `:590-677`.)

`snc` does not generate any C of its own. The only text it writes is the IR file and that probe.

### 3.2 What the finished program needs

A hello program (`print("hi")`) compiles and runs. Its IR contains 332 calls to runtime functions named `sn_*` and only 3 function definitions of its own. The linked binary:

- Links exactly one dynamic library: `/usr/lib/libSystem.B.dylib`.
- Takes 104 symbols from it, including `pthread_create`, `pthread_mutex_lock`, `socket`, `bind`, `accept`, `getaddrinfo`, `mmap`, `kqueue`, `fopen` and `fread`, although the program only prints.

Nothing strips the parts of the runtime a program does not use.

### 3.3 Ten ordinary operations and the C function each ends in

| SNlang operation | C function in `compiler/runtime.c` |
|---|---|
| `print("hi")` | `sn_print_str` (line 1702), which calls `printf` |
| A string value | `sn_str_new` (line 1265) |
| `"a" + "b"` | `sn_str_concat` |
| `s.length()` | `sn_str_len` |
| A list | `sn_list_*` |
| A map | `sn_map_*` |
| `std.file.read` | `sn_file_read_ex` |
| A thread (`spawn`) | `sn_spawn_*`, which calls `pthread_create` |
| `std.time.now_ms()` | `sn_time_now_ms` |
| `input(prompt)` | `sn_input` (line 5525), which calls `fgets` |

The runtime defines 383 global `sn_*` functions in total (364 at the 2026-12-19 snapshot; `llvm.rs` declares 344 unique `@sn_*` symbols) and needs 105+ symbols from the system library: threads, strings/memory, sockets, stdio, files/directories, process/environment, time, memory allocation, and other system calls.

### 3.4 The flags that look like they remove C, and what they do

| Flag | What it does | Does it remove C? |
|---|---|---|
| `--no-runtime` | Stops `runtime.c` being passed to clang. clang still compiles the IR and links. The program then fails to link on undefined `sn_*` symbols unless the source defines them. | No |
| `--freestanding` | Passes `compiler/runtime_freestanding.c` instead of `runtime.c` and drops `-pthread`. That file is 379 lines of C and still calls the system C library (`calloc`, `free`, `realloc`, `fprintf`, `exit`, `atof`, `atoll`). | No |
| `--emit-llvm` | Writes the IR file and stops. Starts no other program, so it works with no clang installed. Produces no executable. | Yes, but no program |
| `--target wasm` and the other wasm targets | Runs clang twice (IR to object, `runtime.c` to object) and then a linker. | No |

There is no flag that produces an object file or assembly and stops.

The freestanding runtime defines 64 `sn_*` functions against 383 in the full runtime (364 in the 2026-12-19 snapshot). In practice `--freestanding` still links the system C library on hosted builds, and a program using a list or a map fails to compile.

### 3.5 What the compiler needs installed

- To build `snc`: Rust with `cargo`. Its only dependencies are `serde_json` and `clap`. No LLVM library is linked in.
- To run `snc`: clang 15 or newer. The error message when clang is missing is `failed to run clang: No such file or directory (os error 2)`.
- For wasm targets: `wasm-ld`, or `rust-lld` from the Rust installation.
- For `snc debug` on macOS: `dsymutil`.

---

## 4. Calling C from SNlang: what works today

All tests in this section were run from a fresh temporary folder with the prebuilt `snc`.

### 4.1 Flat functions: works, no C written

```sn
extern "c" {
    fn getpid() -> int
}

fn main() {
    print(getpid())
}
```

`snc t1_getpid.sn -o t1_getpid` printed `wrote .../t1_getpid`, and the program printed `27412`. The same form with `extern "m" { fn sqrt(float x) -> float }` compiled and ran.

An `extern` block also accepts an absolute path to a `.o`, `.a` or `.dylib`, and the compiler links it and adds a search path for it (`compiler/src/driver.rs:679-702`).

### 4.2 Strings: works, the compiler converts them

Each `str` argument becomes a call to `sn_str_cstr`, and a `str` return becomes a call to `sn_str_from_cstr` (`compiler/src/ir.rs:3731-3735`, `:3816-3820`). The user writes no conversion code.

Tested: `setenv(k, "from-sn-" + "lang", 1)` then `getenv(k)` printed `from-sn-lang`. `strerror(2)` printed `No such file or directory`. A string returned by C is copied, so C may overwrite its own buffer afterwards.

### 4.3 C structs: DONE in Phase A3 (`2026-12-21`)

*(Historically at the 2026-12-19 snapshot, `extern` blocks accepted function declarations only, forcing hand-computed offsets for `struct termios`.)* Phase A3 (`28a6371`) added `struct Name { ... }` (`#[repr(C)]` layout) and `const NAME = ...` inside `extern "c" { ... }` blocks (`compiler/tests/upgrade_a.rs`, `stdlib/std/sys.sn`, `examples/extern_struct.sn`).

### 4.4 Callbacks: Closure ABI shipped (`A10`); raw bare fn ptrs open

*(At the 2026-12-19 snapshot, passing any SNlang function to C failed.)* Phase A10 (`28a6371`) exposed `sn_clos_fn` and `sn_clos_env` so C APIs accepting `(fn_ptr, env_ptr)` pairs can invoke SNlang closures (`compiler/src/ir.rs:3676, 4861`). Bare env-less C callbacks (like `qsort` taking `int (*)(const void *, const void *)`) still cannot receive an SNlang function directly.

| Attempt (raw env-less `qsort`) | Result |
|---|---|
| Pass a named function where the extern declares `ptr` | `error: argument 4 for 'qsort' expected ptr, got fn(ptr, ptr) -> int` |
| Pass an inline function | Same error |
| Store a function name in a `ptr` | `error: cannot assign fn(ptr, ptr) -> int to ptr` |
| Declare the extern parameter with a function type | Passes the checker, then fails inside clang |
| Pass `0` as the callback | Compiles, then crashes when run (`SIGSEGV`) |

### 4.5 One working-directory trap

A C library named by a relative path is looked up relative to the folder where `snc` is started, not the folder of the `.sn` file.

`extern "native/build/term.o"` compiled from an unrelated folder failed with `clang: error: no such file or directory: 'native/build/term.o'`. Started from the folder that holds `native/build/term.o`, the same source compiled. `doshvibe/src/shim.sn:8` uses exactly this relative path.

---

## 5. Bugs found while testing

| # | Bug | Evidence |
|---|---|---|
| 1 | A decimal literal (`2.0`, `Type::Dec(1)`) passed directly to an extern `float` parameter is converted via `sitofp` as scaled integer `20` instead of dividing by $10^{\text{scale}}$. | Re-verified at `c45a0ab`: `sqrt(2.0)` prints `4.4721359549996` (`sitofp i64 20 to double`), whereas `sqrt(2.0f)` (`FloatLit`) prints `1.4142135623731` (`ir.rs:3763-3771` lacks `Dec -> Float` scaling unlike `coerce` at `ir.rs:7089-7099`). |
| 2 | Comparing two strings with `<` fails inside clang instead of giving a language error. | Re-verified at `c45a0ab`: `"abc" < "abd"` gave `clang failed:` then `error: '%t1' defined with type 'ptr' but expected 'i64'` (`ir.rs:3426`). |
| 3 | An integer is accepted where a callback pointer is expected, and the program crashes when run. | Re-verified at `c45a0ab`: `qsort(base, 2, 8, 0)` compiled and died with `SIGSEGV` (`rc = -11`). |
| 4 | Relative library paths depend on the starting folder. | §4.5 |
| 5 | The in-browser compiler never initialises global variables before `main()` runs. | Re-verified at `c45a0ab` via Node: `wasm_emit.rs:1087-1091` computes `init_fn_idx` properly, **but `FnBodyCtx::finish` (`wasm_emit.rs:949-955`) emits `call init_fn_idx` *after* `ctx.emit_stmts(&f.body)` (`wasm_emit.rs:1141-1142`)**, so `G = 42` reads as `0` during `main()`. |
| 6 | A program's exit code is discarded on the default native build. | The generated `@main` always returns `0` (`compiler/src/llvm.rs:138-141`). |

---

## 6. Why `doshvibe/native/term.c` exists, item by item

`term.c` is 1,738 lines. `doshvibe/src/shim.sn` declares 67 functions from it in one `extern "native/build/term.o"` block.

### 6.1 Reasons that need a compiler change

| Reason given in `term.c` | What is missing |
|---|---|
| The `termios` struct has to be filled in field by field | No way to declare a C struct (§4.3) |
| `"\x1b[1;32m"` prints the literal text `x1b[1;32m`, so every escape sequence is written in C | No `\x` or `\u` escapes in string literals at the 2026-12-19 snapshot (later shipped at `compiler/src/lexer.rs:311-370` in A1; single-char `\n`, `\t`, `\r` at `:371-394`) |
| Signal handlers and pipe readers are function pointers handed to the system | No way to pass an SNlang function to C as a callback (§4.4) |
| `chr(65)` and `char(65)` are unknown | No function to build a character from its code |
| `to_int("42")` and `s.to_int()` are unknown | No conversion from text to a number |
| Strings are compared by hand in C | `<` on two strings fails (bug 2) |

### 6.2 Reasons that need a standard library addition

| Reason given in `term.c` | What is missing |
|---|---|
| `cwd()` and a hostname reader were written in C | `std.os` has no `cwd()`; it has `getenv`, `exit`, `args`, `exec`, `system` only. The system `getcwd` is reachable from SNlang through `extern`. |
| HTTP is read in one piece, so streaming responses run through a separate process | No streaming HTTP in `std.http` |
| `std.os.system()` captures output only, with no time limit | No command runner with a timeout |
| Two-way pipes for the MCP protocol | No pipe type |
| Display width, wrapping and character boundaries | No Unicode width helpers |

### 6.3 Parts of `term.c` that are not needed

- `dv_tune_http` only calls `setenv`, which SNlang can call directly.
- `dv_mkdir` only calls `mkdir`, and `stdlib/std/file.sn:29` already has `mkdir`.
- Two comments describe limits that the tests did not reproduce: one says a `-1` returned from C arrives as `4294967295` (a test got `-1`), and one says strings have no `find` (`"hello world".find("world")` printed `6`).

### 6.4 One reason that is a workaround for a possible compiler bug

`term.c:66-69` computes an elapsed time in C because the same expression formatted as an empty string inside the TUI. The bug was not reproduced.

---

## 7. What it took to remove `term.c` (Shipped in Phase A+B + `c45a0ab`)

**Compiler & stdlib changes landed (2026-12-21 – 2026-12-22):** `\xHH`/`\u{XXXX}` escapes, `extern struct`/`const` (`A3`), FFI sign extension (`A2`), closure callbacks (`sn_clos_fn`/`sn_clos_env`, `A10`), `own<T>` + `fn drop()`, fixed arrays, `std.sys` + `sn_sys_ioctl`, `std.term`, `std.process`, `std.stream`, `str.width()`/`grapheme_count()`, `@symbol` on externs, and record-global allocation. `doshvibe/native/term.c` was deleted (`docs/PRODUCTION_READY_UPGRADE.md` §9, `docs/VERIFIED_USAGE_NOTES.md` sixth pass). Remaining open compiler bugs (§5 Bugs 1–3, 5, 6) and `@variadic` are tracked in `docs/ZEROTH_VERSION_UPGRADE_PLAN.md`.

---

## 8. How other languages handle the same question

This section is recalled knowledge and was not looked up. Version details may have changed.

| Language | Its own runtime and library | Finished program links the system C library? | Who links the program | Calling a C library without writing C |
|---|---|---|---|---|
| Python | Written in C, with some modules in Python that wrap C | Yes. The interpreter is a C program. | Nothing: the program runs inside the interpreter | Yes, with `ctypes` or `cffi` |
| Go | Written in Go, with a small amount of C and assembly | By default yes. `CGO_ENABLED=0` gives a static binary on Linux. | Go's own linker | Writes C declarations in a comment; needs a C compiler installed |
| Rust | Written in Rust. The compiler contains LLVM, which is C++. | Yes on most Linux targets. `musl` targets and `no_std` avoid it. | A linker, by default the system C compiler driver; `rust-lld` can be set | Yes, with an `extern "C"` block |
| Zig | Written in Zig. The compiler bundles Clang. | No, not by default | Its own linker | Yes, with `@cImport` |
| Swift | Written in Swift, with a C++ runtime part | Yes | Clang | Yes, by importing the header |
| Nim | Written in Nim, shipped as generated C | Yes | The system C compiler | Yes, with `importc` and `header` pragmas |

None of these six has no C or C++ anywhere in its toolchain. Go, Rust and Zig come closest, because their compilers and linkers are their own.

SNlang today is closest to Nim in the shape of its toolchain: user code in the language, the compiler calls a C compiler, the runtime ships as C. It is closest to Python in what the user sees: code stays in the language while C sits underneath.

The difference is that Nim's runtime is generated from Nim. SNlang's runtime is hand-written C, as CPython's is.

---

## 9. What was not checked

- The build chain and runtime findings (§3) and the WebAssembly findings were read and run by one agent. The second agent assigned to re-check them failed before returning a result.
- Whether a runtime written in SNlang could supply the 332 `sn_*` functions under `--no-runtime`. Two attempts failed to link on `_sn_rt_init`, `_sn_rt_shutdown` and `_sn_str_new`. Defining those in SNlang was not tried.
- Whether C structs other than `termios` can use the offset workaround. Only `termios` was tested.
- Whether the UTF-8 helpers could be written in SNlang with the byte access that exists today. No byte-value accessor on strings was found.
- The elapsed-time formatting bug (§6.4).
- Whether `dv_mkdir` and other helpers were written before the matching standard library function existed.
- Compatibility of `int` in an `extern` block with C functions that take or return 8-byte or unsigned values. Only small and negative values were tested.
- The in-browser compiler was run under node but not in a browser. `cargo test` was not run, so the current pass or fail state of the compiler's own tests is unknown.
- The wasm targets were tried only on this machine, where the default build fails because Apple's clang cannot find `ctype.h` for wasm32.

---

## 10. Other files in the repo written in C

| File | Purpose |
|---|---|
| `compiler/runtime.c` | The runtime, 10,759 lines (10,254 lines on 2026-12-19) |
| `compiler/runtime_freestanding.c` | The reduced runtime for `--freestanding`, 379 lines |
| `compiler/tests/shim.c`, `compiler/tests/tape_shim.c` | Stand-ins for C libraries used by the compiler's own tests |
| `examples/translate/hello.c` | Sample input for the translator |
| `bench/c_malloc_bench.c`, `bench/pinned_lane_bench.c` | C versions of two benchmarks, for comparison |
| `tests/systems/*.c` (13 files) | Tests that call the C runtime's functions directly |

---

## 11. Related corrections (reconciled 2026-12-27 at `HEAD c45a0ab`)

- `README.md:209` and `SELF_HOSTING_GAP_ANALYSIS.md` previously overstated self-hosting status (`examples/selfhost_lexer.sn` is a 10-line program printing `0..9`, not a full lexer; `StringBuilder` is shipped at `compiler/runtime.c:9731-9789` and `stdlib/std/string.sn:18-62`; `check.rs` is 12,109 lines and `ir.rs` is 8,188 lines). Both docs are now updated.
- `HANDOFF_RATTLE_SNC_UPGRADE.md:69` says Rattle's proof story stops at the FFI boundary. That sentence is about Rattle's limits, not about a hole in SNlang's own checks.
- Note on §9's 2026-12-19 `cargo test was not run` caveat: re-verified at `HEAD c45a0ab` with `cargo test --manifest-path compiler/Cargo.toml` passing all **289/289** tests and the top-level `examples/*.sn` sweep at **226/105** (`331` files).
