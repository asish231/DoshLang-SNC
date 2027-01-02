# SN-RP Intake (`E00xx`–`E02xx`) & Structured Gap Cards (`H*` / `S*`)

Track #11 completes the final allocated band of the SNlang E-code registry, bringing `snc` to **75 emitted diagnostic codes and 0 remaining allocated bands (100% live catalog coverage)**.

Every lexing, parsing, attribute, module-loading, and `@gap(...)` intake failure now carries both:
1. A canonical trailing `[E00xx]`–`[E02xx]` diagnostic code registered in `ecodes.rs`.
2. A structured **Gap Card** identifier (`H*` for healing gaps, `S*` for seam gaps) embedded as `(gap: <ID>)`.

All intake checks execute strictly at lex/parse/check time and add **zero runtime overhead**.

---

## Diagnostic Codes & Gap Cards

| Code | Gap Card ID | Kind | Trigger |
|---|---|---|---|
| `E0001` | `H-LEX-CHAR` | Healing (`H*`) | Unexpected or invalid source character during lexing. |
| `E0002` | `H-LEX-STR` | Healing (`H*`) | Unterminated string literal or malformed string / `\u{XXXX}` Unicode escape. |
| `E0003` | `H-LEX-NUM` | Healing (`H*`) | Invalid numeric or hexadecimal (`0x...`) literal. |
| `E0101` | `H-PARSE-TOKEN` | Healing (`H*`) | Unexpected token or missing delimiter/keyword during parsing. |
| `E0102` | `H-PARSE-ATTR` | Healing (`H*`) | Unknown or malformed `@attribute`, attribute key, or attribute value. |
| `E0103` | `H-PARSE-DECL` | Healing (`H*`) | Reserved keyword used as an identifier or non-literal array dimension. |
| `E0201` | `S-MOD-READ` | Seam (`S*`) | Source file could not be read from disk during intake. |
| `E0202` | `S-MOD-MISSING` | Seam (`S*`) | Unresolved `use` module import. |
| `E0203` | `S-GAP-UNHEALED` / `<id>` | Seam / Healing | Blocking `@gap(id = "S..."\|"H...", ...)` card, invalid `@gap` ID prefix, or any `@gap` under `SN_INTAKE_STRICT=1`. |

---

## `@gap(...)` Attribute & Strict Intake Mode

```sn
// Blocking seam gap card (default: blocking = true) -> fails build with E0203
@gap(id = "S001", reason = "missing external adapter")
fn adapt(int x) -> int {
    return x
}

// Advisory healing gap card -> passes by default, fails E0203 under SN_INTAKE_STRICT=1
@gap(id = "H042", reason = "pending optimization", blocking = false)
fn work(int x) -> int {
    return x + 1
}
```

- Gap card IDs must begin with `S` (seam) or `H` (healing) and be at least 2 characters long; invalid prefixes always fail with `E0203`.
- When `SN_INTAKE_STRICT=1` (or `true`/`yes`) is set in the environment:
  - `driver.rs` bypasses the warm `.deps` cache so strict intake verification runs live.
  - Every `@gap(...)` annotation — including `blocking = false` advisory cards — fails the build with `E0203`.
- `snc llm-dump --json <file>` now captures lex, parse, and module-seam intake failures as structured `CheckDump` diagnostics annotated with their `E00xx`–`E02xx` registry `meaning` and `remedy` (and exits non-zero).

---

## Implementation Map

| File | Responsibility |
|---|---|
| `compiler/src/intake.rs` | `GapCard`, `classify_lex_error`, `classify_parse_error`, `classify_seam_error`, `tag_intake_error`, `verify_gap_cards`, `verify_gap_cards_default`, unit tests |
| `compiler/src/ast.rs`, `compiler/src/parser.rs` | `GapSpec`, `@gap(...)` parsing, and `E00xx`/`E01xx` tagging in `Parser::parse_file` |
| `compiler/src/check/mod.rs` | Invokes `intake::verify_gap_cards_default` |
| `compiler/src/driver.rs` | Tags `E0201`/`E0202` in `load_recursive`, surfaces intake errors in `check_only` for `snc llm-dump`, bypasses `.deps` cache when `SN_INTAKE_STRICT` is set |
| `compiler/src/ecodes.rs` | Promoted `E0001`–`E0003`, `E0101`–`E0103`, `E0201`–`E0203` to `emitted` (**75 emitted, 0 allocated**) |
| `compiler/tests/intake_and_gaps.rs` | End-to-end integration test suite (4 tests) |

---

## Verification & Benchmarks

### Tests
- **Unit tests (`compiler/src/intake.rs`):** `1/1` passed (`classifies_all_intake_bands_and_matches_ecodes_registry`); `63/63` library unit tests passing.
- **Integration tests (`compiler/tests/intake_and_gaps.rs`, 4/4 pass):**
  - `e00xx_lexer_intake_codes_and_healing_gap_cards`
  - `e01xx_parser_and_attribute_intake_codes_and_llm_dump_json`
  - `e0201_and_e0202_module_seam_errors_e2e`
  - `e0203_gap_cards_blocking_advisory_invalid_and_strict_mode`
- **Full regression suite:** `63/63` unit tests + `95/95` integration tests across Tracks #1–#11, `llm_dump`, `fixes`, `exit_code`, and `lsp`; `cargo build --release` finished with **0 warnings**.

### Benchmarks (`snc --emit-llvm`, release build, `SNC_CACHE=0`, 15 runs)

40-function module (`worker_00`..`worker_39`) comparing plain SNlang vs. 10 advisory `@gap(id = "H0xx", blocking = false)` cards:

| Configuration | Median (`--emit-llvm`) | Min / Max | LLVM IR Size | Runtime Overhead |
|---|---:|---:|---:|---:|
| Plain 40-function module | `25.092 ms` | `20.590` / `26.146 ms` | `26,667 B` | Baseline |
| 40-function module + 10 `@gap` cards | `24.360 ms` | `22.649` / `29.484 ms` | `26,667 B` (byte-identical) | **0%** |

`snc llm-dump --json` catalog totals: **`75` emitted codes**, **`0` allocated codes** (**100% live**).
