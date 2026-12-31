---
name: snlang-library-dev
description: Build fast, accurate, SNlang-native standard library modules and packages in DoshLang-SNC. Use when creating, optimizing, porting, or testing any SNlang (.sn) library, stdlib module, or ecosystem package, or when wiring SNlang-native features (wave, wave_stream, nursery, region, lcell, morton, hilbert, requires/ensures, @pure) into SNlang code.
---
# SNlang Library Development Skill

Build idiomatic, high-performance, zero-warning SNlang (`snc 0.3.1`) standard library modules and ecosystem packages grounded directly in the compiler docs, runtime architecture, and verified idioms.

## When to Use

- Creating a new SNlang package under `packages/<name>/<name>.sn` with tests under `tests/packages/<name>_test.sn`
- Upgrading or optimizing a standard library module under `stdlib/std/<name>.sn`
- Wiring SNlang-native performance and safety features (`wave`, `wave_stream_*`, `nursery`, `region`, `lcell`, `morton_index`/`hilbert_code`, `requires`/`ensures`, `@pure`) into `.sn` code
- Benchmarking or debugging SNlang library hot paths

## Step 1: Required Reading Map (Exact File Paths and Line Ranges)

Before writing a single line of SNlang library code, read the relevant sections of the repository docs and reference stdlib modules so every syntax choice and optimization is grounded in verified compiler behavior:

- `docs/LANGUAGE.md` lines 14-53: Types, null safety (`T?`), lexical and formatting rules (mandatory `{}` braces, no semicolons)
- `docs/LANGUAGE.md` lines 54-205: Control flow (`for` with commas, `while`, `stop`/`skip`, `guard`, functions, closures)
- `docs/LANGUAGE.md` lines 251-320: Multi-return errors, `try`, `defer`/`errdefer`, and `requires`/`ensures` function contracts
- `docs/LANGUAGE.md` lines 364-515: `blueprint` OOP, inheritance, contracts, access control, generics
- `docs/LANGUAGE.md` lines 516-690: `nursery`/`spawn`, `region`, `StringBuilder` (`sb_*`), and `bytearray_*` buffers
- `docs/WAVE_PARALLEL.md` lines 12-119: `wave (tid in lo..hi)`, `E0812` read-only capture, `lcell` lattice folds, `wave_stream_*` deterministic k-way merge, and `nursery` work-stealing pool
- `docs/MEMORY_SAFETY.md` lines 98-353: `region { lane_alloc(0, N) }` $O(1)$ bump arenas, `E-ESCAPE`, and `E-GC-IN-LANE`
- `docs/SYSTEMS_GUIDE.md` lines 47-519: Elastic arenas, Morton/Hilbert space-filling curves, confluent `lcell` lattices, and DBM contracts
- `stdlib/std/algo.sn` lines 1043-1620: Reference implementations for `wave` + `wave_stream_*`, `nursery` chunked workers, `region` $O(N)$ radix sort, `morton_codes_wave`/`hilbert_codes_wave`, `lcell_unique_count_ints`, and `requires` contracts
- `stdlib/std/crypto.sn` lines 260-470: Reference `nursery` chunked batch hashing and `region` constant-time `eq_region`
- `stdlib/std/encoding.sn` lines 1-120: Reference byte-loop hot path using `bytearray_new` + `bytearray_append_str` + `sb_new` + `sb_append_byte`

## Step 2: Verified SNlang Syntax Rules and Compiler Gotchas

Follow these verified `snc 0.3.1` rules to compile cleanly on the first pass:

- **No semicolons**: Statement termination is newline-based. Semicolons trigger `[E0001]`.
- **Mandatory braces**: Every `if`, `else if`, `else`, `while`, `for`, `nursery`, `wave`, `region`, and `blueprint` requires `{ ... }`.
- **Loop control**: Use `skip` (continue) and `stop` (break). Do not use `continue` or `break`.
- **Reserved keywords (never use as variable or parameter names)**: `dec`, `u64`, `str`, `int`, `float`, `bool`, `error`, `json`, `ptr`, `wave`, `nursery`, `region`, `spawn`, `lock`, `skip`, `stop`, `closed`.
- **Casts**: Use `cast(expr, type)` (e.g. `cast(n, str)`, `cast(x, float)`).
- **String interpolation**: `{expr}` inside `"..."` interpolates `expr`. Always escape literal braces with `\{` and `\}` (for example `"\{\"id\":1\}"`).
- **Multi-return destructuring**: Declare target variables first, then assign without parentheses:
  ```sn
  str data = ""
  error err = none
  data, err = read(path)
  ```
- **String methods**: Use `.length()`, `.slice(lo, hi)`, `.lower()`, `.upper()`, `.contains(sub)`, `.starts_with(p)`, `.ends_with(s)`, `.split(sep)`, `.replace(a, b)`. Do not call `.to_lower()`, `.to_upper()`, or `.trim()` (use `std.string.trim(s)` or a byte-loop trimmer instead).
- **Integer hex literals**: Signed 64-bit `int` max is `0x7FFFFFFFFFFFFFFF`. Do not write 64-bit unsigned literals with bit 63 set (`[E0003]`).
- **Typed float lists**: Declare `list<float> xs = []` and `.push(1.5)`. Bare `[1.5, 2.5]` infers `list<dec(1)>`.
- **Avoid shadowing inside `wave`**: Never give a local inside `wave (tid in 0..t)` the same name as an outer local in the enclosing function (captures resolve by name in function scope).
- **Avoid duplicate `new Blueprint` names in one function**: Use distinct local variable names (e.g. `doc` vs `pdoc`) across branches in the same function to avoid LLVM IR `%v_name` collisions.
- **`ptr_load` arithmetic**: Assign `int v = ptr_load(p, off)` to a typed `int` variable before doing arithmetic on `v`.
- **Contract grammar (`requires`/`ensures`)**: Supports linear integer arithmetic, comparisons, `and`/`or`/`not`, and `.length()` on `list` parameters (not `str.length()`). Put `requires(...)` on explicitly checked variants (e.g. `*_checked`) so dynamic callers of general APIs do not get `[W-CONTRACT]` warnings.

## Step 3: SNlang-Native Performance and Concurrency Patterns

Choose the right native primitive for each workload:

1. **Byte-loop hot paths (5-6x faster than `.slice()` loops)**: Convert input once with `ptr ba = bytearray_new(s.length()); bytearray_append_str(ba, s)`, read bytes via `bytearray_get(ba, i)`, and build output with `ptr sb = sb_new(cap)` + `sb_append_byte(sb, b)` + `sb_to_str(sb)`.
2. **Zero-GC Elastic Lane scratchpads (`region { lane_alloc(0, N) }`)**: Use for temporary integer/byte arrays and histograms (up to 256 MB demand-committed per thread lane, 3 ns bump allocation, $O(1)$ rewind on block exit, zero global `g_gc_mu` lock contention). Never return or store a lane `ptr` outside the `region` (`E-ESCAPE`).
3. **Lock-free data-parallel reductions (`wave (tid in 0..t)` + `wave_stream_*`)**: Use for large numeric/array reductions (`par_sum`, `par_min`, `par_max`, `par_count`, `par_dot`) where each tile emits 1 summary record. Guard small inputs with a sequential fast-path (e.g. `n < 2048`). Do not use `wave_stream` for 1-2 ns scalar ops emitting hundreds of thousands of tiny records, as the k-way heap merge dominates.
4. **Structured batch concurrency (`nursery { spawn { ... } }`)**: Partition batches across 4 workers (`lo = (idx * n) / w`, `hi = ((idx + 1) * n) / w`), accumulate results in a thread-local `list<T>`, and assign `buckets[idx] = local` once under `lock(mu)` to preserve exact input order with near-zero lock contention. Hoist invariant preprocessing (like namespace normalization or key setup) before spawning workers to minimize `g_gc_mu` contention.
5. **Purity and contracts (`@pure`, `requires`, `ensures`)**: Annotate deterministic side-effect-free helpers `@pure` so they are legal inside `wave` blocks. Add `*_checked` functions with compile-time dischargeable `requires(...)` clauses for bounds/range invariants.
6. **Confluent sets and spatial curves (`lcell_new`, `morton_index`, `hilbert_code`)**: Use `lcell_new(1)` (GSET) for confluent distinct-counting and `morton_index`/`hilbert_code` for cache-oblivious 2D spatial ordering.

## Step 4: Package Structure, Testing, and Verification

Every new package MUST follow this layout and pass all checks before completion:

- Package source: `packages/<pkg>/<pkg>.sn` (imported via `use <pkg>.<pkg>`)
- Unit test suite: `tests/packages/<pkg>_test.sn` (using `use std.test` and `fn main()`)
- Set `PATH`: `export PATH="$HOME/.local/bin:/usr/local/cargo/bin:$PATH"`
- Run package tests: `./snc test --root tests/packages <pkg>_test` (if a parallel test run hits transient Linux `Text file busy (os error 26)`, re-run that single test directly)
- Verify zero compiler warnings and zero errors
- Benchmark hot paths with `./snc <bench>.sn -O 2 -o /tmp/<bench> && /tmp/<bench>` and verify exact output match between sequential and parallel implementations
