//! Track 1 — Canonical Static Capability & Effect Table (`caps.rs`).
//!
//! Single source of truth consumed by `warrant.rs` (capability grants,
//! taint origins, and sink policies), `chronicle.rs` (purity grades), and
//! `fuzz_contracts.rs` (purity gate). Eliminates builtin naming drift between
//! `file_read`/`read_file`, `file_write`/`write_file`, `exec`/`shell`, etc.

/// Canonical capability grant required to call a built-in function, if any.
pub fn builtin_required_grant(name: &str) -> Option<&'static str> {
    match name {
        "exec" | "shell" | "os_exec" | "os_system" => Some("exec"),
        "http_get" | "http_post" | "http_request" | "tcp_connect" | "tcp_listen"
        | "tcp_accept" | "tcp_read" | "tcp_write" | "udp_bind" | "udp_send" | "udp_recv" => {
            Some("net")
        }
        "file_read" | "read_file" | "file_write" | "write_file" | "file_append"
        | "append_file" | "file_delete" | "delete_file" | "file_exists" | "file_list" => {
            Some("fs")
        }
        "env_get" | "env_set" => Some("env"),
        _ => None,
    }
}

/// Returns `(checks_taint, checks_secret)` for built-in security sinks.
/// Reconciles `file_write`/`file_append` (and aliases) so both path/data taint
/// and secret exfiltration are checked.
pub fn builtin_sink_policy(name: &str) -> Option<(bool, bool)> {
    match name {
        // Command execution: both command-injection (taint) and secret exfiltration
        "exec" | "shell" | "os_exec" | "os_system" => Some((true, true)),
        // Filesystem writes: path/data taint + secret exfiltration
        "file_write" | "write_file" | "file_append" | "append_file" | "file_delete"
        | "delete_file" => Some((true, true)),
        // Network & stdout exfiltration sinks
        "print" | "println" | "eprint" | "http_get" | "http_post" | "http_request"
        | "tcp_write" | "udp_send" => Some((false, true)),
        _ => None,
    }
}

/// Returns the origin bitmask kind (`"user"`, `"net"`, `"file"`, `"env"`) for
/// built-in taint sources.
pub fn builtin_source_origin(name: &str) -> Option<&'static str> {
    match name {
        "input" | "read_line" => Some("user"),
        "http_get" | "http_post" | "http_request" | "tcp_read" | "udp_recv" => Some("net"),
        "file_read" | "read_file" => Some("file"),
        "env_get" => Some("env"),
        _ => None,
    }
}

/// Returns `true` if the built-in performs observable I/O, process control,
/// non-deterministic time/random reads, or external side effects (i.e. grade
/// `Unpure` under Chronicle and rejected by `--fuzz-contracts`).
pub fn builtin_is_unpure_io(name: &str) -> bool {
    if builtin_required_grant(name).is_some() {
        return true;
    }
    matches!(
        name,
        "print"
            | "println"
            | "eprint"
            | "input"
            | "read_line"
            | "random"
            | "clock_now"
            | "time_now"
            | "time_now_ms"
            | "time_sleep_ms"
            | "sleep"
            | "exit"
            | "os_exit"
            | "panic"
            | "sn_panic"
    ) || name.starts_with("file_")
        || name.starts_with("os_")
        || name.starts_with("http_")
        || name.starts_with("tcp_")
        || name.starts_with("udp_")
        || name.starts_with("env_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_caps_unify_fs_and_exec_aliases() {
        assert_eq!(builtin_required_grant("file_read"), Some("fs"));
        assert_eq!(builtin_required_grant("read_file"), Some("fs"));
        assert_eq!(builtin_required_grant("file_write"), Some("fs"));
        assert_eq!(builtin_required_grant("write_file"), Some("fs"));
        assert_eq!(builtin_required_grant("exec"), Some("exec"));
        assert_eq!(builtin_required_grant("shell"), Some("exec"));
        assert_eq!(builtin_sink_policy("file_write"), Some((true, true)));
        assert_eq!(builtin_sink_policy("file_append"), Some((true, true)));
        assert!(builtin_is_unpure_io("file_read"));
        assert!(builtin_is_unpure_io("read_file"));
        assert!(builtin_is_unpure_io("http_get"));
        assert!(builtin_is_unpure_io("clock_now"));
        assert!(!builtin_is_unpure_io("abs"));
    }
}
