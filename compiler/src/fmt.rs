use std::fs;
use std::path::Path;

pub fn format_file(path: &Path) -> Result<String, String> {
    let src = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format_source(&src))
}

/// Lexer-aware line scanner for `{` / `}` brace balance on a single trimmed
/// line, ignoring braces inside `"..."` string literals, `'...'` char literals,
/// `//` line comments, and `/* ... */` (including multi-line) block comments.
///
/// Returns `(leading_closes, net_delta_after_leading)`:
/// - `leading_closes`: count of consecutive leading `}` tokens (outside comments)
///   that dedent the current line itself (e.g. `}`, `} else {`, `}}`).
/// - `net_delta_after_leading`: net `{` minus `}` over the remainder of the line
///   (applied to `depth` for subsequent lines).
fn scan_line_braces(line: &str, in_block_comment: &mut bool) -> (i32, i32) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut leading_closes: i32 = 0;
    let mut seen_non_close = false;
    let mut net_after: i32 = 0;

    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        let b = bytes[i];
        // Line comment: ignore rest of line
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        }
        // Block comment start
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            *in_block_comment = true;
            i += 2;
            continue;
        }
        // String literal
        if b == b'"' {
            seen_non_close = true;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Char literal
        if b == b'\'' {
            seen_non_close = true;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\'' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }

        if b == b'}' {
            if !seen_non_close {
                leading_closes += 1;
            } else {
                net_after -= 1;
            }
        } else if b == b'{' {
            seen_non_close = true;
            net_after += 1;
        } else if !b.is_ascii_whitespace() {
            seen_non_close = true;
        }
        i += 1;
    }

    (leading_closes, net_after)
}

pub fn format_source(src: &str) -> String {
    if src.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let mut depth: i32 = 0;
    let mut in_block_comment = false;

    for raw in src.lines() {
        let trimmed = raw.trim_end();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        let line = trimmed.trim_start();
        let (leading_closes, net_after) = scan_line_braces(line, &mut in_block_comment);
        depth = (depth - leading_closes).max(0);
        let indent = "    ".repeat(depth as usize);
        out.push_str(&indent);
        out.push_str(line);
        out.push('\n');
        depth = (depth + net_after).max(0);
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_braces_in_strings_and_comments() {
        let src = r#"fn main() {
    str s = "hello { not a block"
    // comment with { open brace
    /* block comment with {{{ */
    int x = 1
}
"#;
        let formatted = format_source(src);
        assert_eq!(formatted, src, "braces in strings/comments must not shift indent");
    }

    #[test]
    fn handles_else_and_nested_blocks_without_double_dedent() {
        let input = "fn f(int x) -> int {\nif (x > 0) {\nreturn 1\n} else {\nreturn 0\n}\n}\n";
        let expected = "\
fn f(int x) -> int {
    if (x > 0) {
        return 1
    } else {
        return 0
    }
}
";
        assert_eq!(format_source(input), expected);
        assert_eq!(format_source(expected), expected, "formatter must be idempotent");
    }

    #[test]
    fn ignores_braces_inside_multiline_block_comment() {
        let src = "\
fn f() {
    /*
       { { {
    */
    int x = 1
}
";
        let formatted = format_source(src);
        assert_eq!(
            formatted,
            "fn f() {\n    /*\n    { { {\n    */\n    int x = 1\n}\n"
        );
    }
}
