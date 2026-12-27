# S4 EVIDENCE — Stage B (post-merge, final)

All commands run on merged main `b23d08d` (release `./snc`), 2026-12-27.
Benchmarks: stateful scenarios measured ONCE per transition (min-of-3 is
invalid across stateful pipelines — the first iteration does the work and
`min()` reports the warm remainder); repeatable scenarios min-of-3.
Comparator: pre-S4 binary built at `d3c2bb9` (the state just before S4's
module work: post-S3 + S4.1 determinism bursts 1-4).

## The cutoff (AC5) — doshvibe, 10+ modules, native

| Scenario | S4 (post) | Pre-S4 | Gain |
|---|---:|---:|---|
| 1-file body edit (council.sn) | **87 ms** | **1465 ms** | **16.8×** |
| cold, fresh cache | 2253 ms | 3502 ms | 1.6× |
| warm unchanged (.deps) | 4 ms | 5 ms | — |

Edit = append one comment line to council.sn (body-only, no ABI change);
edited binary runs (`--help` rc=0 both). Cold = fresh SNC_CACHE_DIR.
Pre-S4 pays the whole-program relower + clang `-O2` on the full `.ll`
every edit; S4 pays one `.mo` recompile + dead-strip link.

## Regression checks (AC6/AC7)

| Scenario | S4 (post) | Gate |
|---|---:|---|
| os wasm cold / warm | 2692 / 4 ms | unchanged whole-program path ✓ |
| `llm-dump project/os` (min-of-3) | 32 ms | <35 ms ✓ |
| hello warm unchanged | 4 ms | ✓ |
| hello 1-line edit | 73 ms | vs ~40 ms S3-era: single-file edits pay 2 small .mo compiles (root+glue) instead of 1 .ll — the documented multi-module-for-single-file tradeoff |
| hello cold, fresh cache | 1341 ms | vs ~700 ms S3-era: same tradeoff on cold (2 .mo compiles + .rto vs 1 .ll + .rto); multi-file cold is 1.6× FASTER (parallel .mo) |

Honest cost statement (F19): per-module `-O2` compiles lose today's
cross-module inlining within one TU; semantics unchanged, all goldens
byte-identical, single-file edit/cold pay a small overhead, multi-file
wins 16.8×/1.6×.

## Suite + build gates (AC6) — final HEAD b23d08d

- `cargo test --manifest-path compiler/Cargo.toml`: **332 / 332 passed,
  0 failed** (326 pre-existing untouched + 6 new in
  `tests/module_cache.rs`: cutoff body-edit==1 fresh .mo, ABI-edit ≥2
  (observed 3), bare-name global type edit recompiles the referrer (F31),
  merged .ll declares each global once + parses under clang -c (F32),
  merged .ll with DWARF byte-identical at -O0, merged .ll deterministic
  across cold builds; + duplicate-module-path hard error test (F34)).
- `cargo build` / `cargo build --release`: **zero warnings** (host).
- `cargo build --target wasm32-unknown-unknown --lib` (dev+release):
  green — the S4 hash machinery moved to `check/modhash.rs` behind one
  `#[cfg(not(target_arch = "wasm32"))]`; `fnv1a64` relocated to
  `types.rs` (the in-browser build lowers type ids too).
- `./project/build.sh`: **rc 0** — snos.wasm + snc_web.wasm (1.1 MB) +
  relay binaries rebuilt clean.
- `tests/wasm_web`: 2/2 (worker.js import parity gate holds).
- Full review loop: implementer (gates green, 10 flagged deviations) →
  critic round 1 (1 blocker F31 + F32/F33/F34) → remediation `b0251ed`
  (all landed, 332/332) → my independent execution verification (merge +
  every gate re-run by me, incl. the wasm32 catch the implementer's
  native-only gates missed).
