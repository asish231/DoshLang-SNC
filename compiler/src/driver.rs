use crate::ast::Program;
use crate::cache;
use crate::diag::Diagnostics;
use crate::ir::lower;
use crate::llvm::emit_llvm;
use crate::parser::Parser;
use crate::span::SourceFile;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct CompileOptions {
    pub input: PathBuf,
    pub output: Option<PathBuf>,
    pub emit_llvm: bool,
    pub target: Option<String>,
    pub clang: String,
    pub opt: String,
    /// Compile-time T-FIBR poison emission (Wave 6, Impl-D): every lane
    /// allocation the compiler lowers fills 0xAA itself and every
    /// region-exit rewind re-poisons the freed range — the debug
    /// guarantee no longer depends on the codegen path or on the
    /// runtime's `SN_POISON` env flag (which stays for the runtime path).
    /// Implied by `-O0` and `snc debug` even when this is false.
    pub poison: bool,
    /// Extra link flags from `extern "lib"` blocks (`-l<name>`) plus any
    /// user-supplied libraries.
    pub libs: Vec<String>,
    /// Emit per-statement `sn_cov_hit` counters. The test runner collects the
    /// resulting `SN_COVERAGE_OUT` dump and maps slots back to source lines.
    pub coverage: bool,
    /// Compile in freestanding / bare-metal mode without GC or pthreads
    pub freestanding: bool,
    /// Omit C runtime linking (e.g. when pure-SN runtime is compiled in-source)
    pub no_runtime: bool,
    /// Optional initial linear memory size in bytes for WebAssembly targets
    pub wasm_initial_memory: Option<u64>,
    /// Emit DWARF `!dbg` metadata (S1b): on by default at `-O0` (which also
    /// links with `-g`); this flag forces it at any optimisation level.
    /// `snc debug` always enables it. Release `-O2` builds drop the whole
    /// DWARF section (~37% of `.ll` bytes on `project/os`).
    pub debug_info: bool,
    /// P2 (CERT-KERNEL, ARCH v3 ruling B7): run the closure-free proof
    /// kernel on every emitted certificate and REFUSE the build on any
    /// kernel event (E1206 through the `diag` error path → exit 1).
    /// Opt-in (default builds change nothing); forces `pre = None`
    /// (the `.deps` fast path is bypassed — the `--coverage` precedent:
    /// a warm build must never skip the check pass the kernel rides).
    /// The proof store always writes (default builds too — a rendered
    /// artifact, not a gate); `--certify` only controls refusal.
    pub certify: bool,
    /// P5: monotonic proof ratchet — fail with E0712 if any previously discharged obligation in sn.proof.toml regresses.
    pub ratchet: bool,
}

pub struct CompileResult {
    pub llvm_ir: String,
    pub binary: Option<PathBuf>,
    /// Coverage counter slots as `(file_id, line)`, when `coverage` was on.
    pub cov_slots: Vec<(u32, u32)>,
    /// `file_id -> source path`, so slot file ids can be resolved.
    pub cov_files: Vec<String>,
    /// True when the IR/binary came from the incremental build cache.
    pub cached: bool,
}

/// Resolve raw `(file, byte_offset)` slots into `(file, line)` pairs.
fn resolve_cov_slots(slots: &[(u32, u32)], files: &[SourceFile]) -> Vec<(u32, u32)> {
    slots
        .iter()
        .map(|(f, off)| {
            let line = files
                .get(*f as usize)
                .map(|sf| sf.loc(*off as usize).0)
                .unwrap_or(0);
            (*f, line)
        })
        .collect()
}

/// Expand a friendly target name into a full LLVM triple.
///
/// Accepts either a preset (`windows`, `linux`, `macos`, optionally with
/// `-arm64` / `-x64`) or a full triple such as
/// `aarch64-unknown-linux-gnu`.
pub fn resolve_target(spec: &str) -> Result<String, String> {
    let s = spec.trim().to_ascii_lowercase();
    // Split an optional arch suffix: `linux-arm64`, `windows-x64`, `macos`.
    let (base, suffix) = match s.rsplit_once('-') {
        Some((b, a)) if a == "arm64" || a == "aarch64" || a == "x64" || a == "x86" || a == "amd64" => {
            (b.to_string(), a)
        }
        _ => (s.clone(), ""),
    };
    let arm = suffix == "arm64" || suffix == "aarch64";
    let os = match base.as_str() {
        "windows" | "win" => "windows",
        "linux" => "linux",
        "macos" | "mac" | "darwin" => "macos",
        "wasm" | "wasm32" => return Ok("wasm32-unknown-unknown".into()),
        "wasm64" => return Ok("wasm64-unknown-unknown".into()),
        "wasi" => return Ok("wasm32-wasip1".into()),
        _ => {
            // Not a preset: accept a full LLVM triple verbatim.
            if spec.contains('-') && spec.matches('-').count() >= 2 {
                return Ok(spec.to_string());
            }
            return Err(format!(
                "unknown target '{spec}'; use a preset (windows, linux, macos, wasm, wasm32, wasm64, wasi) \
                 optionally suffixed with -arm64/-x64, or a full triple"
            ));
        }
    };
    let a = if arm { "aarch64" } else { "x86_64" };
    Ok(match os {
        "windows" => format!("{a}-pc-windows-msvc"),
        "linux" => format!("{a}-unknown-linux-gnu"),
        _ => format!("{a}-apple-macosx14.0.0"),
    })
}

/// Windows binaries get an `.exe` suffix unless the caller named the file.
pub fn output_path(output: &Option<std::path::PathBuf>, triple: &str) -> Option<std::path::PathBuf> {
    let out = output.as_ref()?;
    if !triple.contains("windows") {
        return Some(out.clone());
    }
    if out.extension().is_some() {
        return Some(out.clone());
    }
    let mut name = out.clone();
    name.set_extension("exe");
    Some(name)
}

/// Resolve the final binary path: an explicit `--output`, with `.exe` added
/// for Windows targets, else a stem-based name in the working directory.
fn output_binary(output: &Option<PathBuf>, triple: &str, input: &Path) -> PathBuf {
    if let Some(o) = output_path(output, triple) {
        return o;
    }
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("a");
    if triple.contains("windows") {
        PathBuf::from(format!("{stem}.exe"))
    } else if triple.starts_with("wasm") {
        PathBuf::from(format!("{stem}.wasm"))
    } else {
        PathBuf::from(stem)
    }
}

pub fn default_triple() -> String {
    if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "arm64-apple-macosx14.0.0".into()
        } else {
            "x86_64-apple-macosx14.0.0".into()
        }
    } else if cfg!(target_os = "windows") {
        if cfg!(target_arch = "aarch64") {
            "aarch64-pc-windows-msvc".into()
        } else {
            "x86_64-pc-windows-msvc".into()
        }
    } else if cfg!(target_arch = "aarch64") {
        "aarch64-unknown-linux-gnu".into()
    } else {
        "x86_64-unknown-linux-gnu".into()
    }
}

/// The front half of `compile` with no lowering or codegen: load, parse, and
/// check a file (contracts included), returning the diagnostics context
/// `snc llm-dump` renders. Parse/IO failures come back as `Err` exactly like
/// `compile`'s.
pub fn check_only(input: &Path, freestanding: bool) -> Result<crate::ecodes::CheckDump, String> {
    let mut files = Vec::new();
    let mut programs = Vec::new();
    let mut loaded = std::collections::HashSet::new();
    let mut ignored_stamps = Vec::new();
    if let Err(err) = load_recursive(
        input,
        &mut files,
        &mut programs,
        &mut loaded,
        input.parent().unwrap_or(Path::new(".")),
        Vec::new(),
        &mut ignored_stamps,
    ) {
        let mut diag = Diagnostics::default();
        if files.is_empty() {
            files.push(SourceFile::new(0, input.display().to_string(), String::new()));
        }
        diag.error(crate::span::Span::dummy(), err);
        return Ok(crate::ecodes::CheckDump {
            files,
            diag,
            goals: Vec::new(),
        });
    }
    let mut diag = Diagnostics::default();
    let db = crate::check::check_programs_opts(&programs, &mut diag, freestanding);
    // Z0.1/GOALBOARD: the goal board rides the check-only pass — every
    // contract atom's verdict, including the discharged ones.
    Ok(crate::ecodes::CheckDump {
        files,
        diag,
        goals: db.goal_report,
    })
}

/// P2 (CERT-KERNEL, ARCH v3 ruling B2): `snc verify <entry.sn>` — the
/// standalone re-check. Takes the ENTRY FILE (not the record): the CLI
/// re-parses the source (the import closure via `load_recursive` +
/// parse), runs the trusted front half (`check_programs_opts` into a
/// scratch `Diagnostics` — E0701 etc. discarded), then the kernel
/// re-derives every record's assumption set from the tree (a fresh
/// `SiteSolver` re-seeded per verdict site) and runs the closure-free
/// check steps over the store's records. Exits 0 when every
/// certificate re-checks; any kernel event is an E1206 line naming
/// the obligation, the edge, and the failing sum (exit 1). The store
/// is read from the entry file's directory (`sn.proof.toml`, ruling
/// S5's ONE store per build).
pub fn verify(input: &Path) -> Result<String, Vec<String>> {
    let mut files = Vec::new();
    let mut programs = Vec::new();
    let mut loaded = std::collections::HashSet::new();
    let mut ignored_stamps = Vec::new();
    load_recursive(
        input,
        &mut files,
        &mut programs,
        &mut loaded,
        input.parent().unwrap_or(Path::new(".")),
        Vec::new(),
        &mut ignored_stamps,
    )
    .map_err(|e| vec![e])?;
    // The trusted front half — SF-4: surface real check errors directly
    // instead of silently discarding them and producing a misleading
    // E1206 against partially-populated contract tables.
    let mut diag = Diagnostics::default();
    let db = crate::check::check_programs_opts(&programs, &mut diag, false);
    if !diag.is_empty() {
        return Err(vec![diag.render(&files)]);
    }
    let store = crate::proof_corpus::store_path(input);
    let text = fs::read_to_string(&store)
        .map_err(|e| vec![format!("cannot read {}: {e}", store.display())])?;
    let (_store_count, records) =
        crate::cert::parse_store(&text).map_err(|e| vec![e])?;
    // [critic BLK-2 fix] The count cross-check uses the FRESH re-run's
    // verdict_count (the re-derived check just computed it), NOT the
    // store's own header count — a tampered store that deletes a cert
    // and decrements its own count must NOT self-verify.
    match crate::cert::check_all(&programs, &db, &records, db.verdict_count) {
        Ok(()) => Ok(format!(
            "verified {} certificates (kernel: {} OK, 0 rejected) — {}",
            records.len(),
            records.len(),
            store.display()
        )),
        Err(events) => Err(events.into_iter().map(|e| e.message).collect()),
    }
}

/// A file's identity for the `.deps` pre-check: length plus exact mtime,
/// always stamped BEFORE the file's bytes are read (S3). A file edited
/// between its stamp and its read produces a recorded stat older than the
/// next build's — a guaranteed miss, which is always the safe direction.
#[derive(Clone)]
struct FileStamp {
    path: String,
    len: u64,
    mtime_s: u64,
    mtime_ns: u32,
}

fn stat_stamp(p: &Path) -> Option<FileStamp> {
    let m = fs::metadata(p).ok()?;
    let mt = m.modified().ok()?;
    let d = mt.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(FileStamp {
        path: p.display().to_string(),
        len: m.len(),
        mtime_s: d.as_secs(),
        mtime_ns: d.subsec_nanos(),
    })
}

/// The `.deps` manifest: everything a warm rebuild needs to skip the front
/// half entirely — the content fingerprint to serve from the build cache,
/// whether an executable may be linked, the rendered warnings to replay,
/// and the exact stats of every input file (S3).
struct DepsManifest {
    fp: String,
    can_link: bool,
    warn: String,
    files: Vec<FileStamp>,
}

fn deps_json(m: &DepsManifest) -> String {
    serde_json::json!({
        "v": 1,
        "fp": m.fp,
        "can_link": m.can_link,
        "warn": m.warn,
        "files": m.files.iter().map(|f| serde_json::json!({
            "p": f.path, "l": f.len, "s": f.mtime_s, "n": f.mtime_ns
        })).collect::<Vec<_>>()
    })
    .to_string()
}

fn deps_from_json(txt: &str) -> Option<DepsManifest> {
    let v: serde_json::Value = serde_json::from_str(txt).ok()?;
    if v.get("v")?.as_u64()? != 1 {
        return None;
    }
    let mut files = Vec::new();
    for f in v.get("files")?.as_array()? {
        files.push(FileStamp {
            path: f.get("p")?.as_str()?.to_string(),
            len: f.get("l")?.as_u64()?,
            mtime_s: f.get("s")?.as_u64()?,
            mtime_ns: f.get("n")?.as_u64()? as u32,
        });
    }
    Some(DepsManifest {
        fp: v.get("fp")?.as_str()?.to_string(),
        can_link: v.get("can_link")?.as_bool()?,
        warn: v
            .get("warn")
            .and_then(|w| w.as_str())
            .unwrap_or("")
            .to_string(),
        files,
    })
}

/// S3a: serve an unchanged rebuild without lexing, parsing, checking,
/// lowering or emitting a single byte. Every recorded input must stat
/// exactly as when the build ran and be strictly older than the manifest;
/// then the recorded warnings replay and the content-keyed artifact is
/// served from the build cache. Any doubt — missing manifest, vanished
/// file, one changed stat, a pruned artifact — falls through to the full
/// pipeline (`Ok(None)`), so the fast path can never serve a wrong build.
fn deps_fast_path(
    opts: &CompileOptions,
    pre: &str,
    triple: &str,
) -> Result<Option<CompileResult>, String> {
    let deps = cache::deps_path(pre);
    let Some(txt) = fs::read_to_string(&deps).ok() else {
        return Ok(None);
    };
    let Some(man) = deps_from_json(&txt) else {
        return Ok(None);
    };
    let Ok(meta) = fs::metadata(&deps) else {
        return Ok(None);
    };
    let Ok(deps_mtime) = meta.modified() else {
        return Ok(None);
    };
    for f in &man.files {
        let Ok(m) = fs::metadata(&f.path) else {
            return Ok(None);
        };
        if m.len() != f.len {
            return Ok(None);
        }
        let Ok(mt) = m.modified() else {
            return Ok(None);
        };
        let Ok(d) = mt.duration_since(std::time::UNIX_EPOCH) else {
            return Ok(None);
        };
        if d.as_secs() != f.mtime_s || d.subsec_nanos() != f.mtime_ns {
            return Ok(None);
        }
        // Coarse-timestamp guard: a recorded file newer than the manifest
        // was edited after the manifest was written — miss.
        if mt >= deps_mtime {
            return Ok(None);
        }
    }
    let Some(hit) = cache::get(&man.fp, !opts.emit_llvm) else {
        return Ok(None);
    };
    if !man.warn.is_empty() {
        eprint!("{}", man.warn);
    }
    if opts.emit_llvm {
        if let Some(out) = &opts.output {
            fs::write(out, &hit.llvm_ir).map_err(|e| e.to_string())?;
        }
        return Ok(Some(CompileResult {
            llvm_ir: hit.llvm_ir,
            binary: None,
            cov_slots: Vec::new(),
            cov_files: Vec::new(),
            cached: true,
        }));
    }
    if !man.can_link {
        return Err("no fn main() or @export found; use --emit-llvm to dump IR\n".into());
    }
    let out_bin = output_binary(&opts.output, triple, &opts.input);
    let bytes = hit
        .binary
        .ok_or_else(|| "build cache entry is missing its binary".to_string())?;
    fs::write(&out_bin, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&out_bin, fs::Permissions::from_mode(0o755));
    }
    Ok(Some(CompileResult {
        llvm_ir: hit.llvm_ir,
        binary: Some(out_bin),
        cov_slots: Vec::new(),
        cov_files: Vec::new(),
        cached: true,
    }))
}

pub fn compile(opts: &CompileOptions) -> Result<CompileResult, String> {
    // S3: resolve the request-level identity first — triple, runtime
    // bytes, option key and the `.deps` pre-check key — none of which
    // needs a single `.sn` byte. All of this was previously computed
    // after lex/parse/check/lower.
    let triple = match &opts.target {
        Some(t) => resolve_target(t)?,
        None => default_triple(),
    };
    let is_wasm = triple.starts_with("wasm");
    let runtime = if opts.no_runtime {
        None
    } else if opts.freestanding {
        Some(runtime_freestanding_c_path())
    } else {
        Some(runtime_c_path())
    };
    let runtime_bytes = runtime
        .as_ref()
        .and_then(|p| fs::read(p).ok())
        .unwrap_or_default();
    let mut opt_key = if opts.poison {
        format!("{}+poison", opts.opt)
    } else {
        opts.opt.clone()
    };
    if opts.no_runtime {
        opt_key.push_str("+nort");
    }
    if let Some(mem) = opts.wasm_initial_memory {
        opt_key.push_str(&format!("+mem{mem}"));
    }
    // Key completeness (the audit's false-hit class): --debug-info changes
    // the emitted IR and --freestanding changes the CHECK (even under
    // --no-runtime, where the runtime bytes are empty for both variants,
    // the checker's freestanding mode accepts/rejects different programs).
    // Both must ride the option key or toggling the flag serves the other
    // variant from the content cache / .deps pre-check.
    if opts.freestanding {
        opt_key.push_str("+fs");
    }
    if opts.debug_info {
        opt_key.push_str("+dbg");
    }
    // S3a: the two-tier pre-check — an unchanged rebuild must not pay the
    // front half at all. Coverage builds skip it (their cov_slots come
    // from a real lower). P2 (CERT-KERNEL, ruling B7): --certify skips it
    // too — the kernel rides the check pass, so a warm build must never
    // serve the .deps fast path around it (the --coverage precedent).
    let ffi_belt_manifest_active = std::env::var_os("SN_FFI_BELT_MANIFEST")
        .is_some_and(|v| !v.is_empty());
    let proof_ledger_baseline_active = std::env::var_os("SN_PROOF_LEDGER_BASELINE")
        .is_some_and(|v| !v.is_empty());
    let data_ledger_baseline_active = std::env::var_os("SN_DATA_LEDGER_BASELINE")
        .is_some_and(|v| !v.is_empty());
    let sealed_build_active = std::env::var_os("SN_SEALED_BUILD")
        .is_some_and(|v| !v.is_empty());
    let wells_lock_active = std::env::var_os("SN_WELLS_LOCK")
        .is_some_and(|v| !v.is_empty());
    let test_receipt_active = std::env::var_os("SN_TEST_RECEIPT")
        .is_some_and(|v| !v.is_empty());
    let intake_strict_active = std::env::var_os("SN_INTAKE_STRICT")
        .is_some_and(|v| !v.is_empty());
    let pre = if opts.coverage
        || opts.certify
        || opts.ratchet
        || ffi_belt_manifest_active
        || proof_ledger_baseline_active
        || data_ledger_baseline_active
        || sealed_build_active
        || wells_lock_active
        || test_receipt_active
        || intake_strict_active
    {
        None
    } else {
        Some(cache::pre_fingerprint(
            &opts
                .input
                .canonicalize()
                .unwrap_or_else(|_| opts.input.clone())
                .display()
                .to_string(),
            &triple,
            &opt_key,
            &opts.libs,
            opts.coverage,
            &opts.clang,
            &runtime_bytes,
        ))
    };
    if let Some(pre) = &pre {
        if cache::cache_enabled() {
            if let Some(res) = deps_fast_path(opts, pre, &triple)? {
                return Ok(res);
            }
        }
    }
    let mut stamps: Vec<FileStamp> = Vec::new();
    let mut files = Vec::new();
    let mut programs = Vec::new();
    let mut loaded = std::collections::HashSet::new();
    load_recursive(
        &opts.input,
        &mut files,
        &mut programs,
        &mut loaded,
        opts.input.parent().unwrap_or(Path::new(".")),
        Vec::new(),
        &mut stamps,
    )?;
    // Key completeness (audit #3, the .deps side): the package manifest
    // and lockfile decide which modules `resolve_use_path` loads — stamp
    // every sn.toml / sn.lock.toml on the walk up from the entry (the same
    // bound find_manifest uses) so editing them misses the pre-check
    // instead of serving a stale dependency set.
    {
        let mut dir = opts
            .input
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        loop {
            for name in ["sn.toml", "sn.lock.toml"] {
                let p = dir.join(name);
                if p.is_file() {
                    if let Some(s) = stat_stamp(&p) {
                        stamps.push(s);
                    }
                }
            }
            if !dir.pop() {
                break;
            }
        }
    }
    let mut diag = Diagnostics::default();
    let db = crate::check::check_programs_opts(&programs, &mut diag, opts.freestanding);
    if !diag.is_empty() {
        return Err(diag.render(&files));
    }
    // P2 (CERT-KERNEL, ARCH v3 ruling B7): the kernel invocation + the
    // store write — AFTER check_programs_opts and BEFORE the
    // content-cache GET / compile_mo (the check pass ran once for the
    // whole program; the .mo path is safe because this sits between
    // check and lowering). (d) The proof store ALWAYS writes — default
    // builds included (a rendered artifact, not a gate; SNC_CACHE=0
    // disables writes); (c) --certify runs the kernel on every
    // emitted certificate and renders any event as E1206 through the
    // diag error path → the build exits FAILURE(1). Warm .deps builds
    // skip check → the store is not regenerated (stale-by-design,
    // same-source-identical); --certify never takes that path.
    // P5 (--ratchet): snapshot any existing baseline proof store BEFORE overwriting it.
    let ratchet_baseline = if opts.ratchet {
        let sp = crate::proof_corpus::store_path(&opts.input);
        if sp.is_file() {
            match std::fs::read_to_string(&sp).and_then(|txt| {
                crate::cert::parse_store(&txt)
                    .map(|(_, recs)| recs)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            }) {
                Ok(recs) => Some(recs),
                Err(e) => {
                    diag.error(
                        crate::span::Span::dummy(),
                        format!("E0712: could not read baseline proof store {}: {e} [E0712]", sp.display()),
                    );
                    return Err(diag.render(&files));
                }
            }
        } else {
            None
        }
    } else {
        None
    };
    if let Err(e) = crate::proof_corpus::write_store(
        &opts.input,
        &db.certificates,
        db.verdict_count,
    ) {
        eprintln!(
            "warning: could not write the proof store {}: {e}",
            crate::proof_corpus::store_path(&opts.input).display()
        );
    }
    if opts.certify {
        if let Err(events) =
            crate::cert::check_all_cached(&programs, &db, &db.certificates, db.verdict_count)
        {
            for ev in &events {
                diag.error(crate::span::Span::dummy(), ev.message.clone());
            }
            return Err(diag.render(&files));
        }
    }
    if let Some(baseline) = ratchet_baseline {
        if let Err(events) = crate::cert::check_ratchet(&baseline, &db.certificates) {
            for ev in &events {
                diag.error(crate::span::Span::dummy(), ev.message.clone());
            }
            return Err(diag.render(&files));
        }
    }
    // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the W-*
    // warnings (the T5b lexicographic-over-SFC detector) render to
    // stderr on a SUCCESSFUL build — an advisory about a legal
    // program wasting the layout, never a gate. Printed before the
    // cache path: the warning is a property of the SOURCE, not the
    // build. S3a: the rendered text is also what a warm `.deps` rebuild
    // replays, so an unchanged rebuild shows identical warnings
    // without paying the front half.
    let warn_text = if !diag.warnings.is_empty() {
        let t = diag.render_warnings(&files);
        eprint!("{t}");
        t
    } else {
        String::new()
    };
    let cov_files: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    let _ = crate::ir::cov_collect(opts.coverage);
    // SWARM RABBIT HOLE — D0 gap #2 (Impl-B): -O1+ lowers the inline lane
    // bump/reset fast path; debug builds (-O0) keep the checked, poisoning
    // runtime calls on every lane operation.
    crate::ir::lane_inline(opts.opt != "0");
    // Wave 6 (Impl-D, bench/RESULTS.md §5): poison emission is a
    // compiler-level guarantee in debug builds — every lane allocation
    // fills 0xAA inline, so the T-FIBR guarantee no longer depends on
    // which codegen path ran (SN_POISON=1 was a silent no-op on the
    // inline fast path). Release builds without --poison stay O(1).
    crate::ir::lane_poison(opts.poison || opts.opt == "0");
    // S1b: DWARF emission only where it is consumed — -O0 (which links
    // with -g), an explicit --debug-info, or `snc debug` (compile_debug).
    crate::ir::emit_debug_info_enabled(opts.opt == "0" || opts.debug_info);
    // S4.2 (ARCH v4 §12): link_libraries + fingerprint + the content-cache
    // GET move ABOVE lower — they need only files+db+opt_key, all of which
    // exist post-check. can_link comes from the PROGRAM shape (root
    // non-generic main; the wasm export surface), not from lowered IR.
    let link_libs = if is_wasm {
        opts.libs.clone()
    } else {
        link_libraries(&db, &opts.libs)
    };
    // S3a: stamp linked objects before their bytes are read by the
    // fingerprint — stat-before-read keeps any concurrent edit a miss.
    for lib in &link_libs {
        if std::fs::metadata(lib).map(|m| m.is_file()).unwrap_or(false) {
            if let Some(s) = stat_stamp(Path::new(lib)) {
                stamps.push(s);
            }
        }
    }
    let fp = cache::fingerprint(
        &files,
        &triple,
        &opt_key,
        &link_libs,
        opts.coverage,
        &opts.clang,
        &runtime_bytes,
    );
    // Pre-lower can_link: byte-equivalent to
    // `ir.has_main || (is_wasm && !ir.wasm_exports.is_empty())` — lower()
    // sets has_main for exactly the root file's non-generic main and
    // records an export for every non-generic fn carrying @export.
    let can_link = {
        let mut has_main = false;
        let mut has_export = false;
        for p in &programs {
            for item in &p.items {
                if let crate::ast::Item::Fn(f) = item {
                    if !f.type_params.is_empty() {
                        continue;
                    }
                    if p.file == 0 && f.name == "main" {
                        has_main = true;
                    }
                    if f.export_name.is_some() {
                        has_export = true;
                    }
                }
            }
        }
        has_main || (is_wasm && has_export)
    };
    // S4.2/F30: the reordered content-HIT path returns EMPTY cov_slots
    // (non-coverage cov is empty anyway); coverage builds keep their
    // post-lower GET in the whole-program branch below, where `ir.cov`
    // exists (AC8: coverage never takes the .mo pipeline).
    if !opts.coverage && cache::cache_enabled() {
        if let Some(hit) = cache::get(&fp, !opts.emit_llvm) {
            return serve_content_hit(
                opts,
                &pre,
                &fp,
                can_link,
                &warn_text,
                &stamps,
                Vec::new(),
                &cov_files,
                &triple,
                hit,
            );
        }
    }
    // S4.2 (F13/E5): the per-module `.mo` pipeline — the native,
    // non-coverage, non-wasm, non---emit-llvm path (freestanding and
    // --no-runtime included, E5/F19). The whole-program paths
    // (--emit-llvm, coverage, wasm, `snc debug`) keep lower() UNCHANGED.
    if !opts.emit_llvm && !is_wasm && !opts.coverage {
        return compile_mo(
            opts,
            &programs,
            &db,
            &files,
            &stamps,
            &warn_text,
            &cov_files,
            &triple,
            &opt_key,
            &link_libs,
            &fp,
            &pre,
            can_link,
            runtime.as_deref(),
            &runtime_bytes,
        );
    }
    let ir = lower(&programs, &db, &files);
    let llvm_ir = {
        let raw = emit_llvm(&ir, &triple);
        if opts.freestanding {
            crate::llvm::strip_unused_gc_decls(raw)
        } else {
            raw
        }
    };
    // Coverage builds only: their cov_slots need the full lower, so their
    // content GET stays post-lower (the non-coverage GET ran above).
    if opts.coverage && cache::cache_enabled() {
        if let Some(hit) = cache::get(&fp, !opts.emit_llvm) {
            return serve_content_hit(
                opts,
                &pre,
                &fp,
                can_link,
                &warn_text,
                &stamps,
                resolve_cov_slots(&ir.cov, &files),
                &cov_files,
                &triple,
                hit,
            );
        }
    }
    if opts.emit_llvm {
        if let Some(out) = &opts.output {
            fs::write(out, &llvm_ir).map_err(|e| e.to_string())?;
        }
        if cache::cache_enabled() {
            cache::put(&fp, &llvm_ir, None);
            // S3a: record the manifest only after the artifact it names is
            // in the store, so a `.deps` hit can never point at a missing
            // `.ll`.
            if let Some(pre) = &pre {
                cache::put_deps(
                    pre,
                    deps_json(&DepsManifest {
                        fp: fp.clone(),
                        can_link,
                        warn: warn_text.clone(),
                        files: stamps.clone(),
                    })
                    .as_bytes(),
                );
            }
        }
        return Ok(CompileResult {
            llvm_ir,
            binary: None,
            cov_slots: resolve_cov_slots(&ir.cov, &files),
            cov_files: cov_files.clone(),
            cached: false,
        });
    }
    if !can_link {
        return Err("no fn main() or @export found; use --emit-llvm to dump IR\n".into());
    }
    let out_bin = output_binary(&opts.output, &triple, &opts.input);
    let tmp = tempfile_ll(&opts.input);
    fs::write(&tmp, &llvm_ir).map_err(|e| e.to_string())?;
    if is_wasm {
        compile_wasm(
            &opts,
            &tmp,
            &out_bin,
            &triple,
            &ir,
            &link_libs,
            runtime.as_deref(),
            &runtime_bytes,
        )?;
        let _ = fs::remove_file(&tmp);
    } else {
        // S2 / RTO: stop recompiling the unchanged runtime.c on every edit
        // — fetch (or compile once and cache) its object, keyed by the
        // inputs that determine it. Flags replicate exactly what the old
        // single invocation passed to the C compile: -O{opt}, -g at -O0,
        // --target when explicit, -pthread when the link adds it.
        let want_pthread = !opts.freestanding && !opts.no_runtime && !triple.contains("windows");
        let rt_o: Option<PathBuf> = match runtime.as_ref() {
            Some(rt) => {
                let explicit_target = opts.target.is_some();
                let triple_key = if explicit_target {
                    triple.clone()
                } else {
                    format!("host:{triple}")
                };
                let fp = cache::runtime_fingerprint(
                    &runtime_bytes,
                    &opts.clang,
                    &triple_key,
                    &opts.opt,
                    opts.coverage,
                    opts.opt == "0",
                    false,
                    want_pthread,
                );
                Some(runtime_object(
                    &opts.clang,
                    rt,
                    &fp,
                    explicit_target.then_some(triple.as_str()),
                    &opts.opt,
                    opts.opt == "0",
                    false,
                    want_pthread,
                )?)
            }
            None => None,
        };
        let mut cmd = Command::new(&opts.clang);
        cmd.arg(&tmp);
        if let Some(ro) = &rt_o {
            cmd.arg(ro);
        }
        cmd.arg(format!("-O{}", opts.opt))
            .arg("-o")
            .arg(&out_bin)
            .arg("-Wno-override-module");
        push_opaque_pointer_flag(&mut cmd, &opts.clang);
        if !opts.freestanding && !opts.no_runtime {
            if !triple.contains("windows") {
                cmd.arg("-pthread");
            } else {
                cmd.arg("-lws2_32");
            }
        }
        push_link_args(&mut cmd, &link_libs);
        if opts.opt == "0" {
            cmd.arg("-g");
        }
        if opts.target.is_some() {
            cmd.arg(format!("--target={triple}"));
        }
        let status = cmd.output().map_err(|e| format!("failed to run clang: {e}"))?;
        let _ = fs::remove_file(&tmp);
        if !status.status.success() {
            let stderr = String::from_utf8_lossy(&status.stderr);
            let mut msg = format!(
                "clang failed:\n{}\n{}",
                String::from_utf8_lossy(&status.stdout),
                stderr
            );
            if stderr.contains("opaque-pointers") {
                msg.push_str(
                    "\nsnc emits opaque-pointer LLVM IR, which needs clang 15 or newer \
                     (Ubuntu 22.04: `apt install clang-15`; macOS: Xcode tools; Windows: LLVM).",
                );
            }
            return Err(msg);
        }
    }
    if cache::cache_enabled() {
        if let Ok(bytes) = fs::read(&out_bin) {
            cache::put(&fp, &llvm_ir, Some(&bytes));
            // S3a: same ordering rule as the IR store — the manifest is
            // written only once the binary it names is cached.
            if let Some(pre) = &pre {
                cache::put_deps(
                    pre,
                    deps_json(&DepsManifest {
                        fp: fp.clone(),
                        can_link,
                        warn: warn_text.clone(),
                        files: stamps.clone(),
                    })
                    .as_bytes(),
                );
            }
        }
    }
    Ok(CompileResult {
        llvm_ir,
        binary: Some(out_bin),
        cov_slots: resolve_cov_slots(&ir.cov, &files),
        cov_files: cov_files.clone(),
        cached: false,
    })
}

/// S3a/S4.2: serve a content-cache hit — refresh the `.deps` manifest with
/// the CURRENT stats (a same-content touch re-arms the fast path), then
/// serve the IR (`--emit-llvm`) or the cached binary. `cov_slots` is EMPTY
/// on the reordered non-coverage path (F30) and the real slot table when a
/// coverage build hits after its full lower.
fn serve_content_hit(
    opts: &CompileOptions,
    pre: &Option<String>,
    fp: &str,
    can_link: bool,
    warn_text: &str,
    stamps: &[FileStamp],
    cov_slots: Vec<(u32, u32)>,
    cov_files: &[String],
    triple: &str,
    hit: cache::Cached,
) -> Result<CompileResult, String> {
    if let Some(pre) = pre {
        cache::put_deps(
            pre,
            deps_json(&DepsManifest {
                fp: fp.to_string(),
                can_link,
                warn: warn_text.to_string(),
                files: stamps.to_vec(),
            })
            .as_bytes(),
        );
    }
    if opts.emit_llvm {
        if let Some(out) = &opts.output {
            fs::write(out, &hit.llvm_ir).map_err(|e| e.to_string())?;
        }
        return Ok(CompileResult {
            llvm_ir: hit.llvm_ir,
            binary: None,
            cov_slots,
            cov_files: cov_files.to_vec(),
            cached: true,
        });
    }
    if !can_link {
        return Err("no fn main() or @export found; use --emit-llvm to dump IR\n".into());
    }
    let out_bin = output_binary(&opts.output, triple, &opts.input);
    let bytes = hit
        .binary
        .ok_or_else(|| "build cache entry is missing its binary".to_string())?;
    fs::write(&out_bin, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&out_bin, fs::Permissions::from_mode(0o755));
    }
    Ok(CompileResult {
        llvm_ir: hit.llvm_ir,
        binary: Some(out_bin),
        cov_slots,
        cov_files: cov_files.to_vec(),
        cached: true,
    })
}

/// One compiled `.mo` unit: the object the LINK uses (the cache's
/// `{hash}.mo`, or the temp object when the cache is off) plus the unit's
/// `.ll` text (the merge input).
struct MoOut {
    obj: PathBuf,
    ll: String,
}

/// Write a unit's `.ll` to a temp file and `clang -c` it; returns the temp
/// object path (the caller installs it into the `.mo` store).
fn clang_compile_unit(
    opts: &CompileOptions,
    triple: &str,
    want_pthread: bool,
    ll: &str,
    label: &str,
) -> Result<PathBuf, String> {
    let tmp_ll = tempfile_ll(&opts.input);
    fs::write(&tmp_ll, ll).map_err(|e| e.to_string())?;
    let tmp_o = tempfile_o(&opts.input);
    let mut cc = Command::new(&opts.clang);
    if opts.target.is_some() {
        cc.arg(format!("--target={triple}"));
    }
    cc.arg(format!("-O{}", opts.opt));
    if opts.opt == "0" {
        cc.arg("-g");
    }
    if want_pthread {
        cc.arg("-pthread");
    }
    // F28: per-function/data sections make `--gc-sections` effective on
    // ELF (harmless on macOS) — the link dead-strips unreferenced module
    // code while vtab entries (live references) keep their methods.
    cc.arg("-ffunction-sections").arg("-fdata-sections");
    cc.arg("-c")
        .arg(&tmp_ll)
        .arg("-o")
        .arg(&tmp_o)
        .arg("-Wno-override-module");
    push_opaque_pointer_flag(&mut cc, &opts.clang);
    let st = cc.output().map_err(|e| format!("failed to run clang: {e}"))?;
    let _ = fs::remove_file(&tmp_ll);
    if !st.status.success() {
        let _ = fs::remove_file(&tmp_o);
        let stderr = String::from_utf8_lossy(&st.stderr);
        let mut msg = format!(
            "clang (module {label}) failed:\n{}\n{}",
            String::from_utf8_lossy(&st.stdout),
            stderr
        );
        if stderr.contains("opaque-pointers") {
            msg.push_str(
                "\nsnc emits opaque-pointer LLVM IR, which needs clang 15 or newer \
                 (Ubuntu 22.04: `apt install clang-15`; macOS: Xcode tools; Windows: LLVM).",
            );
        }
        return Err(msg);
    }
    Ok(tmp_o)
}

/// Install a compiled unit into the `.mo` store (+ its `.moll` text
/// sidecar). The temp object STAYS: the link always consumes per-build
/// temp objects (fresh, or materialized from a cache hit), so a sibling
/// process's prune can never break this build's link.
fn finish_mo(tmp_o: PathBuf, ll: &str, hash: &str) -> MoOut {
    if cache::cache_enabled() {
        let bytes = fs::read(&tmp_o).unwrap_or_default();
        cache::mo_put(hash, &bytes, ll);
    }
    MoOut {
        obj: tmp_o,
        ll: ll.to_string(),
    }
}

/// Materialize a cache HIT into this build's link: the object bytes go to
/// a per-build temp object; the `.ll` text is already in hand.
fn materialize_mo(hit: cache::MoHit, input: &Path) -> Result<MoOut, String> {
    let tmp = tempfile_o(input);
    fs::write(&tmp, &hit.bytes).map_err(|e| e.to_string())?;
    Ok(MoOut {
        obj: tmp,
        ll: hit.ll,
    })
}

/// S4.2 (ARCH v4 §12): the per-module `.mo` pipeline — the native,
/// non-coverage, non-wasm, non---emit-llvm path (freestanding and
/// `--no-runtime` included, E5/F19). On a content-cache miss:
///
/// 1. per-program {abi, body} hashes (dep_abis via the use graph) + the
///    glue hash;
/// 2. dirty = `.mo` miss (glue included by its own hash);
/// 3. pre-warm the shared `.rto` ONCE, before the parallel section (S3b);
/// 4. parallel `thread::scope` over the dirty modules — each spawned
///    thread FIRST applies the LowerGates snapshot (F4), then
///    lower_module → emit_module_llvm → `clang -c` → mo_put(+.moll);
/// 5. LINK glue.mo + every module .mo (cached + fresh) + (.rto unless
///    --no-runtime) + libs, with dead_strip/gc-sections (F28);
/// 6. merged whole-program `.ll` = parse(glue) ⊕ parse(modules) →
///    IrModule::merge → emit_llvm, for `cache::put` + `put_deps` exactly
///    as the whole-program path does (F30: shares the content fp; NOT
///    byte-equal to lower()'s text — valid and equivalent).
#[allow(clippy::too_many_arguments)]
fn compile_mo(
    opts: &CompileOptions,
    programs: &[Program],
    db: &crate::check::CheckDb,
    files: &[SourceFile],
    stamps: &[FileStamp],
    warn_text: &str,
    cov_files: &[String],
    triple: &str,
    opt_key: &str,
    link_libs: &[String],
    fp: &str,
    pre: &Option<String>,
    can_link: bool,
    runtime: Option<&Path>,
    runtime_bytes: &[u8],
) -> Result<CompileResult, String> {
    if !can_link {
        return Err("no fn main() or @export found; use --emit-llvm to dump IR\n".into());
    }
    // Root main's ret shape (the glue parse's wrapper fields).
    let mut main_ret_void = true;
    for p in programs {
        if p.file != 0 {
            continue;
        }
        for item in &p.items {
            if let crate::ast::Item::Fn(f) = item {
                if f.type_params.is_empty() && f.name == "main" {
                    main_ret_void = f.ret.is_none();
                }
            }
        }
    }
    // (1) per-module {abi, body} hashes + the glue hash.
    let abis = crate::check::module_abis(programs, db);
    let monos: Vec<crate::ir::MonoSet> = programs
        .iter()
        .map(|p| crate::check::mono_set_for(p, db))
        .collect();
    let bodies: Vec<String> = (0..programs.len())
        .map(|i| {
            crate::check::mod_body_hash(
                &programs[i],
                db,
                &abis[i],
                &monos[i],
                opt_key,
                triple,
                &opts.clang,
            )
        })
        .collect();
    let glue_h = crate::check::glue_hash(programs, db, &abis, opt_key, triple, &opts.clang);
    // (3) pre-warm the .rto ONCE — before the dirty scan AND the parallel
    // section, so N module compiles never race the runtime compile (S3b's
    // pattern). It must also precede the `.mo` GETs: the rto store's put
    // prunes, and a prune between a `.mo` hit and the link could evict a
    // just-hit module object past the KEEP_MO budget.
    let want_pthread = !opts.freestanding && !opts.no_runtime && !triple.contains("windows");
    let rt_o: Option<PathBuf> = match runtime {
        Some(rt) => {
            let explicit_target = opts.target.is_some();
            let triple_key = if explicit_target {
                triple.to_string()
            } else {
                format!("host:{triple}")
            };
            let rfp = cache::runtime_fingerprint(
                runtime_bytes,
                &opts.clang,
                &triple_key,
                &opts.opt,
                opts.coverage,
                opts.opt == "0",
                false,
                want_pthread,
            );
            Some(runtime_object(
                &opts.clang,
                rt,
                &rfp,
                explicit_target.then_some(triple),
                &opts.opt,
                opts.opt == "0",
                false,
                want_pthread,
            )?)
        }
        None => None,
    };
    // (2) dirty = .mo miss; every HIT is materialized NOW (object bytes +
    // `.ll` text read at hit time, the content-cache `get` pattern) and the
    // link consumes per-build temp objects — a sibling `snc` process's
    // prune (`snc test -j`, parallel builds sharing the cache dir) can
    // never yank a file this build already depends on.
    let mut glue_hit: Option<cache::MoHit> = cache::mo_get(&glue_h);
    let mut hits: Vec<Option<cache::MoHit>> = (0..programs.len())
        .map(|i| cache::mo_get(&bodies[i]))
        .collect();
    let dirty: Vec<usize> = (0..programs.len())
        .filter(|&i| hits[i].is_none())
        .collect();
    // (4) F4: the lowering-gate snapshot, captured on the main thread;
    // every spawned worker applies it BEFORE its first lower call.
    let gates = crate::ir::LowerGates {
        cov: opts.coverage,
        lane_inline: opts.opt != "0",
        lane_poison: opts.poison || opts.opt == "0",
        dbg: opts.opt == "0" || opts.debug_info,
        alg: crate::ir::algebraic_enum_set(db),
    };
    // Glue first (one unit — the main thread; it is tiny): cached
    // (materialized) or fresh.
    gates.apply();
    let glue_unit: MoOut = match glue_hit.take() {
        Some(hit) => materialize_mo(hit, &opts.input)?,
        None => {
            let ir = crate::ir::lower_glue(programs, db, files);
            let ll = crate::llvm::emit_module_llvm(&ir, triple, db);
            let obj = clang_compile_unit(opts, triple, want_pthread, &ll, "glue")?;
            finish_mo(obj, &ll, &glue_h)
        }
    };
    // Cached modules: materialize their hits into per-build objects.
    let mut fresh: Vec<Option<MoOut>> = (0..programs.len()).map(|_| None).collect();
    for i in 0..programs.len() {
        if let Some(hit) = hits[i].take() {
            fresh[i] = Some(materialize_mo(hit, &opts.input)?);
        }
    }
    let mut first_err: Option<String> = None;
    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for &i in &dirty {
            let gates = &gates;
            let program = &programs[i];
            let mono = &monos[i];
            let body_h = &bodies[i];
            handles.push(s.spawn(move || -> Result<(usize, MoOut), String> {
                // F4: the spawned thread FIRST sets the four gates +
                // ALGEBRAIC_ENUMS from the snapshot.
                gates.apply();
                let ir = crate::ir::lower_module(program, db, files, mono, gates);
                let ll = crate::llvm::emit_module_llvm(&ir, triple, db);
                let obj =
                    clang_compile_unit(opts, triple, want_pthread, &ll, &crate::ir::modpath_of(program))?;
                Ok((i, finish_mo(obj, &ll, body_h)))
            }));
        }
        for h in handles {
            match h.join() {
                Ok(Ok((i, out))) => fresh[i] = Some(out),
                Ok(Err(e)) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
                Err(_) => {
                    if first_err.is_none() {
                        first_err = Some("a module compile worker panicked".into());
                    }
                }
            }
        }
    });
    if let Some(e) = first_err {
        return Err(e);
    }
    // (5) LINK: glue + every module object (cached + fresh) + the runtime
    // object (unless --no-runtime) + libs.
    let out_bin = output_binary(&opts.output, triple, &opts.input);
    let mut cmd = Command::new(&opts.clang);
    cmd.arg(&glue_unit.obj);
    for i in 0..programs.len() {
        cmd.arg(&fresh[i]
            .as_ref()
            .expect("every module unit is fresh or materialized")
            .obj);
    }
    if let Some(ro) = &rt_o {
        cmd.arg(ro);
    }
    cmd.arg(format!("-O{}", opts.opt))
        .arg("-o")
        .arg(&out_bin)
        .arg("-Wno-override-module");
    push_opaque_pointer_flag(&mut cmd, &opts.clang);
    if !opts.freestanding && !opts.no_runtime {
        if !triple.contains("windows") {
            cmd.arg("-pthread");
        } else {
            cmd.arg("-lws2_32");
        }
    }
    push_link_args(&mut cmd, link_libs);
    if opts.opt == "0" {
        cmd.arg("-g");
    }
    if opts.target.is_some() {
        cmd.arg(format!("--target={triple}"));
    }
    // F28: dead-strip the link — macOS `-dead_strip` / Linux `--gc-sections`
    // (vtab entries are live references, so vtab-referenced methods stay).
    if triple.contains("apple") || triple.contains("macos") {
        cmd.arg("-Wl,-dead_strip");
    } else if triple.contains("linux") {
        cmd.arg("-Wl,--gc-sections");
    }
    let status = cmd.output().map_err(|e| format!("failed to run clang: {e}"))?;
    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        let mut msg = format!(
            "clang failed:\n{}\n{}",
            String::from_utf8_lossy(&status.stdout),
            stderr
        );
        if stderr.contains("opaque-pointers") {
            msg.push_str(
                "\nsnc emits opaque-pointer LLVM IR, which needs clang 15 or newer \
                 (Ubuntu 22.04: `apt install clang-15`; macOS: Xcode tools; Windows: LLVM).",
            );
        }
        return Err(msg);
    }
    // (6) The merged whole-program `.ll` — parsed UNIFORMLY from every
    // part's text (fresh in memory, cached from the .moll sidecar) so the
    // merged output is a pure function of the parts' content, never of
    // which parts happened to be fresh.
    let glue_text = glue_unit.ll;
    let mut parts = vec![crate::ir::parse_module_ll(&glue_text, true, main_ret_void)];
    for i in 0..programs.len() {
        let text = std::mem::take(
            &mut fresh[i]
                .as_mut()
                .expect("every module unit is fresh or materialized")
                .ll,
        );
        parts.push(crate::ir::parse_module_ll(&text, false, true));
    }
    let merged = crate::ir::IrModule::merge(parts);
    let llvm_ir = {
        let raw = emit_llvm(&merged, triple);
        if opts.freestanding {
            crate::llvm::strip_unused_gc_decls(raw)
        } else {
            raw
        }
    };
    if cache::cache_enabled() {
        if let Ok(bytes) = fs::read(&out_bin) {
            cache::put(fp, &llvm_ir, Some(&bytes));
            // S3a: same ordering rule as the IR store — the manifest is
            // written only once the binary it names is cached.
            if let Some(pre) = pre {
                cache::put_deps(
                    pre,
                    deps_json(&DepsManifest {
                        fp: fp.to_string(),
                        can_link,
                        warn: warn_text.to_string(),
                        files: stamps.to_vec(),
                    })
                    .as_bytes(),
                );
            }
        }
    }
    // S4 (§11): the once-per-pipeline prune (mo_put never prunes).
    cache::prune_now();
    Ok(CompileResult {
        llvm_ir,
        binary: Some(out_bin),
        cov_slots: Vec::new(),
        cov_files: cov_files.to_vec(),
        cached: false,
    })
}

fn next_tmp_seq() -> u64 {
    static NEXT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn tempfile_ll(input: &Path) -> PathBuf {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("snc");
    std::env::temp_dir().join(format!("{stem}-{}-{}.ll", std::process::id(), next_tmp_seq()))
}

/// S4.2: a module unit's temp object path (pid + the process-global
/// sequence counter — thread-safe for the parallel `.mo` workers).
fn tempfile_o(input: &Path) -> PathBuf {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("snc");
    std::env::temp_dir().join(format!("{stem}-{}-{}.o", std::process::id(), next_tmp_seq()))
}

fn find_wasm_linker() -> Result<(PathBuf, bool), String> {
    for cand in [
        "wasm-ld",
        "/opt/homebrew/opt/llvm/bin/wasm-ld",
        "/usr/local/opt/llvm/bin/wasm-ld",
    ] {
        if Command::new(cand).arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            return Ok((PathBuf::from(cand), false));
        }
    }
    if Command::new("rust-lld").arg("--version").output().is_ok() {
        return Ok((PathBuf::from("rust-lld"), true));
    }
    if let Ok(out) = Command::new("rustc").args(["--print", "sysroot"]).output() {
        if out.status.success() {
            let sysroot = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let rustlib = PathBuf::from(&sysroot).join("lib").join("rustlib");
            if let Ok(entries) = fs::read_dir(&rustlib) {
                for ent in entries.flatten() {
                    let cand = ent.path().join("bin").join("rust-lld");
                    if cand.exists() {
                        return Ok((cand, true));
                    }
                }
            }
        }
    }
    Err("no WebAssembly linker found (install `lld` / `wasm-ld`, or ensure rustup's `rust-lld` is available)".into())
}

/// S2 / RTO (v2_06_rto_cache.md): fetch the cached runtime object for
/// `fp`, or compile the runtime once and cache it. The object depends only
/// on the fingerprint's inputs — runtime bytes, clang identity, triple,
/// opt and the `-g` / `-ffreestanding -fno-builtin` / `-pthread` flags —
/// never on snc's own identity or the user program, so one object serves
/// every later edit-build until the toolchain or runtime changes. This
/// removes the single largest backend tax on the edit loop: recompiling
/// the unchanged 10.7k-line `runtime.c` was 89.7% of a cold -O2
/// `hello_world` build (569 ms of 634 ms).
fn runtime_object(
    clang: &str,
    runtime: &Path,
    fp: &str,
    target_arg: Option<&str>,
    opt: &str,
    debug_g: bool,
    freestanding_flags: bool,
    pthread: bool,
) -> Result<PathBuf, String> {
    if let Some(hit) = cache::rto_get(fp) {
        return Ok(hit);
    }
    let tmp_obj =
        std::env::temp_dir().join(format!("snc-rto-{}-{}.o", std::process::id(), next_tmp_seq()));
    let mut cc = Command::new(clang);
    if let Some(t) = target_arg {
        cc.arg(format!("--target={t}"));
    }
    if freestanding_flags {
        cc.arg("-ffreestanding").arg("-fno-builtin");
    }
    cc.arg(format!("-O{opt}"));
    if debug_g {
        cc.arg("-g");
    }
    if pthread {
        cc.arg("-pthread");
    }
    cc.arg("-c").arg(runtime).arg("-o").arg(&tmp_obj);
    let st = cc
        .output()
        .map_err(|e| format!("failed to run clang on runtime: {e}"))?;
    if !st.status.success() {
        let _ = fs::remove_file(&tmp_obj);
        return Err(format!(
            "clang (runtime) failed:\n{}\n{}",
            String::from_utf8_lossy(&st.stdout),
            String::from_utf8_lossy(&st.stderr)
        ));
    }
    if cache::cache_enabled() {
        if let Ok(bytes) = fs::read(&tmp_obj) {
            cache::rto_put(fp, &bytes);
            let _ = fs::remove_file(&tmp_obj);
            if let Some(hit) = cache::rto_get(fp) {
                return Ok(hit);
            }
        }
    }
    // Cache disabled or the write failed: use the fresh temp object.
    Ok(tmp_obj)
}

fn compile_wasm(
    opts: &CompileOptions,
    ll_path: &Path,
    out_wasm: &Path,
    triple: &str,
    ir: &crate::ir::IrModule,
    extra_objs: &[String],
    runtime: Option<&Path>,
    runtime_bytes: &[u8],
) -> Result<(), String> {
    let pid = std::process::id();
    let seq = next_tmp_seq();
    let sn_obj = std::env::temp_dir().join(format!("snc-wasm-{pid}-{seq}.o"));

    let mut cc = Command::new(&opts.clang);
    cc.arg(format!("--target={triple}"))
        .arg("-ffreestanding")
        .arg("-fno-builtin")
        .arg(format!("-O{}", opts.opt))
        .arg("-c")
        .arg(ll_path)
        .arg("-o")
        .arg(&sn_obj)
        .arg("-Wno-override-module");
    push_opaque_pointer_flag(&mut cc, &opts.clang);
    let st = cc.output().map_err(|e| format!("failed to run clang for wasm: {e}"))?;
    if !st.status.success() {
        let _ = fs::remove_file(&sn_obj);
        return Err(format!(
            "clang (wasm) failed:\n{}\n{}",
            String::from_utf8_lossy(&st.stdout),
            String::from_utf8_lossy(&st.stderr)
        ));
    }

    let mut objs = vec![sn_obj.clone()];
    if let Some(rt) = runtime {
        // S2 / RTO: the wasm runtime object is keyed by its own inputs and
        // reused across builds; `-ffreestanding -fno-builtin` match the
        // pre-split invocation. No `-g` on this path today.
        let fp = cache::runtime_fingerprint(
            runtime_bytes,
            &opts.clang,
            triple,
            &opts.opt,
            opts.coverage,
            false,
            true,
            false,
        );
        let rt_o = runtime_object(
            &opts.clang,
            rt,
            &fp,
            Some(triple),
            &opts.opt,
            false,
            true,
            false,
        )?;
        objs.push(rt_o);
    }

    let (linker, needs_flavor) = find_wasm_linker()?;
    let mut ld = Command::new(&linker);
    if needs_flavor {
        ld.arg("-flavor").arg("wasm");
    }
    if ir.has_main {
        ld.arg("--entry=main").arg("--export=main");
    } else {
        ld.arg("--no-entry");
    }
    ld.arg("--gc-sections");
    let init_mem = opts.wasm_initial_memory.unwrap_or(16 * 1024 * 1024);
    ld.arg(format!("--initial-memory={init_mem}"));
    for o in &objs {
        ld.arg(o);
    }
    for ex in extra_objs {
        if ex.ends_with(".o") || ex.ends_with(".a") {
            ld.arg(ex);
        }
    }
    ld.arg("-o").arg(out_wasm);
    let lst = ld.output().map_err(|e| format!("failed to run wasm linker: {e}"))?;
    let _ = fs::remove_file(&sn_obj);
    if !lst.status.success() {
        return Err(format!(
            "wasm-ld failed:\n{}\n{}",
            String::from_utf8_lossy(&lst.stdout),
            String::from_utf8_lossy(&lst.stderr)
        ));
    }
    Ok(())
}

/// Unique link libraries in declaration order, collapsing the `extern`
/// blocks and the caller's extra `-L` flags.
fn link_libraries(
    db: &crate::check::CheckDb,
    extra: &[String],
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for lib in db.extern_libs.iter().chain(extra.iter()) {
        if lib.is_empty() || !seen.insert(lib.clone()) {
            continue;
        }
        out.push(lib.clone());
    }
    out
}

pub(crate) fn runtime_c_path() -> PathBuf {
    // Release archives keep runtime.c next to the snc binary; dev checkouts
    // resolve it the same way (…/target/release/snc walks up to compiler/).
    let mut dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    for _ in 0..6 {
        let d = match dir {
            Some(d) => d,
            None => break,
        };
        let cand = d.join("runtime.c");
        if cand.exists() {
            return cand;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("runtime.c");
    if here.exists() {
        here
    } else {
        PathBuf::from("compiler/runtime.c")
    }
}

fn runtime_freestanding_c_path() -> PathBuf {
    let mut dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    for _ in 0..6 {
        let d = match dir {
            Some(d) => d,
            None => break,
        };
        let cand = d.join("runtime_freestanding.c");
        if cand.exists() {
            return cand;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("runtime_freestanding.c");
    if here.exists() {
        here
    } else {
        PathBuf::from("compiler/runtime_freestanding.c")
    }
}

/// How to enable opaque-pointer IR parsing on this toolchain, if needed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpaquePtrFlag {
    /// Driver-level `-opaque-pointers` (transition-era clang that knows it).
    Driver,
    /// `-Xclang -opaque-pointers` passthrough (driver never misparses this
    /// as `-o`, so it is safe to probe on toolchains that dropped the flag).
    Xclang,
}

/// Old clang (e.g. Ubuntu 22.04's clang 14) defaults to typed pointers and
/// rejects the opaque `ptr` IR snc emits. New clangs are opaque-by-default
/// and some (e.g. Apple clang 21) removed the flag entirely -- worse, an
/// unknown `-opaque-pointers` is misparsed as `-o paque-pointers`, silently
/// redirecting output. A `--version` probe cannot catch that, so compile a
/// tiny opaque-pointer `.ll` for real (flag positioned after `-o`, exactly
/// like the build command) and use whichever spelling yields the object.
///
/// S2: probe `[]` FIRST (the clang 15+ default — one call on every modern
/// toolchain, instead of the two guaranteed-to-fail legacy probes costing
/// ~44 ms per cold CLI link on Apple clang 21), then the cc1 passthrough,
/// then the legacy driver flag; the verdict is persisted per clang identity
/// in the cache dir, so later runs skip probing entirely.
fn opaque_pointer_flag(clang: &str) -> Option<OpaquePtrFlag> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Option<OpaquePtrFlag>>>> =
        std::sync::OnceLock::new();
    // Fast path: the probe result is cached per clang executable.
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(clang) {
            return *hit;
        }
    }
    // Second path: the persisted per-toolchain verdict.
    let probe_name = format!(
        "clang-opaque-{}.probe",
        cache::id_hash(&cache::clang_id(clang))
    );
    if cache::cache_enabled() {
        if let Ok(txt) = fs::read_to_string(cache::cache_dir().join(&probe_name)) {
            let found = match txt.trim() {
                "driver" => Some(OpaquePtrFlag::Driver),
                "xclang" => Some(OpaquePtrFlag::Xclang),
                _ => None,
            };
            if let Ok(mut map) = cache.lock() {
                map.insert(clang.to_string(), found);
            }
            return found;
        }
    }
    // `[]` first (opaque-by-default), then the cc1 passthrough, then the
    // legacy driver flag last (some drivers misparse it as `-o`).
    let default_works = probe_opaque_flag(clang, &[]);
    let found = if default_works {
        None
    } else if probe_opaque_flag(clang, &["-Xclang", "-opaque-pointers"]) {
        Some(OpaquePtrFlag::Xclang)
    } else if probe_opaque_flag(clang, &["-opaque-pointers"]) {
        Some(OpaquePtrFlag::Driver)
    } else {
        // Nothing works; no flag helps. Let the real build surface the
        // toolchain's error instead of caching a bogus verdict.
        if let Ok(mut map) = cache.lock() {
            map.insert(clang.to_string(), None);
        }
        return None;
    };
    if let Ok(mut map) = cache.lock() {
        map.insert(clang.to_string(), found);
    }
    if cache::cache_enabled() {
        let tag = match found {
            Some(OpaquePtrFlag::Driver) => "driver",
            Some(OpaquePtrFlag::Xclang) => "xclang",
            None => "none",
        };
        cache::put_probe(&probe_name, tag.as_bytes());
    }
    found
}

/// Append the working opaque-pointer flag for `clang` to `cmd`, if any.
fn push_opaque_pointer_flag(cmd: &mut Command, clang: &str) {
    match opaque_pointer_flag(clang) {
        Some(OpaquePtrFlag::Driver) => {
            cmd.arg("-opaque-pointers");
        }
        Some(OpaquePtrFlag::Xclang) => {
            cmd.arg("-Xclang").arg("-opaque-pointers");
        }
        None => {}
    }
}

fn probe_opaque_flag(clang: &str, flag_args: &[&str]) -> bool {
    let dir = std::env::temp_dir().join(format!("snc-opaque-probe-{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let ll = dir.join("probe.ll");
    let obj = dir.join("probe.o");
    // Opaque `ptr` types: rejected by typed-pointer-era clang without the flag.
    const PROBE_LL: &str = "declare ptr @sn_probe_fn(ptr, i64)\n\
         define i32 @main() {\n  ret i32 0\n}\n";
    if std::fs::write(&ll, PROBE_LL).is_err() {
        return false;
    }
    let status = std::process::Command::new(clang)
        // NB: the flag goes AFTER `-o`, mirroring the real build command.
        // Drivers that dropped the flag misparse it as `-o paque-pointers`,
        // which would clobber the output; running with the temp dir as CWD
        // keeps any such stray file inside the probe dir we delete below.
        .current_dir(&dir)
        .arg(&ll)
        .arg("-c")
        .arg("-o")
        .arg(&obj)
        .arg("-Wno-override-module")
        .args(flag_args)
        .output();
    let ok = status.map(|o| o.status.success()).unwrap_or(false) && obj.exists();
    let _ = std::fs::remove_dir_all(&dir);
    // Belt and braces: never leave a misdirected output behind in the
    // caller's directory if the driver ignored `current_dir` somehow.
    let _ = std::fs::remove_file(dir.join("paque-pointers"));
    ok
}

/// Translate a deduplicated library list into clang arguments, recording an
/// rpath for explicit files so the loader finds them at run time.
fn push_link_args(cmd: &mut Command, libs: &[String]) {
    let mut seen = std::collections::HashSet::new();
    for lib in libs {
        if lib.starts_with('-')
            || lib.ends_with(".a")
            || lib.ends_with(".so")
            || lib.ends_with(".dll.a")
        {
            cmd.arg(lib);
        } else if lib.ends_with(".dylib") || lib.ends_with(".so.1") || lib.contains('/')
            || lib.contains(".dylib.")
        {
            cmd.arg(lib);
            if let Some(dir) = Path::new(&lib).parent() {
                let dir = dir.to_string_lossy().to_string();
                if !dir.is_empty() && seen.insert(format!("rpath:{dir}")) {
                    cmd.arg(format!("-Wl,-rpath,{dir}"));
                }
            }
        } else {
            cmd.arg(format!("-l{lib}"));
        }
    }
}

/// Build with full DWARF and preserved object files for `snc debug`.
///
/// Unlike `compile`, the intermediates are kept (in a per-pid directory next
/// to the output) so `dsymutil` can assemble a dSYM on macOS and lldb can
/// resolve SN source lines.
pub fn compile_debug(input: &Path, output: &Path, clang: &str) -> Result<(), String> {
    let mut files = Vec::new();
    let mut programs = Vec::new();
    let mut loaded = std::collections::HashSet::new();
    let mut ignored_stamps = Vec::new();
    load_recursive(
        input,
        &mut files,
        &mut programs,
        &mut loaded,
        input.parent().unwrap_or(Path::new(".")),
        Vec::new(),
        &mut ignored_stamps,
    )?;
    let mut diag = Diagnostics::default();
    let db = crate::check::check_programs_opts(&programs, &mut diag, false);
    if !diag.is_empty() {
        return Err(diag.render(&files));
    }
    let _ = crate::ir::cov_collect(false);
    // Debug builds keep the checked runtime lane calls (D0 gap #2, Impl-B)
    // and poison-fill unconditionally (Wave 6, Impl-D: T-FIBR's debug
    // guarantee, W4A repair 2).
    crate::ir::lane_inline(false);
    crate::ir::lane_poison(true);
    // `snc debug` links with -g: full DWARF emission, always.
    crate::ir::emit_debug_info_enabled(true);
    let ir = lower(&programs, &db, &files);
    if !ir.has_main {
        return Err("no fn main() found\n".into());
    }
    let llvm_ir = emit_llvm(&ir, &default_triple());
    let workdir = output
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let stem = output
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("snc-debug");
    let workdir = workdir.join(format!(".{stem}-dbg-{}", std::process::id()));
    fs::create_dir_all(&workdir).map_err(|e| e.to_string())?;
    let ll = workdir.join("sn.ll");
    let sn_o = workdir.join("sn.o");
    let rt_o = workdir.join("rt.o");
    fs::write(&ll, &llvm_ir).map_err(|e| e.to_string())?;
    let runtime = runtime_c_path();

    let run = |mut cmd: Command, what: &str| -> Result<(), String> {
        let status = cmd.output().map_err(|e| format!("failed to run {what}: {e}"))?;
        if !status.status.success() {
            return Err(format!(
                "{what} failed:\n{}\n{}",
                String::from_utf8_lossy(&status.stdout),
                String::from_utf8_lossy(&status.stderr)
            ));
        }
        Ok(())
    };

    let mut cc = Command::new(clang);
    cc.arg("-c").arg(&ll).arg("-O0").arg("-g").arg("-o").arg(&sn_o).arg("-Wno-override-module");
    push_opaque_pointer_flag(&mut cc, clang);
    run(cc, "clang -c sn.ll")?;

    // S2 / RTO: reuse the cached -O0 -g runtime object when present. The
    // copy into the workdir keeps `snc debug`'s contract of preserved
    // intermediates for dsymutil/lldb.
    let rt_bytes = fs::read(&runtime).unwrap_or_default();
    let rt_fp = cache::runtime_fingerprint(
        &rt_bytes,
        clang,
        &format!("host:{}", default_triple()),
        "0",
        false,
        true,
        false,
        false,
    );
    let rt_src = runtime_object(clang, &runtime, &rt_fp, None, "0", true, false, false)?;
    fs::copy(&rt_src, &rt_o).map_err(|e| e.to_string())?;

    let mut link = Command::new(clang);
    link.arg(&sn_o).arg(&rt_o).arg("-O0").arg("-g").arg("-o").arg(output);
    link.arg("-pthread");
    push_link_args(&mut link, &link_libraries(&db, &[]));
    run(link, "clang link")?;

    #[cfg(target_os = "macos")]
    {
        let mut dsym = Command::new("dsymutil");
        dsym.arg(output);
        run(dsym, "dsymutil")?;
    }
    Ok(())
}

fn load_recursive(
    path: &Path,
    files: &mut Vec<SourceFile>,
    programs: &mut Vec<Program>,
    loaded: &mut std::collections::HashSet<PathBuf>,
    from_dir: &Path,
    module_path: Vec<String>,
    stamps: &mut Vec<FileStamp>,
) -> Result<(), String> {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !loaded.insert(canon.clone()) {
        return Ok(());
    }
    // S3a: stat BEFORE reading — a file edited between the stat and the
    // read yields a recorded stat older than the next build's, so the
    // `.deps` fast path misses and recompiles (the safe direction).
    if let Some(s) = stat_stamp(path) {
        stamps.push(s);
    }
    let src = fs::read_to_string(path).map_err(|e| {
        let msg = format!("cannot read {}: {e}", path.display());
        let card = crate::intake::classify_seam_error(&msg);
        crate::intake::tag_intake_error(msg, card)
    })?;
    let id = files.len() as u32;
    let file = SourceFile::new(id, path.display().to_string(), src.clone());
    let mut program = Parser::parse_file(id, &src).map_err(|e| format!("{}: {e}", path.display()))?;
    program.module_path = module_path;
    let uses: Vec<Vec<String>> = program
        .items
        .iter()
        .filter_map(|it| match it {
            crate::ast::Item::Use(u) => Some(u.path.clone()),
            _ => None,
        })
        .collect();
    files.push(file);
    programs.push(program);
    for p in uses {
        if let Some(found) = crate::pkg::resolve_use_path(&p, from_dir, path) {
            let parent = found.parent().unwrap_or(from_dir).to_path_buf();
            load_recursive(&found, files, programs, loaded, &parent, p, stamps)?;
        } else {
            let msg = format!(
                "cannot find module '{}' imported from {}",
                p.join("."),
                path.display()
            );
            let card = crate::intake::classify_seam_error(&msg);
            return Err(crate::intake::tag_intake_error(msg, card));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::SourceFile;

    #[test]
    fn coverage_slots_resolve_byte_offsets_to_lines() {
        let files = vec![SourceFile::new(0, "a.sn".to_string(), "aa\nbbb\n".to_string())];
        assert_eq!(
            resolve_cov_slots(&[(0, 0), (0, 3)], &files),
            vec![(0, 1), (0, 2)]
        );
    }

    #[test]
    fn deps_manifest_roundtrip_preserves_fields() {
        let m = DepsManifest {
            fp: "abcd0123".into(),
            can_link: true,
            warn: "W-CONTRACT: refuted atom 'result > x'\nsecond line\n".into(),
            files: vec![
                FileStamp { path: "a.sn".into(), len: 3, mtime_s: 100, mtime_ns: 7 },
                FileStamp { path: "b.o".into(), len: 42, mtime_s: 9_999, mtime_ns: 999_999_999 },
            ],
        };
        let back = deps_from_json(&deps_json(&m)).expect("roundtrip parses");
        assert_eq!(back.fp, "abcd0123");
        assert!(back.can_link);
        assert_eq!(back.warn, m.warn);
        assert_eq!(back.files.len(), 2);
        assert_eq!(back.files[0].path, "a.sn");
        assert_eq!(back.files[0].len, 3);
        assert_eq!((back.files[0].mtime_s, back.files[0].mtime_ns), (100, 7));
        assert_eq!((back.files[1].mtime_s, back.files[1].mtime_ns), (9_999, 999_999_999));
    }

    #[test]
    fn deps_manifest_rejects_garbage_and_wrong_version() {
        assert!(deps_from_json("not json at all").is_none());
        assert!(deps_from_json("{}").is_none());
        assert!(deps_from_json(r#"{"v":2,"fp":"x"}"#).is_none());
        // Missing fields of the right version still parse as None.
        assert!(deps_from_json(r#"{"v":1}"#).is_none());
    }

    #[test]
    fn stat_stamp_matches_only_while_the_file_is_untouched() {
        let dir = std::env::temp_dir().join(format!("snc_stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.sn");
        std::fs::write(&p, b"fn main() {}\n").unwrap();
        let a = stat_stamp(&p).expect("stamps an existing file");
        assert_eq!(a.len, 13);
        // Same bytes rewritten: length matches, mtime moves (coarse FS
        // granularity would too, but APFS gives ns) — the stamp must
        // differ, which is what forces a `.deps` miss after a touch.
        std::thread::sleep(std::time::Duration::from_millis(15));
        std::fs::write(&p, b"fn main() {}\n").unwrap();
        let b = stat_stamp(&p).expect("stamps again");
        assert!(
            a.mtime_s < b.mtime_s || (a.mtime_s == b.mtime_s && a.mtime_ns < b.mtime_ns),
            "rewriting the same bytes must move the recorded mtime"
        );
        assert!(stat_stamp(&dir.join("missing.sn")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
