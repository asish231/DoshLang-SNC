use crate::span::Span;
use crate::token::{Token, TokenKind};

pub struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    file: u32,
    /// Byte offsets where each line starts (`line_starts[0] == 0`), built in
    /// one linear pass in `new`. `loc` binary-searches this instead of
    /// rescanning from byte 0 per token: the old rescan made tokenization
    /// O(N²) — 546 ms on `project/os` (75k tokens) against ~0.9 ms for this
    /// table. Byte-identical results to both the old scan and
    /// `SourceFile::loc` (see tests/lexer_loc.rs).
    line_starts: Vec<usize>,
}

impl<'a> Lexer<'a> {
    pub fn new(file: u32, src: &'a str) -> Self {
        let mut line_starts = vec![0usize];
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            file,
            line_starts,
        }
    }

    pub fn tokenize(&mut self) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();
        loop {
            let tok = self.next_token()?;
            let eof = tok.kind == TokenKind::Eof;
            tokens.push(tok);
            if eof {
                break;
            }
        }
        Ok(tokens)
    }

    fn next_token(&mut self) -> Result<Token, String> {
        self.skip_ws_and_comments();
        let start = self.pos;
        if self.pos >= self.bytes.len() {
            return Ok(self.mk(TokenKind::Eof, start, start, ""));
        }
        let b = self.bytes[self.pos];
        match b {
            b'(' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::LParen, start, self.pos, "("))
            }
            b')' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::RParen, start, self.pos, ")"))
            }
            b'{' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::LBrace, start, self.pos, "{"))
            }
            b'}' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::RBrace, start, self.pos, "}"))
            }
            b'[' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::LBracket, start, self.pos, "["))
            }
            b']' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::RBracket, start, self.pos, "]"))
            }
            b',' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::Comma, start, self.pos, ","))
            }
            b'.' => {
                self.pos += 1;
                if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::DotDot, start, self.pos, ".."))
                } else {
                    Ok(self.mk(TokenKind::Dot, start, self.pos, "."))
                }
            }
            b':' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::Colon, start, self.pos, ":"))
            }
            b'?' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::Question, start, self.pos, "?"))
            }
            b'@' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::At, start, self.pos, "@"))
            }
            b'+' => Ok(self.op2(start, b'+', TokenKind::Plus, TokenKind::PlusEq)),
            b'-' => {
                if self.peek_at(1) == Some(b'>') {
                    self.pos += 2;
                    return Ok(self.mk(TokenKind::Arrow, start, self.pos, "->"));
                }
                Ok(self.op2(start, b'-', TokenKind::Minus, TokenKind::MinusEq))
            }
            b'*' => {
                if self.peek_at(1) == Some(b'*') {
                    self.pos += 2;
                    return Ok(self.mk(TokenKind::StarStar, start, self.pos, "**"));
                }
                Ok(self.op2(start, b'*', TokenKind::Star, TokenKind::StarEq))
            }
            b'/' => Ok(self.op2(start, b'/', TokenKind::Slash, TokenKind::SlashEq)),
            b'%' => Ok(self.op2(start, b'%', TokenKind::Percent, TokenKind::PercentEq)),
            b'=' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::EqEq, start, self.pos, "=="))
                } else {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::Eq, start, self.pos, "="))
                }
            }
            b'!' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::BangEq, start, self.pos, "!="))
                } else if self.peek_at(1) == Some(b'!') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::BangBang, start, self.pos, "!!"))
                } else {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::Not, start, self.pos, "!"))
                }
            }
            b'<' => {
                if self.peek_at(1) == Some(b'<') {
                    if self.peek_at(2) == Some(b'=') {
                        self.pos += 3;
                        return Ok(self.mk(TokenKind::ShlEq, start, self.pos, "<<="));
                    }
                    self.pos += 2;
                    return Ok(self.mk(TokenKind::Shl, start, self.pos, "<<"));
                }
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::LtEq, start, self.pos, "<="))
                } else {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::Lt, start, self.pos, "<"))
                }
            }
            b'>' => {
                if self.peek_at(1) == Some(b'>') {
                    if self.peek_at(2) == Some(b'=') {
                        self.pos += 3;
                        return Ok(self.mk(TokenKind::ShrEq, start, self.pos, ">>="));
                    }
                    self.pos += 2;
                    return Ok(self.mk(TokenKind::Shr, start, self.pos, ">>"));
                }
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::GtEq, start, self.pos, ">="))
                } else {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::Gt, start, self.pos, ">"))
                }
            }
            b'&' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::AmpEq, start, self.pos, "&="))
                } else if self.peek_at(1) == Some(b'&') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::And, start, self.pos, "&&"))
                } else {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::Amp, start, self.pos, "&"))
                }
            }
            b'|' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::PipeEq, start, self.pos, "|="))
                } else if self.peek_at(1) == Some(b'|') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::Or, start, self.pos, "||"))
                } else {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::Pipe, start, self.pos, "|"))
                }
            }
            b'^' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    Ok(self.mk(TokenKind::CaretEq, start, self.pos, "^="))
                } else {
                    self.pos += 1;
                    Ok(self.mk(TokenKind::Caret, start, self.pos, "^"))
                }
            }
            b'~' => {
                self.pos += 1;
                Ok(self.mk(TokenKind::Tilde, start, self.pos, "~"))
            }
            b'"' => self.lex_string(start),
            b'0'..=b'9' => self.lex_number(start),
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => Ok(self.lex_ident(start)),
            _ => {
                let ch = self.src[start..].chars().next().unwrap_or(b as char);
                Err(self.err(start, format!("unexpected character '{ch}'")))
            }
        }
    }

    fn op2(&mut self, start: usize, _ch: u8, base: TokenKind, eq: TokenKind) -> Token {
        if self.peek_at(1) == Some(b'=') {
            self.pos += 2;
            let text = &self.src[start..self.pos];
            self.mk(eq, start, self.pos, text)
        } else {
            self.pos += 1;
            let text = &self.src[start..self.pos];
            self.mk(base, start, self.pos, text)
        }
    }

    fn lex_ident(&mut self, start: usize) -> Token {
        self.pos += 1;
        while self.pos < self.bytes.len() {
            let c = self.bytes[self.pos];
            if c.is_ascii_alphanumeric() || c == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        let kind = keyword(text);
        self.mk(kind, start, self.pos, text)
    }

    fn lex_number(&mut self, start: usize) -> Result<Token, String> {
        if self.bytes[self.pos] == b'0'
            && self.peek_at(1).map(|c| c == b'x' || c == b'X').unwrap_or(false)
        {
            self.pos += 2;
            let hex_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_hexdigit() {
                self.pos += 1;
            }
            if self.pos == hex_start {
                return Err(self.err(start, "invalid hex literal"));
            }
            let text = &self.src[start..self.pos];
            let val = i64::from_str_radix(&self.src[hex_start..self.pos], 16)
                .map_err(|_| self.err(start, "hex literal out of range"))?;
            let mut tok = self.mk(TokenKind::Int, start, self.pos, text);
            tok.int = val;
            return Ok(tok);
        }
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos < self.bytes.len()
            && self.bytes[self.pos] == b'.'
            && self.peek_at(1).map(|c| c.is_ascii_digit()).unwrap_or(false)
        {
            self.pos += 1;
            let frac_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            let scale = (self.pos - frac_start) as u32;
            // Scientific notation float literal: e.g. 1.5e-4, 2.0E+3 (optional trailing f/F)
            if self.pos < self.bytes.len()
                && (self.bytes[self.pos] == b'e' || self.bytes[self.pos] == b'E')
            {
                let exp_pos = self.pos;
                let mut p = exp_pos + 1;
                if p < self.bytes.len() && (self.bytes[p] == b'+' || self.bytes[p] == b'-') {
                    p += 1;
                }
                if p < self.bytes.len() && self.bytes[p].is_ascii_digit() {
                    while p < self.bytes.len() && self.bytes[p].is_ascii_digit() {
                        p += 1;
                    }
                    let text = &self.src[start..p];
                    let val: f64 = text
                        .parse()
                        .map_err(|_| self.err(start, "float literal out of range"))?;
                    if !val.is_finite() {
                        return Err(self.err(start, "float literal out of range"));
                    }
                    self.pos = p;
                    if self.pos < self.bytes.len()
                        && (self.bytes[self.pos] == b'f' || self.bytes[self.pos] == b'F')
                    {
                        self.pos += 1;
                    }
                    let mut tok = self.mk(TokenKind::FloatLit, start, self.pos, text);
                    tok.float_val = val;
                    return Ok(tok);
                }
            }
            // Float literal: trailing 'f' / 'F' => e.g. 3.14f . Otherwise dec.
            if self.pos < self.bytes.len()
                && (self.bytes[self.pos] == b'f' || self.bytes[self.pos] == b'F')
            {
                let text = &self.src[start..self.pos];
                let val: f64 = text
                    .parse()
                    .map_err(|_| self.err(start, "float literal out of range"))?;
                self.pos += 1;
                let mut tok = self.mk(TokenKind::FloatLit, start, self.pos, text);
                tok.float_val = val;
                return Ok(tok);
            }
            let text = &self.src[start..self.pos];
            let digits: String = text.chars().filter(|c| *c != '.').collect();
            let scaled: i64 = digits
                .parse()
                .map_err(|_| self.err(start, "decimal literal out of range"))?;
            let mut tok = self.mk(TokenKind::Dec, start, self.pos, text);
            tok.int = scaled;
            tok.scale = scale;
            return Ok(tok);
        }
        // Scientific notation with integer mantissa: e.g. 1e6, 1e-4, 2E+3
        if self.pos < self.bytes.len()
            && (self.bytes[self.pos] == b'e' || self.bytes[self.pos] == b'E')
        {
            let mut p = self.pos + 1;
            if p < self.bytes.len() && (self.bytes[p] == b'+' || self.bytes[p] == b'-') {
                p += 1;
            }
            if p < self.bytes.len() && self.bytes[p].is_ascii_digit() {
                while p < self.bytes.len() && self.bytes[p].is_ascii_digit() {
                    p += 1;
                }
                let text = &self.src[start..p];
                let val: f64 = text
                    .parse()
                    .map_err(|_| self.err(start, "float literal out of range"))?;
                if !val.is_finite() {
                    return Err(self.err(start, "float literal out of range"));
                }
                self.pos = p;
                if self.pos < self.bytes.len()
                    && (self.bytes[self.pos] == b'f' || self.bytes[self.pos] == b'F')
                {
                    self.pos += 1;
                }
                let mut tok = self.mk(TokenKind::FloatLit, start, self.pos, text);
                tok.float_val = val;
                return Ok(tok);
            }
        }
        let text = &self.src[start..self.pos];
        let val: i64 = text
            .parse()
            .map_err(|_| self.err(start, "integer literal out of range"))?;
        let mut tok = self.mk(TokenKind::Int, start, self.pos, text);
        tok.int = val;
        Ok(tok)
    }

    fn lex_string(&mut self, start: usize) -> Result<Token, String> {
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let c = self.bytes[self.pos];
            if c == b'"' {
                self.pos += 1;
                let mut tok = self.mk(TokenKind::String, start, self.pos, &out);
                tok.text = out;
                return Ok(tok);
            }
            if c == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    return Err(self.err(start, "unterminated string"));
                }
                let e = self.bytes[self.pos];
                // A1 (PRODUCTION_READY_UPGRADE): \xHH byte escape (Rust
                // semantics — 0x00..=0x7F only; above that, UTF-8 needs
                // \u{XXXX}) and \u{XXXX} Unicode scalar escape. Handled
                // before the single-char match because both consume more
                // than one byte and manage `self.pos` themselves.
                if e == b'x' {
                    self.pos += 1;
                    let mut v: u8 = 0;
                    for _ in 0..2 {
                        if self.pos >= self.bytes.len() {
                            return Err(self.err(start, "unterminated string"));
                        }
                        let d = self.bytes[self.pos];
                        let dv = (d as char)
                            .to_digit(16)
                            .ok_or_else(|| self.err(self.pos, "\\xHH needs two hex digits"))?;
                        v = v * 16 + dv as u8;
                        self.pos += 1;
                    }
                    if v > 0x7f {
                        return Err(self.err(
                            start,
                            "\\xHH above 0x7F is not a character escape (use \\u{XXXX} for codepoints)",
                        ));
                    }
                    out.push(v as char);
                    continue;
                }
                if e == b'u' {
                    self.pos += 1;
                    if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'{' {
                        return Err(self.err(self.pos, "\\u{XXXX} needs an opening brace"));
                    }
                    self.pos += 1;
                    let hstart = self.pos;
                    while self.pos < self.bytes.len() && self.bytes[self.pos] != b'}' {
                        // A string terminator inside the escape means it was
                        // never closed — report unterminated, not bad hex.
                        if self.bytes[self.pos] == b'"' || self.bytes[self.pos] == b'\n' {
                            return Err(self.err(start, "unterminated \\u{...} escape"));
                        }
                        self.pos += 1;
                    }
                    if self.pos >= self.bytes.len() {
                        return Err(self.err(start, "unterminated \\u{...} escape"));
                    }
                    let hex = &self.src[hstart..self.pos];
                    if hex.is_empty() {
                        return Err(self.err(hstart, "\\u{} needs at least one hex digit"));
                    }
                    let cp = u32::from_str_radix(hex, 16)
                        .map_err(|_| self.err(hstart, "invalid \\u{XXXX} hex digits"))?;
                    self.pos += 1;
                    let ch = char::from_u32(cp).ok_or_else(|| {
                        self.err(
                            hstart,
                            "invalid Unicode scalar (surrogates U+D800..U+DFFF and above U+10FFFF are rejected)",
                        )
                    })?;
                    out.push(ch);
                    continue;
                }
                match e {
                    b'n' => out.push('\n'),
                    b't' => out.push('\t'),
                    b'r' => out.push('\r'),
                    b'\\' => out.push('\\'),
                    b'"' => out.push('"'),
                    b'{' => {
                        out.push('\\');
                        out.push('{');
                    }
                    b'}' => {
                        out.push('\\');
                        out.push('}');
                    }
                    other => out.push(other as char),
                }
                self.pos += 1;
                continue;
            }
            if c == b'\n' {
                return Err(self.err(start, "unterminated string"));
            }
            if c < 0x80 {
                out.push(c as char);
                self.pos += 1;
            } else {
                let rest = &self.src[self.pos..];
                if let Some(ch) = rest.chars().next() {
                    out.push(ch);
                    self.pos += ch.len_utf8();
                } else {
                    out.push(c as char);
                    self.pos += 1;
                }
            }
        }
        Err(self.err(start, "unterminated string"))
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos + 1 < self.bytes.len()
                && self.bytes[self.pos] == b'/'
                && self.bytes[self.pos + 1] == b'/'
            {
                self.pos += 2;
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            if self.pos + 1 < self.bytes.len()
                && self.bytes[self.pos] == b'/'
                && self.bytes[self.pos + 1] == b'*'
            {
                self.pos += 2;
                while self.pos + 1 < self.bytes.len()
                    && !(self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/')
                {
                    self.pos += 1;
                }
                if self.pos + 1 < self.bytes.len() {
                    self.pos += 2;
                }
                continue;
            }
            break;
        }
    }

    fn peek_at(&self, off: usize) -> Option<u8> {
        self.bytes.get(self.pos + off).copied()
    }

    fn mk(&self, kind: TokenKind, start: usize, end: usize, text: &str) -> Token {
        let (line, col) = self.loc(start);
        Token {
            kind,
            span: Span::new(self.file, start, end),
            text: text.to_string(),
            int: 0,
            scale: 0,
            float_val: 0.0,
            line,
            col,
        }
    }

    /// `(line, col)` for a byte offset: the line is the 1-based index of the
    /// greatest line start <= offset, the column the 1-based byte distance
    /// from it. Byte-identical to `SourceFile::loc` and to the linear rescan
    /// this replaced.
    fn loc(&self, offset: usize) -> (u32, u32) {
        let mut lo = 0usize;
        let mut hi = self.line_starts.len();
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.line_starts[mid] <= offset {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let line = lo as u32 + 1;
        let col = (offset.saturating_sub(self.line_starts[lo]) + 1) as u32;
        (line, col)
    }

    fn err(&self, start: usize, msg: impl Into<String>) -> String {
        format!("{} at offset {}", msg.into(), start)
    }
}

fn keyword(text: &str) -> TokenKind {
    match text {
        "fn" => TokenKind::Fn,
        "int" => TokenKind::IntKw,
        "i8" => TokenKind::I8Kw,
        "i16" => TokenKind::I16Kw,
        "i32" => TokenKind::I32Kw,
        "u8" => TokenKind::U8Kw,
        "u16" => TokenKind::U16Kw,
        "u32" => TokenKind::U32Kw,
        "u64" => TokenKind::U64Kw,
        "float" => TokenKind::FloatKw,
        "str" => TokenKind::StrKw,
        "bool" => TokenKind::BoolKw,
        "byte" => TokenKind::ByteKw,
        "enum" => TokenKind::EnumKw,
        "packed" => TokenKind::PackedKw,
        "dec" => TokenKind::DecKw,
        "list" => TokenKind::ListKw,
        "map" => TokenKind::MapKw,
        "const" => TokenKind::Const,
        "let" => TokenKind::Let,
        "if" => TokenKind::If,
        "else" => TokenKind::Else,
        "while" => TokenKind::While,
        "for" => TokenKind::For,
        "in" => TokenKind::In,
        "match" => TokenKind::Match,
        "default" => TokenKind::Default,
        "stop" => TokenKind::Stop,
        "skip" => TokenKind::Skip,
        "return" => TokenKind::Return,
        "use" => TokenKind::Use,
        "and" => TokenKind::And,
        "or" => TokenKind::Or,
        "not" => TokenKind::Not,
        "true" => TokenKind::True,
        "false" => TokenKind::False,
        "none" => TokenKind::None,
        "otherwise" => TokenKind::Otherwise,
        "blueprint" => TokenKind::Blueprint,
        "contract" => TokenKind::Contract,
        "follows" => TokenKind::Follows,
        "from" => TokenKind::From,
        "new" => TokenKind::New,
        "self" => TokenKind::SelfKw,
        "open" => TokenKind::Open,
        "closed" => TokenKind::Closed,
        "guarded" => TokenKind::Guarded,
        "spawn" => TokenKind::Spawn,
        "chan" => TokenKind::Chan,
        "async" => TokenKind::Async,
        "await" => TokenKind::Await,
        "lock" => TokenKind::Lock,
        "error" => TokenKind::ErrorKw,
        "ref" => TokenKind::RefKw,
        "defer" => TokenKind::Defer,
        "try" => TokenKind::TryKw,
        "record" => TokenKind::Record,
        "extension" => TokenKind::Extension,
        "any" => TokenKind::AnyKw,
        "super" => TokenKind::Super,
        "goroutine" => TokenKind::Goroutine,
        "asm" => TokenKind::Asm,
        "static" => TokenKind::Static,
        "abstract" => TokenKind::Abstract,
        "extern" => TokenKind::Extern,
        "ptr" => TokenKind::Ptr,
        "mut" => TokenKind::Mut,
        "inout" => TokenKind::Inout,
        "guard" => TokenKind::Guard,
        "errdefer" => TokenKind::Errdefer,
        "verified" => TokenKind::Verified,
        "frozen" => TokenKind::Frozen,
        "unfrozen" => TokenKind::Unfrozen,
        "resource" => TokenKind::Resource,
        "region" => TokenKind::Region,
        "nursery" => TokenKind::Nursery,
        "wave" => TokenKind::Wave,
        "pool" => TokenKind::PoolKw,
        "handle" => TokenKind::HandleKw,
        // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the self-relative
        // link type — `link<T, u16>` (also accepted: the one-arg shorthand
        // `link<T>`; u16 is the only implemented width — the pool-relative
        // `link<T in pool, u32>` form is documented out of scope).
        "link" => TokenKind::LinkKw,
        // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the SFC
        // layout type keywords — `morton list<T, dims=[n1, n2]>` and
        // `hilbert map<K, V>` (A2 §2.4's decision table, executable).
        "morton" => TokenKind::MortonKw,
        "hilbert" => TokenKind::HilbertKw,
        // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε —
        // the numeric contract layer's clause heads (requires/ensures
        // on fn declarations; `result` stays a contextual ident).
        "requires" => TokenKind::Requires,
        "ensures" => TokenKind::Ensures,
        // SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the tape
        // — W2C's P5↔P2 elevation plan (§36–§38, §48 item 4). The
        // chronicle type `tape<int>` and E1's extern-result annotation
        // `-> tape_delta(G|L)`.
        "tape" => TokenKind::TapeKw,
        "tape_delta" => TokenKind::TapeDeltaKw,
        _ => TokenKind::Ident,
    }
}
