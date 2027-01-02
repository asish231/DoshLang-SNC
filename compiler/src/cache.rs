//! Incremental build cache: content-keyed storage for compiled outputs.
//!
//! `driver::compile` fingerprints every input that can change the result —
//! all loaded `.sn` sources, the target triple, optimisation level, link
//! libraries, coverage mode, the clang binary identity and `runtime.c` bytes.
//! On a hit the cached LLVM IR and linked binary are reused instead of
//! recompiling and relinking.
//!
//! The cache lives in `$SNC_CACHE_DIR`, defaulting to `snc-cache` inside the
//! platform temp dir. Set `SNC_CACHE=0` to disable it (codegen debugging).

use crate::span::SourceFile;
use std::path::{Path, PathBuf};

/// FNV-1a 64. Small and, unlike `DefaultHasher`, stable across processes.
fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// S4: FNV-1a-64 — shared with `types.rs` (the wasm32 in-browser build
/// excludes this module but still lowers type ids).
pub use crate::types::fnv1a64;

fn mix(mut h: u64, s: &str) -> u64 {
    h = fnv(h, s.as_bytes());
    fnv(h, &[0xff])
}

/// Minimal `PATH` lookup for a bare binary name.
fn which(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let p = dir.join(name);
        #[cfg(windows)]
        let p = if p.extension().is_none() {
            p.with_extension("exe")
        } else {
            p
        };
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Identity of the clang binary, in two halves with very different costs
/// (THREAT_MODEL §7.3: toolchain substitution / upgrades via PATH).
///
/// **Cheap half — computed in-process on every call:** the name, the
/// resolved absolute path, and the resolved binary's size/mtime. A `PATH`
/// walk and a `stat`; this is all a warm compile ever pays.
///
/// **Expensive half — fetched once per toolchain and persisted:** the
/// first line of `clang --version` and, on macOS, `xcrun
/// --show-sdk-version` (SDK identity — an Xcode upgrade must invalidate
/// `.rto`/`.deps` cache entries even when the clang binary's size/mtime
/// are unchanged).
///
/// `clang_id` is called on EVERY compile (`fingerprint`, `pre_fingerprint`,
/// `runtime_fingerprint`), and the `.deps` warm-rebuild gate is <10 ms —
/// while one `clang --version` subprocess costs 30–60 ms and `xcrun
/// --show-sdk-version` can cost seconds (or fail slowly on a broken
/// CommandLineTools install). So the expensive half never runs inline on a
/// warm build: the cheap metadata is the probe KEY. The version/SDK pair
/// is persisted as a probe file in the cache dir —
/// `clang-id-<fnv of the cheap identity>.probe`, holding
/// `<version first line>\n<sdk version or empty>` — exactly the
/// persisted-probe pattern of driver.rs's `clang-opaque-<fnv>.probe`, and
/// memoized in-process like that probe too. Cold miss: run the subprocesses
/// once, `put_probe`, memoize. Warm hit: read the file, never subprocess.
/// `SNC_CACHE=0` skips the persisted probe entirely (no read, no write)
/// and probes inline once per process.
pub fn clang_id(clang: &str) -> String {
    let (cheap, resolved) = clang_cheap_id(clang);
    let (ver, sdk) = clang_version_and_sdk(clang, &cheap, resolved.as_deref());
    format!("{cheap};ver={ver};sdk={sdk}")
}

/// The cheap, purely in-process half of [`clang_id`]: the name, the
/// resolved absolute path and the resolved binary's size/mtime. This
/// string is the persisted probe's key — and the only thing a warm
/// compile has to compute.
fn clang_cheap_id(clang: &str) -> (String, Option<PathBuf>) {
    let p = Path::new(clang);
    let (resolved, meta) = if p.components().count() > 1 {
        let meta = std::fs::metadata(p).ok();
        (meta.is_some().then(|| p.to_path_buf()), meta)
    } else {
        match which(clang) {
            Some(abs) => {
                let meta = std::fs::metadata(&abs).ok();
                (Some(abs), meta)
            }
            None => (None, None),
        }
    };
    let mut id = String::from("clang=");
    id.push_str(clang);
    if let Some(r) = &resolved {
        id.push_str(&format!(";path={}", r.display()));
    }
    if let Some(m) = &meta {
        id.push_str(&format!(";len={};mtime={:?}", m.len(), m.modified().ok()));
    }
    (id, resolved)
}

/// Probe file name for a cheap identity: `clang-id-<fnv>.probe`.
fn clang_id_probe_name(cheap: &str) -> String {
    format!("clang-id-{}.probe", id_hash(cheap))
}

/// The expensive half of [`clang_id`]: `clang --version`'s first line and,
/// on macOS, the SDK version. Served from the in-process memo, else the
/// persisted probe file, else one inline subprocess probe — persisted
/// unless `SNC_CACHE=0`. Never a subprocess on a memo or probe-file hit.
fn clang_version_and_sdk(clang: &str, cheap: &str, resolved: Option<&Path>) -> (String, String) {
    static MEMO: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, (String, String)>>,
    > = std::sync::OnceLock::new();
    let memo = MEMO.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(m) = memo.lock() {
        if let Some(hit) = m.get(cheap) {
            return hit.clone();
        }
    }
    let persist = cache_enabled();
    let probe_name = clang_id_probe_name(cheap);
    if persist {
        if let Ok(txt) = std::fs::read_to_string(cache_dir().join(&probe_name)) {
            // A well-formed probe is exactly `<version>\n<sdk>` — anything
            // without the newline is garbage (tampering; `write_atomic`
            // cannot leave a truncated write), so re-probe rather than
            // trust it.
            if let Some((v, s)) = txt.split_once('\n') {
                let hit = (v.trim().to_string(), s.trim().to_string());
                if let Ok(mut m) = memo.lock() {
                    m.insert(cheap.to_string(), hit.clone());
                }
                return hit;
            }
        }
    }
    // Miss: pay the subprocesses once. The version verdict decides whether
    // the SDK probe is worth its cost — a clang that cannot even answer
    // `--version` will never link a build, while a failing `xcrun` can take
    // seconds to say so.
    let exe = resolved
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| clang.to_string());
    let ver = first_output_line(&exe, &["--version"]);
    let sdk = if ver.is_empty() {
        String::new()
    } else {
        macos_sdk_version()
    };
    if let Ok(mut m) = memo.lock() {
        m.insert(cheap.to_string(), (ver.clone(), sdk.clone()));
    }
    if persist {
        put_probe(&probe_name, format!("{ver}\n{sdk}").as_bytes());
    }
    (ver, sdk)
}

/// First line of `<exe> <args...>` stdout, trimmed; empty on any failure.
fn first_output_line(exe: &str, args: &[&str]) -> String {
    match std::process::Command::new(exe).args(args).output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

/// macOS SDK identity: Xcode/SDK upgrades must invalidate cached runtime
/// objects even when the clang binary is untouched. Empty when `xcrun`
/// cannot answer (e.g. CommandLineTools without the macOS SDK) — recorded
/// deterministically in the probe.
#[cfg(target_os = "macos")]
fn macos_sdk_version() -> String {
    first_output_line("xcrun", &["--show-sdk-version"])
}

/// Not macOS: no SDK identity to record (the probe's second line is empty).
#[cfg(not(target_os = "macos"))]
fn macos_sdk_version() -> String {
    String::new()
}

/// Identity of the running compiler binary, so codegen changes invalidate
/// the cache even when the package version has not been bumped.
pub fn compiler_id() -> String {
    let mut id = String::from("snc=");
    if let Ok(exe) = std::env::current_exe() {
        id.push_str(&exe.display().to_string());
        if let Ok(m) = std::fs::metadata(&exe) {
            id.push_str(&format!(";len={};mtime={:?}", m.len(), m.modified().ok()));
        }
    }
    id
}

/// S2 / RTO (v2_06_rto_cache.md): fingerprint of the precompiled runtime
/// object — exactly the inputs that determine `clang -c runtime.c` output:
///
/// * `runtime_bytes` — already distinguishes `runtime.c` from
///   `runtime_freestanding.c`, and covers snc-side edits to the runtime;
/// * `clang_id` — toolchain identity (resolved path + size/mtime + the
///   persisted version/SDK probe);
/// * `triple` — pass a key that also encodes whether `--target` was
///   explicit (`host:<triple>` vs the bare triple), because the flag
///   changes the object;
/// * `opt`, `coverage`, `debug_g` (`-g`), `freestanding`
///   (`-ffreestanding -fno-builtin`), `pthread` — the flag set the three
///   compile sites actually pass.
///
/// Deliberately **excludes** `compiler_id()`: the object depends on clang,
/// not on snc — rebuilding snc must not invalidate cached runtime objects.
pub fn runtime_fingerprint(
    runtime_bytes: &[u8],
    clang: &str,
    triple: &str,
    opt: &str,
    coverage: bool,
    debug_g: bool,
    freestanding: bool,
    pthread: bool,
) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    h = mix(h, "rto-v1");
    h = fnv(h, runtime_bytes);
    h = fnv(h, &[0xff]);
    h = mix(h, &clang_id(clang));
    h = mix(h, triple);
    h = mix(h, opt);
    h = mix(h, if coverage { "cov=1" } else { "cov=0" });
    h = mix(h, if debug_g { "g=1" } else { "g=0" });
    h = mix(h, if freestanding { "fstand=1" } else { "fstand=0" });
    h = mix(h, if pthread { "pthread=1" } else { "pthread=0" });
    format!("{h:016x}")
}

/// FNV-1a-64 of a string as a hex key (used for toolchain probe files).
pub fn id_hash(s: &str) -> String {
    format!("{:016x}", fnv(0xcbf29ce484222325, s.as_bytes()))
}

/// Stable fingerprint over everything that can change the build output.
pub fn fingerprint(
    files: &[SourceFile],
    triple: &str,
    opt: &str,
    libs: &[String],
    coverage: bool,
    clang: &str,
    runtime_bytes: &[u8],
) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    h = mix(h, env!("CARGO_PKG_VERSION"));
    h = mix(h, &compiler_id());
    h = mix(h, triple);
    h = mix(h, opt);
    h = mix(h, if coverage { "cov=1" } else { "cov=0" });
    h = mix(h, &clang_id(clang));
    h = fnv(h, runtime_bytes);
    h = fnv(h, &[0xff]);
    for f in files {
        h = mix(h, &f.path);
        h = fnv(h, f.src.as_bytes());
        h = fnv(h, &[0xff]);
    }
    for lib in libs {
        h = mix(h, lib);
        // A linked object/archive (e.g. `extern "native/build/term.o"`) is a
        // build input: fold its bytes in so rebuilding the shim invalidates
        // the cached binary. Without this a changed .o kept serving the old
        // executable from the cache (the "stale shim" trap for CLI tools).
        // Only hash regular files: `std::fs::read` on a FIFO/char device
        // blocks forever on open, and a linked "lib" that is not a plain
        // file has no stable byte content to key on anyway.
        let is_regular = std::fs::metadata(lib).map(|m| m.is_file()).unwrap_or(false);
        if is_regular {
            if let Ok(bytes) = std::fs::read(lib) {
                h = fnv(h, &bytes);
                h = mix(h, &format!(";len={}", bytes.len()));
            }
        }
    }
    format!("{h:016x}")
}

/// Cache directory: `$SNC_CACHE_DIR`, else the platform temp dir.
pub fn cache_dir() -> PathBuf {
    if let Ok(d) = std::env::var("SNC_CACHE_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    std::env::temp_dir().join("snc-cache")
}

/// `SNC_CACHE=0|off|no|false` disables the cache.
pub fn cache_enabled() -> bool {
    !matches!(
        std::env::var("SNC_CACHE")
            .map(|v| v.to_ascii_lowercase())
            .as_deref(),
        Ok("0" | "off" | "no" | "false")
    )
}

pub struct Cached {
    pub llvm_ir: String,
    pub binary: Option<Vec<u8>>,
}

/// Look up a fingerprint. For `--emit-llvm` builds only the IR is needed.
pub fn get(fp: &str, need_binary: bool) -> Option<Cached> {
    let dir = cache_dir();
    let llvm_ir = std::fs::read_to_string(dir.join(format!("{fp}.ll"))).ok()?;
    let binary = if need_binary {
        Some(std::fs::read(dir.join(format!("{fp}.bin"))).ok()?)
    } else {
        None
    };
    Some(Cached { llvm_ir, binary })
}

/// Store an entry atomically, then prune the oldest entries past the cap.
pub fn put(fp: &str, llvm_ir: &str, binary: Option<&[u8]>) {
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    write_atomic(&dir.join(format!("{fp}.ll")), llvm_ir.as_bytes());
    if let Some(b) = binary {
        write_atomic(&dir.join(format!("{fp}.bin")), b);
    }
    prune(&dir);
}

/// Path of the cached runtime object for `fp` (S2 / RTO).
pub fn rto_path(fp: &str) -> PathBuf {
    cache_dir().join(format!("{fp}.rto"))
}

/// Look up a precompiled runtime object. `None` when the cache is off or
/// the object is not present (the caller compiles it and calls `rto_put`).
pub fn rto_get(fp: &str) -> Option<PathBuf> {
    if !cache_enabled() {
        return None;
    }
    let p = rto_path(fp);
    p.is_file().then_some(p)
}

/// Install compiled runtime-object bytes atomically (S2 / RTO).
pub fn rto_put(fp: &str, bytes: &[u8]) {
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    write_atomic(&dir.join(format!("{fp}.rto")), bytes);
    prune(&dir);
}

/// Persist a small toolchain probe file (e.g. the opaque-pointer verdict,
/// "none" / "driver" / "xclang") atomically in the cache dir (S2).
pub fn put_probe(name: &str, content: &[u8]) {
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    write_atomic(&dir.join(name), content);
}

/// S4 (ARCH v4 §11): the `.mo` store — per-module objects keyed by
/// `mod_body_hash` (and the glue unit keyed by its hash), each with a
/// `.moll` TEXT sidecar holding the unit's emitted `.ll` (the merge input
/// for cached parts of the whole-program `.ll`).
///
/// Path of a cached per-module object.
pub fn mo_path(hash: &str) -> PathBuf {
    cache_dir().join(format!("{hash}.mo"))
}

/// Path of the `.moll` text sidecar (the unit's `.ll`).
pub fn mo_ll_path(hash: &str) -> PathBuf {
    cache_dir().join(format!("{hash}.moll"))
}

/// A `.mo` unit HIT: the object bytes and the `.ll` text, read at HIT
/// time (the content-cache `get` pattern — the whole artifact is in hand,
/// so a concurrent prune by a sibling `snc` process (`snc test -j`, or any
/// parallel builds sharing the cache dir) can never yank a file out from
/// under the link or the merge).
pub struct MoHit {
    /// The unit's object bytes (`clang -c` output).
    pub bytes: Vec<u8>,
    /// The unit's `.ll` text (the `.moll` sidecar).
    pub ll: String,
}

/// Look up a cached per-module unit, reading BOTH halves at hit time.
/// `None` when the cache is off or either half is missing/unreadable — a
/// crash between the two atomic writes, or a sibling process's prune,
/// must RECOMPILE, never serve a half or hand the merge a text-less part.
pub fn mo_get(hash: &str) -> Option<MoHit> {
    if !cache_enabled() {
        return None;
    }
    let bytes = std::fs::read(mo_path(hash)).ok()?;
    let ll = std::fs::read_to_string(mo_ll_path(hash)).ok()?;
    Some(MoHit { bytes, ll })
}

/// Install a module object + its `.ll` text sidecar atomically. Deliberately
/// NO prune here — a build puts N modules; the driver prunes ONCE per
/// pipeline (not per put).
pub fn mo_put(hash: &str, obj: &[u8], ll: &str) {
    if !cache_enabled() {
        return;
    }
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    write_atomic(&dir.join(format!("{hash}.mo")), obj);
    write_atomic(&dir.join(format!("{hash}.moll")), ll.as_bytes());
}

/// S4 (§11): the once-per-pipeline prune call (`mo_put` never prunes).
pub fn prune_now() {
    if !cache_enabled() {
        return;
    }
    prune(&cache_dir());
}

/// S4 (§10): FNV-1a-64 over a domain tag + a canonical text — the module
/// ABI / body / glue hash key. The tag keeps the three hash families from
/// ever colliding.
pub fn canon_hash(tag: &str, text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    h = mix(h, tag);
    h = fnv(h, text.as_bytes());
    h = fnv(h, &[0xff]);
    format!("{h:016x}")
}

/// S3: pre-check key for the `.deps` manifest — the coarse identity of the
/// build *request* (canonical entry path, triple, option key, extra libs,
/// coverage, clang identity, snc identity, runtime bytes), computable
/// without reading a single `.sn` source. The manifest it names carries the
/// exact per-file stats and the content fingerprint, so this key is only a
/// directory entry: a collision or staleness here can never serve a wrong
/// build — the per-file stat check and the content-keyed lookup decide.
pub fn pre_fingerprint(
    input_canon: &str,
    triple: &str,
    opt_key: &str,
    libs: &[String],
    coverage: bool,
    clang: &str,
    runtime_bytes: &[u8],
) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    h = mix(h, "deps-v1");
    h = mix(h, &compiler_id());
    h = mix(h, input_canon);
    h = mix(h, triple);
    h = mix(h, opt_key);
    h = mix(h, if coverage { "cov=1" } else { "cov=0" });
    h = mix(h, &clang_id(clang));
    h = fnv(h, runtime_bytes);
    h = fnv(h, &[0xff]);
    for lib in libs {
        h = mix(h, lib);
    }
    format!("{h:016x}")
}

/// Path of the `.deps` pre-check manifest for `pre` (S3).
pub fn deps_path(pre: &str) -> PathBuf {
    cache_dir().join(format!("{pre}.deps"))
}

/// Store a `.deps` pre-check manifest atomically (S3).
pub fn put_deps(pre: &str, json: &[u8]) {
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    write_atomic(&dir.join(format!("{pre}.deps")), json);
    prune(&dir);
}

/// Thread-safe atomic replace: the temp name carries the pid AND a
/// process-global sequence counter, so `snc test -j` workers (and any
/// multithreaded caller) can never collide on the same temp file the way a
/// pid-only name could.
fn write_atomic(path: &Path, bytes: &[u8]) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!(
        "{}.tmp-{}-{seq}",
        path.extension().and_then(|e| e.to_str()).unwrap_or("dat"),
        std::process::id()
    ));
    if std::fs::write(&tmp, bytes).is_err() {
        return;
    }
    let _ = std::fs::rename(&tmp, path);
}

/// Keep the newest entries (by mtime); drop older ones. `.bin`/`.ll` pairs
/// share the main budget; `.rto` runtime objects, `.deps` pre-check
/// manifests, `.probe` toolchain probes and S4's per-module `.mo` objects
/// each get their own small cap so one kind cannot evict another.
fn prune(dir: &Path) {
    const KEEP: usize = 256;
    const KEEP_RTO: usize = 16;
    const KEEP_DEPS: usize = 128;
    const KEEP_PROBE: usize = 32;
    // S4 (ARCH v4 §11): per-module objects get their own aux budget; the
    // `.moll` text sidecar rides its `.mo` out (the budget counts module
    // UNITS, and a pruned unit's sidecar must not linger as an orphan).
    const KEEP_MO: usize = 64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut bins: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut lone_ll: Vec<PathBuf> = Vec::new();
    let mut aux: Vec<(&'static str, usize, Vec<(std::time::SystemTime, PathBuf)>)> = vec![
        ("rto", KEEP_RTO, Vec::new()),
        ("deps", KEEP_DEPS, Vec::new()),
        ("probe", KEEP_PROBE, Vec::new()),
        ("mo", KEEP_MO, Vec::new()),
        ("pcert", 512, Vec::new()),
        ("pdag", 128, Vec::new()),
    ];
    for e in entries.flatten() {
        let p = e.path();
        match p.extension().and_then(|x| x.to_str()) {
            Some("bin") => {
                let mtime = e.metadata().and_then(|m| m.modified()).ok();
                if let Some(t) = mtime {
                    bins.push((t, p));
                }
            }
            Some("ll") => {
                let stem = p.file_stem().unwrap_or_default().to_owned();
                if !dir.join(&stem).with_extension("bin").exists() {
                    lone_ll.push(p);
                }
            }
            Some("moll") => {
                // An orphaned text sidecar (its .mo was pruned or a crash
                // split the pair): drop it so the store cannot accumulate.
                let stem = p.file_stem().unwrap_or_default().to_owned();
                if !dir.join(&stem).with_extension("mo").exists() {
                    let _ = std::fs::remove_file(&p);
                }
            }
            Some(other) => {
                if let Some((_, _, v)) = aux.iter_mut().find(|(ext, _, _)| *ext == other) {
                    if let Ok(m) = e.metadata() {
                        if let Ok(t) = m.modified() {
                            v.push((t, p));
                        }
                    }
                }
            }
            None => {}
        }
    }
    bins.sort_by_key(|(t, _)| *t);
    bins.reverse();
    for (_, p) in bins.into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(p.with_extension("ll"));
        let _ = std::fs::remove_file(&p);
    }
    // Lone IR entries (from `--emit-llvm` builds) share the same budget.
    if lone_ll.len() > KEEP {
        let drop = lone_ll.len() - KEEP;
        for p in lone_ll.into_iter().take(drop) {
            let _ = std::fs::remove_file(&p);
        }
    }
    for (ext, keep, mut v) in aux {
        v.sort_by_key(|(t, _)| *t);
        let drop = v.len().saturating_sub(keep);
        for (_, p) in v.into_iter().take(drop) {
            if ext == "mo" {
                let _ = std::fs::remove_file(p.with_extension("moll"));
            }
            let _ = std::fs::remove_file(&p);
        }
    }
}


// ---------------------------------------------------------------------
// P3: Content-addressed proof certificate (.pcert) & obligation DAG (.pdag)
// ---------------------------------------------------------------------

pub const PROOF_CACHE_SCHEMA: &str = "pcert-v1";

pub fn proof_cache_key(oid: &str, site_sig: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(PROOF_CACHE_SCHEMA.as_bytes());
    h.update(b"\0");
    h.update(oid.as_bytes());
    h.update(b"\0");
    h.update(site_sig.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
}

pub fn proof_get(key: &str) -> Option<String> {
    if !cache_enabled() {
        return None;
    }
    let dir = cache_dir();
    let p = dir.join(format!("{key}.pcert"));
    std::fs::read_to_string(p).ok()
}

pub fn proof_put(key: &str, payload: &str) {
    if !cache_enabled() {
        return;
    }
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!("{key}.pcert"));
    write_atomic(&p, payload.as_bytes());
    prune(&dir);
}

pub fn dag_get(program_key: &str) -> Option<String> {
    if !cache_enabled() {
        return None;
    }
    let dir = cache_dir();
    let p = dir.join(format!("{program_key}.pdag"));
    std::fs::read_to_string(p).ok()
}

pub fn dag_put(program_key: &str, payload: &str) {
    if !cache_enabled() {
        return;
    }
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!("{program_key}.pdag"));
    write_atomic(&p, payload.as_bytes());
    prune(&dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<SourceFile> {
        vec![SourceFile::new(
            0,
            "a.sn".to_string(),
            "fn main() {\n}\n".to_string(),
        )]
    }

    fn fp(
        files: &[SourceFile],
        opt: &str,
        libs: &[String],
        coverage: bool,
        runtime: &[u8],
    ) -> String {
        fingerprint(files, "triple", opt, libs, coverage, "clang", runtime)
    }

    #[test]
    fn fingerprint_covers_linked_object_contents() {
        let dir = std::env::temp_dir();
        let p = dir.join(format!("snc_fp_test_{}.o", std::process::id()));
        std::fs::write(&p, b"shim-v1").unwrap();
        let libs = vec![p.to_string_lossy().to_string()];
        let a = fp(&files(), "2", &libs, false, b"rt");
        std::fs::write(&p, b"shim-v2").unwrap();
        let b = fp(&files(), "2", &libs, false, b"rt");
        let _ = std::fs::remove_file(&p);
        assert_ne!(a, b, "changing a linked object must change the fingerprint");
    }

    #[test]
    fn fingerprint_is_stable() {
        let a = fp(&files(), "2", &[], false, b"rt");
        let b = fp(&files(), "2", &[], false, b"rt");
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn fingerprint_covers_sources_options_and_runtime() {
        let base = fp(&files(), "2", &[], false, b"rt");
        let mut changed = files();
        changed[0] = SourceFile::new(
            0,
            "a.sn".to_string(),
            "fn main() {\n    print(1)\n}\n".to_string(),
        );
        assert_ne!(base, fp(&changed, "2", &[], false, b"rt"));
        assert_ne!(base, fp(&files(), "0", &[], false, b"rt"));
        assert_ne!(base, fp(&files(), "2", &["m".to_string()], false, b"rt"));
        assert_ne!(base, fp(&files(), "2", &[], true, b"rt"));
        assert_ne!(base, fp(&files(), "2", &[], false, b"rt2"));
    }

    #[test]
    fn runtime_fingerprint_covers_each_input_independently() {
        let base = rt(b"rt", "t0", "2", false, false, false, false);
        // Runtime bytes (also distinguishes the freestanding variant's file).
        assert_ne!(base, rt(b"rt2", "t0", "2", false, false, false, false));
        // Clang identity (a different clang name resolves differently).
        let a = runtime_fingerprint(b"rt", "clang-a", "t0", "2", false, false, false, false);
        let b = runtime_fingerprint(b"rt", "clang-b", "t0", "2", false, false, false, false);
        assert_ne!(a, b);
        // Triple / opt / coverage / -g / -ffreestanding / -pthread.
        assert_ne!(base, rt(b"rt", "t1", "2", false, false, false, false));
        assert_ne!(base, rt(b"rt", "t0", "0", false, false, false, false));
        assert_ne!(base, rt(b"rt", "t0", "2", true, false, false, false));
        assert_ne!(base, rt(b"rt", "t0", "2", false, true, false, false));
        assert_ne!(base, rt(b"rt", "t0", "2", false, false, true, false));
        assert_ne!(base, rt(b"rt", "t0", "2", false, false, false, true));
        assert_eq!(base, rt(b"rt", "t0", "2", false, false, false, false));
    }

    /// The hash must be byte-exact what the documented mix chain produces —
    /// which does NOT include `compiler_id()`. Rebuilding snc must not
    /// invalidate cached runtime objects.
    #[test]
    fn runtime_fingerprint_excludes_compiler_identity() {
        let got = runtime_fingerprint(b"rt", "clang-x", "t0", "2", true, false, false, false);
        let mut h: u64 = 0xcbf29ce484222325;
        h = mix(h, "rto-v1");
        h = fnv(h, b"rt");
        h = fnv(h, &[0xff]);
        h = mix(h, &clang_id("clang-x"));
        h = mix(h, "t0");
        h = mix(h, "2");
        h = mix(h, "cov=1");
        h = mix(h, "g=0");
        h = mix(h, "fstand=0");
        h = mix(h, "pthread=0");
        assert_eq!(got, format!("{h:016x}"));
    }

    /// `snc test -j` workers race on `.rto` misses: parallel writers must
    /// never collide on a temp file or corrupt each other's objects. The
    /// count stays within the prune budget so no writer loses its file to
    /// the cap.
    #[test]
    fn rto_put_is_thread_safe_under_parallel_writers() {
        // clang_id now also consults the cache env (the persisted version
        // probe), so every env-flapping test in this module — this one
        // included — serializes on the same lock.
        let _env = CLANG_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("snc_rto_race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("SNC_CACHE_DIR", &dir);
        const THREADS: usize = 8;
        const PER: usize = 2;
        let fps: Vec<String> = (0..THREADS)
            .map(|t| (0..PER).map(move |i| format!("race{t:02}{i:02}")).collect::<Vec<_>>())
            .flatten()
            .collect();
        std::thread::scope(|s| {
            for t in 0..THREADS {
                let fps = &fps;
                s.spawn(move || {
                    for (i, fp) in fps[t * PER..(t + 1) * PER].iter().enumerate() {
                        let bytes = format!("payload-{t}-{i}").into_bytes();
                        rto_put(fp, &bytes);
                    }
                });
            }
        });
        for (n, fp) in fps.iter().enumerate() {
            let t = n / PER;
            let i = n % PER;
            let got = std::fs::read(rto_path(fp)).unwrap_or_default();
            assert_eq!(
                got,
                format!("payload-{t}-{i}").into_bytes(),
                "parallel rto writes must not corrupt each other"
            );
        }
        std::env::remove_var("SNC_CACHE_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- Track 3 (THREAT_MODEL §7.3): clang identity = cheap metadata +
    // a persisted version/SDK probe — never a subprocess on the hot path.

    /// The cache env is process-global and the default harness runs the
    /// tests in parallel; every test that flips it serializes here.
    static CLANG_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// This machine's real clang, resolved the way `clang_id` resolves it.
    /// The absolute-path spelling is a different memo key than the bare
    /// "clang" one, so a test can own its memo/probe entry.
    fn real_clang_abs() -> String {
        which("clang")
            .expect("clang on PATH — the suite links every binary with it")
            .display()
            .to_string()
    }

    /// A private cache dir for one test (call under CLANG_ENV_LOCK).
    fn fresh_cache_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("snc-clangid-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("SNC_CACHE_DIR", &dir);
        dir
    }

    /// Restore the ambient cache env and remove the test dir.
    fn drop_cache_dir(dir: &std::path::Path) {
        std::env::remove_var("SNC_CACHE_DIR");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The identity must embed the REAL `clang --version` first line: a
    /// toolchain upgrade that somehow kept size/mtime identical must still
    /// change every fingerprint that folds `clang_id` in.
    #[test]
    fn clang_id_embeds_the_real_clang_version() {
        let exe = real_clang_abs();
        let id = clang_id(&exe);
        let out = std::process::Command::new(&exe)
            .arg("--version")
            .output()
            .expect("run clang --version");
        assert!(out.status.success());
        let txt = String::from_utf8_lossy(&out.stdout);
        let first = txt.lines().next().unwrap_or("").trim();
        assert!(
            id.contains(first),
            "clang_id must embed the real version text {first:?}, got: {id}"
        );
        assert!(
            id.contains(";ver=") && id.contains(";sdk="),
            "the expensive half of the identity is present: {id}"
        );
    }

    /// First (cold) call: run the subprocesses once and persist
    /// `clang-id-<fnv of the cheap identity>.probe` holding exactly
    /// `<version first line>\n<sdk version or empty>`.
    #[test]
    #[cfg(unix)]
    fn clang_id_persists_the_probe_on_the_first_call() {
        let _env = CLANG_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = fresh_cache_dir("probe");
        // A fresh spelling of the real clang that still EXECUTES as clang:
        // /usr/bin/clang is the xcode-select shim, which dispatches by
        // argv[0] basename (a symlink named anything else exits 72), so
        // the link must be called "clang" — its directory keeps the
        // memo/probe key unique to this test.
        let link = dir.join("clang");
        std::os::unix::fs::symlink(real_clang_abs(), &link).unwrap();
        let alias = link.display().to_string();
        let cheap = clang_cheap_id(&alias).0;
        let id = clang_id(&alias);
        let probe = dir.join(clang_id_probe_name(&cheap));
        let txt = std::fs::read_to_string(&probe)
            .expect("the probe file must exist after the first call");
        drop_cache_dir(&dir);
        assert_eq!(
            txt.matches('\n').count(),
            1,
            "the probe is exactly '<version>\\n<sdk>': {txt:?}"
        );
        let ver = txt.split('\n').next().unwrap_or("").trim();
        assert!(
            !ver.is_empty(),
            "the probe carries the version line: {txt:?}"
        );
        assert!(
            id.contains(ver),
            "the identity embeds the probed version: {id}"
        );
    }

    /// The second call must be byte-identical AND served from the
    /// in-process memo, not the probe file: a file forged between the two
    /// calls must not leak into the identity.
    #[test]
    fn clang_id_second_call_hits_the_memo_not_the_probe_file() {
        let _env = CLANG_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = fresh_cache_dir("memo");
        // A clang that does not exist: the inline probe fails fast, the
        // empty verdict is memoized and persisted, and only the memo can
        // answer once the file is forged.
        let name = format!("snc-clang-memo-{}", std::process::id());
        let first = clang_id(&name);
        let probe = dir.join(clang_id_probe_name(&clang_cheap_id(&name).0));
        assert_eq!(
            std::fs::read_to_string(&probe).expect("the failed probe is persisted"),
            "\n",
            "the failed probe is persisted as '<empty version>\\n<empty sdk>'"
        );
        std::fs::write(&probe, b"FORGED-VERSION\nFORGED-SDK").unwrap();
        let second = clang_id(&name);
        drop_cache_dir(&dir);
        assert_eq!(
            first, second,
            "the second call must be the identical, memoized string"
        );
        assert!(
            !second.contains("FORGED-VERSION") && !second.contains("FORGED-SDK"),
            "a forged probe file must not leak into the identity: {second}"
        );
    }

    /// A pre-seeded probe file answers WITHOUT any subprocess: the seeded
    /// version/SDK text must appear in the identity verbatim (this probe's
    /// clang name does not even exist — a subprocess would have produced
    /// the empty verdict instead).
    #[test]
    fn clang_id_uses_a_preseeded_probe_verbatim() {
        let _env = CLANG_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = fresh_cache_dir("seed");
        let name = format!("snc-clang-seeded-{}", std::process::id());
        let probe = dir.join(clang_id_probe_name(&clang_cheap_id(&name).0));
        std::fs::write(&probe, b"PRESEEDED-VERSION-9c4\nPRESEEDED-SDK-77").unwrap();
        let id = clang_id(&name);
        drop_cache_dir(&dir);
        assert!(
            id.contains("ver=PRESEEDED-VERSION-9c4") && id.contains("sdk=PRESEEDED-SDK-77"),
            "the seeded probe must be used verbatim, no subprocess: {id}"
        );
    }

    /// `SNC_CACHE=0` must skip the persisted probe entirely: a seeded file
    /// is not consulted (the inline probe runs instead) and nothing is
    /// written back.
    #[test]
    fn clang_id_with_cache_disabled_probes_inline_without_persistence() {
        let _env = CLANG_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = fresh_cache_dir("nocache");
        let name = format!("snc-clang-nocache-{}", std::process::id());
        let probe = dir.join(clang_id_probe_name(&clang_cheap_id(&name).0));
        std::fs::write(&probe, b"IGNORED-SEED\nIGNORED").unwrap();
        std::env::set_var("SNC_CACHE", "0");
        let id = clang_id(&name);
        std::env::remove_var("SNC_CACHE");
        // Memoized: still no subprocess, still no file touched.
        let again = clang_id(&name);
        let seed = std::fs::read(&probe).ok();
        drop_cache_dir(&dir);
        assert!(
            !id.contains("IGNORED-SEED") && !again.contains("IGNORED-SEED"),
            "SNC_CACHE=0 must not consult the persisted probe: {id}"
        );
        assert_eq!(
            seed.as_deref(),
            Some(b"IGNORED-SEED\nIGNORED".as_slice()),
            "SNC_CACHE=0 must not write probes"
        );
        assert_eq!(id, again);
    }

    fn rt(bytes: &[u8], triple: &str, opt: &str, cov: bool, g: bool, fs: bool, pt: bool) -> String {
        runtime_fingerprint(bytes, "clang-probe-nonexistent-xyz", triple, opt, cov, g, fs, pt)
    }

    #[test]
    fn fingerprint_ignores_volatile_file_id() {
        let a = vec![SourceFile::new(0, "main.sn".to_string(), "fn main() { print(1) }\n".to_string())];
        let b = vec![SourceFile::new(7, "main.sn".to_string(), "fn main() { print(1) }\n".to_string())];
        let fa = fingerprint(&a, "x86_64-unknown-linux-gnu", "0", &[], false, "clang", b"rt");
        let fb = fingerprint(&b, "x86_64-unknown-linux-gnu", "0", &[], false, "clang", b"rt");
        assert_eq!(fa, fb, "cache fingerprint must not depend on DFS file id");
    }
}
