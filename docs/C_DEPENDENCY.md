# SNlang — Where C Sits Today, and What It Takes to Remove `term.c`

**Written:** 2026-12-19, against the working tree of this repo and the `snc` binary built at 20:18 that day. Companion to `docs/GAPS.md`, which lists the language gaps.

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

1. **The runtime.** Every normal build compiles and links `compiler/runtime.c`, 10,254 lines of C. `print`, string `+`, lists, maps, file reads and threads all end in that file, which calls the system C library.
2. **The compiler.** `snc` writes LLVM IR and runs `clang`, which compiles that IR together with the C runtime and links the finished program.

**So for doshvibe the goal is reachable:** with four compiler changes and some standard library additions, `term.c` can be replaced by SNlang code that calls the system's own C library. That is the same arrangement Python has.

**Removing C from SNlang's own toolchain is a different and much larger project.** It means rewriting the 10,254-line runtime in SNlang and compiling and linking without clang. Nothing in the repo plans it, and the handoff document explicitly rules it out for now (`HANDOFF_RATTLE_SNC_UPGRADE.md:77`: "No rewrite, no self-hosting detour").

---

## 3. Where C sits in the toolchain

### 3.1 What a normal build does

`snc file.sn -o out` performs one main step:

```
clang <tmp>/file.ll compiler/runtime.c -O2 -o out -Wno-override-module -Xclang -opaque-pointers -pthread
```

`clang` compiles the SNlang program's IR and the C runtime in one command and links the executable. Before that, `snc` runs clang once or twice on a small fixed IR file to probe which flags the installed clang accepts. (`compiler/src/driver.rs:303-327`, `:614-646`.)

`snc` does not generate any C of its own. The only text it writes is the IR file and that probe.

### 3.2 What the finished program needs

A hello program (`print("hi")`) compiles and runs. Its IR contains 332 calls to runtime functions named `sn_*` and only 3 function definitions of its own. The linked binary:

- Links exactly one dynamic library: `/usr/lib/libSystem.B.dylib`.
- Takes 104 symbols from it, including `pthread_create`, `pthread_mutex_lock`, `socket`, `bind`, `accept`, `getaddrinfo`, `mmap`, `kqueue`, `fopen` and `fread`, although the program only prints.

Nothing strips the parts of the runtime a program does not use.

### 3.3 Ten ordinary operations and the C function each ends in

| SNlang operation | C function in `compiler/runtime.c` |
|---|---|
| `print("hi")` | `sn_print_str` (line 1483), which calls `printf` |
| A string value | `sn_str_new` (line 1265) |
| `"a" + "b"` | `sn_str_concat` |
| `s.length()` | `sn_str_len` |
| A list | `sn_list_*` |
| A map | `sn_map_*` |
| `std.file.read` | `sn_file_read_ex` |
| A thread (`spawn`) | `sn_spawn_*`, which calls `pthread_create` |
| `std.time.now_ms()` | `sn_time_now_ms` |
| `input(prompt)` | `sn_input` (line 5215), which calls `fgets` |

The runtime defines 364 global `sn_*` functions in total and needs 105 symbols from the system library: 21 for threads, 16 for strings and memory, 14 for sockets, 14 for stdio, 8 for files and directories, 8 for process and environment, 5 for time, 4 for memory allocation and the rest for other system calls.

### 3.4 The flags that look like they remove C, and what they do

| Flag | What it does | Does it remove C? |
|---|---|---|
| `--no-runtime` | Stops `runtime.c` being passed to clang. clang still compiles the IR and links. The program then fails to link on undefined `sn_*` symbols unless the source defines them. | No |
| `--freestanding` | Passes `compiler/runtime_freestanding.c` instead of `runtime.c` and drops `-pthread`. That file is 379 lines of C and still calls the system C library (`calloc`, `free`, `realloc`, `fprintf`, `exit`, `atof`, `atoll`). | No |
| `--emit-llvm` | Writes the IR file and stops. Starts no other program, so it works with no clang installed. Produces no executable. | Yes, but no program |
| `--target wasm` and the other wasm targets | Runs clang twice (IR to object, `runtime.c` to object) and then a linker. | No |

There is no flag that produces an object file or assembly and stops.

The freestanding runtime defines 64 `sn_*` functions against 364 in the full runtime. Of the 332 runtime functions a program can call, 268 are missing from it. In practice `--freestanding` still links the system C library, and a program using a list or a map fails to compile.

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

An `extern` block also accepts an absolute path to a `.o`, `.a` or `.dylib`, and the compiler links it and adds a search path for it (`compiler/src/driver.rs:650-671`).

### 4.2 Strings: works, the compiler converts them

Each `str` argument becomes a call to `sn_str_cstr`, and a `str` return becomes a call to `sn_str_from_cstr` (`compiler/src/ir.rs:3457-3460`, `:3518-3521`). The user writes no conversion code.

Tested: `setenv(k, "from-sn-" + "lang", 1)` then `getenv(k)` printed `from-sn-lang`. `strerror(2)` printed `No such file or directory`. A string returned by C is copied, so C may overwrite its own buffer afterwards.

### 4.3 C structs: not possible today

An `extern` block accepts function declarations only (`compiler/src/parser.rs:445-447`).

- `struct termios { ... }` inside the block: `3:5: expected Fn, found Ident (near 'struct')`
- A `const` inside the block: `3:5: expected Fn, found Const (near 'const')`

**The workaround used today.** The struct is treated as a block of bytes, and each field is read or written at an offset found by hand:

```sn
ptr t = ptr_alloc(72)
tcgetattr(0, t)
ptr_load(t, 24)
ptr_store(t, 24, lflag & ~8)
```

The offsets were found by compiling a C program against `<termios.h>`: size 72 bytes; `c_iflag` at 0, `c_oflag` at 8, `c_cflag` at 16, `c_lflag` at 24, `c_cc` at 32, `c_ispeed` at 56, `c_ospeed` at 64. The offsets are correct only for the machine and system they were measured on.

The workaround reads the right bytes when the offsets are right: on a pseudo-terminal it gave the same values as a C program.

### 4.4 Callbacks: not possible today

An SNlang function cannot be passed to C as a function pointer.

| Attempt | Result |
|---|---|
| Pass a named function where the extern declares `ptr` | `error: argument 4 for 'qsort' expected ptr, got fn(ptr, ptr) -> int` |
| Pass an inline function | Same error |
| Store a function name in a `ptr` | `error: cannot assign fn(ptr, ptr) -> int to ptr` |
| Declare the extern parameter with a function type | Passes the checker, then fails inside clang: `error: '%t4' defined with type 'ptr' but expected 'i64'` |
| Pass `0` as the callback | Compiles, then crashes when run (exit code 139) |

A function name compiles to a closure object, never to its raw symbol. The one direction that works is C calling an SNlang function, when a hand-written C file declares it by name. The SNlang function needs `@symbol("name")`. That still needs C.

### 4.5 One working-directory trap

A C library named by a relative path is looked up relative to the folder where `snc` is started, not the folder of the `.sn` file.

`extern "native/build/term.o"` compiled from an unrelated folder failed with `clang: error: no such file or directory: 'native/build/term.o'`. Started from the folder that holds `native/build/term.o`, the same source compiled. `doshvibe/src/shim.sn:8` uses exactly this relative path.

---

## 5. Bugs found while testing

| # | Bug | Evidence |
|---|---|---|
| 1 | A float literal passed directly to an extern `float` parameter is converted from an integer scaled by ten. | `print(sqrt(2.0))` printed `4.4721359549996`. `sqrt(x)` with `float x = 2.0` printed `1.4142135623731`. The IR contains `sitofp i64 20 to double`. The cause in the checker was not traced. |
| 2 | Comparing two strings with `<` fails inside clang instead of giving a language error. | `"abc" < "abd"` gave `clang failed:` then `error: '%t3' defined with type 'ptr' but expected 'i64'`. |
| 3 | An integer is accepted where a callback pointer is expected, and the program crashes when run. | `qsort(base, 8, 8, 0)` compiled and exited with code 139. |
| 4 | Relative library paths depend on the starting folder. | §4.5 |
| 5 | The in-browser compiler never initialises global variables. | `compiler/src/wasm_emit.rs:1088` computes the wrong function index for the initialiser. |
| 6 | A program's exit code is discarded on the default wasm build. | The generated `main` always returns 0 (`compiler/src/llvm.rs:138-141`). |

---

## 6. Why `doshvibe/native/term.c` exists, item by item

`term.c` is 1,738 lines. `doshvibe/src/shim.sn` declares 67 functions from it in one `extern "native/build/term.o"` block.

### 6.1 Reasons that need a compiler change

| Reason given in `term.c` | What is missing |
|---|---|
| The `termios` struct has to be filled in field by field | No way to declare a C struct (§4.3) |
| `"\x1b[1;32m"` prints the literal text `x1b[1;32m`, so every escape sequence is written in C | No `\x` or `\u` escapes in string literals (`compiler/src/lexer.rs:311-313` handles `\n`, `\t`, `\r` only) |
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

## 7. What it takes to remove `term.c`

**Compiler changes (four)**

1. `\xHH` and `\u{HHHH}` escapes in string literals.
2. A way to declare a C struct, so `termios` fields are named instead of offsets.
3. Passing an SNlang function to C as a callback.
4. Fix bug 1 (float arguments) and bug 2 (`<` on strings).

**Standard library additions**

5. A `std.term` module: `is_tty`, `size`, `raw_on`, `raw_off`, reading a key press.
6. `std.os`: `cwd`, a command with a time limit, a live child process with pipes.
7. Text helpers: character from code, text to number, display width.
8. Streaming HTTP.

**Then in doshvibe**

9. Move each function in `shim.sn` to SNlang that calls the system library directly, one group at a time.
10. Delete `native/term.c` and its build rule when nothing in it is still called.

Nothing in this list changes how an existing SNlang program is compiled, so programs that do not use the new features are unaffected.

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
| `compiler/runtime.c` | The runtime, 10,254 lines |
| `compiler/runtime_freestanding.c` | The reduced runtime for `--freestanding`, 379 lines |
| `compiler/tests/shim.c`, `compiler/tests/tape_shim.c` | Stand-ins for C libraries used by the compiler's own tests |
| `examples/translate/hello.c` | Sample input for the translator |
| `bench/c_malloc_bench.c`, `bench/pinned_lane_bench.c` | C versions of two benchmarks, for comparison |
| `tests/systems/*.c` (13 files) | Tests that call the C runtime's functions directly |

---

## 11. Related corrections

- `README.md:209` says "Self-hosted lexer complete; AST and code generation in development". The only self-hosting file in the repo is `examples/selfhost_lexer.sn`, a 10-line program that prints the numbers 0 to 9. No parser, type checker or code generator has been written in SNlang.
- `SELF_HOSTING_GAP_ANALYSIS.md` is out of date in both directions. It marks string building "In Progress", and `StringBuilder` is implemented in the runtime (`compiler/runtime.c:9211-9250`). Its line numbers no longer match the source: it cites `check.rs` at 2,558 lines, and the file is now 11,844 lines.
- `HANDOFF_RATTLE_SNC_UPGRADE.md:69` says Rattle's proof story stops at the FFI boundary. That sentence is about Rattle's limits, not about a hole in SNlang's own checks.
