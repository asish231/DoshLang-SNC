# SNlang (`snc 0.3.1`) — Agent & Developer Quick Reference

## Core CLI Workflows

- **Build native binary:** `snc path/to/main.sn -o app` (add `--dev` for fast `-O0` edit/test loops)
- **Check + agent diagnostics (compact JSON, no catalog bloat):** `snc llm-dump path/to/main.sn --no-catalog --json`
- **Look up a single diagnostic code:** `snc llm-dump --code E0750 --json` (or Markdown without `--json`)
- **Strict parse-only symbol map (works even on files with type errors):** `snc map path/to/file.sn [--json]`
- **Purity-gated contract fuzzer (Miné §4.3 octagon sampling + POSIX `fork()`):** `snc fuzz-contracts path/to/file.sn [--samples 32] [--seed 0x5EEDC0DE] [--json]`
- **Format / CI check:** `snc fmt file.sn` / `snc fmt --check file.sn` (lexer-aware: ignores `{`/`}` in strings and comments)
- **Run test suite with merge gate & contract fuzzing:** `snc test --root <dir> --merge-gate --fuzz-contracts --fuzz-samples 32` (or emit a receipt with `--emit-receipt receipt.txt`)
- **Bare-metal / GC-free mode:** `snc --freestanding main.sn -o kernel.o` (rejects `new T()` with `E-NO-GC-IN-FREESTANDING` and strips unused `@sn_gc_*` LLVM IR declarations)
- **Proof verification:** `snc verify main.sn` / `snc --certify main.sn`

## SNlang Syntax Essentials

- **Variable declarations are type-first:**
  ```sn
  int x = 42
  float y = 3.14
  str s = "hello"
  ```
- **Function signatures are type-first:**
  ```sn
  fn add(int a, int b) -> int {
      return a + b
  }
  ```
- **String interpolation:** `{expr}` interpolates inside `"..."`; escape literal braces as `\{` and `\}` (for example in JSON literals).
- **Tuple destructuring:**
  ```sn
  json doc, error err = json_parse("\{\"pi\":3.14159\}")
  ```
- **Blueprints, `@derive(Eq, Debug)`, & heap allocation (hosted GC mode):**
  ```sn
  @derive(Eq, Debug)
  blueprint Point {
      open int x
      open int y
  }
  new Point p(1, 2)
  ```
- **GC-free memory primitives:** `region { ... }` elastic arenas, pinned lanes, `std.pool` generational handles, and `--freestanding`.
- **JSON API:** `json_parse`, `json_encode`, `json_object_new`, `json_array_new`, `json_string_new`, `json_int_new`, `json_float_new`, `json_bool_new`, `json_null_new`, `json_set`, `json_push`, plus methods `.get(k)`, `.at(i)`, `.keys()`, `.length()`, `.as_str()`, `.as_int()`, `.as_float()`, `.as_bool()`, `.is_null()`, `.is_object()`, `.is_list()`, `.is_int()`, `.is_float()`.
