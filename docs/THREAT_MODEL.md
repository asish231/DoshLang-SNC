# SNlang Threat Model — `snc` 0.3.1

**Written:** 2026-12-21 · **Scope:** the `snc` compiler + runtime + package manager as shipped in this
repo. Every claim below is backed by a file reference in this tree; doc-only aspirations are
marked as such. This is a security-and-correctness trust map, not a pentest report.

---

## 1. Purpose

SNlang's pitch is "wrong code cannot hide." That promise is only as strong as the base the
compiler actually trusts. This document inventories that base: what code must be correct for
SNlang's guarantees to hold, where trust crosses a boundary (PATH, network, subprocess, cache),
and which holes the project itself has already documented.

## 2. Assets and actors

| Asset | Threat |
|---|---|
| Build integrity — the binary you ship is built from the source you read | stale cache hit, substituted toolchain, tampered dependency |
| Supply chain — `snc pkg` registry packages | malicious or tampered package, MITM on fetch |
| Memory-safety claims — lanes/regions/links/pools invariants | runtime.c bugs, unchecked FFI, unsafe language edges |
| Contract guarantees — "proved at compile time" | solver unsoundness, degradation misunderstood as proof |
| Host machine — compiler runs locally on every build | malicious `examples/*.sn`/packages invoking process/network surface; subprocess hijack |
| Secrets — `snlang.pem`, `.env`, registries | key material in the working tree (`snlang.pem` is untracked + gitignored), credential leakage |

Actors: any author (including LLM agents) compiling `.sn` files and fetching packages; any
end user running the produced binaries; any attacker on the network path or with write access to a
directory on `PATH`.

## 3. Trusted computing base

| Component | Size | Role | Notes / evidence |
|---|---|---|---|
| Rust toolchain | — | builds `snc` | **Not pinned.** No `rust-toolchain` file; `compiler/Cargo.toml` has no `rust-version` |
| `snc` frontend itself | `check.rs` 550 KB, `ir.rs` 352 KB, `parser.rs` 90 KB, ... | lexer/parser/typechecker/contract engine/codegen | **Unverified Rust.** No proof the checker is sound; spec self-scores are aspirational (`HANDOFF_RATTLE_SNC_UPGRADE.md` §7) |
| `clap 4`, `serde_json 1.0.151` | external crates | CLI parsing, LSP/test JSON | the only dependencies (`compiler/Cargo.toml:16,19-20`) |
| clang/LLVM | external ≥ 15 | consumes snc-emitted LLVM IR, links every binary | resolved **via PATH** at run time (`main.rs:25` `default_value = "clang"`; `driver.rs:303,327`); snc "does not generate any C of its own" (`docs/C_DEPENDENCY.md:46-52`) |
| `runtime.c` | **10,254 lines**, ~377 KB | the whole language runtime, linked into **every** binary | ARC/GC, lanes, defer/closures, waves, lcell, morton/hilbert, tapes, zsets, links, pools, chans, nursery, spawn, JSON, HTTP, TCP, files, SHA-256/MD5/HMAC, and `sn_os_system` → `popen` (`runtime.c:7124-7138`). Nothing strips the parts a program does not use (`docs/C_DEPENDENCY.md:54-62`) |
| `runtime_freestanding.c` | 379 lines | `--freestanding` runtime | still links system libc (`calloc/free/realloc/fprintf/exit/...`, `docs/C_DEPENDENCY.md:81-90`); 268 of 332 runtime fns missing |
| DBM engine (`dbm.rs`) | 445 lines | compile-time contract solver | sound, not complete; `INF = i64::MAX/8` sentinel, saturating adds (`dbm.rs:47-49,90-120`); runtime never sees a DBM (`dbm.rs:40-43`) |
| Build cache (`cache.rs`) | 282 lines | incremental build reuse | keyed by **FNV-1a-64** fingerprint of sources + runtime bytes + linked `.o` bytes + options (`cache.rs:76-113,243`) — non-cryptographic; a collision silently serves a stale binary (see §6) |
| LSP (`lsp.rs`) | 1,053 lines | editor diagnostics over stdio | in-process, no network (`lsp.rs:1-6`) |
| `pkg` (`pkg.rs`) | 959 lines | dependency fetch/build | registry fetch shells out to **`curl` and `tar` from PATH** (`pkg.rs:540,701,719,843`); no checksum or signature verification; `SN_HTTP_INSECURE=1` adds `curl -k` — TLS verification off (`pkg.rs:685-694`) |
| stdlib `.sn` wrappers | ~2,047 lines / 19 modules | thin surface over `runtime.c` (`docs/GAPS.md` §2) | correctness inherits the runtime |

## 4. Trust boundaries crossed on every build

1. **PATH resolution of subprocesses.** `clang` (default; overridable `--clang`), and for
   `pkg`/HTTP paths: `curl`, `tar`; for `snc debug`: `lldb`, `dsymutil`. A writable directory
   earlier on `PATH` silently substitutes any of these — the substituted binary receives snc's
   emitted IR and writes the "verified" executable.
2. **Network (opt-in).** Registry package fetch (`pkg.rs:522-551`), std.http via the runtime's
   curl. TLS is on by default but *disableable* by env (`SN_HTTP_INSECURE`).
3. **Filesystem writes.** Output binaries, `.ll` intermediates, `dist/` packages, the cache dir
   (`$SNC_CACHE_DIR` else `$TMPDIR/snc-cache`, `cache.rs:121-128`). Build caches and temp dirs
   are classic cross-user tamper points on shared machines.
4. **Environment knobs read by the toolchain/runtime:** `SNC_CACHE_DIR`, `SNC_CACHE_VERBOSE`,
   `SN_POISON`, `SN_LATTICE_CHECK`, `SN_HTTP_INSECURE`, `SN_COVERAGE_OUT`. An env-var flip can
   weaken guarantees (poison off, TLS off, lattice self-check off).
5. **Executed source.** Compiling a `.sn` file can emit calls into the runtime surface
   (`std.process` → `sn_os_system`/`popen`, sockets, files) that run when the binary runs;
   `examples/https_get.sn` is a compile-and-run example that hits the network.

## 5. Attack surface inventory

- **Supply chain (registry mode).** `snc pkg add <name> --registry <url>` fetches
  `{registry}/index.json`, downloads a `.tar.gz`, and extracts it with `tar -xzf` — **no checksum,
  no signature, no pinning of the tar contents**. Combined with `SN_HTTP_INSECURE=1` this is a
  full MITM-code-execution path into every downstream build (the package's `.sn` is compiled and
  its native deps linked). Local `--path` deps never touch the network.
- **`extern` FFI.** `extern "c" { fn ... }` plus linking arbitrary absolute-path `.o`/`.a`/
  `.dylib` (`docs/GAPS.md` §1.3, `docs/C_DEPENDENCY.md:121`): no type checking across the
  boundary, no ABI validation, no provenance. Every documented `doshvibe` TUI bug class lives
  here by construction.
- **Runtime surface in every binary.** `system`/`popen` (`runtime.c:7124`), sockets/TCP, file IO,
  a hand-rolled JSON parser, and crypto primitives are linked into every produced executable even
  when unused — attack surface and patch surface scale with `runtime.c`, not with the program.
- **Cache poisoning (local).** The fingerprint is FNV-1a-64 over content bytes
  (`cache.rs:15-16`: "Small and, unlike `DefaultHasher`, stable across processes"). 64-bit
  non-cryptographic hash ⇒ collision feasibility ~2³² attempts (birthday); a hit skips compile
  and link entirely and **silently serves whatever binary is cached under that key**. The
  historical stale-binary-after-shim-edit bug (`docs/VERIFIED_USAGE_NOTES.md` bug 5, fixed by
  hashing linked `.o` contents) was this class with the collision replaced by "input not hashed".
- **Compiler as parser of untrusted input.** Panics/bugs in the unverified Rust frontend while
  checking hostile `.sn` are a local DoS (the compiler process), not a memory-safety breach of
  the host, by virtue of Rust. Produced binaries have no such backstop.

## 6. Known soundness & correctness holes (documented in this repo)

| Hole | What it means | Where documented |
|---|---|---|
| Wave alias hole | wave mode analysis is name-based; `ptr p = s; lcell_value(p)` slips past the `read_S` refusal. Soundness preserved only in slice-1 (frozen snapshot); a discipline hole that becomes load-bearing under the parallel form | `SNLANG_SPEC.md:1350` |
| Contracts: sound, not complete | the DBM engine discharges what it can; everything else degrades to a fail-fast runtime assertion — "proved" only ever means "this atom discharged"; the solver is honest, users may not be | `SNLANG_SPEC.md:1424,1435,1438` |
| REFUTED atoms | when the engine proves the negation, the runtime assertion **will always fail** — compiles fine, dies at run | `SNLANG_SPEC.md:1435`; `examples/contract_degrade_fail.sn` |
| Plain `.` on an optional is unchecked | `Opt.field` compiles with **no null check** (typed as the inner field, lowered via the inner member: "no null check, no boxing"); `?.` is the safe form | commit `dc386bd`; `docs/LANGUAGE.md:19-44` |
| Degraded assertions kill the process | a violated `[E-0702]` calls `fprintf(stderr)` + `exit(1)` — an availability (not memory-safety) property by design | `runtime.c:5593-5598`; `SNLANG_SPEC.md:1435` |
| Freestanding is partial | `--freestanding` still links the system libc; list/map programs fail to compile; 268 of 332 runtime fns missing | `docs/C_DEPENDENCY.md:81-90` |
| FNV-1a-64 cache key | non-cryptographic fingerprint; collision = stale binary silently served | `cache.rs:9,15-16`; §5 above |
| Doc-only codes | `docs/MEMORY_SAFETY.md:588-594` lists codes (`E-CAPTURE-MUTATE`, `E-CHAN-MOVE-ALIAS`, ...) the compiler never emits — the checks exist, uncoded; do not treat doc tables as registry truth | `docs/MEMORY_SAFETY.md`; contracts inventory 2026-12-21 |

## 7. Findings and recommendations (ranked)

1. **LOW (verified 2026-12-21, corrected) — private key file in the repo working
   directory.** `snlang.pem` (mode `0400`) sits in the repo root. It is
   **untracked and listed in `.gitignore`** — never committed, absent from
   `origin/main` and all history (`git ls-files`, `git log --all -- snlang.pem`
   both empty), so no history scrub is needed. Residual risk: a real key living
   in a directory that gets zipped/shared as a whole, and a future `.gitignore`
   regression.
   *Action:* confirm what the key protects; if it is used for package signing,
   consider moving it out of the repo tree (e.g. `~/.config/snlang/`) and rotate
   it if the directory has ever been shared wholesale.
2. **HIGH (registry users) — unverified package fetch.** No checksum/signature over downloaded
   packages; `tar -xzf` on remote archives; `SN_HTTP_INSECURE` turns TLS off.
   *Fix (minimum):* publish a SHA-256 per artifact in `index.json`, verify after download, refuse
   `SN_HTTP_INSECURE` outside an explicit `--insecure` flag, and extract with tar's
   path-traversal protections. Until then: treat registry packages as untrusted native code.
3. **MEDIUM — toolchain substitution via PATH.** `clang`, `curl`, `tar`, `lldb`, `dsymutil` are
   resolved from `PATH` at run time; the docs already require clang ≥ 15 but nothing verifies it.
   *Fix:* document the trusted-PATH assumption in the build docs; consider recording the resolved
   absolute path (and clang version) into the cache fingerprint or a build manifest so builds are
   reproducible and auditable.
4. **MEDIUM — unpinned Rust toolchain.** No `rust-toolchain.toml`, no `rust-version`.
   *Fix:* pin the toolchain; the 2026-12-19 verification pass ("byte-identical results to the
   pre-fix compiler", `docs/VERIFIED_USAGE_NOTES.md`) is only reproducible with a pin.
5. **LOW (correctness) — FNV-1a-64 cache fingerprint.** Fine for speed; the honest fix for
   collision-serves-stale-binary is a content-addressed store (hash the *outputs*, serve by
   digest) — already the direction named in `approch/innovation_lab` (BEDROCK). Document the
   collision bound meanwhile.
6. **INFO — runtime surface in every binary.** `sn_os_system`, sockets, and file IO are linked
   into every program. Consider a documented "minimal runtime" link mode (like freestanding, but
   hosted) so shipped binaries carry the surface they use.

## 8. Assumptions and non-goals

- Assumes the developer's machine and `PATH` are not attacker-controlled (standard for local
  toolchains; §7.3 documents the consequence).
- Does not cover: the `project/` SNOS artifacts, `website_server`, the VSCode extension, or
  `approch/` theory docs (aspirational by their own labels).
- Memory-safety claims about lanes/regions/pools **inside** produced binaries are the language's
  pitch and are tested (`docs/MEMORY_SAFETY.md`), but the runtime implementing them is trusted C,
  not verified C — that is the central honest boundary of this whole model.
