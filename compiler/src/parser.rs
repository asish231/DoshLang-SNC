use crate::ast::*;
use crate::lexer::Lexer;
use crate::span::Span;
use crate::token::{Token, TokenKind};

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    file: u32,
}

impl Parser {
    pub fn parse_file(file: u32, src: &str) -> Result<Program, String> {
        let mut lexer = Lexer::new(file, src);
        let tokens = lexer.tokenize().map_err(|e| {
            let card = crate::intake::classify_lex_error(&e);
            crate::intake::tag_intake_error(e, card)
        })?;
        let mut p = Parser {
            tokens,
            pos: 0,
            file,
        };
        p.parse_program().map_err(|e| {
            let card = crate::intake::classify_parse_error(&e);
            crate::intake::tag_intake_error(e, card)
        })
    }

    fn parse_program(&mut self) -> Result<Program, String> {
        let mut items = Vec::new();
        while !self.at(TokenKind::Eof) {
            let item = self.parse_item()?;
            let extra_ext = match &item {
                Item::Record(r) if !r.derives.is_empty() => Some(synthesize_record_derives(r)?),
                Item::Enum(e) if !e.derives.is_empty() => Some(synthesize_enum_derives(e)?),
                _ => None,
            };
            items.push(item);
            if let Some(ext) = extra_ext {
                items.push(Item::Extension(ext));
            }
        }
        Ok(Program {
            file: self.file,
            module_path: Vec::new(),
            items,
        })
    }

    fn parse_item(&mut self) -> Result<Item, String> {
        match self.peek_kind() {
            TokenKind::Use => Ok(Item::Use(self.parse_use()?)),
            TokenKind::At => {
                let attrs = self.parse_fn_attrs()?;
                if self.at(TokenKind::Record) {
                    let mut r = self.parse_record()?;
                    if attrs.11.is_some() {
                        return Err(format!(
                            "@pure / chronicle grade attribute is not valid on record '{}'",
                            r.name
                        ));
                    }
                    r.epoch = attrs.8;
                    r.derives = attrs.17;
                    return Ok(Item::Record(r));
                }
                if self.at(TokenKind::PackedKw) {
                    if matches!(self.peek_n(1), TokenKind::EnumKw) {
                        self.bump();
                        let mut e = self.parse_enum()?;
                        if attrs.11.is_some() {
                            return Err(format!(
                                "@pure / chronicle grade attribute is not valid on packed enum '{}'",
                                e.name
                            ));
                        }
                        e.derives = attrs.17;
                        return Ok(Item::Enum(e));
                    }
                    let mut r = self.parse_packed_record()?;
                    if attrs.11.is_some() {
                        return Err(format!(
                            "@pure / chronicle grade attribute is not valid on packed record '{}'",
                            r.name
                        ));
                    }
                    r.epoch = attrs.8;
                    r.derives = attrs.17;
                    return Ok(Item::Record(r));
                }
                if self.at(TokenKind::EnumKw) {
                    let mut e = self.parse_enum()?;
                    if attrs.11.is_some() {
                        return Err(format!(
                            "@pure / chronicle grade attribute is not valid on enum '{}'",
                            e.name
                        ));
                    }
                    e.derives = attrs.17;
                    return Ok(Item::Enum(e));
                }
                if self.at(TokenKind::Blueprint) || self.at(TokenKind::Resource) {
                    let mut b = self.parse_blueprint()?;
                    b.derives = attrs.17;
                    if let Some(ref ch) = attrs.11 {
                        for m in &mut b.methods {
                            if m.chronicle.is_none() {
                                m.chronicle = Some(ch.clone());
                            }
                        }
                    }
                    if let Some(ref w) = attrs.3 {
                        for m in &mut b.methods {
                            if m.warrant.is_none() {
                                m.warrant = Some(w.clone());
                            }
                        }
                    }
                    synthesize_blueprint_derives(&mut b)?;
                    return Ok(Item::Blueprint(b));
                }
                let mut f = self.parse_fn()?;
                f.export_name = attrs.0.map(|s| if s.is_empty() { f.name.clone() } else { s });
                if attrs.1.is_some() {
                    f.symbol_name = attrs.1;
                }
                if attrs.2.is_some() {
                    f.budget = attrs.2;
                }
                if attrs.3.is_some() {
                    f.warrant = attrs.3;
                }
                if attrs.4.is_some() {
                    f.belt = attrs.4;
                }
                if attrs.5.is_some() {
                    f.ffi_gates = attrs.5;
                }
                if attrs.6.is_some() {
                    f.proof_gate = attrs.6;
                }
                if !attrs.7.is_empty() {
                    f.assumes = attrs.7;
                }
                if attrs.9.is_some() {
                    f.migration = attrs.9;
                }
                if !attrs.10.is_empty() {
                    f.schema_boundaries = attrs.10;
                }
                if attrs.11.is_some() {
                    f.chronicle = attrs.11;
                }
                if attrs.12.is_some() {
                    f.well = attrs.12;
                }
                if attrs.13.is_some() {
                    f.patch = attrs.13;
                }
                if attrs.14.is_some() {
                    f.overlay = attrs.14;
                }
                if attrs.15.is_some() {
                    f.attempt = attrs.15;
                }
                if attrs.16.is_some() {
                    f.gap = attrs.16;
                }
                if attrs.18.is_some() {
                    f.prop_cases = attrs.18;
                }
                Ok(Item::Fn(f))
            }
            TokenKind::Async | TokenKind::Fn | TokenKind::Verified => Ok(Item::Fn(self.parse_fn()?)),
            TokenKind::Blueprint | TokenKind::Resource => Ok(Item::Blueprint(self.parse_blueprint()?)),
            TokenKind::Record => Ok(Item::Record(self.parse_record()?)),
            TokenKind::PackedKw => {
                if matches!(self.peek_n(1), TokenKind::EnumKw) {
                    self.bump(); // consume `packed`
                    Ok(Item::Enum(self.parse_enum()?))
                } else {
                    Ok(Item::Record(self.parse_packed_record()?))
                }
            }
            TokenKind::EnumKw => Ok(Item::Enum(self.parse_enum()?)),
            TokenKind::Extension => Ok(Item::Extension(self.parse_extension()?)),
            TokenKind::Extern => Ok(Item::Extern(self.parse_extern()?)),
            TokenKind::Contract => Ok(Item::Contract(self.parse_contract()?)),
            _ => Ok(Item::Stmt(self.parse_stmt()?)),
        }
    }

    fn parse_use(&mut self) -> Result<UseItem, String> {
        let start = self.eat(TokenKind::Use)?;
        let mut path = vec![self.expect_ident()?];
        while self.at(TokenKind::Dot) {
            self.bump();
            path.push(self.expect_ident()?);
        }
        Ok(UseItem {
            span: start.merge(self.prev_span()),
            path,
        })
    }

    #[allow(clippy::type_complexity)]
    fn parse_fn_attrs(&mut self) -> Result<(Option<String>, Option<String>, Option<TollBudget>, Option<WarrantSpec>, Option<FfiBeltSpec>, Option<Vec<String>>, Option<ProofGateSpec>, Vec<String>, Option<SchemaEpochSpec>, Option<MigrationSpec>, Vec<SchemaBoundarySpec>, Option<ChronicleSpec>, Option<WellSpec>, Option<PatchSpec>, Option<OverlaySpec>, Option<AttemptSpec>, Option<GapSpec>, Vec<String>, Option<usize>), String> {
        let mut export_name = None;
        let mut symbol_name = None;
        let mut budget: Option<TollBudget> = None;
        let mut warrant: Option<WarrantSpec> = None;
        let mut belt: Option<FfiBeltSpec> = None;
        let mut ffi_gates: Option<Vec<String>> = None;
        let mut proof_gate: Option<ProofGateSpec> = None;
        let mut assumes: Vec<String> = Vec::new();
        let mut epoch: Option<SchemaEpochSpec> = None;
        let mut migration: Option<MigrationSpec> = None;
        let mut schema_boundaries: Vec<SchemaBoundarySpec> = Vec::new();
        let mut chronicle: Option<ChronicleSpec> = None;
        let mut well: Option<WellSpec> = None;
        let mut patch: Option<PatchSpec> = None;
        let mut overlay: Option<OverlaySpec> = None;
        let mut attempt: Option<AttemptSpec> = None;
        let mut gap: Option<GapSpec> = None;
        let mut derives: Vec<String> = Vec::new();
        let mut prop_cases: Option<usize> = None;
        while self.eat_if(TokenKind::At) {
            let attr = self.expect_ident()?;
            match attr.as_str() {
                "export" => {
                    let arg = if self.eat_if(TokenKind::LParen) {
                        let t = match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => return Err("@export(...) expects a string literal".to_string()),
                        };
                        self.eat(TokenKind::RParen)?;
                        Some(t)
                    } else {
                        None
                    };
                    export_name = Some(arg.unwrap_or_default());
                }
                "symbol" => {
                    let arg = if self.eat_if(TokenKind::LParen) {
                        let t = match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => return Err("@symbol(...) expects a string literal".to_string()),
                        };
                        self.eat(TokenKind::RParen)?;
                        Some(t)
                    } else {
                        None
                    };
                    let sym = arg.ok_or_else(|| "@symbol(\"name\") requires a symbol name".to_string())?;
                    symbol_name = Some(sym);
                }
                "noalloc" => {
                    let b = budget.get_or_insert(TollBudget { max_ops: None, max_allocs: None });
                    b.max_allocs = Some(0);
                }
                "budget" => {
                    self.eat(TokenKind::LParen)?;
                    let b = budget.get_or_insert(TollBudget { max_ops: None, max_allocs: None });
                    let mut parsed_any = false;
                    while !self.at(TokenKind::RParen) {
                        parsed_any = true;
                        if matches!(self.peek_kind(), TokenKind::Int) {
                            let tok = self.bump();
                            if tok.int < 0 {
                                return Err("@budget(...) expects a non-negative integer".to_string());
                            }
                            b.max_ops = Some(tok.int as u64);
                        } else {
                            let key = self.expect_ident()?;
                            self.eat(TokenKind::Eq)?;
                            if !matches!(self.peek_kind(), TokenKind::Int) {
                                return Err(format!("@budget({key} = ...) expects a non-negative integer"));
                            }
                            let tok = self.bump();
                            if tok.int < 0 {
                                return Err(format!("@budget({key} = ...) expects a non-negative integer"));
                            }
                            match key.as_str() {
                                "ops" => b.max_ops = Some(tok.int as u64),
                                "alloc" | "allocs" => b.max_allocs = Some(tok.int as u64),
                                _ => return Err(format!("unknown @budget key '{key}'; expected 'ops' or 'alloc'")),
                            }
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    if !parsed_any {
                        return Err("@budget(...) requires at least one limit (e.g. ops = 100, alloc = 0)".to_string());
                    }
                }
                "origin" => {
                    self.eat(TokenKind::LParen)?;
                    let first = match &self.peek().kind {
                        TokenKind::String => {
                            let tok = self.bump();
                            tok.text.trim_matches('"').to_string()
                        }
                        _ => return Err("@origin(...) expects a string literal".to_string()),
                    };
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    if self.eat_if(TokenKind::Comma) {
                        let tag = match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => return Err("@origin(\"param\", \"tag\") expects a string tag".to_string()),
                        };
                        w.param_origins.insert(first, tag);
                    } else {
                        w.return_origin = Some(first);
                    }
                    self.eat(TokenKind::RParen)?;
                }
                "taint" => {
                    self.eat(TokenKind::LParen)?;
                    let param = match &self.peek().kind {
                        TokenKind::String => {
                            let tok = self.bump();
                            tok.text.trim_matches('"').to_string()
                        }
                        _ => self.expect_ident()?,
                    };
                    let tag = if self.eat_if(TokenKind::Comma) {
                        match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => return Err("@taint(param, \"origin\") expects a string origin tag".to_string()),
                        }
                    } else {
                        "user".to_string()
                    };
                    self.eat(TokenKind::RParen)?;
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    w.param_origins.insert(param, tag);
                }
                "secret" => {
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    if self.eat_if(TokenKind::LParen) {
                        while !self.at(TokenKind::RParen) {
                            let pname = match &self.peek().kind {
                                TokenKind::String => {
                                    let tok = self.bump();
                                    tok.text.trim_matches('"').to_string()
                                }
                                _ => self.expect_ident()?,
                            };
                            w.param_origins.insert(pname, "secret".to_string());
                            if !self.eat_if(TokenKind::Comma) {
                                break;
                            }
                        }
                        self.eat(TokenKind::RParen)?;
                    } else {
                        w.return_origin = Some("secret".to_string());
                    }
                }
                "sink" => {
                    self.eat(TokenKind::LParen)?;
                    let kind = match &self.peek().kind {
                        TokenKind::String => {
                            let tok = self.bump();
                            tok.text.trim_matches('"').to_string()
                        }
                        _ => return Err("@sink(\"kind\") expects a string literal".to_string()),
                    };
                    self.eat(TokenKind::RParen)?;
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    w.sink_kind = Some(kind);
                }
                "sanitize" | "endorse" => {
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    w.is_sanitize = true;
                }
                "declassify" => {
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    w.is_declassify = true;
                }
                "sandbox" => {
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    w.grants = Some(Vec::new());
                }
                "grant" => {
                    self.eat(TokenKind::LParen)?;
                    let w = warrant.get_or_insert_with(WarrantSpec::default);
                    let list = w.grants.get_or_insert_with(Vec::new);
                    while !self.at(TokenKind::RParen) {
                        let cap = match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => return Err("@grant(...) expects string capability names".to_string()),
                        };
                        if cap != "none" {
                            list.push(cap);
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                }
                "belt" => {
                    let b = belt.get_or_insert(FfiBeltSpec { version: 1, abi_pin: None });
                    if self.eat_if(TokenKind::LParen) {
                        while !self.at(TokenKind::RParen) {
                            if matches!(self.peek_kind(), TokenKind::String) {
                                let tok = self.bump();
                                let v = tok.text.trim_matches('"').to_string();
                                if v != "auto" {
                                    b.abi_pin = Some(v);
                                }
                            } else {
                                let key = self.expect_ident()?;
                                if key == "auto" && !self.at(TokenKind::Eq) {
                                    // `@belt(auto)` — enforce C-ABI safety & @ffi_gate without an inline hash pin.
                                    if !self.eat_if(TokenKind::Comma) {
                                        break;
                                    }
                                    continue;
                                }
                                self.eat(TokenKind::Eq)?;
                                match key.as_str() {
                                    "abi" | "sha256" => {
                                        let tok = match &self.peek().kind {
                                            TokenKind::String => self.bump(),
                                            _ => return Err("@belt(abi = ...) expects a string literal".to_string()),
                                        };
                                        b.abi_pin = Some(tok.text.trim_matches('"').to_string());
                                    }
                                    "version" | "v" => {
                                        if !matches!(self.peek_kind(), TokenKind::Int) {
                                            return Err("@belt(version = ...) expects an integer".to_string());
                                        }
                                        let tok = self.bump();
                                        b.version = tok.int.max(0) as u32;
                                    }
                                    _ => return Err(format!("unknown @belt key '{key}'; expected 'abi' or 'version'")),
                                }
                            }
                            if !self.eat_if(TokenKind::Comma) {
                                break;
                            }
                        }
                        self.eat(TokenKind::RParen)?;
                    }
                }
                "ffi_gate" | "gate" => {
                    self.eat(TokenKind::LParen)?;
                    let list = ffi_gates.get_or_insert_with(Vec::new);
                    while !self.at(TokenKind::RParen) {
                        let sym = match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => self.expect_ident()?,
                        };
                        list.push(sym);
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                }
                "proof_gate" => {
                    let pg = proof_gate.get_or_insert_with(ProofGateSpec::default);
                    if self.eat_if(TokenKind::LParen) {
                        while !self.at(TokenKind::RParen) {
                            let key = self.expect_ident()?;
                            if key == "strict" && !self.at(TokenKind::Eq) {
                                pg.max_holes = Some(0);
                                pg.fail_on_counterexample = true;
                            } else {
                                self.eat(TokenKind::Eq)?;
                                match key.as_str() {
                                    "max_holes" | "holes" => {
                                        if !matches!(self.peek_kind(), TokenKind::Int) {
                                            return Err("@proof_gate(max_holes = ...) expects an integer".to_string());
                                        }
                                        let tok = self.bump();
                                        pg.max_holes = Some(tok.int.max(0) as u32);
                                    }
                                    "counterexample" | "ce" => {
                                        match self.peek_kind() {
                                            TokenKind::True => { self.bump(); pg.fail_on_counterexample = true; }
                                            TokenKind::False => { self.bump(); pg.fail_on_counterexample = false; }
                                            _ => return Err("@proof_gate(counterexample = ...) expects true or false".to_string()),
                                        }
                                    }
                                    "pin" | "backstop" => {
                                        let tok = match &self.peek().kind {
                                            TokenKind::String => self.bump(),
                                            _ => return Err("@proof_gate(pin = ...) expects a string literal".to_string()),
                                        };
                                        pg.pinned_backstops.push(tok.text.trim_matches('"').to_string());
                                    }
                                    _ => return Err(format!("unknown @proof_gate key '{key}'; expected 'strict', 'max_holes', 'counterexample', or 'pin'")),
                                }
                            }
                            if !self.eat_if(TokenKind::Comma) {
                                break;
                            }
                        }
                        self.eat(TokenKind::RParen)?;
                    }
                }
                "assume" => {
                    let reason = if self.eat_if(TokenKind::LParen) {
                        let r = match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => return Err("@assume(...) expects a string literal reason".to_string()),
                        };
                        self.eat(TokenKind::RParen)?;
                        r
                    } else {
                        "unverified assumption".to_string()
                    };
                    assumes.push(reason);
                }
                "epoch" => {
                    let ep = epoch.get_or_insert(SchemaEpochSpec {
                        family: None,
                        version: 1,
                        pin: None,
                    });
                    if self.eat_if(TokenKind::LParen) {
                        while !self.at(TokenKind::RParen) {
                            if matches!(self.peek_kind(), TokenKind::Int) {
                                let tok = self.bump();
                                ep.version = tok.int.max(0) as u32;
                            } else {
                                let key = self.expect_ident()?;
                                self.eat(TokenKind::Eq)?;
                                match key.as_str() {
                                    "family" | "name" => {
                                        let tok = match &self.peek().kind {
                                            TokenKind::String => self.bump(),
                                            _ => return Err("@epoch(family = ...) expects a string literal".to_string()),
                                        };
                                        ep.family = Some(tok.text.trim_matches('"').to_string());
                                    }
                                    "version" | "v" | "epoch" => {
                                        if !matches!(self.peek_kind(), TokenKind::Int) {
                                            return Err("@epoch(version = ...) expects an integer".to_string());
                                        }
                                        let tok = self.bump();
                                        ep.version = tok.int.max(0) as u32;
                                    }
                                    "pin" | "sha256" => {
                                        let tok = match &self.peek().kind {
                                            TokenKind::String => self.bump(),
                                            _ => return Err("@epoch(pin = ...) expects a string literal".to_string()),
                                        };
                                        ep.pin = Some(tok.text.trim_matches('"').to_string());
                                    }
                                    _ => return Err(format!("unknown @epoch key '{key}'; expected 'family', 'version', or 'pin'")),
                                }
                            }
                            if !self.eat_if(TokenKind::Comma) {
                                break;
                            }
                        }
                        self.eat(TokenKind::RParen)?;
                    }
                }
                "migrate" => {
                    self.eat(TokenKind::LParen)?;
                    let mut from_rec: Option<String> = None;
                    let mut to_rec: Option<String> = None;
                    while !self.at(TokenKind::RParen) {
                        let key = match self.peek_kind() {
                            TokenKind::Ident | TokenKind::From | TokenKind::Record => self.bump().text,
                            _ => self.expect_ident()?,
                        };
                        self.eat(TokenKind::Eq)?;
                        let val = match &self.peek().kind {
                            TokenKind::String => {
                                let tok = self.bump();
                                tok.text.trim_matches('"').to_string()
                            }
                            _ => self.expect_ident()?,
                        };
                        match key.as_str() {
                            "from" => from_rec = Some(val),
                            "to" => to_rec = Some(val),
                            _ => return Err(format!("unknown @migrate key '{key}'; expected 'from' or 'to'")),
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    let from_record = from_rec.ok_or_else(|| "@migrate requires 'from = ...'".to_string())?;
                    let to_record = to_rec.ok_or_else(|| "@migrate requires 'to = ...'".to_string())?;
                    migration = Some(MigrationSpec { from_record, to_record });
                }
                "schema_boundary" => {
                    self.eat(TokenKind::LParen)?;
                    let mut rec_name: Option<String> = None;
                    let mut expected: Option<String> = None;
                    let mut expected_fields: Option<String> = None;
                    while !self.at(TokenKind::RParen) {
                        let key = match self.peek_kind() {
                            TokenKind::Ident | TokenKind::Record | TokenKind::From => self.bump().text,
                            _ => self.expect_ident()?,
                        };
                        self.eat(TokenKind::Eq)?;
                        let tok = match &self.peek().kind {
                            TokenKind::String => self.bump(),
                            _ => return Err("@schema_boundary values must be string literals".to_string()),
                        };
                        let val = tok.text.trim_matches('"').to_string();
                        match key.as_str() {
                            "record" | "schema" => rec_name = Some(val),
                            "expected" | "sha256" | "pin" => expected = Some(val),
                            "expected_fields" | "fields" => expected_fields = Some(val),
                            _ => return Err(format!("unknown @schema_boundary key '{key}'")),
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    schema_boundaries.push(SchemaBoundarySpec {
                        record_name: rec_name.ok_or_else(|| "@schema_boundary requires 'record = ...'".to_string())?,
                        expected_sha256: expected.ok_or_else(|| "@schema_boundary requires 'expected = ...'".to_string())?,
                        expected_fields,
                    });
                }
                "pure" => {
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    ch.grade = Some(PurityGrade::Pure);
                }
                "unpure" => {
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    ch.grade = Some(PurityGrade::Unpure);
                }
                "grade" => {
                    self.eat(TokenKind::LParen)?;
                    let tok = match &self.peek().kind {
                        TokenKind::String => self.bump(),
                        _ => return Err("@grade(...) expects a string literal ('pure', 'delta_g', 'delta_l', 'unpure', 'opaque')".to_string()),
                    };
                    let val = tok.text.trim_matches('"').to_ascii_lowercase();
                    self.eat(TokenKind::RParen)?;
                    let g = match val.as_str() {
                        "pure" => PurityGrade::Pure,
                        "delta_g" | "g" => PurityGrade::DeltaG,
                        "delta_l" | "l" => PurityGrade::DeltaL,
                        "unpure" => PurityGrade::Unpure,
                        "opaque" => PurityGrade::Opaque,
                        _ => return Err(format!("unknown @grade '{val}'; expected pure, delta_g, delta_l, unpure, or opaque")),
                    };
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    ch.grade = Some(g);
                }
                "sealed" => {
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    ch.sealed = true;
                }
                "ghost" => {
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    if self.eat_if(TokenKind::LParen) {
                        while !self.at(TokenKind::RParen) {
                            let p = match &self.peek().kind {
                                TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                                _ => self.expect_ident()?,
                            };
                            ch.ghost_params.push(p);
                            if !self.eat_if(TokenKind::Comma) {
                                break;
                            }
                        }
                        self.eat(TokenKind::RParen)?;
                    } else {
                        ch.is_ghost_fn = true;
                    }
                }
                "tick_frozen" => {
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    ch.tick_frozen = true;
                }
                "tick_advance" => {
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    ch.tick_advance = true;
                }
                "tick_budget" => {
                    self.eat(TokenKind::LParen)?;
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    if matches!(self.peek_kind(), TokenKind::Int) {
                        ch.max_ticks = Some(self.bump().int.max(0) as u64);
                    } else {
                        let key = self.expect_ident()?;
                        self.eat(TokenKind::Eq)?;
                        if key != "max_ticks" && key != "ticks" {
                            return Err(format!("unknown @tick_budget key '{key}'; expected 'max_ticks'"));
                        }
                        if !matches!(self.peek_kind(), TokenKind::Int) {
                            return Err("@tick_budget expects an integer".to_string());
                        }
                        ch.max_ticks = Some(self.bump().int.max(0) as u64);
                    }
                    self.eat(TokenKind::RParen)?;
                }
                "observe" => {
                    self.eat(TokenKind::LParen)?;
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    if matches!(self.peek_kind(), TokenKind::Int) {
                        ch.observe_cost = Some(self.bump().int.max(0) as u64);
                    } else {
                        let key = self.expect_ident()?;
                        self.eat(TokenKind::Eq)?;
                        if key != "cost" {
                            return Err(format!("unknown @observe key '{key}'; expected 'cost'"));
                        }
                        if !matches!(self.peek_kind(), TokenKind::Int) {
                            return Err("@observe(cost = ...) expects an integer".to_string());
                        }
                        ch.observe_cost = Some(self.bump().int.max(0) as u64);
                    }
                    self.eat(TokenKind::RParen)?;
                }
                "observe_budget" => {
                    self.eat(TokenKind::LParen)?;
                    let ch = chronicle.get_or_insert_with(ChronicleSpec::default);
                    if matches!(self.peek_kind(), TokenKind::Int) {
                        ch.max_observe_cost = Some(self.bump().int.max(0) as u64);
                    } else {
                        let key = self.expect_ident()?;
                        self.eat(TokenKind::Eq)?;
                        if key != "max_cost" && key != "cost" {
                            return Err(format!("unknown @observe_budget key '{key}'; expected 'max_cost'"));
                        }
                        if !matches!(self.peek_kind(), TokenKind::Int) {
                            return Err("@observe_budget expects an integer".to_string());
                        }
                        ch.max_observe_cost = Some(self.bump().int.max(0) as u64);
                    }
                    self.eat(TokenKind::RParen)?;
                }
                "well" => {
                    self.eat(TokenKind::LParen)?;
                    let mut id: Option<String> = None;
                    let mut pin: Option<String> = None;
                    while !self.at(TokenKind::RParen) {
                        if matches!(self.peek_kind(), TokenKind::String) {
                            id = Some(self.bump().text.trim_matches('"').to_string());
                        } else {
                            let key = self.expect_ident()?;
                            self.eat(TokenKind::Eq)?;
                            let val = match &self.peek().kind {
                                TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                                _ => return Err("@well(...) values must be string literals".to_string()),
                            };
                            match key.as_str() {
                                "id" | "name" => id = Some(val),
                                "pin" | "sha256" => pin = Some(val),
                                _ => return Err(format!("unknown @well key '{key}'; expected 'id' or 'pin'")),
                            }
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    well = Some(WellSpec {
                        id: id.ok_or_else(|| "@well(...) requires an id".to_string())?,
                        pin,
                    });
                }
                "patch" => {
                    self.eat(TokenKind::LParen)?;
                    let target = if matches!(self.peek_kind(), TokenKind::String) {
                        self.bump().text.trim_matches('"').to_string()
                    } else {
                        let key = self.expect_ident()?;
                        self.eat(TokenKind::Eq)?;
                        if key != "target" && key != "fn" {
                            return Err(format!("unknown @patch key '{key}'; expected 'target'"));
                        }
                        match &self.peek().kind {
                            TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                            _ => self.expect_ident()?,
                        }
                    };
                    self.eat(TokenKind::RParen)?;
                    patch = Some(PatchSpec { target });
                }
                "overlay" => {
                    self.eat(TokenKind::LParen)?;
                    let mut name: Option<String> = None;
                    let mut base: Option<String> = None;
                    let mut priority: i64 = 0;
                    while !self.at(TokenKind::RParen) {
                        let key = self.expect_ident()?;
                        self.eat(TokenKind::Eq)?;
                        match key.as_str() {
                            "name" | "id" => {
                                name = Some(match &self.peek().kind {
                                    TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                                    _ => self.expect_ident()?,
                                });
                            }
                            "base" | "target" => {
                                base = Some(match &self.peek().kind {
                                    TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                                    _ => self.expect_ident()?,
                                });
                            }
                            "priority" | "prio" => {
                                if !matches!(self.peek_kind(), TokenKind::Int) {
                                    return Err("@overlay(priority = ...) expects an integer".to_string());
                                }
                                priority = self.bump().int;
                            }
                            _ => return Err(format!("unknown @overlay key '{key}'; expected 'name', 'base', or 'priority'")),
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    overlay = Some(OverlaySpec {
                        name: name.ok_or_else(|| "@overlay requires 'name = ...'".to_string())?,
                        base: base.ok_or_else(|| "@overlay requires 'base = ...'".to_string())?,
                        priority,
                    });
                }
                "attempt" | "fork" => {
                    self.eat(TokenKind::LParen)?;
                    let mut fork_id: Option<String> = None;
                    let mut failures: u32 = 0;
                    while !self.at(TokenKind::RParen) {
                        if matches!(self.peek_kind(), TokenKind::String) {
                            fork_id = Some(self.bump().text.trim_matches('"').to_string());
                        } else {
                            let key = self.expect_ident()?;
                            self.eat(TokenKind::Eq)?;
                            match key.as_str() {
                                "fork" | "id" => {
                                    fork_id = Some(match &self.peek().kind {
                                        TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                                        _ => self.expect_ident()?,
                                    });
                                }
                                "failures" | "retries" | "kills" => {
                                    if !matches!(self.peek_kind(), TokenKind::Int) {
                                        return Err("@attempt(failures = ...) expects an integer".to_string());
                                    }
                                    failures = self.bump().int.max(0) as u32;
                                }
                                _ => return Err(format!("unknown @attempt key '{key}'; expected 'fork' or 'failures'")),
                            }
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    attempt = Some(AttemptSpec {
                        fork_id: fork_id.ok_or_else(|| "@attempt requires 'fork = ...'".to_string())?,
                        failures,
                    });
                }
                "gap" => {
                    self.eat(TokenKind::LParen)?;
                    let mut gid: Option<String> = None;
                    let mut reason = String::new();
                    let mut blocking = true;
                    while !self.at(TokenKind::RParen) {
                        if matches!(self.peek_kind(), TokenKind::String) && gid.is_none() {
                            gid = Some(self.bump().text.trim_matches('"').to_string());
                        } else {
                            let key = self.expect_ident()?;
                            self.eat(TokenKind::Eq)?;
                            match key.as_str() {
                                "id" => {
                                    gid = Some(match &self.peek().kind {
                                        TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                                        _ => self.expect_ident()?,
                                    });
                                }
                                "reason" | "msg" => {
                                    reason = match &self.peek().kind {
                                        TokenKind::String => self.bump().text.trim_matches('"').to_string(),
                                        _ => self.expect_ident()?,
                                    };
                                }
                                "blocking" => {
                                    blocking = match self.peek_kind() {
                                        TokenKind::True => { self.bump(); true }
                                        TokenKind::False => { self.bump(); false }
                                        _ => return Err("@gap(blocking = ...) expects 'true' or 'false'".to_string()),
                                    };
                                }
                                _ => return Err(format!("unknown @gap key '{key}'; expected 'id', 'reason', or 'blocking'")),
                            }
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    gap = Some(GapSpec {
                        id: gid.ok_or_else(|| "@gap requires \'id = \"S...\"|\"H...\"\'".to_string())?,
                        reason,
                        blocking,
                    });
                }
                "derive" => {
                    self.eat(TokenKind::LParen)?;
                    while !self.at(TokenKind::RParen) && !self.at(TokenKind::Eof) {
                        let tr = self.expect_ident()?;
                        if tr != "Eq" && tr != "Debug" && tr != "Json" {
                            return Err(format!(
                                "unknown @derive trait '{tr}' (supported: Eq, Debug, Json) [E1701]"
                            ));
                        }
                        if !derives.contains(&tr) {
                            derives.push(tr);
                        }
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                }
                "prop" => {
                    let mut cases = 32usize;
                    if self.eat_if(TokenKind::LParen) {
                        while !self.at(TokenKind::RParen) && !self.at(TokenKind::Eof) {
                            if self.at(TokenKind::Int) {
                                let tok = self.bump();
                                cases = tok.text.parse::<usize>().unwrap_or(32).max(1);
                            } else {
                                let key = self.expect_ident()?;
                                self.eat(TokenKind::Eq)?;
                                let tok = self.bump();
                                if key == "cases" {
                                    cases = tok.text.parse::<usize>().unwrap_or(32).max(1);
                                }
                            }
                            if !self.eat_if(TokenKind::Comma) {
                                break;
                            }
                        }
                        self.eat(TokenKind::RParen)?;
                    }
                    prop_cases = Some(cases);
                }
                _ => return Err(format!("unknown attribute '@{attr}'")),
            }
        }
        Ok((export_name, symbol_name, budget, warrant, belt, ffi_gates, proof_gate, assumes, epoch, migration, schema_boundaries, chronicle, well, patch, overlay, attempt, gap, derives, prop_cases))
    }

    /// `fn name(params) -> T` with no body, for `extern` blocks.
    fn parse_extern_fn(&mut self) -> Result<FnItem, String> {
        let start_span = self.peek().span;
        self.eat(TokenKind::Fn)?;
        let name = self.expect_ident()?;
        self.eat(TokenKind::LParen)?;
        let mut params = Vec::new();
        if !self.at(TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                if !self.eat_if(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.eat(TokenKind::RParen)?;
        let ret = if self.eat_if(TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        Ok(FnItem {
            is_async: false,
            is_static: false,
            is_abstract: true,
            is_verified: false,
            access: Access::Open,
            name,
            type_params: Vec::new(),
            params,
            ret,
            // Wave 15 (Impl-T): extern declarations take no contract
            // clauses (there is no body to lower an entry/exit
            // assertion into; the parser stops after the return type,
            // so a clause here is a parse error by construction).
            requires: Vec::new(),
            ensures: Vec::new(),
            body: Vec::new(),
            export_name: None,
            symbol_name: None,
            budget: None,
            warrant: None,
            belt: None,
            ffi_gates: None,
            proof_gate: None,
            assumes: Vec::new(),
            migration: None,
            schema_boundaries: Vec::new(),
            chronicle: None,
            well: None,
            patch: None,
            overlay: None,
            attempt: None,
            gap: None,
            prop_cases: None,
            span: start_span.merge(self.prev_span()),
        })
    }

    fn parse_fn(&mut self) -> Result<FnItem, String> {
        let start_span = self.peek().span;
        let is_verified = self.eat_if(TokenKind::Verified);
        let is_abstract = self.eat_if(TokenKind::Abstract);
        let access = if self.eat_if(TokenKind::Open) {
            Access::Open
        } else if self.eat_if(TokenKind::Closed) {
            Access::Closed
        } else if self.eat_if(TokenKind::Guarded) {
            Access::Guarded
        } else {
            Access::Open
        };
        let is_async = self.eat_if(TokenKind::Async);
        self.eat(TokenKind::Fn)?;
        let mut name = self.expect_ident()?;
        if self.eat_if(TokenKind::Dot) {
            let vname = self.expect_ident()?;
            name = format!("{name}.{vname}");
        }
        let mut type_params = Vec::new();
        if self.eat_if(TokenKind::Lt) {
            type_params.push(self.parse_type_param()?);
            while self.eat_if(TokenKind::Comma) {
                type_params.push(self.parse_type_param()?);
            }
            self.eat_gt()?;
        }
        self.eat(TokenKind::LParen)?;
        let mut params = Vec::new();
        if !self.at(TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                if !self.eat_if(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.eat(TokenKind::RParen)?;
        let ret = if self.eat_if(TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        // SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε —
        // the contract clause heads: zero or more requires/ensures
        // clauses between the signature and the body (conjunction;
        // each is one parenthesized condition over the existing
        // expression grammar — no new expression forms).
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        loop {
            if self.eat_if(TokenKind::Requires) {
                requires.push(self.parse_contract_clause()?);
            } else if self.eat_if(TokenKind::Ensures) {
                ensures.push(self.parse_contract_clause()?);
            } else {
                break;
            }
        }
        // `abstract fn f() -> T` declares a signature with no body.
        let body = if is_abstract {
            Vec::new()
        } else {
            let has_lbrace = self.at(TokenKind::LBrace);
            let parsed = self.parse_block();
            match parsed {
                Ok(b) => b,
                Err(e) => {
                    if !has_lbrace {
                        return Err(format!(
                            "{e} (a method with no body must be declared `abstract fn {name}`)"
                        ));
                    }
                    return Err(e);
                }
            }
        };
        Ok(FnItem {
            is_async,
            is_static: false,
            is_abstract,
            is_verified,
            access,
            name,
            type_params,
            params,
            ret,
            requires,
            ensures,
            body,
            export_name: None,
            symbol_name: None,
            budget: None,
            warrant: None,
            belt: None,
            ffi_gates: None,
            proof_gate: None,
            assumes: Vec::new(),
            migration: None,
            schema_boundaries: Vec::new(),
            chronicle: None,
            well: None,
            patch: None,
            overlay: None,
            attempt: None,
            gap: None,
            prop_cases: None,
            span: start_span.merge(self.prev_span()),
        })
    }

    /// Wave 15 (Impl-T): one parenthesized contract condition. The
    /// grammar is the existing expression grammar; the one clause-level
    /// rewrite is the COMPARISON-CHAIN desugar — the parser is
    /// left-associative, so `0 <= i < xs.length()` parses as
    /// `(0 <= i) < xs.length()` (a bool compared against an int);
    /// inside a contract clause the standard mathematical reading is
    /// the conjunction `0 <= i and i < xs.length()`, so nested
    /// comparison chains are re-joined into `and` trees (the middle
    /// term is shared, not re-evaluated — the runtime lowering sees
    /// the correct chain semantics, which is what makes the degraded
    /// runtime assertion sound).
    fn parse_contract_clause(&mut self) -> Result<Expr, String> {
        self.eat(TokenKind::LParen)?;
        let e = self.parse_expr()?;
        self.eat(TokenKind::RParen)?;
        Ok(desugar_compare_chains(e))
    }

    fn parse_param(&mut self) -> Result<Param, String> {
        let is_inout = self.eat_if(TokenKind::Inout);
        let ty = self.parse_type()?;
        let name = self.expect_ident()?;
        let default = if self.eat_if(TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        Ok(Param {
            is_inout,
            ty,
            name,
            default,
        })
    }

    fn parse_blueprint(&mut self) -> Result<BlueprintItem, String> {
        let start = self.peek().span;
        let is_resource = self.eat_if(TokenKind::Resource);
        if !is_resource {
            self.eat(TokenKind::Blueprint)?;
        } else {
            self.eat_if(TokenKind::Blueprint);
        }
        let name = self.expect_ident()?;
        let mut type_params = Vec::new();
        if self.eat_if(TokenKind::Lt) {
            type_params.push(self.parse_type_param()?);
            while self.eat_if(TokenKind::Comma) {
                type_params.push(self.parse_type_param()?);
            }
            self.eat_gt()?;
        }
        let mut parent = None;
        let mut contracts = Vec::new();
        if self.eat_if(TokenKind::From) {
            parent = Some(self.expect_ident()?);
        }
        if self.eat_if(TokenKind::Follows) {
            contracts.push(self.expect_ident()?);
            while self.eat_if(TokenKind::Comma) {
                contracts.push(self.expect_ident()?);
            }
        }
        self.eat(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            if self.at(TokenKind::At) {
                let attrs = self.parse_fn_attrs()?;
                let is_static = self.eat_if(TokenKind::Static);
                let mut m = self.parse_fn()?;
                m.is_static = is_static;
                if attrs.3.is_some() {
                    m.warrant = attrs.3;
                }
                if attrs.11.is_some() {
                    m.chronicle = attrs.11;
                }
                if attrs.18.is_some() {
                    m.prop_cases = attrs.18;
                }
                methods.push(m);
            } else if self.at(TokenKind::Static) {
                self.bump();
                let mut m = self.parse_fn()?;
                m.is_static = true;
                methods.push(m);
            } else if self.at(TokenKind::Fn)
                || self.at(TokenKind::Async)
                || self.at(TokenKind::Abstract)
                || ((self.at(TokenKind::Open)
                    || self.at(TokenKind::Closed)
                    || self.at(TokenKind::Guarded))
                    && matches!(self.peek_n(1), TokenKind::Fn | TokenKind::Async))
            {
                methods.push(self.parse_fn()?);
            } else {
                fields.push(self.parse_field()?);
            }
        }
        self.eat(TokenKind::RBrace)?;
        Ok(BlueprintItem {
            name,
            is_resource,
            type_params,
            parent,
            contracts,
            fields,
            methods,
            derives: Vec::new(),
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_record(&mut self) -> Result<RecordItem, String> {
        let start = self.eat(TokenKind::Record)?;
        let name = self.expect_ident()?;
        self.eat(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            fields.push(self.parse_field()?);
        }
        self.eat(TokenKind::RBrace)?;
        Ok(RecordItem {
            name,
            fields,
            packed: false,
            epoch: None,
            derives: Vec::new(),
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_packed_record(&mut self) -> Result<RecordItem, String> {
        let start = self.eat(TokenKind::PackedKw)?;
        self.eat(TokenKind::Record)?;
        let name = self.expect_ident()?;
        self.eat(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            fields.push(self.parse_field()?);
        }
        self.eat(TokenKind::RBrace)?;
        Ok(RecordItem {
            name,
            fields,
            packed: true,
            epoch: None,
            derives: Vec::new(),
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_enum(&mut self) -> Result<EnumItem, String> {
        let start = self.eat(TokenKind::EnumKw)?;
        let name = self.expect_ident()?;
        self.eat(TokenKind::LBrace)?;
        let mut variants = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            let v_start = self.peek().span;
            let v_name = self.expect_ident()?;
            let mut fields = Vec::new();
            if self.eat_if(TokenKind::LParen) {
                if !self.at(TokenKind::RParen) {
                    loop {
                        let ty = self.parse_type()?;
                        let fname = if !self.at(TokenKind::Comma) && !self.at(TokenKind::RParen) {
                            self.expect_ident()?
                        } else {
                            format!("_{}", fields.len())
                        };
                        fields.push(crate::ast::Field {
                            name: fname,
                            ty,
                            access: crate::ast::Access::Open,
                            init: None,
                        });
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.eat(TokenKind::RParen)?;
            }
            variants.push(crate::ast::EnumVariant {
                name: v_name,
                fields,
                span: v_start.merge(self.prev_span()),
            });
            self.eat_if(TokenKind::Comma);
        }
        self.eat(TokenKind::RBrace)?;
        if variants.is_empty() {
            return Err(self.error("enum needs at least one variant"));
        }
        Ok(EnumItem {
            name,
            variants,
            derives: Vec::new(),
            span: start.merge(self.prev_span()),
        })
    }

    /// `extern "sqlite3" { fn sqlite3_open(ptr path, ptr db) -> int }`
    fn parse_extern(&mut self) -> Result<ExternItem, String> {
        let start = self.eat(TokenKind::Extern)?;
        let lib = match &self.peek().kind {
            TokenKind::String => {
                let t = self.bump();
                t.text.trim_matches('"').to_string()
            }
            _ => String::new(),
        };
        self.eat(TokenKind::LBrace)?;
        let mut funcs = Vec::new();
        let mut structs = Vec::new();
        let mut consts = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            // A3 (PRODUCTION_READY_UPGRADE.md): the extern block also
            // accepts `struct Name { fields }` (a C-layout record) and
            // `const NAME = <int literal>` (a C constant), the two
            // things every OS binding needs — declared inside the same
            // block the user approved.
            if self.peek().kind == TokenKind::Ident && self.peek().text == "struct" {
                let s_start = self.peek().span;
                self.bump();
                let name = self.expect_ident()?;
                self.eat(TokenKind::LBrace)?;
                let mut fields = Vec::new();
                while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
                    fields.push(self.parse_field()?);
                }
                self.eat(TokenKind::RBrace)?;
                structs.push(RecordItem {
                    name,
                    fields,
                    packed: true,
                    epoch: None,
                    derives: Vec::new(),
                    span: s_start.merge(self.prev_span()),
                });
                continue;
            }
            if self.at(TokenKind::Const) {
                let c_start = self.peek().span;
                self.bump();
                let name = self.expect_ident()?;
                self.eat(TokenKind::Eq)?;
                let tok = self.bump();
                if tok.kind != TokenKind::Int {
                    return Err(format!(
                        "{}: extern const '{}' needs an integer literal",
                        c_start, name
                    ));
                }
                consts.push(ExternConst {
                    name,
                    value: tok.int,
                    span: c_start.merge(self.prev_span()),
                });
                continue;
            }
            let attrs = self.parse_fn_attrs()?;
            let mut f = self.parse_extern_fn()?;
            f.export_name = attrs.0;
            if attrs.1.is_some() {
                f.symbol_name = attrs.1;
            }
            if attrs.2.is_some() {
                f.budget = attrs.2;
            }
            if attrs.3.is_some() {
                f.warrant = attrs.3;
            }
            if attrs.4.is_some() {
                f.belt = attrs.4;
            }
            if attrs.11.is_some() {
                f.chronicle = attrs.11;
            }
            if attrs.5.is_some() {
                f.ffi_gates = attrs.5;
            }
            funcs.push(f);
        }
        self.eat(TokenKind::RBrace)?;
        Ok(ExternItem {
            lib,
            funcs,
            structs,
            consts,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_extension(&mut self) -> Result<ExtensionItem, String> {
        let start = self.eat(TokenKind::Extension)?;
        let ty = self.parse_type()?;
        self.eat(TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            if self.at(TokenKind::At) {
                let attrs = self.parse_fn_attrs()?;
                let is_static = self.eat_if(TokenKind::Static);
                let mut m = self.parse_fn()?;
                m.is_static = is_static;
                if attrs.3.is_some() {
                    m.warrant = attrs.3;
                }
                if attrs.11.is_some() {
                    m.chronicle = attrs.11;
                }
                if attrs.18.is_some() {
                    m.prop_cases = attrs.18;
                }
                methods.push(m);
            } else if self.at(TokenKind::Static) {
                self.bump(); // consume "static"
                let mut m = self.parse_fn()?;
                m.is_static = true;
                methods.push(m);
            } else {
                methods.push(self.parse_fn()?);
            }
        }
        self.eat(TokenKind::RBrace)?;
        Ok(ExtensionItem {
            ty,
            methods,
            span: start.merge(self.prev_span()),
        })
    }

    /// `T`, `T: Bound`, `out T`, `in T`, or `out T: Bound`.
    ///
    /// `out` / `in` are contextual keywords: they only introduce a variance
    /// here, so `str out = ""` still parses as an ordinary declaration.
    fn parse_type_param(&mut self) -> Result<TypeParam, String> {
        let variance = if self.at_variance_marker() {
            if self.peek().text == "out" {
                self.bump();
                Variance::Covariant
            } else {
                self.bump();
                Variance::Contravariant
            }
        } else {
            Variance::Invariant
        };
        let name = self.expect_ident()?;
        let bound = if self.eat(TokenKind::Colon).is_ok() {
            Some(self.expect_ident()?)
        } else {
            None
        };
        Ok(TypeParam {
            name,
            bound,
            variance,
        })
    }

    fn parse_field(&mut self) -> Result<Field, String> {
        let access = if self.eat_if(TokenKind::Open) {
            Access::Open
        } else if self.eat_if(TokenKind::Closed) {
            Access::Closed
        } else if self.eat_if(TokenKind::Guarded) {
            Access::Guarded
        } else {
            Access::Open
        };
        let ty = self.parse_type()?;
        let name = self.expect_ident()?;
        let init = if self.eat_if(TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        Ok(Field {
            access,
            ty,
            name,
            init,
        })
    }

    fn parse_contract(&mut self) -> Result<ContractItem, String> {
        let start = self.eat(TokenKind::Contract)?;
        let name = self.expect_ident()?;
        self.eat(TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            let mstart = self.eat(TokenKind::Fn)?;
            let mname = self.expect_ident()?;
            self.eat(TokenKind::LParen)?;
            let mut params = Vec::new();
            if !self.at(TokenKind::RParen) {
                loop {
                    params.push(self.parse_param()?);
                    if !self.eat_if(TokenKind::Comma) {
                        break;
                    }
                }
            }
            self.eat(TokenKind::RParen)?;
            let ret = if self.eat_if(TokenKind::Arrow) {
                Some(self.parse_type()?)
            } else {
                None
            };
            methods.push(ContractMethod {
                name: mname,
                params,
                ret,
                span: mstart.merge(self.prev_span()),
            });
        }
        self.eat(TokenKind::RBrace)?;
        Ok(ContractItem {
            name,
            methods,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_type(&mut self) -> Result<TypeAst, String> {
        let mut ty = self.parse_type_base()?;
        if self.eat_if(TokenKind::Question) {
            ty = TypeAst::Optional(Box::new(ty));
        }
        Ok(ty)
    }

    fn parse_type_base(&mut self) -> Result<TypeAst, String> {
        if self.eat_if(TokenKind::LParen) {
            let mut parts = vec![self.parse_type()?];
            self.eat(TokenKind::Comma)?;
            parts.push(self.parse_type()?);
            while self.eat_if(TokenKind::Comma) {
                parts.push(self.parse_type()?);
            }
            self.eat(TokenKind::RParen)?;
            return Ok(TypeAst::Tuple(parts));
        }
        match self.peek_kind() {
            TokenKind::IntKw => {
                self.bump();
                Ok(TypeAst::Int)
            }
            TokenKind::I8Kw => {
                self.bump();
                Ok(TypeAst::I8)
            }
            TokenKind::I16Kw => {
                self.bump();
                Ok(TypeAst::I16)
            }
            TokenKind::I32Kw => {
                self.bump();
                Ok(TypeAst::I32)
            }
            TokenKind::U8Kw => {
                self.bump();
                Ok(TypeAst::U8)
            }
            TokenKind::U16Kw => {
                self.bump();
                Ok(TypeAst::U16)
            }
            TokenKind::U32Kw => {
                self.bump();
                Ok(TypeAst::U32)
            }
            TokenKind::U64Kw => {
                self.bump();
                Ok(TypeAst::U64)
            }
            TokenKind::FloatKw => {
                self.bump();
                Ok(TypeAst::Float)
            }
            TokenKind::StrKw => {
                self.bump();
                Ok(TypeAst::Str)
            }
            TokenKind::BoolKw => {
                self.bump();
                Ok(TypeAst::Bool)
            }
            TokenKind::ByteKw => {
                self.bump();
                Ok(TypeAst::Byte)
            }
            TokenKind::ErrorKw => {
                self.bump();
                Ok(TypeAst::Error)
            }
            TokenKind::DecKw => {
                self.bump();
                self.eat(TokenKind::LParen)?;
                let n = self.expect_int()?;
                self.eat(TokenKind::RParen)?;
                Ok(TypeAst::Dec(n as u32))
            }
            TokenKind::ListKw => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::List(Box::new(inner)))
            }
            TokenKind::MapKw => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let k = self.parse_type()?;
                self.eat(TokenKind::Comma)?;
                let v = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Map(Box::new(k), Box::new(v)))
            }
            TokenKind::Chan => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Chan(Box::new(inner)))
            }
            TokenKind::RefKw => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Ref(Box::new(inner)))
            }
            // A4 (PRODUCTION_READY_UPGRADE.md): `own<T>` — an owned
            // handle, moved on assignment. Parsed as a soft keyword
            // (no TokenKind — programs using 'own' as a type name
            // keep working).
            TokenKind::Ident if self.peek().text == "own" => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Own(Box::new(inner)))
            }
            TokenKind::Fn => {
                self.bump();
                self.eat(TokenKind::LParen)?;
                let mut params = Vec::new();
                if !self.at(TokenKind::RParen) {
                    loop {
                        params.push(self.parse_type()?);
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.eat(TokenKind::RParen)?;
                let ret = if self.eat_if(TokenKind::Arrow) {
                    Some(Box::new(self.parse_type()?))
                } else {
                    None
                };
                Ok(TypeAst::Fn { params, ret })
            }
            TokenKind::AnyKw => {
                self.bump();
                Ok(TypeAst::Any)
            }
            TokenKind::Ptr => {
                self.bump();
                Ok(TypeAst::Ptr)
            }
            TokenKind::Mut => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Mut(Box::new(inner)))
            }
            TokenKind::PoolKw => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Pool(Box::new(inner)))
            }
            TokenKind::HandleKw => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Handle(Box::new(inner)))
            }
            /* SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the
               self-relative link type — `link<T, u16>` (the 2-byte
               delta field). The explicit width must be u16 (the only
               implemented form — the pool-relative `link<T in pool,
               u32>` form is documented out of scope for this slice);
               the one-arg shorthand `link<T>` means the same u16 form. */
            TokenKind::LinkKw => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let inner = self.parse_type()?;
                if self.eat_if(TokenKind::Comma) {
                    self.eat(TokenKind::U16Kw)?;
                }
                self.eat_gt()?;
                Ok(TypeAst::Link(Box::new(inner)))
            }
            /* SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the
               SFC layout types — A2 §2.4's decision table executable.
               `morton list<T, dims=[n1, n2]>`: the dims are integer
               literals (they are part of the TYPE; the checker's
               power-of-two rule fires at resolve time). `hilbert
               map<K, V>`: the d=2 point-key map (slice 1: int, int). */
            TokenKind::MortonKw => {
                self.bump();
                self.eat(TokenKind::ListKw)?;
                self.eat(TokenKind::Lt)?;
                let elem = self.parse_type()?;
                let mut dims = Vec::new();
                if self.eat_if(TokenKind::Comma) {
                    let kw = self.expect_ident()?;
                    if kw != "dims" {
                        return Err(self.error("expected 'dims' — the morton dims are a named type argument"));
                    }
                    self.eat(TokenKind::Eq)?;
                    self.eat(TokenKind::LBracket)?;
                    loop {
                        let d = self.expect_int()?;
                        dims.push(d);
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                    self.eat(TokenKind::RBracket)?;
                }
                self.eat_gt()?;
                Ok(TypeAst::Morton { elem: Box::new(elem), dims })
            }
            TokenKind::HilbertKw => {
                self.bump();
                self.eat(TokenKind::MapKw)?;
                self.eat(TokenKind::Lt)?;
                let k = self.parse_type()?;
                self.eat(TokenKind::Comma)?;
                let v = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Hilbert(Box::new(k), Box::new(v)))
            }
            /* SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the
               tape types — W2C's P5↔P2 elevation plan executable
               (§36–§38, §48 item 4). `tape<T>`: the δ₀-chronicle's
               type (lane-backed; the elem discipline — slice 1 is
               tape<int> — fires at the declaration site).
               `tape_delta(G|L)`: E1's extern-result annotation (the
               dec(n) keyword+parens precedent; the tier is validated
               HERE — G or L, anything else is a parse error, so the
               extern walk only ever sees a well-formed tier). */
            TokenKind::TapeKw => {
                self.bump();
                self.eat(TokenKind::Lt)?;
                let elem = self.parse_type()?;
                self.eat_gt()?;
                Ok(TypeAst::Tape(Box::new(elem)))
            }
            TokenKind::TapeDeltaKw => {
                self.bump();
                self.eat(TokenKind::LParen)?;
                let tier = self.expect_ident()?;
                let code = match tier.as_str() {
                    "G" => 1,
                    "L" => 2,
                    _ => {
                        return Err(self.error(
                            "expected the delta tier G or L — tape_delta(G|L) types \
                             the extern's results against the Tier-G carrier or a \
                             Tier-L carrier (W2C §1.1; E1)",
                        ));
                    }
                };
                self.eat(TokenKind::RParen)?;
                Ok(TypeAst::TapeDelta(code))
            }
            TokenKind::Ident => {
                let name = self.expect_ident()?;
                if self.at(TokenKind::Lt) {
                    // `Foo<Bar>` in type position. Guard against `a < b`
                    // comparisons: only treat `<` as a type argument list when
                    // a matching `>` closes it.
                    if self.looks_like_type_args() {
                        self.bump(); // `<`
                        let mut args = Vec::new();
                        if !self.at(TokenKind::Gt) {
                            loop {
                                args.push(self.parse_type()?);
                                if !self.eat_if(TokenKind::Comma) {
                                    break;
                                }
                            }
                        }
                        self.eat_gt()?;
                        return Ok(TypeAst::Generic(name, args));
                    }
                }
                Ok(TypeAst::Named(name))
            }
            _ => Err(self.error("expected type")),
        }
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.eat(TokenKind::LBrace)?;
        let mut stmts = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            stmts.push(self.parse_stmt()?);
        }
        self.eat(TokenKind::RBrace)?;
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, String> {
        match self.peek_kind() {
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Match => self.parse_match(),
            TokenKind::Return => {
                let start = self.bump().span;
                let value = if self.starts_expr() && !self.at(TokenKind::From) {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                let from_fn = if self.eat_if(TokenKind::From) {
                    Some(self.expect_ident()?)
                } else {
                    None
                };
                Ok(Stmt::Return {
                    value,
                    from_fn,
                    span: start.merge(self.prev_span()),
                })
            }
            TokenKind::Guard => {
                let start = self.bump().span;
                let has_paren = self.eat_if(TokenKind::LParen);
                let cond = self.parse_expr()?;
                if has_paren {
                    self.eat(TokenKind::RParen)?;
                }
                if !self.eat_if(TokenKind::Else) {
                    self.eat(TokenKind::Otherwise)?;
                }
                let else_body = self.parse_block()?;
                Ok(Stmt::Guard {
                    cond,
                    else_body,
                    span: start.merge(self.prev_span()),
                })
            }
            TokenKind::Errdefer => {
                let span = self.bump().span;
                let body = self.parse_block()?;
                Ok(Stmt::ErrDefer {
                    span: span.merge(self.prev_span()),
                    body,
                })
            }
            TokenKind::Region => {
                let span = self.bump().span;
                let body = self.parse_block()?;
                Ok(Stmt::Region {
                    span: span.merge(self.prev_span()),
                    body,
                })
            }
            TokenKind::Nursery => {
                let span = self.bump().span;
                let body = self.parse_block()?;
                Ok(Stmt::NurseryBlock {
                    span: span.merge(self.prev_span()),
                    body,
                })
            }
            // SWARM RABBIT HOLE — Wave 13 (Impl-R): the wave region —
            // the Region/Nursery block shape (parser.rs:733); the body
            // is one block, the seam cells are the module-scope
            // lcell-declared globals the body names (the checker's
            // capture walk derives the set — the spawn-capture
            // analysis shape).
            TokenKind::Wave => {
                let span = self.bump().span;
                let tile = if self.eat_if(TokenKind::LParen) {
                    let var = self.expect_ident()?;
                    self.eat(TokenKind::In)?;
                    let lo = self.parse_expr()?;
                    self.eat(TokenKind::DotDot)?;
                    let hi = self.parse_expr()?;
                    self.eat(TokenKind::RParen)?;
                    Some(WaveTileRange { var, lo, hi })
                } else {
                    None
                };
                let body = self.parse_block()?;
                Ok(Stmt::Wave {
                    tile,
                    span: span.merge(self.prev_span()),
                    body,
                })
            }
            TokenKind::Frozen => {
                let start = self.bump().span;
                self.eat(TokenKind::LParen)?;
                let mut names = Vec::new();
                if !self.at(TokenKind::RParen) {
                    loop {
                        names.push(self.expect_ident()?);
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.eat(TokenKind::RParen)?;
                let body = self.parse_block()?;
                Ok(Stmt::Frozen {
                    names,
                    body,
                    span: start.merge(self.prev_span()),
                })
            }
            // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the
            // `unfrozen (P) { ... }` window — Stmt::Frozen's pattern
            // (parser.rs:741), exactly one pool (the window is
            // per-pool: P's freelist is what a receiver could race).
            TokenKind::Unfrozen => {
                let start = self.bump().span;
                self.eat(TokenKind::LParen)?;
                let pool = self.expect_ident()?;
                self.eat(TokenKind::RParen)?;
                let body = self.parse_block()?;
                Ok(Stmt::Unfrozen {
                    pool,
                    body,
                    span: start.merge(self.prev_span()),
                })
            }
            TokenKind::Stop => {
                let span = self.bump().span;
                Ok(Stmt::Stop(span))
            }
            TokenKind::Skip => {
                let span = self.bump().span;
                Ok(Stmt::Skip(span))
            }
            TokenKind::Spawn => self.parse_spawn(),
            TokenKind::Goroutine => self.parse_goroutine(),
            TokenKind::Lock => self.parse_lock_stmt(),
            TokenKind::Asm => self.parse_asm(),
            TokenKind::New => self.parse_new(true),
            TokenKind::Const => self.parse_decl(true),
            TokenKind::Let => self.parse_decl(false),
            TokenKind::Chan => self.parse_typed_decl(),
            TokenKind::Defer => {
                let span = self.bump().span;
                let body = self.parse_block()?;
                Ok(Stmt::Defer {
                    span: span.merge(self.prev_span()),
                    body,
                })
            }
            TokenKind::Fn | TokenKind::Async | TokenKind::Verified => {
                if self.at(TokenKind::Fn) && matches!(self.peek_n(1), TokenKind::LParen) {
                    let expr = self.parse_expr()?;
                    self.finish_expr_stmt(expr)
                } else {
                    Ok(Stmt::NestedFn(self.parse_fn()?))
                }
            }
            k if is_type_start(k) => {
                if self.looks_like_new_without_keyword() {
                    self.parse_new(false)
                } else if self.looks_like_typed_decl() {
                    self.parse_typed_decl()
                } else {
                    let expr = self.parse_expr()?;
                    self.finish_expr_stmt(expr)
                }
            }
            _ => {
                let expr = self.parse_expr()?;
                self.finish_expr_stmt(expr)
            }
        }
    }

    fn finish_expr_stmt(&mut self, expr: Expr) -> Result<Stmt, String> {
        if let Some(op) = self.assign_op() {
            self.bump();
            let value = self.parse_expr()?;
            let span = expr.span.merge(value.span);
            return Ok(Stmt::Assign {
                target: expr,
                op,
                value,
                span,
            });
        }
        if self.at(TokenKind::Comma) {
            let mut names = match &expr.kind {
                ExprKind::Ident(n) => vec![n.clone()],
                _ => return Err(self.error("tuple assignment requires identifiers")),
            };
            while self.eat_if(TokenKind::Comma) {
                names.push(self.expect_ident()?);
            }
            self.eat(TokenKind::Eq)?;
            let value = self.parse_expr()?;
            let span = expr.span.merge(value.span);
            let els: Vec<Expr> = names
                .into_iter()
                .map(|n| Expr::ident(n, span))
                .collect();
            return Ok(Stmt::Assign {
                target: Expr {
                    kind: ExprKind::Tuple(els),
                    span,
                },
                op: AssignOp::Eq,
                value,
                span,
            });
        }
        Ok(Stmt::Expr(expr))
    }

    fn looks_like_typed_decl(&self) -> bool {
        match self.peek_kind() {
            TokenKind::IntKw
            | TokenKind::I8Kw
            | TokenKind::I16Kw
            | TokenKind::I32Kw
            | TokenKind::U8Kw
            | TokenKind::U16Kw
            | TokenKind::U32Kw
            | TokenKind::U64Kw
            | TokenKind::FloatKw
            | TokenKind::StrKw
            | TokenKind::BoolKw
            | TokenKind::ByteKw
            | TokenKind::DecKw
            | TokenKind::ListKw
            | TokenKind::MapKw
            | TokenKind::Chan
            | TokenKind::RefKw
            | TokenKind::ErrorKw
            | TokenKind::Ptr
            | TokenKind::Mut
            | TokenKind::LParen => true,
            TokenKind::Fn => true,
            // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the typed
            // pool/handle declarations (`pool<T> p = ...`,
            // `handle<T> h = ...`) parse through the typed-decl path
            // (the pool-mode annotation is parsed there). Without this
            // arm the decl fell through to the expression path and
            // failed on the `<`.
            TokenKind::PoolKw | TokenKind::HandleKw => true,
            // SWARM RABBIT HOLE — Wave 11 / DIFF-5 (Impl-P): the
            // self-relative link declaration (`link<Node> x = ...`)
            // parses through the typed-decl path like pool/handle.
            TokenKind::LinkKw => true,
            // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the
            // SFC layout declarations (`morton list<int, dims=[8, 8]>
            // m = ...`, `hilbert map<int, int> h = ...`) parse
            // through the typed-decl path like link/pool — the `<`
            // after the `list`/`map` keyword is unambiguous here.
            TokenKind::MortonKw | TokenKind::HilbertKw => true,
            // SWARM RABBIT HOLE — Wave 16 (Impl-U, Cohort Delta): the
            // tape declaration (`tape<int> t = ...`) parses through
            // the typed-decl path — the `<` after `tape` is
            // unambiguous (TapeDeltaKw never starts a decl: it is an
            // extern-result annotation only, parsed in type position).
            TokenKind::TapeKw => true,
            TokenKind::Ident => {
                matches!(self.peek_n(1), TokenKind::Ident | TokenKind::Question)
                    // `Foo<Bar> x = ...` — generic type application in a
                    // decl. SWARM RABBIT HOLE — Wave 11 / DIFF-5
                    // (Impl-P): the close must be followed by the
                    // DECLARED NAME — `link_set<Node>(...)` (a typed
                    // intrinsic call in statement position: after the
                    // `>` comes `(`) is an expression, not a decl, and
                    // previously misparsed here.
                    || (self.peek_n(1) == TokenKind::Lt
                        && self
                            .type_args_close_at(1)
                            .map(|c| matches!(self.peek_n(c + 1), TokenKind::Ident))
                            .unwrap_or(false))
            }
            _ => false,
        }
    }

    /// The relative index of the `>` closing a type-argument list that
    /// starts with `<` at `at`, or None (unbalanced / too long).
    fn type_args_close_at(&self, at: usize) -> Option<usize> {
        let mut i = at + 1; // first token after `<`
        let mut depth = 1i32;
        let mut steps = 0usize;
        loop {
            steps += 1;
            if steps > 64 {
                return None;
            }
            match self.peek_n(i) {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                TokenKind::GtEq | TokenKind::PlusEq | TokenKind::MinusEq
                | TokenKind::StarEq | TokenKind::SlashEq
                | TokenKind::LBrace | TokenKind::RBrace | TokenKind::Eof => return None,
                _ => {}
            }
            i += 1;
        }
    }

    /// Distinguish `Foo<Bar>` (type application) from `a < b` (comparison) by
    /// scanning forward for a `>` that closes before any token that cannot
    /// appear inside a type argument list.
    fn looks_like_type_args(&self) -> bool {
        self.looks_like_type_args_at(1)
    }

    /// `at` is the index of the `<` token relative to the current position.
    fn looks_like_type_args_at(&self, at: usize) -> bool {
        let mut i = at + 1; // first token after `<`
        let mut depth = 1i32;
        let mut steps = 0usize;
        loop {
            steps += 1;
            if steps > 64 {
                return false;
            }
            match self.peek_n(i) {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => {
                    depth -= 1;
                    if depth == 0 {
                        return true;
                    }
                }
                TokenKind::GtEq | TokenKind::PlusEq | TokenKind::MinusEq
                | TokenKind::StarEq | TokenKind::SlashEq => return false,
                TokenKind::LBrace | TokenKind::RBrace | TokenKind::Eof => return false,
                _ => {}
            }
            i += 1;
        }
    }

    fn looks_like_generic_call_at(&self, at: usize) -> bool {
        let mut i = at + 1; // first token after `<`
        let mut depth = 1i32;
        let mut steps = 0usize;
        loop {
            steps += 1;
            if steps > 64 {
                return false;
            }
            match self.peek_n(i) {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(self.peek_n(i + 1), TokenKind::LParen);
                    }
                }
                TokenKind::GtEq | TokenKind::PlusEq | TokenKind::MinusEq
                | TokenKind::StarEq | TokenKind::SlashEq => return false,
                TokenKind::LBrace | TokenKind::RBrace | TokenKind::Eof => return false,
                _ => {}
            }
            i += 1;
        }
    }

    fn looks_like_new_without_keyword(&self) -> bool {
        // Type name (
        if !matches!(
            self.peek_kind(),
            TokenKind::Ident
                | TokenKind::IntKw
                | TokenKind::I8Kw
                | TokenKind::I16Kw
                | TokenKind::I32Kw
                | TokenKind::U8Kw
                | TokenKind::U16Kw
                | TokenKind::U32Kw
                | TokenKind::U64Kw
                | TokenKind::FloatKw
                | TokenKind::StrKw
                | TokenKind::BoolKw
                | TokenKind::ByteKw
        ) {
            return false;
        }
        matches!(self.peek_n(1), TokenKind::Ident) && matches!(self.peek_n(2), TokenKind::LParen)
    }

    fn parse_new(&mut self, heap: bool) -> Result<Stmt, String> {
        let start = self.peek().span;
        if heap {
            self.eat(TokenKind::New)?;
        }
        let ty = self.expect_ident()?;
        let mut type_args = Vec::new();
        if self.eat_if(TokenKind::Lt) {
            type_args.push(self.parse_type()?);
            while self.eat_if(TokenKind::Comma) {
                type_args.push(self.parse_type()?);
            }
            self.eat_gt()?;
        }
        let name = self.expect_ident()?;
        self.eat(TokenKind::LParen)?;
        let args = self.parse_arg_list()?;
        self.eat(TokenKind::RParen)?;
        Ok(Stmt::New {
            heap,
            ty,
            type_args,
            name,
            args,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_decl(&mut self, is_const: bool) -> Result<Stmt, String> {
        let start = self.peek().span;
        if is_const {
            self.eat(TokenKind::Const)?;
        } else {
            self.eat(TokenKind::Let)?;
        }
        let ty = if is_const {
            if matches!(self.peek_kind(), TokenKind::Ident) && matches!(self.peek_n(1), TokenKind::Eq | TokenKind::Comma) {
                None
            } else if is_type_start(self.peek_kind()) {
                Some(self.parse_type()?)
            } else {
                None
            }
        } else {
            None
        };
        let mut names = vec![self.expect_ident()?];
        while self.eat_if(TokenKind::Comma) {
            names.push(self.expect_ident()?);
        }
        let value = if self.eat_if(TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        Ok(Stmt::Decl {
            is_const,
            ty,
            names,
            value,
            // DIFF-4 (Impl-O): `let` declarations carry no pool-mode
            // annotation (only the typed-decl surface parses them).
            mode: crate::ast::PoolMode::Frozen,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_typed_decl(&mut self) -> Result<Stmt, String> {
        let start = self.peek().span;
        let is_const = false;
        let first_ty = self.parse_type()?;
        // SWARM RABBIT HOLE — Wave 10 / DIFF-4 (Impl-O): the pool
        // mutability-class annotation — parsed WITH the declaration.
        // `pool<T>` bare = Frozen (the default), `pool<T> thread_local`
        // = ThreadConfined, `pool<T> synchronized` = Synchronized. The
        // two idents are plain Tokens (not keywords — they stay valid
        // variable names everywhere else).
        let mut mode = crate::ast::PoolMode::Frozen;
        if matches!(first_ty, TypeAst::Pool(_)) {
            if self.at(TokenKind::Ident) && self.peek().text == "thread_local" {
                self.bump();
                mode = crate::ast::PoolMode::ThreadConfined;
            } else if self.at(TokenKind::Ident) && self.peek().text == "synchronized" {
                self.bump();
                mode = crate::ast::PoolMode::Synchronized;
            }
        }
        let mut types = vec![first_ty];
        let mut has_per_var_types = false;
        let mut names = vec![self.expect_ident()?];
        // A6 (PRODUCTION_READY_UPGRADE.md): the C-style fixed-array
        // declarator — `int grid[16]` puts the dimension on the name,
        // desugared into the declared type.
        if self.at(TokenKind::LBracket) {
            self.bump();
            let dim = self.bump();
            if dim.kind != TokenKind::Int {
                return Err(format!("{}: array dimension must be an integer literal", dim.span));
            }
            self.eat(TokenKind::RBracket)?;
            types[0] = TypeAst::Array(Box::new(types[0].clone()), dim.int);
        }
        while self.eat_if(TokenKind::Comma) {
            let save = self.pos;
            if is_type_start(self.peek_kind()) {
                if let Ok(next_ty) = self.parse_type() {
                    if let Ok(next_name) = self.expect_ident() {
                        if matches!(self.peek_kind(), TokenKind::Comma | TokenKind::Eq) {
                            has_per_var_types = true;
                            types.push(next_ty);
                            names.push(next_name);
                            continue;
                        }
                    }
                }
            }
            self.pos = save;
            names.push(self.expect_ident()?);
        }
        let ty = if has_per_var_types {
            while types.len() < names.len() {
                types.push(types[0].clone());
            }
            TypeAst::Tuple(types)
        } else {
            types.into_iter().next().unwrap()
        };
        let value = if self.eat_if(TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        Ok(Stmt::Decl {
            is_const,
            ty: Some(ty),
            names,
            value,
            mode,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_if(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::If)?;
        self.eat(TokenKind::LParen)?;
        let cond = self.parse_expr()?;
        self.eat(TokenKind::RParen)?;
        let then_body = self.parse_block()?;
        let mut else_ifs = Vec::new();
        let mut else_body = None;
        while self.at(TokenKind::Else) {
            self.bump();
            if self.at(TokenKind::If) {
                self.bump();
                self.eat(TokenKind::LParen)?;
                let c = self.parse_expr()?;
                self.eat(TokenKind::RParen)?;
                let b = self.parse_block()?;
                else_ifs.push((c, b));
            } else {
                else_body = Some(self.parse_block()?);
                break;
            }
        }
        Ok(Stmt::If {
            cond,
            then_body,
            else_ifs,
            else_body,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::While)?;
        self.eat(TokenKind::LParen)?;
        let cond = self.parse_expr()?;
        self.eat(TokenKind::RParen)?;
        let body = self.parse_block()?;
        Ok(Stmt::While {
            cond,
            body,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_for(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::For)?;
        self.eat(TokenKind::LParen)?;
        // for (name in expr) vs for (int i = 0, cond, step)
        if self.at(TokenKind::Ident) && matches!(self.peek_n(1), TokenKind::In) {
            let name = self.expect_ident()?;
            self.eat(TokenKind::In)?;
            let iter = self.parse_expr()?;
            self.eat(TokenKind::RParen)?;
            let body = self.parse_block()?;
            return Ok(Stmt::ForIn {
                name,
                iter,
                body,
                span: start.merge(self.prev_span()),
            });
        }
        let init = self.parse_stmt()?;
        self.eat(TokenKind::Comma)?;
        let cond = self.parse_expr()?;
        self.eat(TokenKind::Comma)?;
        let step = self.parse_stmt()?;
        self.eat(TokenKind::RParen)?;
        let body = self.parse_block()?;
        Ok(Stmt::ForCount {
            init: Box::new(init),
            cond,
            step: Box::new(step),
            body,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_match(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::Match)?;
        self.eat(TokenKind::LParen)?;
        let expr = self.parse_expr()?;
        self.eat(TokenKind::RParen)?;
        self.eat(TokenKind::LBrace)?;
        let mut arms = Vec::new();
        let mut default = None;
        while !self.at(TokenKind::RBrace) && !self.at(TokenKind::Eof) {
            if self.eat_if(TokenKind::Default) {
                default = Some(self.parse_block()?);
            } else {
                let pat = self.parse_expr()?;
                let body = self.parse_block()?;
                arms.push((pat, body));
            }
        }
        self.eat(TokenKind::RBrace)?;
        Ok(Stmt::Match {
            expr,
            arms,
            default,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_goroutine(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::Goroutine)?;
        let body = self.parse_block()?;
        Ok(Stmt::GoroutineBlock {
            body,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_spawn(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::Spawn)?;
        if self.at(TokenKind::LBrace) {
            let body = self.parse_block()?;
            Ok(Stmt::SpawnBlock {
                body,
                span: start.merge(self.prev_span()),
            })
        } else {
            let expr = self.parse_expr()?;
            Ok(Stmt::SpawnExpr {
                expr,
                span: start.merge(self.prev_span()),
            })
        }
    }

    fn parse_asm(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::Asm)?;
        if !self.at(TokenKind::String) {
            return Err(self.error("expected inline assembly template string"));
        }
        let tok = self.bump();
        let template = tok.text;
        let mut clobbers = Vec::new();
        if self.eat_if(TokenKind::Colon) {
            loop {
                let name = self.expect_ident()?;
                clobbers.push(name);
                if !self.eat_if(TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(Stmt::Asm {
            template,
            clobbers,
            span: start.merge(self.prev_span()),
        })
    }

    fn parse_lock_stmt(&mut self) -> Result<Stmt, String> {
        let start = self.eat(TokenKind::Lock)?;
        if self.at(TokenKind::LParen) {
            self.bump();
            let name = self.expect_ident()?;
            self.eat(TokenKind::RParen)?;
            let body = self.parse_block()?;
            Ok(Stmt::LockBlock {
                name,
                body,
                span: start.merge(self.prev_span()),
            })
        } else {
            let name = self.expect_ident()?;
            Ok(Stmt::Decl {
                is_const: false,
                ty: Some(TypeAst::Named("lock".into())),
                names: vec![name],
                value: None,
                mode: crate::ast::PoolMode::Frozen,
                span: start.merge(self.prev_span()),
            })
        }
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_otherwise()
    }

    fn parse_otherwise(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_or()?;
        while self.at(TokenKind::Otherwise) {
            self.bump();
            let rhs = self.parse_or()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::Otherwise,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_and()?;
        while self.at(TokenKind::Or) {
            self.bump();
            let rhs = self.parse_and()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::Or,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_bitor()?;
        while self.at(TokenKind::And) {
            self.bump();
            let rhs = self.parse_bitor()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::And,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_bitor(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_bitxor()?;
        while self.at(TokenKind::Pipe) {
            self.bump();
            let rhs = self.parse_bitxor()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitOr,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_bitand()?;
        while self.at(TokenKind::Caret) {
            self.bump();
            let rhs = self.parse_bitand()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitXor,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_cmp()?;
        while self.at(TokenKind::Amp) {
            self.bump();
            let rhs = self.parse_cmp()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitAnd,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_cmp(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_shift()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::BangEq => BinOp::Ne,
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::LtEq => BinOp::Le,
                TokenKind::GtEq => BinOp::Ge,
                TokenKind::In => BinOp::In,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_shift()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Shl => BinOp::Shl,
                TokenKind::Shr => BinOp::Shr,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_add()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_mul()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_pow()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Mod,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_pow()?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_pow(&mut self) -> Result<Expr, String> {
        let lhs = self.parse_unary()?;
        if self.at(TokenKind::StarStar) {
            self.bump();
            let rhs = self.parse_pow()?;
            let span = lhs.span.merge(rhs.span);
            return Ok(Expr {
                kind: ExprKind::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            });
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if self.at(TokenKind::Minus) {
            let span = self.bump().span;
            let expr = self.parse_unary()?;
            return Ok(Expr {
                span: span.merge(expr.span),
                kind: ExprKind::Unary {
                    op: UnOp::Neg,
                    expr: Box::new(expr),
                },
            });
        }
        if self.at(TokenKind::Not) {
            let span = self.bump().span;
            let expr = self.parse_unary()?;
            return Ok(Expr {
                span: span.merge(expr.span),
                kind: ExprKind::Unary {
                    op: UnOp::Not,
                    expr: Box::new(expr),
                },
            });
        }
        if self.at(TokenKind::Tilde) {
            let span = self.bump().span;
            let expr = self.parse_unary()?;
            return Ok(Expr {
                span: span.merge(expr.span),
                kind: ExprKind::Unary {
                    op: UnOp::BitNot,
                    expr: Box::new(expr),
                },
            });
        }
        if self.at(TokenKind::Await) {
            let span = self.bump().span;
            let expr = self.parse_unary()?;
            return Ok(Expr {
                span: span.merge(expr.span),
                kind: ExprKind::Await(Box::new(expr)),
            });
        }
        if self.at(TokenKind::TryKw) {
            let span = self.bump().span;
            let expr = self.parse_unary()?;
            return Ok(Expr {
                span: span.merge(expr.span),
                kind: ExprKind::Try(Box::new(expr)),
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.at(TokenKind::Lt) && self.looks_like_generic_call_at(0) {
                self.bump();
                let mut type_args = Vec::new();
                type_args.push(self.parse_type()?);
                while self.eat_if(TokenKind::Comma) {
                    type_args.push(self.parse_type()?);
                }
                self.eat_gt()?;
                self.eat(TokenKind::LParen)?;
                let args = self.parse_arg_list()?;
                self.eat(TokenKind::RParen)?;
                let span = expr.span.merge(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        type_args,
                        args,
                    },
                    span,
                };
            } else if self.at(TokenKind::LParen) {
                self.bump();
                let args = self.parse_arg_list()?;
                self.eat(TokenKind::RParen)?;
                let span = expr.span.merge(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        type_args: Vec::new(),
                        args,
                    },
                    span,
                };
            } else if self.at(TokenKind::LBracket) {
                self.bump();
                let index = self.parse_expr()?;
                self.eat(TokenKind::RBracket)?;
                let span = expr.span.merge(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Index {
                        base: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                };
            } else if self.at(TokenKind::Dot) {
                self.bump();
                let name = self.expect_ident()?;
                let span = expr.span.merge(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Member {
                        base: Box::new(expr),
                        name,
                    },
                    span,
                };
            } else if self.at(TokenKind::Question) {
                let span = self.bump().span;
                expr = Expr {
                    span: expr.span.merge(span),
                    kind: ExprKind::OptionalChain(Box::new(expr)),
                };
            } else if self.at(TokenKind::BangBang) {
                let span = self.bump().span;
                expr = Expr {
                    span: expr.span.merge(span),
                    kind: ExprKind::ForceUnwrap(Box::new(expr)),
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_arg_list(&mut self) -> Result<Vec<Arg>, String> {
        let mut args = Vec::new();
        if self.at(TokenKind::RParen) {
            return Ok(args);
        }
        loop {
            if self.eat_if(TokenKind::Inout) {
                args.push(Arg::Inout(self.parse_expr()?));
            } else if self.at_ident_like() && matches!(self.peek_n(1), TokenKind::Colon) {
                let name = self.expect_ident()?;
                self.eat(TokenKind::Colon)?;
                let value = self.parse_expr()?;
                args.push(Arg::Named { name, value });
            } else {
                args.push(Arg::Pos(self.parse_expr()?));
            }
            if !self.eat_if(TokenKind::Comma) {
                break;
            }
        }
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Int(tok.int),
                    span: tok.span,
                })
            }
            TokenKind::Dec => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Dec {
                        scaled: tok.int,
                        scale: tok.scale,
                    },
                    span: tok.span,
                })
            }
            TokenKind::FloatLit => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Float(tok.float_val),
                    span: tok.span,
                })
            }
            TokenKind::True => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::False => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::None => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::None,
                    span: tok.span,
                })
            }
            TokenKind::SelfKw => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Self_,
                    span: tok.span,
                })
            }
            TokenKind::Super => {
                let start = self.bump().span;
                self.eat(TokenKind::Dot)?;
                let method = self.expect_ident()?;
                self.eat(TokenKind::LParen)?;
                let args = self.parse_arg_list()?;
                self.eat(TokenKind::RParen)?;
                Ok(Expr {
                    kind: ExprKind::SuperCall { method, args },
                    span: start.merge(self.prev_span()),
                })
            }
            TokenKind::String => {
                self.bump();
                self.parse_string_expr(tok)
            }
            TokenKind::Ident => {
                let name = self.expect_ident()?;
                if name == "cast" && self.at(TokenKind::LParen) {
                    self.bump();
                    let expr = self.parse_expr()?;
                    self.eat(TokenKind::Comma)?;
                    let ty = self.parse_type()?;
                    self.eat(TokenKind::RParen)?;
                    return Ok(Expr {
                        span: tok.span.merge(self.prev_span()),
                        kind: ExprKind::Cast {
                            expr: Box::new(expr),
                            ty,
                        },
                    });
                }
                Ok(Expr {
                    kind: ExprKind::Ident(name),
                    span: tok.span,
                })
            }
            TokenKind::Fn => self.parse_lambda(tok.span),
            TokenKind::ErrorKw => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Ident("error".into()),
                    span: tok.span,
                })
            }
            TokenKind::PoolKw => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Ident("pool".into()),
                    span: tok.span,
                })
            }
            TokenKind::HandleKw => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Ident("handle".into()),
                    span: tok.span,
                })
            }
            TokenKind::LParen => {
                self.bump();
                let first = self.parse_expr()?;
                if self.eat_if(TokenKind::Comma) {
                    let mut els = vec![first];
                    if !self.at(TokenKind::RParen) {
                        loop {
                            els.push(self.parse_expr()?);
                            if !self.eat_if(TokenKind::Comma) {
                                break;
                            }
                        }
                    }
                    self.eat(TokenKind::RParen)?;
                    Ok(Expr {
                        span: tok.span.merge(self.prev_span()),
                        kind: ExprKind::Tuple(els),
                    })
                } else {
                    self.eat(TokenKind::RParen)?;
                    Ok(first)
                }
            }
            TokenKind::LBracket => {
                self.bump();
                let mut els = Vec::new();
                if !self.at(TokenKind::RBracket) {
                    loop {
                        els.push(self.parse_expr()?);
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.eat(TokenKind::RBracket)?;
                Ok(Expr {
                    span: tok.span.merge(self.prev_span()),
                    kind: ExprKind::List(els),
                })
            }
            TokenKind::LBrace => {
                self.bump();
                let mut entries = Vec::new();
                if !self.at(TokenKind::RBrace) {
                    loop {
                        let k = self.parse_expr()?;
                        self.eat(TokenKind::Colon)?;
                        let v = self.parse_expr()?;
                        entries.push((k, v));
                        if !self.eat_if(TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.eat(TokenKind::RBrace)?;
                Ok(Expr {
                    span: tok.span.merge(self.prev_span()),
                    kind: ExprKind::Map(entries),
                })
            }
            _ => Err(self.error("expected expression")),
        }
    }

    fn parse_lambda(&mut self, start: Span) -> Result<Expr, String> {
        self.eat(TokenKind::Fn)?;
        self.eat(TokenKind::LParen)?;
        let mut params = Vec::new();
        if !self.at(TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                if !self.eat_if(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.eat(TokenKind::RParen)?;
        let ret = if self.eat_if(TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        Ok(Expr {
            span: start.merge(self.prev_span()),
            kind: ExprKind::Lambda { params, ret, body },
        })
    }

    fn parse_string_expr(&mut self, tok: Token) -> Result<Expr, String> {
        let s = tok.text;
        let chars: Vec<char> = s.chars().collect();
        let mut has_unescaped_brace = false;
        let mut idx = 0;
        while idx < chars.len() {
            if chars[idx] == '\\' && idx + 1 < chars.len() && (chars[idx + 1] == '{' || chars[idx + 1] == '}') {
                idx += 2;
            } else if chars[idx] == '{' {
                has_unescaped_brace = true;
                break;
            } else {
                idx += 1;
            }
        }
        if !has_unescaped_brace {
            let mut cleaned = String::new();
            let mut idx = 0;
            while idx < chars.len() {
                if chars[idx] == '\\' && idx + 1 < chars.len() && (chars[idx + 1] == '{' || chars[idx + 1] == '}') {
                    cleaned.push(chars[idx + 1]);
                    idx += 2;
                } else {
                    cleaned.push(chars[idx]);
                    idx += 1;
                }
            }
            return Ok(Expr {
                kind: ExprKind::Str(cleaned),
                span: tok.span,
            });
        }
        let mut parts = Vec::new();
        let mut buf = String::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '\\' && i + 1 < chars.len() && (chars[i + 1] == '{' || chars[i + 1] == '}') {
                buf.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if chars[i] == '{' {
                if !buf.is_empty() {
                    parts.push(InterpPart::Lit(std::mem::take(&mut buf)));
                }
                i += 1;
                let start = i;
                let mut depth = 1;
                while i < chars.len() && depth > 0 {
                    if chars[i] == '\\' && i + 1 < chars.len() && (chars[i + 1] == '{' || chars[i + 1] == '}') {
                        i += 2;
                    } else if chars[i] == '{' {
                        depth += 1;
                        i += 1;
                    } else if chars[i] == '}' {
                        depth -= 1;
                        if depth > 0 {
                            i += 1;
                        }
                    } else {
                        i += 1;
                    }
                }
                if depth != 0 {
                    return Err("unclosed interpolation".into());
                }
                let inner: String = chars[start..i].iter().collect();
                if inner.trim().is_empty() {
                    return Err("empty string interpolation '{}' (use \\{...\\} for literal braces)".into());
                }
                let inner_prefix: String = chars[..start].iter().collect();
                let base_offset = tok.span.start + 1 + inner_prefix.len() as u32;
                i += 1;
                let mut lexer = Lexer::new(self.file, &inner);
                let mut tokens = lexer.tokenize()?;
                for t in &mut tokens {
                    t.span.start += base_offset;
                    t.span.end += base_offset;
                }
                let mut ip = Parser {
                    tokens,
                    pos: 0,
                    file: self.file,
                };
                let inner_expr = ip.parse_expr()?;
                if !ip.at(TokenKind::Eof) {
                    return Err(ip.error("unexpected token in string interpolation (use \\{...\\} for literal braces)"));
                }
                parts.push(InterpPart::Expr(inner_expr));
            } else {
                buf.push(chars[i]);
                i += 1;
            }
        }
        if !buf.is_empty() {
            parts.push(InterpPart::Lit(buf));
        }
        Ok(Expr {
            kind: ExprKind::Interpolate { parts },
            span: tok.span,
        })
    }

    fn assign_op(&self) -> Option<AssignOp> {
        match self.peek_kind() {
            TokenKind::Eq => Some(AssignOp::Eq),
            TokenKind::PlusEq => Some(AssignOp::PlusEq),
            TokenKind::MinusEq => Some(AssignOp::MinusEq),
            TokenKind::StarEq => Some(AssignOp::StarEq),
            TokenKind::SlashEq => Some(AssignOp::SlashEq),
            TokenKind::PercentEq => Some(AssignOp::PercentEq),
            TokenKind::AmpEq => Some(AssignOp::AmpEq),
            TokenKind::PipeEq => Some(AssignOp::PipeEq),
            TokenKind::CaretEq => Some(AssignOp::CaretEq),
            TokenKind::ShlEq => Some(AssignOp::ShlEq),
            TokenKind::ShrEq => Some(AssignOp::ShrEq),
            _ => None,
        }
    }

    fn starts_expr(&self) -> bool {
        matches!(
            self.peek_kind(),
            TokenKind::Ident
                | TokenKind::Int
                | TokenKind::FloatLit
                | TokenKind::Dec
                | TokenKind::String
                | TokenKind::True
                | TokenKind::False
                | TokenKind::None
                | TokenKind::SelfKw
                | TokenKind::Super
                | TokenKind::LParen
                | TokenKind::LBracket
                | TokenKind::LBrace
                | TokenKind::Minus
                | TokenKind::Tilde
                | TokenKind::Not
                | TokenKind::Await
                | TokenKind::ErrorKw
                | TokenKind::TryKw
                | TokenKind::Fn
        )
    }

    fn at_ident_like(&self) -> bool {
        matches!(
            self.peek_kind(),
            TokenKind::Ident
                | TokenKind::IntKw
                | TokenKind::StrKw
                | TokenKind::BoolKw
                | TokenKind::ErrorKw
                | TokenKind::Default
                | TokenKind::New
                | TokenKind::PoolKw
                | TokenKind::HandleKw
        )
    }

    fn expect_ident(&mut self) -> Result<String, String> {
        match self.peek_kind() {
            TokenKind::Ident => Ok(self.bump().text),
            TokenKind::IntKw => {
                self.bump();
                Ok("int".into())
            }
            TokenKind::StrKw => {
                self.bump();
                Ok("str".into())
            }
            TokenKind::BoolKw => {
                self.bump();
                Ok("bool".into())
            }
            TokenKind::ErrorKw => {
                self.bump();
                Ok("error".into())
            }
            TokenKind::Default => {
                self.bump();
                Ok("default".into())
            }
            TokenKind::New => {
                self.bump();
                Ok("new".into())
            }
            TokenKind::PoolKw => {
                self.bump();
                Ok("pool".into())
            }
            TokenKind::HandleKw => {
                self.bump();
                Ok("handle".into())
            }
            _ => {
                let tok = self.peek();
                if tok.text.chars().next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false) {
                    Err(self.error(format!("expected identifier, found reserved keyword '{}'", tok.text)))
                } else {
                    Err(self.error("expected identifier"))
                }
            }
        }
    }

    fn expect_int(&mut self) -> Result<i64, String> {
        if self.at(TokenKind::Int) {
            Ok(self.bump().int)
        } else {
            Err(self.error("expected integer"))
        }
    }

    fn eat(&mut self, kind: TokenKind) -> Result<Span, String> {
        if self.at(kind) {
            Ok(self.bump().span)
        } else {
            Err(self.error(format!("expected {kind:?}, found {:?}", self.peek_kind())))
        }
    }

    fn eat_gt(&mut self) -> Result<Span, String> {
        if self.at(TokenKind::Gt) {
            Ok(self.bump().span)
        } else if self.at(TokenKind::Shr) {
            let cur = &mut self.tokens[self.pos];
            let orig_start = cur.span.start;
            let orig_file = cur.span.file;
            cur.span.start += 1;
            cur.text = ">".into();
            cur.kind = TokenKind::Gt;
            Ok(Span {
                file: orig_file,
                start: orig_start,
                end: orig_start + 1,
            })
        } else {
            Err(self.error(format!("expected '>', found {:?}", self.peek_kind())))
        }
    }

    fn eat_if(&mut self, kind: TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.peek_kind() == kind
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_kind(&self) -> TokenKind {
        self.peek().kind
    }

    fn peek_n(&self, n: usize) -> TokenKind {
        self.tokens
            .get(self.pos + n)
            .map(|t| t.kind)
            .unwrap_or(TokenKind::Eof)
    }

    /// True when the next tokens form a variance annotation: `out T`, `in T`,
    /// or the `In` keyword followed by a type parameter name. `out` stays a
    /// plain identifier everywhere else, so `str out = ""` still parses.
    fn at_variance_marker(&self) -> bool {
        if self.at(TokenKind::In) {
            return matches!(
                self.tokens.get(self.pos + 1).map(|n| n.kind),
                Some(TokenKind::Ident)
            );
        }
        let t = self.peek();
        if t.kind != TokenKind::Ident {
            return false;
        }
        if t.text != "out" && t.text != "in" {
            return false;
        }
        // A type parameter name follows, so `out`/`in` here is the marker.
        matches!(
            self.tokens.get(self.pos + 1).map(|n| n.kind),
            Some(TokenKind::Ident)
        )
    }

    fn bump(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    fn prev_span(&self) -> Span {
        if self.pos == 0 {
            Span::dummy()
        } else {
            self.tokens[self.pos - 1].span
        }
    }

    fn error(&self, msg: impl Into<String>) -> String {
        let tok = self.peek();
        format!("{}:{}: {} (near '{}')", tok.line, tok.col, msg.into(), tok.text)
    }
}

fn is_type_start(k: TokenKind) -> bool {
    matches!(
        k,
        TokenKind::IntKw
            | TokenKind::I8Kw
            | TokenKind::I16Kw
            | TokenKind::I32Kw
            | TokenKind::U8Kw
            | TokenKind::U16Kw
            | TokenKind::U32Kw
            | TokenKind::U64Kw
            | TokenKind::FloatKw
            | TokenKind::StrKw
            | TokenKind::BoolKw
            | TokenKind::ByteKw
            | TokenKind::DecKw
            | TokenKind::ListKw
            | TokenKind::MapKw
            | TokenKind::Chan
            | TokenKind::RefKw
            | TokenKind::ErrorKw
            | TokenKind::AnyKw
            | TokenKind::Ptr
            | TokenKind::Mut
            | TokenKind::PoolKw
            | TokenKind::HandleKw
            | TokenKind::Ident
            | TokenKind::LParen
            | TokenKind::Fn
            // SWARM RABBIT HOLE — Wave 14 (Impl-S, Cohort Delta): the
            // SFC layout declarations route through the typed-decl
            // path (the statement dispatcher's gate — the method
            // form looks_like_typed_decl holds the full context).
            | TokenKind::MortonKw
            | TokenKind::HilbertKw
            // Wave 16 (Impl-U): the tape chronicle declaration.
            | TokenKind::TapeKw
    )
}

// ---------------------------------------------------------------------
// SWARM RABBIT HOLE — Wave 15 (Impl-T, Cohort Delta): Salt ε's
// clause-level comparison-chain desugar. The expression grammar is
// left-associative, so `0 <= i < xs.length()` parses as
// `(0 <= i) < xs.length()` — a bool compared against an int. Inside a
// requires/ensures clause the standard mathematical reading is the
// conjunction `0 <= i and i < xs.length()`, and that is the semantics
// both the discharge engine and the degraded runtime assertion must
// see (evaluating the raw left-associated tree would compare 0/1
// against the length — the runtime check would be wrong, i.e. the
// desugar is what keeps the degrade path SOUND). Only fires on nested
// comparison-of-comparison shapes inside clauses; ordinary expression
// code is untouched.
// ---------------------------------------------------------------------

fn is_cmp_op(op: BinOp) -> bool {
    matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge)
}

fn desugar_compare_chains(e: Expr) -> Expr {
    match &e.kind {
        ExprKind::Binary { op, lhs, rhs }
            if is_cmp_op(*op) && matches!(&lhs.kind, ExprKind::Binary { op: o2, .. } if is_cmp_op(*o2)) =>
        {
            // (a ⊲ b) ⊳ c  ⟹  (a ⊲ b) and (b ⊳ c), recursively: the
            // middle term b is the shared operand (cloned, not
            // re-evaluated — the IR evaluates each conjunct's own
            // copy, which is correct for pure comparisons).
            let mid = match &lhs.kind {
                ExprKind::Binary { rhs: b, .. } => desugar_compare_chains(b.as_ref().clone()),
                _ => unreachable!("guarded by the match arm"),
            };
            let new_lhs = desugar_compare_chains(lhs.as_ref().clone());
            let mut new_rhs = Expr {
                kind: ExprKind::Binary {
                    op: *op,
                    lhs: Box::new(mid),
                    rhs: Box::new(desugar_compare_chains(rhs.as_ref().clone())),
                },
                span: e.span,
            };
            // The re-joined right leg may itself end up a comparison
            // whose LEFT is the shared middle term compared against a
            // further chain — no: the right leg's left is the middle
            // term (already an atom), so one recursive pass suffices.
            new_rhs = desugar_compare_chains(new_rhs);
            let span = new_lhs.span.merge(new_rhs.span);
            Expr {
                kind: ExprKind::Binary {
                    op: BinOp::And,
                    lhs: Box::new(new_lhs),
                    rhs: Box::new(new_rhs),
                },
                span,
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let l = desugar_compare_chains(lhs.as_ref().clone());
            let r = desugar_compare_chains(rhs.as_ref().clone());
            let span = l.span.merge(r.span);
            Expr {
                kind: ExprKind::Binary {
                    op: *op,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                },
                span,
            }
        }
        ExprKind::Unary { op, expr } => {
            let inner = desugar_compare_chains(expr.as_ref().clone());
            Expr {
                kind: ExprKind::Unary {
                    op: *op,
                    expr: Box::new(inner),
                },
                span: e.span,
            }
        }
        _ => e,
    }
}

/// Wave C (Track 6): synthesize real AST methods for `@derive(Eq, Debug)` on a
/// Wave C — Track 6: synthesize real AST methods for `@derive(Eq, Debug, Json)`.
fn make_derived_fn(
    name: &str,
    params: Vec<Param>,
    ret: TypeAst,
    body: Vec<Stmt>,
    sp: Span,
) -> FnItem {
    FnItem {
        access: Access::Open,
        is_static: false,
        is_async: false,
        is_abstract: false,
        is_verified: false,
        name: name.to_string(),
        type_params: Vec::new(),
        params,
        ret: Some(ret),
        requires: Vec::new(),
        ensures: Vec::new(),
        body,
        export_name: None,
        symbol_name: None,
        budget: None,
        warrant: None,
        belt: None,
        ffi_gates: None,
        proof_gate: None,
        assumes: Vec::new(),
        migration: None,
        schema_boundaries: Vec::new(),
        chronicle: None,
        well: None,
        patch: None,
        overlay: None,
        attempt: None,
        gap: None,
        prop_cases: None,
        span: sp,
    }
}

fn build_eq_body(fields: &[Field], sp: Span) -> Vec<Stmt> {
    let eq_expr = if fields.is_empty() {
        Expr { kind: ExprKind::Bool(true), span: sp }
    } else {
        let mut iter = fields.iter().map(|f| {
            let lhs = Expr {
                kind: ExprKind::Member {
                    base: Box::new(Expr { kind: ExprKind::Self_, span: sp }),
                    name: f.name.clone(),
                },
                span: sp,
            };
            let rhs = Expr {
                kind: ExprKind::Member {
                    base: Box::new(Expr {
                        kind: ExprKind::Ident("other".to_string()),
                        span: sp,
                    }),
                    name: f.name.clone(),
                },
                span: sp,
            };
            if matches!(&f.ty, TypeAst::Named(n) if n != "json") {
                Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(Expr {
                            kind: ExprKind::Member {
                                base: Box::new(lhs),
                                name: "equals".to_string(),
                            },
                            span: sp,
                        }),
                        type_args: Vec::new(),
                        args: vec![Arg::Pos(rhs)],
                    },
                    span: sp,
                }
            } else {
                Expr {
                    kind: ExprKind::Binary {
                        op: BinOp::Eq,
                        lhs: Box::new(lhs),
                        rhs: Box::new(rhs),
                    },
                    span: sp,
                }
            }
        });
        let first = iter.next().unwrap();
        iter.fold(first, |acc, next| Expr {
            kind: ExprKind::Binary {
                op: BinOp::And,
                lhs: Box::new(acc),
                rhs: Box::new(next),
            },
            span: sp,
        })
    };
    vec![Stmt::Return { value: Some(eq_expr), from_fn: None, span: sp }]
}

fn build_debug_expr(type_name: &str, fields: &[Field], sp: Span) -> Expr {
    let mut parts: Vec<InterpPart> = Vec::new();
    parts.push(InterpPart::Lit(format!("{type_name}(")));
    for (idx, f) in fields.iter().enumerate() {
        if idx > 0 {
            parts.push(InterpPart::Lit(format!(", {}=", f.name)));
        } else {
            parts.push(InterpPart::Lit(format!("{}=", f.name)));
        }
        let self_field = Expr {
            kind: ExprKind::Member {
                base: Box::new(Expr { kind: ExprKind::Self_, span: sp }),
                name: f.name.clone(),
            },
            span: sp,
        };
        let field_expr = match &f.ty {
            TypeAst::Named(n) if n == "json" => Expr {
                kind: ExprKind::Call {
                    callee: Box::new(Expr { kind: ExprKind::Ident("json_encode".to_string()), span: sp }),
                    type_args: Vec::new(),
                    args: vec![Arg::Pos(self_field)],
                },
                span: sp,
            },
            TypeAst::Named(_) => Expr {
                kind: ExprKind::Call {
                    callee: Box::new(Expr {
                        kind: ExprKind::Member {
                            base: Box::new(self_field),
                            name: "debug_str".to_string(),
                        },
                        span: sp,
                    }),
                    type_args: Vec::new(),
                    args: Vec::new(),
                },
                span: sp,
            },
            _ => self_field,
        };
        parts.push(InterpPart::Expr(field_expr));
    }
    parts.push(InterpPart::Lit(")".to_string()));
    Expr { kind: ExprKind::Interpolate { parts }, span: sp }
}

fn field_to_json_expr(f: &Field, sp: Span) -> Result<Expr, String> {
    let self_field = Expr {
        kind: ExprKind::Member {
            base: Box::new(Expr { kind: ExprKind::Self_, span: sp }),
            name: f.name.clone(),
        },
        span: sp,
    };
    let wrap = |ctor: &str, arg: Expr| Expr {
        kind: ExprKind::Call {
            callee: Box::new(Expr { kind: ExprKind::Ident(ctor.to_string()), span: sp }),
            type_args: Vec::new(),
            args: vec![Arg::Pos(arg)],
        },
        span: sp,
    };
    match &f.ty {
        TypeAst::Int
        | TypeAst::I8
        | TypeAst::I16
        | TypeAst::I32
        | TypeAst::U8
        | TypeAst::U16
        | TypeAst::U32
        | TypeAst::U64 => Ok(wrap("json_int_new", self_field)),
        TypeAst::Float | TypeAst::Dec(_) => Ok(wrap("json_float_new", self_field)),
        TypeAst::Bool => Ok(wrap("json_bool_new", self_field)),
        TypeAst::Str => Ok(wrap("json_string_new", self_field)),
        TypeAst::Named(n) if n == "json" => Ok(self_field),
        TypeAst::Named(_) => Ok(Expr {
            kind: ExprKind::Call {
                callee: Box::new(Expr {
                    kind: ExprKind::Member {
                        base: Box::new(self_field),
                        name: "to_json".to_string(),
                    },
                    span: sp,
                }),
                type_args: Vec::new(),
                args: Vec::new(),
            },
            span: sp,
        }),
        other => Err(format!(
            "unsupported field type '{other:?}' for field '{}' in @derive(Json) [E1702]",
            f.name
        )),
    }
}

fn build_to_json_body(fields: &[Field], sp: Span) -> Result<Vec<Stmt>, String> {
    let mut body = Vec::new();
    body.push(Stmt::Decl {
        is_const: false,
        ty: Some(TypeAst::Named("json".to_string())),
        names: vec!["_j".to_string()],
        value: Some(Expr {
            kind: ExprKind::Call {
                callee: Box::new(Expr {
                    kind: ExprKind::Ident("json_object_new".to_string()),
                    span: sp,
                }),
                type_args: Vec::new(),
                args: Vec::new(),
            },
            span: sp,
        }),
        mode: PoolMode::Frozen,
        span: sp,
    });
    for f in fields {
        let val_expr = field_to_json_expr(f, sp)?;
        body.push(Stmt::Expr(Expr {
            kind: ExprKind::Call {
                callee: Box::new(Expr {
                    kind: ExprKind::Ident("json_set".to_string()),
                    span: sp,
                }),
                type_args: Vec::new(),
                args: vec![
                    Arg::Pos(Expr { kind: ExprKind::Ident("_j".to_string()), span: sp }),
                    Arg::Pos(Expr { kind: ExprKind::Str(f.name.clone()), span: sp }),
                    Arg::Pos(val_expr),
                ],
            },
            span: sp,
        }));
    }
    body.push(Stmt::Return {
        value: Some(Expr { kind: ExprKind::Ident("_j".to_string()), span: sp }),
        from_fn: None,
        span: sp,
    });
    Ok(body)
}

fn synthesize_blueprint_derives(b: &mut BlueprintItem) -> Result<(), String> {
    if b.derives.is_empty() {
        return Ok(());
    }
    let sp = b.span;
    if b.derives.iter().any(|d| d == "Eq") && !b.methods.iter().any(|m| m.name == "equals") {
        let other_ty = if b.type_params.is_empty() {
            TypeAst::Named(b.name.clone())
        } else {
            TypeAst::Generic(
                b.name.clone(),
                b.type_params.iter().map(|tp| TypeAst::Named(tp.name.clone())).collect(),
            )
        };
        let param = Param {
            is_inout: false,
            ty: other_ty,
            name: "other".to_string(),
            default: None,
        };
        b.methods.push(make_derived_fn(
            "equals",
            vec![param],
            TypeAst::Bool,
            build_eq_body(&b.fields, sp),
            sp,
        ));
    }
    if b.derives.iter().any(|d| d == "Debug") {
        let dbg_expr = build_debug_expr(&b.name, &b.fields, sp);
        if !b.methods.iter().any(|m| m.name == "debug_str") {
            b.methods.push(make_derived_fn(
                "debug_str",
                Vec::new(),
                TypeAst::Str,
                vec![Stmt::Return { value: Some(dbg_expr.clone()), from_fn: None, span: sp }],
                sp,
            ));
        }
        if !b.methods.iter().any(|m| m.name == "to_str") {
            b.methods.push(make_derived_fn(
                "to_str",
                Vec::new(),
                TypeAst::Str,
                vec![Stmt::Return { value: Some(dbg_expr), from_fn: None, span: sp }],
                sp,
            ));
        }
    }
    if b.derives.iter().any(|d| d == "Json") && !b.methods.iter().any(|m| m.name == "to_json") {
        let body = build_to_json_body(&b.fields, sp)?;
        b.methods.push(make_derived_fn("to_json", Vec::new(), TypeAst::Named("json".to_string()), body, sp));
    }
    Ok(())
}

fn synthesize_record_derives(r: &RecordItem) -> Result<ExtensionItem, String> {
    let sp = r.span;
    let mut methods = Vec::new();
    if r.derives.iter().any(|d| d == "Eq") {
        let param = Param {
            is_inout: false,
            ty: TypeAst::Named(r.name.clone()),
            name: "other".to_string(),
            default: None,
        };
        methods.push(make_derived_fn(
            "equals",
            vec![param],
            TypeAst::Bool,
            build_eq_body(&r.fields, sp),
            sp,
        ));
    }
    if r.derives.iter().any(|d| d == "Debug") {
        let dbg_expr = build_debug_expr(&r.name, &r.fields, sp);
        methods.push(make_derived_fn(
            "debug_str",
            Vec::new(),
            TypeAst::Str,
            vec![Stmt::Return { value: Some(dbg_expr.clone()), from_fn: None, span: sp }],
            sp,
        ));
        methods.push(make_derived_fn(
            "to_str",
            Vec::new(),
            TypeAst::Str,
            vec![Stmt::Return { value: Some(dbg_expr), from_fn: None, span: sp }],
            sp,
        ));
    }
    if r.derives.iter().any(|d| d == "Json") {
        let body = build_to_json_body(&r.fields, sp)?;
        methods.push(make_derived_fn("to_json", Vec::new(), TypeAst::Named("json".to_string()), body, sp));
    }
    Ok(ExtensionItem {
        ty: TypeAst::Named(r.name.clone()),
        methods,
        span: sp,
    })
}

fn synthesize_enum_derives(e: &EnumItem) -> Result<ExtensionItem, String> {
    let sp = e.span;
    let mut methods = Vec::new();
    if e.derives.iter().any(|d| d == "Eq") {
        let param = Param {
            is_inout: false,
            ty: TypeAst::Named(e.name.clone()),
            name: "other".to_string(),
            default: None,
        };
        let eq_expr = Expr {
            kind: ExprKind::Binary {
                op: BinOp::Eq,
                lhs: Box::new(Expr { kind: ExprKind::Self_, span: sp }),
                rhs: Box::new(Expr { kind: ExprKind::Ident("other".to_string()), span: sp }),
            },
            span: sp,
        };
        methods.push(make_derived_fn(
            "equals",
            vec![param],
            TypeAst::Bool,
            vec![Stmt::Return { value: Some(eq_expr), from_fn: None, span: sp }],
            sp,
        ));
    }
    if e.derives.iter().any(|d| d == "Debug") {
        let arms: Vec<(Expr, Vec<Stmt>)> = e
            .variants
            .iter()
            .map(|v| {
                let pat = Expr {
                    kind: ExprKind::Member {
                        base: Box::new(Expr { kind: ExprKind::Ident(e.name.clone()), span: sp }),
                        name: v.name.clone(),
                    },
                    span: sp,
                };
                let ret_str = Expr {
                    kind: ExprKind::Str(format!("{}::{}", e.name, v.name)),
                    span: sp,
                };
                (pat, vec![Stmt::Return { value: Some(ret_str), from_fn: None, span: sp }])
            })
            .collect();
        let body = vec![
            Stmt::Match {
                expr: Expr { kind: ExprKind::Self_, span: sp },
                arms,
                default: Some(vec![Stmt::Return {
                    value: Some(Expr { kind: ExprKind::Str(e.name.clone()), span: sp }),
                    from_fn: None,
                    span: sp,
                }]),
                span: sp,
            },
            Stmt::Return {
                value: Some(Expr { kind: ExprKind::Str(e.name.clone()), span: sp }),
                from_fn: None,
                span: sp,
            },
        ];
        methods.push(make_derived_fn("debug_str", Vec::new(), TypeAst::Str, body.clone(), sp));
        methods.push(make_derived_fn("to_str", Vec::new(), TypeAst::Str, body, sp));
    }
    if e.derives.iter().any(|d| d == "Json") {
        return Err(format!(
            "@derive(Json) is not yet supported on enum '{}' [E1703]",
            e.name
        ));
    }
    Ok(ExtensionItem {
        ty: TypeAst::Named(e.name.clone()),
        methods,
        span: sp,
    })
}
