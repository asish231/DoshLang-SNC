# Wave C Implementation — `@derive(Eq, Debug)` & Strict `parse_only` `snc map`

**Branch:** `agent-work` (on top of Wave B + JSON GC root fix `fb51ad7`; `origin/main` untouched at `a144cd5`)  
**Scope:** Real AST-level `@derive(Eq, Debug)` code synthesis for blueprints (Track 6) and strict `parse_only` structural symbol mapping via `snc map <FILE> [--json]` (Track 7).

---

## 1. Track 6 — `@derive(Eq, Debug)` on `blueprint`

### Design
- **`compiler/src/ast.rs`:** Added `pub derives: Vec<String>` to `BlueprintItem`.
- **`compiler/src/parser.rs`:**
  - Extended `parse_fn_attrs` to parse `@derive(Eq, Debug)` (rejecting unknown traits at parse time with `unknown @derive trait '<name>' (supported: Eq, Debug)`).
  - Updated `parse_item()` under `TokenKind::At` to accept `TokenKind::Blueprint | TokenKind::Resource`, attach `b.derives`, and invoke `synthesize_blueprint_derives(&mut b)`.
  - `synthesize_blueprint_derives` synthesizes genuine AST `FnItem` methods appended to `b.methods` without overwriting any user-defined method:
    - **`Eq`:** synthesizes `open fn equals(<Name> other) -> bool` comparing every field `self.<f> == other.<f>` via `BinOp::And` (or returning `true` for zero-field blueprints).
    - **`Debug`:** synthesizes `open fn debug_str() -> str` (and `open fn to_str() -> str` if not user-defined) using `ExprKind::Interpolate` to format `<Name>(f0={self.f0}, f1={self.f1})`.
  - Because the synthesized methods are real AST `FnItem` nodes, typechecking, vtables, LLVM lowering, `modhash.rs` incremental caching, and `merge_gate.rs` digests all work automatically.

---

## 2. Track 7 — Strict `parse_only` `snc map <FILE> [--json]`

### Design
- **`compiler/src/map.rs`, `compiler/src/lib.rs`, `compiler/src/main.rs`:**
  - Added `snc map <FILE> [--json]` backed solely by `Parser::parse_file(0, &src)` — never runs typechecking, IR lowering, or `clang`, so it succeeds instantly even on files with unfinished types or unresolved imports.
  - Emits top-level `uses`, `blueprints` (including `@derive(...)` and synthesized/declared methods), `records`, `enums`, `contracts`, `externs`, and `functions` with 1-based line numbers in either compact text or structured JSON (`"mode": "parse_only"`).

---

## 3. Verification Results

- **Wave C integration tests (`cargo test --test wave_c`):** `3 passed; 0 failed` (`derive_eq_and_debug_end_to_end`, `derive_unknown_trait_is_rejected`, `snc_map_is_strict_parse_only_and_emits_json_and_text`).
- **Library unit tests (`cargo test --lib`):** `70 passed; 0 failed`.
- **Release build (`cargo build --release`):** `0` warnings; root `./snc` rebuilt and synced.
