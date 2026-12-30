# Wave B Hardening & Feature Implementation

**Branch:** `agent-work` (on top of Wave A `e659f05` + freestanding IR cleanup `b4591af`; `origin/main` untouched at `a144cd5`)  
**Scope:** Real end-to-end implementations across Track 5 (`.rodata` immortal `Str` literals), Track 6 (full `J_FLOAT` JSON support), and Track 7 (`llm-dump --no-catalog`/`--code`, lexer-aware `snc fmt --check`, and `SKILL.md`).

---

## 1. Track 5 — `.rodata` Immortal `Str` Literals

### Motivation
Previously, every `ExprKind::Str(s)` literal in SNlang lowered to `call ptr @sn_str_new(ptr @.str.<hash>, i64 <len>)`, performing a heap `xmalloc`, `memcpy`, and `gc_alloc` every time the literal was evaluated.

### Implementation
- **`compiler/runtime.c`:**
  - Guarded `sn_retain(void *p)` and `sn_release(void *p)` with `if (o->rc < 0) return;` so immortal `.rodata` objects (`rc = -1`) are never written to (preventing SIGSEGV on read-only memory) and never freed.
  - Because `.rodata` `Str` structs are never registered in `g_gc_objs`, `gc_mark` ignores them in O(1) without touching their memory.
- **`compiler/src/ir/mod.rs`:**
  - Added `pub fn str_obj_global(s: &str) -> String` returning `.snstr.<fnv1a64>_<len>`.
- **`compiler/src/llvm.rs`:**
  - In both `emit_module_llvm` and `emit_llvm`, alongside `@.str.<fnv>_<len>`, emitted the companion immortal `Str` struct matching `typedef struct Str { int64_t rc; int64_t kind; int64_t len; char data[]; }`:
    ```llvm
    @.snstr.<fnv>_<len> = linkonce_odr unnamed_addr constant { i64, i64, i64, [N x i8] } { i64 -1, i64 1, i64 <len>, [N x i8] c"..." }, align 8
    ```
  - Registered `str_obj_global(lit)` in `g_defined` inside `emit_module_llvm` so per-module `.moll` builds never treat it as an external symbol.
- **`compiler/src/ir/merge.rs`:**
  - Skipped `@.snstr.*` lines in `parse_module_ll` because `emit_llvm` / `emit_module_llvm` regenerate both `@.str.*` and `@.snstr.*` from `module.strings`.
- **`compiler/src/ir/expr_stmt.rs`:**
  - Lowered `ExprKind::Str(s)` directly to `(format!("@{}", str_obj_global(s)), Type::Str)`.

### Verification
- `rodata_immortal_str_literals_allocate_zero_gc_objects` (`compiler/tests/wave_b.rs`): confirms `@.snstr.` is emitted, `call ptr @sn_str_new` does not appear for string literals, and `gc_count()` is `0`.

---

## 2. Track 6 — Full `J_FLOAT` JSON Support

### Motivation
`compiler/runtime.c` previously defined `enum { J_NULL = 0, J_BOOL = 1, J_INT = 2, J_STR = 3, J_ARR = 4, J_OBJ = 5 }` and silently truncated fractional JSON numbers to `J_INT` while ignoring scientific exponents (`e`/`E`).

### Implementation
- **`compiler/runtime.c`:**
  - Extended the JSON tag enum with `J_FLOAT = 6`.
  - Stored IEEE-754 `double` bits in slot `j[3]` (`ival`) via `memcpy` (`json_new_float` / `json_fval`), keeping the 5-word JSON object layout (`[rc, kind, tag, ival/fval_bits, pval]`) and `KIND_JSON` GC tracing/release intact.
  - Updated `jparse_number` to detect fractional (`.`) and exponent (`e`/`E` with optional `+/-`) syntax, validate required digits, and parse floats via `strtod`.
  - Updated `json_encode_into` to serialize `J_FLOAT` using `%.17g`, emitting `null` for NaN/Inf (using header-free IEEE-754 check `d != d || (d - d) != 0.0` per RFC 8259) and appending `.0` when a whole-valued float would otherwise lose its float tag on round-trip.
  - Added `sn_json_float(double)`, `sn_json_as_float(void *)`, `sn_json_is_float(void *)`, `sn_json_is_int(void *)`, and updated `sn_json_as_int` and `sn_json_as_bool` to handle `J_FLOAT`.
- **`compiler/src/llvm.rs`:**
  - Declared `@sn_json_float(double)`, `@sn_json_as_float(ptr)`, `@sn_json_is_int(ptr)`, and `@sn_json_is_float(ptr)`.
- **`compiler/src/check/mod.rs` & `compiler/src/check/expr.rs`:**
  - Registered `json_float_new` (arity 1, returns `Type::Json`) and methods `(Type::Json, "as_float") -> Type::Float`, `(Type::Json, "is_int" | "is_float") -> Type::Bool`.
- **`compiler/src/ir/call.rs`:**
  - Lowered `json_float_new` with proper `Type::Float` pass-through, `Type::Dec(scale)` conversion (`sitofp` + `fdiv` by `10^scale` so literals like `json_float_new(2.5)` produce `2.5` rather than `25.0`), and `Type::Int` `sitofp`.
  - Lowered `.as_float()`, `.is_int()`, and `.is_float()`.

### Verification
- `json_j_float_parse_construct_and_encode_e2e` (`compiler/tests/wave_b.rs`): verifies parsing `3.14159`, `-0.5`, `1.5e2`, `42`, `is_float()`/`is_int()`, `as_float()`, `json_float_new(2.5)` → `2.5`, and `json_float_new(3.0)` → `3.0`.

---

## 3. Track 7 — CLI & Agent Ergonomics

### Implementation
- **`compiler/src/ecodes.rs` & `compiler/src/main.rs` (`llm-dump --no-catalog` and `--code`):**
  - Added `lookup_code`, `render_single_code_markdown`, `render_single_code_json`, `render_dump_markdown_opts`, and `render_dump_json_opts` (preserving existing `render_dump_*` signatures for backwards compatibility).
  - Wired `--no-catalog` (omits the full E-code catalog from Markdown/JSON file dumps) and `--code <CODE>` (case-insensitive lookup; exits 1 on unknown code) in `Cmd::LlmDump`.
- **`compiler/src/fmt.rs` & `compiler/src/main.rs` (lexer-aware `fmt` + `--check`):**
  - Replaced the naive character-loop brace counter with `scan_line_braces(line, &mut in_block_comment)` that skips `"..."` strings, `'...'` chars, `//` line comments, and `/* ... */` multi-line block comments.
  - Fixed the double-dedent bug on lines beginning with `}` (e.g. `} else {`).
  - Added `--check` to `Cmd::Fmt` (non-mutating check; exits 1 with unformatted filenames if any differ).
  - Added 3 unit tests in `compiler/src/fmt.rs`.
- **`SKILL.md`:**
  - Added repo-root agent quick reference for `snc 0.3.1` workflows and syntax.

---

## 4. Full Verification Summary

- **Library unit tests (`cargo test --lib`):** `70 passed; 0 failed`
- **Wave B integration tests (`cargo test --test wave_b`):** `4 passed; 0 failed`
- **All integration test suites (`cargo test --test '*'`):** all suites passed with `0` failures
- **Release build (`cargo build --release`):** `0` warnings; root `./snc` updated from `compiler/target/release/snc`
