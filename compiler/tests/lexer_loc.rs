//! S1a regression gate (BOOST_COMPILE_SPEED_ARCHITECTURE.md §3.1): the
//! `Lexer::loc` line/col table must be byte-identical to the linear rescan it
//! replaced (reproduced independently below) and to `SourceFile::loc`, for
//! every token of every file — including multi-line strings, `/* */` block
//! comments spanning lines, `//` line comments, `\xHH`/`\u{...}` escapes,
//! multi-byte UTF-8, CRLF endings and files without a trailing newline.

use snc::lexer::Lexer;
use snc::span::SourceFile;

fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// The pre-S1a implementation, verbatim: rescan from byte 0 per token.
/// Kept here as the independent reference oracle.
fn linear_loc(bytes: &[u8], offset: usize) -> (u32, u32) {
    let mut line = 1u32;
    let mut col = 1u32;
    for (_, &b) in bytes.iter().enumerate().take(offset) {
        if b == b'\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn check_source(name: &str, src: &str) {
    let bytes = src.as_bytes();
    let toks = match Lexer::new(0, src).tokenize() {
        Ok(t) => t,
        Err(e) => panic!("{name}: tokenize failed: {e}"),
    };
    assert!(!toks.is_empty(), "{name}: no tokens");
    let sf = SourceFile::new(0, name.to_string(), src.to_string());
    for t in &toks {
        let got = (t.line, t.col);
        let want = linear_loc(bytes, t.span.start as usize);
        assert_eq!(
            got, want,
            "{name}: token {:?} at byte {} — lexer says {got:?}, linear rescan says {want:?}",
            t.text, t.span.start
        );
        assert_eq!(
            got,
            sf.loc(t.span.start as usize),
            "{name}: token {:?} at byte {} — lexer disagrees with SourceFile::loc",
            t.text,
            t.span.start
        );
    }
}

#[test]
fn lexer_loc_matches_reference_on_tricky_sources() {
    let long = {
        let mut s = (0..500)
            .map(|i| format!("int v{i} = {i} // line {i}\n"))
            .collect::<String>();
        s.push_str("fn main() { print(v1) }\n");
        s
    };
    let cases: Vec<(&str, &str)> = vec![
        ("empty", ""),
        ("only-newlines", "\n\n\n"),
        ("no-trailing-newline", "fn main() { print(1) }"),
        ("crlf", "fn main() {\r\n    print(1)\r\n}\r\n"),
        (
            "block-comment-spanning-lines",
            "fn main() { /* a\nb\nc */ print(1)\n} // trailing\n",
        ),
        (
            "strings-and-comments-mixed",
            "fn main() {\n    str s = \"tab\\tquoted \\\" end\" // comment after string\n    /* multi\n               line */ print(s.length())\n}\n",
        ),
        (
            "escapes",
            "fn main() {\n    print(\"\\x1b[1;32m\\u{1F600}\\u{10FFFF}end\")\n}\n",
        ),
        (
            "utf8-in-strings-and-comments",
            "fn main() {\n    str s = \"café 🎉 知乎\" // 🎉 comment\n    int ascii_only = 3\n    print(s)\n}\n",
        ),
        (
            "dense-single-line",
            "fn f(int a,int b)->int{if a<b{return a}else{return b}}fn main(){print(f(1,2))}",
        ),
        ("long-file", &long),
    ];
    for (name, src) in cases {
        check_source(name, src);
    }
}

#[test]
fn lexer_loc_matches_reference_on_project_os_corpus() {
    let root = repo_root().join("project").join("os");
    if !root.is_dir() {
        // Keep the corpus check honest when the tree is pruned.
        eprintln!("project/os not present; skipping corpus parity");
        return;
    }
    let mut checked = 0usize;
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for ent in entries.flatten() {
            let p = ent.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|x| x.to_str()) == Some("sn") {
                let Ok(src) = std::fs::read_to_string(&p) else {
                    continue;
                };
                // Corpus files must lex; a lex error here is a real bug.
                let toks = Lexer::new(0, &src)
                    .tokenize()
                    .unwrap_or_else(|e| panic!("{}: tokenize failed: {e}", p.display()));
                let sf = SourceFile::new(0, p.display().to_string(), src.clone());
                for t in &toks {
                    let got = (t.line, t.col);
                    assert_eq!(
                        got,
                        linear_loc(src.as_bytes(), t.span.start as usize),
                        "{}: token {:?} at byte {} — linear rescan mismatch",
                        p.display(),
                        t.text,
                        t.span.start
                    );
                    assert_eq!(
                        got,
                        sf.loc(t.span.start as usize),
                        "{}: token {:?} — SourceFile::loc mismatch",
                        p.display(),
                        t.text
                    );
                }
                checked += 1;
            }
        }
    }
    assert!(checked >= 5, "expected the project/os corpus, found {checked} files");
}
