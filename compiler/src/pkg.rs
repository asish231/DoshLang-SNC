use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Default)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub deps: Vec<(String, DepSpec)>,
}

#[derive(Clone, Debug)]
pub enum DepSpec {
    Version(String),
    Path(PathBuf),
    Registry { url: String, version: String },
}

#[derive(Clone, Debug)]
pub struct LockEntry {
    pub name: String,
    pub version: String,
    pub source: String,
    pub path: Option<String>,
    pub registry: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Lockfile {
    pub packages: Vec<LockEntry>,
}

pub fn find_manifest(start: &Path) -> Option<PathBuf> {
    let mut cur = start.to_path_buf();
    if cur.is_file() {
        cur = cur.parent().unwrap_or(Path::new(".")).to_path_buf();
    }
    loop {
        let cand = cur.join("sn.toml");
        if cand.exists() {
            return Some(cand);
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn parse_manifest(src: &str) -> Result<Manifest, String> {
    let mut m = Manifest::default();
    let mut section = String::new();
    for raw in src.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(name) = rest.strip_suffix(']') {
                section = name.trim().to_string();
                continue;
            }
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let v = v.trim();
        if section.is_empty() {
            match k {
                "name" => m.name = unquote(v),
                "version" => m.version = unquote(v),
                _ => {}
            }
        } else if section == "deps" {
            if let Some(path) = parse_path_table(v) {
                m.deps.push((k.to_string(), DepSpec::Path(path)));
            } else if let Some(reg) = parse_registry_table(v) {
                m.deps.push((k.to_string(), reg));
            } else {
                m.deps.push((k.to_string(), DepSpec::Version(unquote(v))));
            }
        }
    }
    if m.name.is_empty() {
        return Err("sn.toml is missing name".into());
    }
    if m.version.is_empty() {
        m.version = "0.0.0".into();
    }
    Ok(m)
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if let Some(s) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        s.to_string()
    } else {
        v.to_string()
    }
}

fn parse_registry_table(v: &str) -> Option<DepSpec> {
    let v = v.trim();
    if !v.starts_with('{') || !v.contains("registry") {
        return None;
    }
    let url = extract_table_field(v, "registry")?;
    let version = extract_table_field(v, "version").unwrap_or_else(|| "0.1.0".into());
    Some(DepSpec::Registry { url, version })
}

fn extract_table_field(v: &str, key: &str) -> Option<String> {
    // Match `key = "..."` or `key = '...'` inside a `{ ... }` table.
    let pat = format!("{key}");
    let bytes = v.as_bytes();
    let mut i = 0;
    while i + pat.len() <= v.len() {
        if v[i..].starts_with(&pat) {
            let before_ok = i == 0
                || bytes[i - 1].is_ascii_whitespace()
                || bytes[i - 1] == b'{'
                || bytes[i - 1] == b',';
            let after = i + pat.len();
            let after_ok = after < v.len()
                && (bytes[after].is_ascii_whitespace() || bytes[after] == b'=');
            if before_ok && after_ok {
                let rest = v[after..].trim_start();
                let rest = rest.strip_prefix('=')?.trim_start();
                if let Some(rest) = rest.strip_prefix('"') {
                    let end = rest.find('"')?;
                    return Some(rest[..end].to_string());
                }
                // Unquoted until comma or }
                let end = rest
                    .find([',', '}'])
                    .unwrap_or(rest.len());
                let s = rest[..end].trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_path_table(v: &str) -> Option<PathBuf> {
    let v = v.trim();
    if !v.starts_with('{') {
        return None;
    }
    if let Some(i) = v.find("path") {
        let rest = &v[i + 4..];
        let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
        let s = unquote(rest.trim_end_matches('}').trim().trim_end_matches(','));
        if s.is_empty() {
            return None;
        }
        return Some(PathBuf::from(s));
    }
    None
}

pub fn load_manifest(path: &Path) -> Result<Manifest, String> {
    let src = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_manifest(&src)
}

pub fn write_manifest(path: &Path, m: &Manifest) -> Result<(), String> {
    let mut s = format!("name = \"{}\"\nversion = \"{}\"\n", m.name, m.version);
    if !m.deps.is_empty() {
        s.push_str("\n[deps]\n");
        for (name, spec) in &m.deps {
            match spec {
                DepSpec::Version(v) => s.push_str(&format!("{name} = \"{v}\"\n")),
                DepSpec::Path(p) => {
                    s.push_str(&format!("{name} = {{ path = \"{}\" }}\n", p.display()))
                }
                DepSpec::Registry { url, version } => {
                    s.push_str(&format!(
                        "{name} = {{ registry = \"{url}\", version = \"{version}\" }}\n"
                    ))
                }
            }
        }
    }
    fs::write(path, s).map_err(|e| e.to_string())
}

/// Resolve a dependency's recorded version (semver-ish string from sn.toml or registry).
pub fn resolve_dep_version(root: &Path, _name: &str, spec: &DepSpec) -> String {
    match spec {
        DepSpec::Version(v) => v.clone(),
        DepSpec::Registry { version, .. } => version.clone(),
        DepSpec::Path(p) => {
            let abs = if p.is_absolute() {
                p.clone()
            } else {
                root.join(p)
            };
            let man = abs.join("sn.toml");
            if man.exists() {
                if let Ok(m) = load_manifest(&man) {
                    if !m.version.is_empty() {
                        return m.version;
                    }
                }
            }
            "0.0.0".into()
        }
    }
}

pub fn lockfile_path(dir: &Path) -> PathBuf {
    dir.join("sn.lock.toml")
}

pub fn write_lockfile(dir: &Path, m: &Manifest) -> Result<PathBuf, String> {
    let root = find_manifest(dir)
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| dir.to_path_buf());
    let mut lock = Lockfile::default();
    lock.packages.push(LockEntry {
        name: m.name.clone(),
        version: m.version.clone(),
        source: "root".into(),
        path: Some(".".into()),
        registry: None,
    });
    for (name, spec) in &m.deps {
        let version = resolve_dep_version(&root, name, spec);
        let entry = match spec {
            DepSpec::Version(v) => LockEntry {
                name: name.clone(),
                version: v.clone(),
                source: "version".into(),
                path: None,
                registry: None,
            },
            DepSpec::Path(p) => LockEntry {
                name: name.clone(),
                version,
                source: "path".into(),
                path: Some(p.display().to_string()),
                registry: None,
            },
            DepSpec::Registry { url, version } => LockEntry {
                name: name.clone(),
                version: version.clone(),
                source: "registry".into(),
                path: Some(format!("packages/{name}")),
                registry: Some(url.clone()),
            },
        };
        lock.packages.push(entry);
    }
    let path = lockfile_path(&root);
    fs::write(&path, render_lockfile(&lock)).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn render_lockfile(lock: &Lockfile) -> String {
    let mut s = String::from("# Auto-generated by snc pkg. Do not edit by hand.\n");
    s.push_str("# Commit this file to pin dependency versions.\n\n");
    for p in &lock.packages {
        s.push_str("[[package]]\n");
        s.push_str(&format!("name = \"{}\"\n", p.name));
        s.push_str(&format!("version = \"{}\"\n", p.version));
        s.push_str(&format!("source = \"{}\"\n", p.source));
        if let Some(path) = &p.path {
            s.push_str(&format!("path = \"{path}\"\n"));
        }
        if let Some(reg) = &p.registry {
            s.push_str(&format!("registry = \"{reg}\"\n"));
        }
        s.push('\n');
    }
    s
}

pub fn parse_lockfile(src: &str) -> Lockfile {
    let mut lock = Lockfile::default();
    let mut cur: Option<LockEntry> = None;
    let flush = |cur: &mut Option<LockEntry>, lock: &mut Lockfile| {
        if let Some(e) = cur.take() {
            if !e.name.is_empty() {
                lock.packages.push(e);
            }
        }
    };
    for raw in src.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[package]]" {
            flush(&mut cur, &mut lock);
            cur = Some(LockEntry {
                name: String::new(),
                version: "0.0.0".into(),
                source: String::new(),
                path: None,
                registry: None,
            });
            continue;
        }
        let Some(entry) = cur.as_mut() else {
            continue;
        };
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let v = unquote(v.trim());
        match k {
            "name" => entry.name = v,
            "version" => entry.version = v,
            "source" => entry.source = v,
            "path" => entry.path = Some(v),
            "registry" => entry.registry = Some(v),
            _ => {}
        }
    }
    flush(&mut cur, &mut lock);
    lock
}

pub fn repo_root() -> PathBuf {
    // Release archives keep stdlib/ next to the snc binary, so look there
    // first: walk up from the running executable for a dir containing it.
    // Dev checkouts resolve the same way (…/compiler/target/release/snc
    // walks up to the repo root), then fall back to the build-time path.
    let mut dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    for _ in 0..6 {
        let d = match dir {
            Some(d) => d,
            None => break,
        };
        if d.join("stdlib").exists() {
            return d;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf()
}

pub fn package_search_roots(from_dir: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    roots.push(from_dir.to_path_buf());
    roots.push(from_dir.join("packages"));
    if let Some(man) = find_manifest(from_dir) {
        if let Some(parent) = man.parent() {
            roots.push(parent.to_path_buf());
            roots.push(parent.join("packages"));
            if let Ok(m) = load_manifest(&man) {
                for (_, spec) in &m.deps {
                    if let DepSpec::Path(p) = spec {
                        let abs = if p.is_absolute() {
                            p.clone()
                        } else {
                            parent.join(p)
                        };
                        roots.push(abs);
                    }
                }
            }
        }
    }
    let repo = repo_root();
    roots.push(repo.join("stdlib"));
    roots.push(repo.join("packages"));
    roots.push(PathBuf::from("stdlib"));
    roots.push(PathBuf::from("packages"));
    roots
}

pub fn resolve_use_path(path: &[String], from_dir: &Path, importer: &Path) -> Option<PathBuf> {
    let rel = path.join("/") + ".sn";
    let dotted = path.join(".") + ".sn";
    let mut cands = vec![
        from_dir.join(&rel),
        from_dir.join(&dotted),
        importer.parent().unwrap_or(from_dir).join(&rel),
    ];
    if path.len() >= 2 {
        let pkg = &path[0];
        let rest = path[1..].join("/") + ".sn";
        cands.push(from_dir.join("packages").join(pkg).join(&rest));
        cands.push(from_dir.join(pkg).join(&rest));
    }
    for root in package_search_roots(from_dir) {
        cands.push(root.join(&rel));
        cands.push(root.join(&dotted));
        if path.len() >= 2 {
            cands.push(root.join(&path[0]).join(path[1..].join("/") + ".sn"));
        }
        if path.len() == 1 {
            cands.push(root.join(format!("{}.sn", path[0])));
            cands.push(root.join(&path[0]).join("lib.sn"));
            cands.push(root.join(&path[0]).join("mod.sn"));
        }
    }
    cands.into_iter().find(|p| p.exists())
}

pub fn cmd_init(dir: &Path, name: Option<&str>) -> Result<String, String> {
    let path = dir.join("sn.toml");
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    let name = name
        .map(|s| s.to_string())
        .or_else(|| {
            dir.file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "app".into());
    let m = Manifest {
        name: name.clone(),
        version: "0.1.0".into(),
        deps: vec![],
    };
    write_manifest(&path, &m)?;
    let lock = write_lockfile(dir, &m)?;
    let main = dir.join("main.sn");
    if !main.exists() {
        fs::write(
            &main,
            "fn main() {\n    print(\"hello from {name}\")\n}\n".replace("{name}", &name),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(format!("wrote {} and {}", path.display(), lock.display()))
}

pub fn cmd_add(
    dir: &Path,
    name: &str,
    path: Option<&Path>,
    registry: Option<&str>,
    version: Option<&str>,
    insecure: bool,
) -> Result<String, String> {
    let man_path = find_manifest(dir).unwrap_or_else(|| dir.join("sn.toml"));
    let root = man_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dir.to_path_buf());
    let mut m = if man_path.exists() {
        load_manifest(&man_path)?
    } else {
        Manifest {
            name: dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("app")
                .into(),
            version: "0.1.0".into(),
            deps: vec![],
        }
    };
    if m.deps.iter().any(|(n, _)| n == name) {
        let _ = write_lockfile(&root, &m)?;
        return Ok(format!("{name} already in sn.toml"));
    }
    let spec = if let Some(reg) = registry {
        let dest = root.join("packages").join(name);
        let ver = version.unwrap_or("0.1.0");
        let resolved = fetch_registry_package(reg, name, ver, &dest, insecure)?;
        DepSpec::Registry {
            url: reg.to_string(),
            version: resolved,
        }
    } else if let Some(p) = path {
        DepSpec::Path(p.to_path_buf())
    } else {
        let local = root.join("packages").join(name);
        let std = repo_root().join("stdlib").join(name);
        let pkg = repo_root().join("packages").join(name);
        if local.exists() {
            DepSpec::Path(PathBuf::from(format!("packages/{name}")))
        } else if pkg.exists() {
            let rel = if pkg.starts_with(&root) {
                PathBuf::from(format!("packages/{name}"))
            } else {
                pkg.clone()
            };
            DepSpec::Path(rel)
        } else if std.exists() || name == "std" {
            DepSpec::Version(version.unwrap_or("0.2.0").into())
        } else {
            return Err(format!(
                "cannot find package '{name}' in packages/ or stdlib/; pass --path or --registry"
            ));
        }
    };
    // Normalize recorded version for path deps from their sn.toml.
    let spec = match &spec {
        DepSpec::Path(p) => {
            let ver = resolve_dep_version(&root, name, &spec);
            let _ = ver; // version lives in lockfile; path dep stays path
            DepSpec::Path(p.clone())
        }
        other => other.clone(),
    };
    m.deps.push((name.to_string(), spec));
    write_manifest(&man_path, &m)?;
    let lock = write_lockfile(&root, &m)?;
    Ok(format!(
        "added {name} to {} (lockfile {})",
        man_path.display(),
        lock.display()
    ))
}

// ---------------------------------------------------------------------------
// Supply-chain hardening (THREAT_MODEL.md §5 "Supply chain (registry mode)"
// and §7.2). Registry fetches used to download a .tar.gz with no checksum and
// extract it sight-unseen, while SN_HTTP_INSECURE=1 silently turned TLS
// verification off — a MITM code-execution path into every downstream build.
// The helpers below are pure so the guards are unit-testable; the network
// path itself shells out to curl/tar exactly as before, but now verifies.
// ---------------------------------------------------------------------------

/// Lowercase-hex SHA-256 of `bytes` (the digest format index.json carries).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Verify downloaded archive bytes against the registry-declared digest.
/// Refuses on a malformed digest or a mismatch, naming both digests so the
/// operator can see whether the bytes or the index are wrong.
fn verify_package_digest(bytes: &[u8], expected: &str) -> Result<(), String> {
    let expected = expected.trim().to_ascii_lowercase();
    let expected = expected.strip_prefix("sha256:").unwrap_or(&expected);
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "registry index.json declares an invalid sha256 digest ({expected:?}); \
             expected 64 hex characters — refusing unverified archive"
        ));
    }
    let actual = sha256_hex(bytes);
    if actual != expected {
        return Err(format!(
            "sha256 mismatch for downloaded package archive: registry index.json \
             says {expected}, but the downloaded bytes hash to {actual} — the archive \
             is tampered or the index is stale; refusing to extract"
        ));
    }
    Ok(())
}

/// True for paths that name a location outside any directory: absolute
/// POSIX (`/x`) or Windows (`\x`) paths, and Windows drive letters
/// (`C:/evil`, `C:\evil`).
fn path_is_absolute(p: &str) -> bool {
    p.starts_with('/')
        || p.starts_with('\\')
        || (p.len() >= 2 && p.as_bytes()[1] == b':' && p.as_bytes()[0].is_ascii_alphabetic())
}

/// True when a tar member name would extract outside the destination:
/// an absolute path or any `..` path segment (checked across both
/// separators).
fn tar_member_name_escapes(name: &str) -> bool {
    path_is_absolute(name) || name.split(['/', '\\']).any(|seg| seg == "..")
}

/// True when a symlink member `member -> target` points outside the
/// extraction root once followed: an absolute target, or a relative target
/// with more `..` segments than the member's directory depth. (A `..` in a
/// *target* is legitimate while it stays inside the archive — only member
/// *names* refuse `..` outright.)
fn symlink_target_escapes(member: &str, target: &str) -> bool {
    let target = target.trim();
    if path_is_absolute(target) {
        return true;
    }
    let mut depth: Vec<&str> = member.rsplit(['/', '\\']).skip(1).collect();
    depth.reverse(); // path segments of the member's directory, in order
    for seg in target.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                if depth.pop().is_none() {
                    return true; // popped past the destination root
                }
            }
            _ => depth.push(seg),
        }
    }
    false
}

/// Pure validator over a normalized tar listing: each entry is a member
/// name, or `name -> target` when the member is a symlink. Ok(()) means
/// every member extracts inside the destination directory; Err names the
/// first offending member. This is the path-traversal guard run before
/// `tar -xzf`.
fn archive_members_safe(listing: &[String]) -> Result<(), String> {
    for entry in listing {
        if let Some((name, target)) = entry.split_once(" -> ") {
            if tar_member_name_escapes(name) {
                return Err(format!(
                    "archive member {name:?} is an absolute path or contains a '..' \
                     segment — refusing to extract"
                ));
            }
            if symlink_target_escapes(name, target) {
                return Err(format!(
                    "archive member {name:?} is a symlink to {target:?}, which escapes \
                     the destination directory — refusing to extract"
                ));
            }
        } else if tar_member_name_escapes(entry) {
            return Err(format!(
                "archive member {entry:?} is an absolute path or contains a '..' \
                 segment — refusing to extract"
            ));
        }
    }
    Ok(())
}

/// List the archive for [`archive_members_safe`]: exact member names from
/// `tar -tzf`, zipped with the `tar -tvzf` verbose listing to pick up symlink
/// targets (`name -> target`). Any disagreement between the two listings
/// refuses extraction — the guard must fail closed, not open.
fn tar_listing(archive: &Path) -> Result<Vec<String>, String> {
    let run_tar = |args: [&str; 2]| -> Result<Vec<String>, String> {
        let out = Command::new("tar")
            .args(args)
            .output()
            .map_err(|e| format!("tar {} failed: {e}", args[0]))?;
        if !out.status.success() {
            return Err(format!(
                "cannot list archive {}: {}",
                archive.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.to_string())
            .collect())
    };
    let names = run_tar(["-tzf", archive.to_str().unwrap_or_default()])?;
    let verbose = run_tar(["-tvzf", archive.to_str().unwrap_or_default()])?;
    if names.len() != verbose.len() {
        return Err(format!(
            "cannot verify archive {}: tar -tzf listed {} members but tar -tvzf \
             listed {} — refusing to extract",
            archive.display(),
            names.len(),
            verbose.len()
        ));
    }
    let mut listing = Vec::with_capacity(names.len());
    for (name, verb) in names.iter().zip(&verbose) {
        match verb.split_once(" -> ") {
            Some((meta, target)) => {
                // The member name must terminate the verbose entry's metadata
                // prefix; otherwise the correlation is unproven — refuse.
                if !meta.ends_with(name.as_str()) {
                    return Err(format!(
                        "cannot verify archive member {name:?} against tar's verbose \
                         listing — refusing to extract"
                    ));
                }
                listing.push(format!("{name} -> {target}"));
            }
            None => listing.push(name.clone()),
        }
    }
    Ok(listing)
}

fn fetch_registry_package(
    registry: &str,
    name: &str,
    want_version: &str,
    dest: &Path,
    insecure: bool,
) -> Result<String, String> {
    if insecure {
        eprintln!(
            "WARNING: --insecure disables TLS verification; do not use with \
             registries you do not control"
        );
    }
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|e| format!("cannot clear {}: {e}", dest.display()))?;
    }
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let index_url = format!("{}/index.json", registry.trim_end_matches('/'));
    let index = http_get_text(&index_url, insecure)?;
    let (url, version, digest) = resolve_registry_entry(&index, registry, name, want_version)?;
    let archive = dest
        .parent()
        .unwrap_or(dest)
        .join(format!("{name}-{version}.tar.gz"));
    http_download(&url, &archive, insecure)?;
    // Supply-chain guard 1: verify the downloaded bytes against the digest
    // the registry declared in index.json before doing anything with them.
    let refuse = |msg: String| -> Result<String, String> {
        let _ = fs::remove_file(&archive);
        let _ = fs::remove_dir_all(dest);
        Err(msg)
    };
    let bytes = match fs::read(&archive) {
        Ok(b) => b,
        Err(e) => {
            return refuse(format!(
                "cannot read downloaded archive {}: {e}",
                archive.display()
            ))
        }
    };
    if let Err(msg) = verify_package_digest(&bytes, &digest) {
        return refuse(msg);
    }
    // Supply-chain guard 2: refuse to extract archives whose members would
    // write outside dest (absolute paths, `..` segments, escaping symlinks).
    let listing = match tar_listing(&archive) {
        Ok(l) => l,
        Err(e) => return refuse(format!("refusing to extract package '{name}': {e}")),
    };
    if let Err(msg) = archive_members_safe(&listing) {
        return refuse(format!(
            "refusing to extract package '{name}' from {url}: {msg}"
        ));
    }
    let status = Command::new("tar")
        .args([
            "-xzf",
            archive.to_str().unwrap(),
            "-C",
            dest.to_str().unwrap(),
        ])
        .status()
        .map_err(|e| format!("tar failed: {e}"))?;
    let _ = fs::remove_file(&archive);
    if !status.success() {
        let _ = fs::remove_dir_all(dest);
        return Err(format!(
            "failed to extract package '{name}' from {url}: tar exited with error (refusing to write stub lib.sn)"
        ));
    }
    // If tarball had a single top-level dir, flatten one level when needed.
    flatten_single_dir(dest)?;
    // Prefer version from extracted sn.toml when present.
    let man = dest.join("sn.toml");
    if man.exists() {
        if let Ok(m) = load_manifest(&man) {
            if !m.version.is_empty() {
                return Ok(m.version);
            }
        }
    }
    Ok(version)
}

fn flatten_single_dir(dest: &Path) -> Result<(), String> {
    let entries: Vec<_> = fs::read_dir(dest)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .collect();
    if entries.len() != 1 {
        return Ok(());
    }
    let only = &entries[0];
    if !only.file_type().map(|t| t.is_dir()).unwrap_or(false) {
        return Ok(());
    }
    let inner = only.path();
    let tmp = dest.parent().unwrap_or(dest).join(format!(
        ".sn-extract-{}",
        dest.file_name().and_then(|s| s.to_str()).unwrap_or("pkg")
    ));
    if tmp.exists() {
        fs::remove_dir_all(&tmp).ok();
    }
    fs::rename(&inner, &tmp).map_err(|e| e.to_string())?;
    // Move children up.
    for ent in fs::read_dir(&tmp).map_err(|e| e.to_string())? {
        let ent = ent.map_err(|e| e.to_string())?;
        let to = dest.join(ent.file_name());
        fs::rename(ent.path(), to).map_err(|e| e.to_string())?;
    }
    let _ = fs::remove_dir_all(&tmp);
    Ok(())
}

/// Resolve `name` against the registry index. Returns the archive URL, the
/// version, and the **required** sha256 digest the downloaded bytes must
/// match. Both a missing index entry and a missing digest refuse the fetch:
/// an unverified download is a MITM code-execution path (THREAT_MODEL.md §5).
/// This is an intentional breaking change for registries — every index.json
/// entry must now carry a "sha256" field.
fn resolve_registry_entry(
    index: &str,
    registry: &str,
    name: &str,
    want_version: &str,
) -> Result<(String, String, String), String> {
    let tarball_key = format!("\"{name}\"");
    if !index.contains(&tarball_key) {
        return Err(format!(
            "registry index.json has no entry for package '{name}' (with its sha256 \
             digest) — refusing unverified fetch"
        ));
    }
    let snippet = index.split(&tarball_key).nth(1).unwrap_or("");
    let version =
        extract_json_string_field(snippet, "version").unwrap_or_else(|| want_version.into());
    let url = extract_json_string_field(snippet, "url")
        .or_else(|| extract_json_string_field(snippet, "tarball"))
        .unwrap_or_else(|| {
            format!(
                "{}/packages/{name}-{version}.tar.gz",
                registry.trim_end_matches('/')
            )
        });
    let Some(digest) = extract_json_string_field(snippet, "sha256") else {
        return Err(format!(
            "registry index.json entry for '{name}' is missing the required \"sha256\" \
             digest — refusing unverified download of {url} (registries must list \
             every package with a sha256; this is an intentional format change)"
        ));
    };
    if want_version != "*"
        && want_version != "latest"
        && version != want_version
        && !version_satisfies(&version, want_version)
    {
        // Still allow fetch if index only lists one version; warn via Err only on hard mismatch
        // when URL explicitly pinned differently — soft accept listed version.
        let _ = want_version;
    }
    Ok((url, version, digest))
}

/// Very small semver-ish check: exact match, or `^1.2` / `~1.2.3` / `>=1.0.0` prefixes.
fn version_satisfies(have: &str, want: &str) -> bool {
    if want.is_empty() || want == "*" || want == "latest" || have == want {
        return true;
    }
    if let Some(req) = want.strip_prefix('^') {
        let (hm, _) = semver_major_minor(have);
        let (wm, _) = semver_major_minor(req);
        return hm == wm;
    }
    if let Some(req) = want.strip_prefix('~') {
        let (hm, hmi) = semver_major_minor(have);
        let (wm, wmi) = semver_major_minor(req);
        return hm == wm && hmi == wmi;
    }
    if let Some(req) = want.strip_prefix(">=") {
        return semver_cmp(have, req.trim()) >= 0;
    }
    false
}

fn semver_major_minor(v: &str) -> (u64, u64) {
    let mut parts = v.trim().split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor)
}

fn semver_cmp(a: &str, b: &str) -> i32 {
    let pa: Vec<u64> = a.split('.').filter_map(|s| s.parse().ok()).collect();
    let pb: Vec<u64> = b.split('.').filter_map(|s| s.parse().ok()).collect();
    for i in 0..3 {
        let x = *pa.get(i).unwrap_or(&0);
        let y = *pb.get(i).unwrap_or(&0);
        if x < y {
            return -1;
        }
        if x > y {
            return 1;
        }
    }
    0
}

// TLS verification is on by default and can only be disabled by the explicit
// `--insecure` CLI flag threaded down here — the old SN_HTTP_INSECURE env
// var silently weakened every fetch and is no longer read (THREAT_MODEL.md
// §7.2: refuse env-triggered TLS-off outside an explicit flag).
fn curl_base_args(insecure: bool) -> Vec<String> {
    let mut args = vec!["-sS".into(), "-L".into()];
    if insecure {
        args.push("-k".into());
    }
    args
}

fn http_get_text(url: &str, insecure: bool) -> Result<String, String> {
    let mut args = curl_base_args(insecure);
    args.push(url.to_string());
    let out = Command::new("curl")
        .args(&args)
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "fetch failed ({url}): {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into())
}

fn http_download(url: &str, dest: &Path, insecure: bool) -> Result<(), String> {
    let mut args = curl_base_args(insecure);
    args.push("-o".into());
    args.push(dest.to_str().unwrap().into());
    args.push(url.to_string());
    let status = Command::new("curl")
        .args(&args)
        .status()
        .map_err(|e| format!("curl: {e}"))?;
    if !status.success() {
        return Err(format!("download failed: {url}"));
    }
    Ok(())
}

fn extract_json_string_field(s: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let i = s.find(&pat)?;
    let rest = &s[i + pat.len()..];
    let rest = rest.trim_start_matches(|c: char| c == ':' || c.is_whitespace());
    if let Some(rest) = rest.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].to_string());
        }
    }
    None
}

pub fn cmd_list(dir: &Path) -> Result<String, String> {
    let Some(man_path) = find_manifest(dir) else {
        return Ok("no sn.toml found".into());
    };
    let m = load_manifest(&man_path)?;
    let root = man_path.parent().unwrap_or(dir);
    let mut out = format!("{} {} ({})\n", m.name, m.version, man_path.display());
    if m.deps.is_empty() {
        out.push_str("deps: (none)\n");
    } else {
        out.push_str("deps:\n");
        for (n, s) in &m.deps {
            let ver = resolve_dep_version(root, n, s);
            match s {
                DepSpec::Version(v) => out.push_str(&format!("  {n} = {v}\n")),
                DepSpec::Path(p) => {
                    out.push_str(&format!("  {n} = path {} @ {ver}\n", p.display()))
                }
                DepSpec::Registry { url, version } => {
                    out.push_str(&format!(
                        "  {n} = {{ registry = \"{url}\", version = \"{version}\" }}\n"
                    ))
                }
            }
        }
    }
    let lock = lockfile_path(root);
    if lock.exists() {
        out.push_str(&format!("lockfile: {}\n", lock.display()));
    }
    Ok(out)
}

pub fn cmd_build_prepare(dir: &Path, insecure: bool) -> Result<(PathBuf, Manifest), String> {
    let man_path = find_manifest(dir).ok_or_else(|| "no sn.toml found".to_string())?;
    let root = man_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dir.to_path_buf());
    let m = load_manifest(&man_path)?;
    // Ensure registry deps are present.
    for (name, spec) in &m.deps {
        if let DepSpec::Registry { url, version } = spec {
            let dest = root.join("packages").join(name);
            if !dest.exists() {
                fetch_registry_package(url, name, version, &dest, insecure)?;
            }
        }
    }
    let lock = write_lockfile(&root, &m)?;
    let _ = lock;
    Ok((root, m))
}

/// Pack current package as `.tar.gz` into `dist/` (or `packages/dist/`).
pub fn cmd_publish(dir: &Path, out_dir: Option<&Path>) -> Result<String, String> {
    let man_path = find_manifest(dir).ok_or_else(|| "no sn.toml found; run snc pkg init".to_string())?;
    let root = man_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dir.to_path_buf());
    let m = load_manifest(&man_path)?;
    let dist = out_dir
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| {
            if root.join("packages").is_dir() && root.file_name().and_then(|s| s.to_str()) != Some("packages")
            {
                // Prefer packages/dist when publishing from a monorepo packages/<name>
                if root
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    == Some("packages")
                {
                    root.parent().unwrap().join("dist")
                } else {
                    root.join("dist")
                }
            } else {
                root.join("dist")
            }
        });
    fs::create_dir_all(&dist).map_err(|e| e.to_string())?;
    let archive_name = format!("{}-{}.tar.gz", m.name, m.version);
    let archive = dist.join(&archive_name);

    // Collect sources: sn.toml + *.sn (non-recursive top + one level).
    let mut files: Vec<PathBuf> = vec![PathBuf::from("sn.toml")];
    collect_sn_files(&root, &root, &mut files)?;
    if files.len() == 1 {
        return Err("no .sn source files found to publish".into());
    }

    // tar from package root so archive paths are relative.
    let mut args = vec![
        "-czf".to_string(),
        archive.to_str().unwrap().to_string(),
    ];
    for f in &files {
        args.push(f.to_str().unwrap().to_string());
    }
    let status = Command::new("tar")
        .args(&args)
        .current_dir(&root)
        .status()
        .map_err(|e| format!("tar: {e}"))?;
    if !status.success() {
        return Err(format!("tar failed creating {}", archive.display()));
    }
    let _ = write_lockfile(&root, &m);
    // Registries must now list a sha256 per package (fetch refuses without
    // it), so print the digest of the archive we just created.
    let digest = fs::read(&archive)
        .map(|bytes| sha256_hex(&bytes))
        .map_err(|e| format!("cannot read {} to hash it: {e}", archive.display()))?;
    Ok(format!(
        "published {} -> {}\narchive sha256: {digest}\nList this digest as the \
         \"sha256\" field for {name} in index.json — snc refuses to install \
         archives whose digest is missing or mismatched.\nServe with a static \
         host: put this file at packages/{} and list it in index.json (see \
         docs/PACKAGES.md)",
        m.name,
        archive.display(),
        archive_name,
        name = m.name
    ))
}

fn collect_sn_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for ent in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let ent = ent.map_err(|e| e.to_string())?;
        let path = ent.path();
        let name = ent.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "dist" || name == "target" || name == "packages" {
            continue;
        }
        if path.is_dir() {
            // one extra level only (avoid huge trees)
            if dir == root {
                collect_sn_files(root, &path, out)?;
            }
            continue;
        }
        if name.ends_with(".sn") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_path_buf();
            out.push(rel);
        }
    }
    Ok(())
}

pub fn default_build_input(dir: &Path) -> Result<PathBuf, String> {
    for cand in ["main.sn", "src/main.sn"] {
        let p = dir.join(cand);
        if p.exists() {
            return Ok(p);
        }
    }
    Err("no main.sn or src/main.sn found; pass a file to snc".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockfile_roundtrip() {
        let lock = Lockfile {
            packages: vec![
                LockEntry {
                    name: "app".into(),
                    version: "0.1.0".into(),
                    source: "root".into(),
                    path: Some(".".into()),
                    registry: None,
                },
                LockEntry {
                    name: "mylib".into(),
                    version: "0.1.0".into(),
                    source: "path".into(),
                    path: Some("packages/mylib".into()),
                    registry: None,
                },
            ],
        };
        let rendered = render_lockfile(&lock);
        let parsed = parse_lockfile(&rendered);
        assert_eq!(parsed.packages.len(), 2);
        assert_eq!(parsed.packages[1].name, "mylib");
        assert_eq!(parsed.packages[1].version, "0.1.0");
        assert_eq!(parsed.packages[1].source, "path");
    }

    #[test]
    fn semver_helpers() {
        assert!(version_satisfies("1.2.3", "1.2.3"));
        assert!(version_satisfies("1.9.0", "^1.0.0"));
        assert!(!version_satisfies("2.0.0", "^1.0.0"));
        assert!(version_satisfies("1.2.9", "~1.2.0"));
        assert!(version_satisfies("1.5.0", ">=1.2.0"));
        assert_eq!(semver_cmp("1.0.0", "1.0.1"), -1);
    }

    #[test]
    fn parse_registry_dep() {
        let m = parse_manifest(
            r#"
name = "app"
version = "0.1.0"

[deps]
foo = { registry = "https://example.com/sn", version = "1.2.3" }
"#,
        )
        .unwrap();
        match &m.deps[0].1 {
            DepSpec::Registry { url, version } => {
                assert_eq!(url, "https://example.com/sn");
                assert_eq!(version, "1.2.3");
            }
            _ => panic!("expected registry dep"),
        }
    }

    // ---- Supply-chain hardening (THREAT_MODEL.md §5/§7.2) ----

    /// FIPS 180-4 test vectors, hard-coded so the digest helper is checked
    /// against the standard rather than against itself.
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn sha256_matches_fips_vectors() {
        assert_eq!(sha256_hex(b"abc"), ABC_SHA256);
        assert_eq!(sha256_hex(b""), EMPTY_SHA256);
    }

    #[test]
    fn digest_verify_accepts_correct_digest() {
        assert!(verify_package_digest(b"abc", ABC_SHA256).is_ok());
        // Tolerated formatting: whitespace, uppercase hex, `sha256:` prefix.
        assert!(verify_package_digest(b"abc", &format!("  {ABC_SHA256}  ")).is_ok());
        assert!(verify_package_digest(b"abc", &ABC_SHA256.to_uppercase()).is_ok());
        assert!(verify_package_digest(b"abc", &format!("sha256:{ABC_SHA256}")).is_ok());
    }

    #[test]
    fn digest_verify_refuses_tampered_bytes() {
        // One flipped byte must fail, and the error must name BOTH digests.
        let err = verify_package_digest(b"abd", ABC_SHA256).unwrap_err();
        assert!(
            err.contains(ABC_SHA256),
            "must name the registry digest: {err}"
        );
        assert!(
            err.contains(&sha256_hex(b"abd")),
            "must name the computed digest: {err}"
        );
        // Non-empty content that is not what the index declared:
        assert!(verify_package_digest(b"evil payload", ABC_SHA256).is_err());
    }

    #[test]
    fn digest_verify_refuses_invalid_digest_format() {
        assert!(verify_package_digest(b"abc", "").is_err());
        assert!(verify_package_digest(b"abc", "not-a-digest").is_err());
        // 63 hex chars — one short — must not pass.
        assert!(verify_package_digest(b"abc", &ABC_SHA256[..63]).is_err());
        // 64 non-hex chars must not pass either.
        assert!(verify_package_digest(b"abc", &"z".repeat(64)).is_err());
    }

    #[test]
    fn registry_entry_requires_sha256() {
        let index =
            r#"{"mylib": {"version": "0.1.0", "url": "https://r.example/mylib-0.1.0.tar.gz"}}"#;
        // Listed entry without a digest: refuse.
        let err = resolve_registry_entry(index, "https://r.example", "mylib", "0.1.0").unwrap_err();
        assert!(
            err.contains("sha256"),
            "must name the missing digest: {err}"
        );
        assert!(err.contains("mylib"), "must name the package: {err}");
        // Package not listed at all: no digest exists, refuse.
        let err = resolve_registry_entry(index, "https://r.example", "other", "2.0.0").unwrap_err();
        assert!(err.contains("other"), "must name the package: {err}");
        assert!(err.contains("refusing"), "must say it refuses: {err}");
    }

    #[test]
    fn registry_entry_returns_declared_digest() {
        let index = r#"{"mylib": {"version": "0.1.0", "url": "https://r.example/mylib-0.1.0.tar.gz", "sha256": "abcd0123"}}"#;
        let (url, version, digest) =
            resolve_registry_entry(index, "https://r.example", "mylib", "0.1.0").unwrap();
        assert_eq!(url, "https://r.example/mylib-0.1.0.tar.gz");
        assert_eq!(version, "0.1.0");
        assert_eq!(digest, "abcd0123");
    }

    #[test]
    fn archive_listing_clean_passes() {
        let listing = vec![
            "sn.toml".to_string(),
            "lib.sn".to_string(),
            "src/mod.sn".to_string(),
            "dir with space/file.sn".to_string(),
            "notes..txt".to_string(), // '..' as a substring, not a segment
            "a/safe-link -> ../b".to_string(), // resolves inside dest (a/.. = root)
            "nested/pkg -> ./local".to_string(),
        ];
        assert!(archive_members_safe(&listing).is_ok());
        // An empty archive (no members) is trivially safe.
        assert!(archive_members_safe(&[]).is_ok());
    }

    #[test]
    fn archive_listing_refuses_absolute_members() {
        let err = archive_members_safe(&["/etc/passwd".to_string()]).unwrap_err();
        assert!(err.contains("/etc/passwd"), "{err}");
        assert!(err.contains("refusing"), "{err}");
        // One bad member poisons the whole archive.
        assert!(archive_members_safe(&["lib.sn".into(), "/abs".into()]).is_err());
        // Windows drive-letter and backslash-absolute forms.
        assert!(archive_members_safe(&["C:/evil".to_string()]).is_err());
        assert!(archive_members_safe(&["\\windows\\evil".to_string()]).is_err());
    }

    #[test]
    fn archive_listing_refuses_dotdot_members() {
        let err = archive_members_safe(&["foo/../../bar".to_string()]).unwrap_err();
        assert!(err.contains("foo/../../bar"), "{err}");
        assert!(archive_members_safe(&["../escape".to_string()]).is_err());
        assert!(archive_members_safe(&["ok.sn".into(), "a/../b".into()]).is_err());
        // Backslash-separated traversal must refuse too.
        assert!(archive_members_safe(&["win\\..\\..\\x".to_string()]).is_err());
    }

    #[test]
    fn archive_listing_refuses_escaping_symlinks() {
        // Absolute symlink target.
        let err = archive_members_safe(&["link -> /etc/passwd".to_string()]).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(err.contains("/etc/passwd"), "{err}");
        // Relative target with more `..` than the member's directory depth.
        assert!(archive_members_safe(&["deep/link -> ../../evil".to_string()]).is_err());
        assert!(archive_members_safe(&["vendor/inner -> ../../vendor2".to_string()]).is_err());
        // A top-level symlink pointing at the parent directory.
        assert!(archive_members_safe(&["up -> ..".to_string()]).is_err());
        // Drive-letter symlink target.
        assert!(archive_members_safe(&["win -> C:/Windows/evil".to_string()]).is_err());
        // ...while a target that stays inside the archive passes:
        assert!(archive_members_safe(&["a/link -> ../b".to_string()]).is_ok());
        assert!(archive_members_safe(&["link -> sub/file".to_string()]).is_ok());
    }
}
