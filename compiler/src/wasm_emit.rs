//! Self-contained direct `wasm32-unknown-unknown` bytecode emitter for SNlang.
//! Powers the in-browser `snc_web.wasm` compiler inside SNOS without needing clang/lld.

use crate::ast::*;
use crate::check::{check_programs_opts, CheckDb};
use crate::diag::Diagnostics;
use crate::parser::Parser;
use crate::span::{SourceFile, Span};
use crate::types::Type;
use std::collections::HashMap;

const OS_PRELUDE: &str = r#"extern "os" {
    fn os_print_str(str s)
    fn os_print_i64(int v)
    fn os_draw_rect(int x, int y, int w, int h, int color)
    fn os_draw_text(int x, int y, str s, int color)
    fn os_http_get(str url) -> str
}
"#;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ValType {
    I32,
    I64,
}

impl ValType {
    fn byte(self) -> u8 {
        match self {
            ValType::I32 => 0x7F,
            ValType::I64 => 0x7E,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct FuncSigKey {
    params: Vec<ValType>,
    ret: Option<ValType>,
}

#[derive(Clone, Copy)]
enum CtrlKind {
    Block,
    Loop,
    If,
}

struct CtrlFrame {
    kind: CtrlKind,
    break_depth_marker: bool,
    continue_depth_marker: bool,
}

pub fn compile_sn_to_wasm(src: &str) -> Result<Vec<u8>, String> {
    let prelude_prog = Parser::parse_file(0, OS_PRELUDE)
        .map_err(|e| format!("internal prelude parse error: {e}"))?;
    let user_prog = Parser::parse_file(1, src).map_err(|e| format!("syntax error: {e}"))?;

    let files = vec![
        SourceFile::new(0, "<os_prelude>".into(), OS_PRELUDE.into()),
        SourceFile::new(1, "studio.sn".into(), src.into()),
    ];
    let mut diag = Diagnostics::default();
    let programs = vec![prelude_prog, user_prog];
    let db = check_programs_opts(&programs, &mut diag, false);
    if !diag.is_empty() {
        return Err(diag.render(&files));
    }
    emit_wasm_module(&programs[1], &db)
}

fn val_type_of(ty: &Type) -> Option<ValType> {
    match ty {
        Type::Void | Type::None => None,
        Type::Str | Type::List(_) | Type::Ptr => Some(ValType::I32),
        _ => Some(ValType::I64),
    }
}

fn is_str_ty(ty: &Type) -> bool {
    matches!(ty, Type::Str)
}

fn is_list_ty(ty: &Type) -> bool {
    matches!(ty, Type::List(_))
}

fn push_uleb(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn push_sleb64(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        out.push(if done { b } else { b | 0x80 });
        if done {
            break;
        }
    }
}

fn push_sleb32(out: &mut Vec<u8>, mut v: i32) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        out.push(if done { b } else { b | 0x80 });
        if done {
            break;
        }
    }
}

fn push_name(out: &mut Vec<u8>, s: &str) {
    push_uleb(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

fn push_section(wasm: &mut Vec<u8>, id: u8, payload: &[u8]) {
    wasm.push(id);
    push_uleb(wasm, payload.len() as u32);
    wasm.extend_from_slice(payload);
}

struct ModuleEmitter<'a> {
    db: &'a CheckDb,
    types: Vec<FuncSigKey>,
    type_map: HashMap<FuncSigKey, u32>,
    imports: Vec<(String, String, u32)>,
    import_idx: HashMap<(&'static str, &'static str), u32>,
    fn_indices: HashMap<String, u32>,
    fn_sigs: HashMap<String, FuncSigKey>,
    global_indices: HashMap<String, (u32, ValType)>,
    data_bytes: Vec<u8>,
    string_pool: HashMap<String, (u32, u32)>,
}

impl<'a> ModuleEmitter<'a> {
    fn new(db: &'a CheckDb) -> Self {
        Self {
            db,
            types: Vec::new(),
            type_map: HashMap::new(),
            imports: Vec::new(),
            import_idx: HashMap::new(),
            fn_indices: HashMap::new(),
            fn_sigs: HashMap::new(),
            global_indices: HashMap::new(),
            data_bytes: Vec::new(),
            string_pool: HashMap::new(),
        }
    }

    fn intern_type(&mut self, params: Vec<ValType>, ret: Option<ValType>) -> u32 {
        let key = FuncSigKey { params, ret };
        if let Some(&id) = self.type_map.get(&key) {
            return id;
        }
        let id = self.types.len() as u32;
        self.types.push(key.clone());
        self.type_map.insert(key, id);
        id
    }

    fn add_import(
        &mut self,
        module: &'static str,
        name: &'static str,
        params: Vec<ValType>,
        ret: Option<ValType>,
    ) -> u32 {
        let tid = self.intern_type(params, ret);
        let idx = self.imports.len() as u32;
        self.imports.push((module.into(), name.into(), tid));
        self.import_idx.insert((module, name), idx);
        idx
    }

    fn imp(&self, module: &'static str, name: &'static str) -> u32 {
        self.import_idx[&(module, name)]
    }

    fn intern_str(&mut self, s: &str) -> (u32, u32) {
        if let Some(&loc) = self.string_pool.get(s) {
            return loc;
        }
        let off = 4096 + self.data_bytes.len() as u32;
        let bytes = s.as_bytes();
        let len = bytes.len() as u32;
        self.data_bytes.extend_from_slice(bytes);
        self.data_bytes.push(0);
        self.string_pool.insert(s.to_string(), (off, len));
        (off, len)
    }

    fn ty_of(&self, expr: &Expr) -> Type {
        self.db
            .expr_ty
            .get(&(expr.span.file, expr.span.start, expr.span.end))
            .cloned()
            .unwrap_or_else(|| match &expr.kind {
                ExprKind::Int(_) => Type::Int,
                ExprKind::Bool(_) => Type::Bool,
                ExprKind::Str(_) | ExprKind::Interpolate { .. } => Type::Str,
                ExprKind::List(_) => Type::List(Box::new(Type::Int)),
                _ => Type::Int,
            })
    }
}

struct FnBodyCtx<'a, 'b> {
    m: &'a mut ModuleEmitter<'b>,
    code: Vec<u8>,
    locals: Vec<ValType>,
    param_count: u32,
    scopes: Vec<HashMap<String, (u32, ValType)>>,
    ctrl: Vec<CtrlFrame>,
    ret_vt: Option<ValType>,
    pow_fn_idx: u32,
    init_fn_idx: Option<u32>,
    is_main: bool,
}

impl<'a, 'b> FnBodyCtx<'a, 'b> {
    fn new(
        m: &'a mut ModuleEmitter<'b>,
        params: &[(String, ValType)],
        ret_vt: Option<ValType>,
        pow_fn_idx: u32,
        init_fn_idx: Option<u32>,
        is_main: bool,
    ) -> Self {
        let mut param_map = HashMap::new();
        for (i, (name, vt)) in params.iter().enumerate() {
            param_map.insert(name.clone(), (i as u32, *vt));
        }
        Self {
            m,
            code: Vec::new(),
            locals: Vec::new(),
            param_count: params.len() as u32,
            scopes: vec![param_map],
            ctrl: Vec::new(),
            ret_vt,
            pow_fn_idx,
            init_fn_idx,
            is_main,
        }
    }

    fn alloc_local(&mut self, vt: ValType) -> u32 {
        let idx = self.param_count + self.locals.len() as u32;
        self.locals.push(vt);
        idx
    }

    fn declare_var(&mut self, name: &str, vt: ValType) -> u32 {
        let idx = self.alloc_local(vt);
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), (idx, vt));
        idx
    }

    fn lookup_var(&self, name: &str) -> Option<(u32, ValType)> {
        for sc in self.scopes.iter().rev() {
            if let Some(&v) = sc.get(name) {
                return Some(v);
            }
        }
        None
    }

    fn op(&mut self, byte: u8) {
        self.code.push(byte);
    }

    fn op_u32(&mut self, byte: u8, v: u32) {
        self.code.push(byte);
        push_uleb(&mut self.code, v);
    }

    fn i32_const(&mut self, v: i32) {
        self.code.push(0x41);
        push_sleb32(&mut self.code, v);
    }

    fn i64_const(&mut self, v: i64) {
        self.code.push(0x42);
        push_sleb64(&mut self.code, v);
    }

    fn block_void(&mut self, break_marker: bool, continue_marker: bool) {
        self.code.push(0x02);
        self.code.push(0x40);
        self.ctrl.push(CtrlFrame {
            kind: CtrlKind::Block,
            break_depth_marker: break_marker,
            continue_depth_marker: continue_marker,
        });
    }

    fn loop_void(&mut self, continue_marker: bool) {
        self.code.push(0x03);
        self.code.push(0x40);
        self.ctrl.push(CtrlFrame {
            kind: CtrlKind::Loop,
            break_depth_marker: false,
            continue_depth_marker: continue_marker,
        });
    }

    fn if_void(&mut self) {
        self.code.push(0x04);
        self.code.push(0x40);
        self.ctrl.push(CtrlFrame {
            kind: CtrlKind::If,
            break_depth_marker: false,
            continue_depth_marker: false,
        });
    }

    fn if_res(&mut self, vt: ValType) {
        self.code.push(0x04);
        self.code.push(vt.byte());
        self.ctrl.push(CtrlFrame {
            kind: CtrlKind::If,
            break_depth_marker: false,
            continue_depth_marker: false,
        });
    }

    fn else_op(&mut self) {
        self.code.push(0x05);
    }

    fn end_ctrl(&mut self) {
        self.code.push(0x0B);
        self.ctrl.pop();
    }

    fn break_depth(&self) -> Result<u32, String> {
        for (i, f) in self.ctrl.iter().enumerate().rev() {
            if f.break_depth_marker {
                return Ok((self.ctrl.len() - 1 - i) as u32);
            }
        }
        Err("`stop` used outside loop".into())
    }

    fn continue_depth(&self) -> Result<u32, String> {
        for (i, f) in self.ctrl.iter().enumerate().rev() {
            if f.continue_depth_marker {
                let _ = f.kind;
                return Ok((self.ctrl.len() - 1 - i) as u32);
            }
        }
        Err("`skip` used outside loop".into())
    }

    fn top_depth(&self) -> u32 {
        0
    }

    fn emit_stmts(&mut self, stmts: &[Stmt]) -> Result<(), String> {
        for s in stmts {
            self.emit_stmt(s)?;
        }
        Ok(())
    }

    fn emit_stmt(&mut self, stmt: &Stmt) -> Result<(), String> {
        match stmt {
            Stmt::Expr(e) => {
                let vt = val_type_of(&self.m.ty_of(e));
                self.emit_expr(e)?;
                if vt.is_some() {
                    self.op(0x1A); // drop
                }
                Ok(())
            }
            Stmt::Decl {
                names, value, ..
            } => {
                if names.len() != 1 {
                    return Err("tuple destructuring is not yet supported in in-browser snc_web".into());
                }
                let name = &names[0];
                let vt = if let Some(v) = value {
                    val_type_of(&self.m.ty_of(v)).unwrap_or(ValType::I64)
                } else {
                    ValType::I64
                };
                let idx = self.declare_var(name, vt);
                if let Some(v) = value {
                    self.emit_expr(v)?;
                    self.op_u32(0x21, idx); // local.set
                }
                Ok(())
            }
            Stmt::Assign { target, op, value, .. } => self.emit_assign(target, *op, value),
            Stmt::If {
                cond,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                self.emit_bool_i32(cond)?;
                self.if_void();
                self.scopes.push(HashMap::new());
                self.emit_stmts(then_body)?;
                self.scopes.pop();
                if !else_ifs.is_empty() || else_body.is_some() {
                    self.else_op();
                    self.emit_else_ifs(else_ifs, else_body)?;
                }
                self.end_ctrl();
                Ok(())
            }
            Stmt::While { cond, body, .. } => {
                self.block_void(true, false);
                self.loop_void(true);
                self.emit_bool_i32(cond)?;
                self.op(0x45); // i32.eqz
                self.op_u32(0x0D, 1); // br_if outer block
                self.scopes.push(HashMap::new());
                self.emit_stmts(body)?;
                self.scopes.pop();
                self.op_u32(0x0C, 0); // br loop head
                self.end_ctrl();
                self.end_ctrl();
                Ok(())
            }
            Stmt::ForCount {
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.scopes.push(HashMap::new());
                self.emit_stmt(init)?;
                self.block_void(true, false); // $brk
                self.loop_void(false); // $top
                self.emit_bool_i32(cond)?;
                self.op(0x45); // i32.eqz
                let brk_d = self.break_depth()?;
                self.op_u32(0x0D, brk_d);
                self.block_void(false, true); // $skip target so step still runs
                self.scopes.push(HashMap::new());
                self.emit_stmts(body)?;
                self.scopes.pop();
                self.end_ctrl(); // end $skip
                self.emit_stmt(step)?;
                self.op_u32(0x0C, self.top_depth()); // br $top
                self.end_ctrl(); // end loop
                self.end_ctrl(); // end $brk
                self.scopes.pop();
                Ok(())
            }
            Stmt::ForIn { name, iter, body, .. } => {
                let iter_ty = self.m.ty_of(iter);
                let elem_vt = match iter_ty {
                    Type::List(inner) => val_type_of(&inner).unwrap_or(ValType::I64),
                    _ => return Err("for..in currently requires list<T> in in-browser snc_web".into()),
                };
                self.scopes.push(HashMap::new());
                self.emit_expr(iter)?;
                let list_loc = self.alloc_local(ValType::I32);
                self.op_u32(0x21, list_loc);
                self.op_u32(0x20, list_loc);
                self.op_u32(0x10, self.m.imp("rt", "sn_list_len"));
                let len_loc = self.alloc_local(ValType::I64);
                self.op_u32(0x21, len_loc);
                let idx_loc = self.alloc_local(ValType::I64);
                self.i64_const(0);
                self.op_u32(0x21, idx_loc);
                let var_loc = self.declare_var(name, elem_vt);

                self.block_void(true, false);
                self.loop_void(false);
                self.op_u32(0x20, idx_loc);
                self.op_u32(0x20, len_loc);
                self.op(0x55); // i64.ge_s
                let brk_d = self.break_depth()?;
                self.op_u32(0x0D, brk_d);

                self.op_u32(0x20, list_loc);
                self.op_u32(0x20, idx_loc);
                self.op_u32(0x10, self.m.imp("rt", "sn_list_get_i64"));
                if elem_vt == ValType::I32 {
                    self.op(0xA7); // i32.wrap_i64
                }
                self.op_u32(0x21, var_loc);

                self.block_void(false, true);
                self.scopes.push(HashMap::new());
                self.emit_stmts(body)?;
                self.scopes.pop();
                self.end_ctrl();

                self.op_u32(0x20, idx_loc);
                self.i64_const(1);
                self.op(0x7C); // i64.add
                self.op_u32(0x21, idx_loc);
                self.op_u32(0x0C, 0);
                self.end_ctrl();
                self.end_ctrl();
                self.scopes.pop();
                Ok(())
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    self.emit_expr(v)?;
                    if self.is_main && self.ret_vt == Some(ValType::I32) {
                        self.op(0xA7); // main i64 return -> i32 exit code
                    }
                } else if self.is_main && self.ret_vt == Some(ValType::I32) {
                    self.i32_const(0);
                }
                self.op(0x0F); // return
                Ok(())
            }
            Stmt::Stop(_) => {
                let d = self.break_depth()?;
                self.op_u32(0x0C, d);
                Ok(())
            }
            Stmt::Skip(_) => {
                let d = self.continue_depth()?;
                self.op_u32(0x0C, d);
                Ok(())
            }
            _ => Err("unsupported statement construct in in-browser snc_web".into()),
        }
    }

    fn emit_else_ifs(
        &mut self,
        else_ifs: &[(Expr, Vec<Stmt>)],
        else_body: &Option<Vec<Stmt>>,
    ) -> Result<(), String> {
        if else_ifs.is_empty() {
            if let Some(eb) = else_body {
                self.scopes.push(HashMap::new());
                self.emit_stmts(eb)?;
                self.scopes.pop();
            }
            return Ok(());
        }
        let (cond, body) = &else_ifs[0];
        self.emit_bool_i32(cond)?;
        self.if_void();
        self.scopes.push(HashMap::new());
        self.emit_stmts(body)?;
        self.scopes.pop();
        if else_ifs.len() > 1 || else_body.is_some() {
            self.else_op();
            self.emit_else_ifs(&else_ifs[1..], else_body)?;
        }
        self.end_ctrl();
        Ok(())
    }

    fn emit_assign(&mut self, target: &Expr, op: AssignOp, value: &Expr) -> Result<(), String> {
        match &target.kind {
            ExprKind::Ident(name) => {
                if let Some((idx, vt)) = self.lookup_var(name) {
                    if op == AssignOp::Eq {
                        self.emit_expr(value)?;
                        self.op_u32(0x21, idx);
                    } else if vt == ValType::I64 {
                        self.op_u32(0x20, idx);
                        self.emit_expr(value)?;
                        self.emit_compound_i64(op)?;
                        self.op_u32(0x21, idx);
                    } else {
                        return Err("compound assignment only supported on integer variables".into());
                    }
                    return Ok(());
                }
                if let Some(&(gidx, vt)) = self.m.global_indices.get(name) {
                    if op == AssignOp::Eq {
                        self.emit_expr(value)?;
                        self.op_u32(0x24, gidx); // global.set
                    } else if vt == ValType::I64 {
                        self.op_u32(0x23, gidx); // global.get
                        self.emit_expr(value)?;
                        self.emit_compound_i64(op)?;
                        self.op_u32(0x24, gidx);
                    } else {
                        return Err("compound assignment only supported on integer globals".into());
                    }
                    return Ok(());
                }
                Err(format!("unknown variable `{name}`"))
            }
            ExprKind::Index { base, index } => {
                if op != AssignOp::Eq {
                    return Err("compound indexed assignment is not supported yet".into());
                }
                self.emit_expr(base)?;
                self.code.extend_from_slice(&[0x28, 0x02, 40]); // i32.load align=2 offset=40 (items ptr)
                self.emit_expr(index)?;
                self.op(0xA7); // i32.wrap_i64
                self.i32_const(8);
                self.op(0x6C); // i32.mul
                self.op(0x6A); // i32.add
                let val_vt = val_type_of(&self.m.ty_of(value)).unwrap_or(ValType::I64);
                self.emit_expr(value)?;
                if val_vt == ValType::I32 {
                    self.op(0xAD); // i64.extend_i32_u
                }
                self.code.extend_from_slice(&[0x37, 0x03, 0]); // i64.store align=3 offset=0
                Ok(())
            }
            _ => Err("unsupported assignment target in in-browser snc_web".into()),
        }
    }

    fn emit_compound_i64(&mut self, op: AssignOp) -> Result<(), String> {
        match op {
            AssignOp::PlusEq => self.op(0x7C),
            AssignOp::MinusEq => self.op(0x7D),
            AssignOp::StarEq => self.op(0x7E),
            AssignOp::SlashEq => self.op(0x7F),
            AssignOp::PercentEq => self.op(0x81),
            AssignOp::AmpEq => self.op(0x83),
            AssignOp::PipeEq => self.op(0x84),
            AssignOp::CaretEq => self.op(0x85),
            AssignOp::ShlEq => self.op(0x86),
            AssignOp::ShrEq => self.op(0x87),
            AssignOp::Eq => {}
        }
        Ok(())
    }

    fn emit_bool_i32(&mut self, expr: &Expr) -> Result<(), String> {
        self.emit_expr(expr)?;
        self.i64_const(0);
        self.op(0x52); // i64.ne -> i32
        Ok(())
    }

    fn emit_expr(&mut self, expr: &Expr) -> Result<(), String> {
        match &expr.kind {
            ExprKind::Int(n) => {
                self.i64_const(*n);
                Ok(())
            }
            ExprKind::Bool(b) => {
                self.i64_const(if *b { 1 } else { 0 });
                Ok(())
            }
            ExprKind::Str(s) => {
                let (off, len) = self.m.intern_str(s);
                self.i32_const(off as i32);
                self.i64_const(len as i64);
                self.op_u32(0x10, self.m.imp("rt", "sn_str_new"));
                Ok(())
            }
            ExprKind::None => {
                self.i32_const(0);
                Ok(())
            }
            ExprKind::Ident(name) => {
                if let Some((idx, _)) = self.lookup_var(name) {
                    self.op_u32(0x20, idx);
                    return Ok(());
                }
                if let Some(&(gidx, _)) = self.m.global_indices.get(name) {
                    self.op_u32(0x23, gidx);
                    return Ok(());
                }
                Err(format!("unknown identifier `{name}`"))
            }
            ExprKind::Unary { op, expr } => match op {
                UnOp::Neg => {
                    self.i64_const(0);
                    self.emit_expr(expr)?;
                    self.op(0x7D); // i64.sub
                    Ok(())
                }
                UnOp::Not => {
                    self.emit_expr(expr)?;
                    self.op(0x50); // i64.eqz -> i32
                    self.op(0xAC); // i64.extend_i32_s
                    Ok(())
                }
                UnOp::BitNot => {
                    self.emit_expr(expr)?;
                    self.i64_const(-1);
                    self.op(0x85); // i64.xor
                    Ok(())
                }
            },
            ExprKind::Binary { op, lhs, rhs } => self.emit_binary(*op, lhs, rhs),
            ExprKind::Interpolate { parts } => {
                let (off, _) = self.m.intern_str("");
                self.i32_const(off as i32);
                self.i64_const(0);
                self.op_u32(0x10, self.m.imp("rt", "sn_str_new"));
                for part in parts {
                    match part {
                        InterpPart::Lit(s) => {
                            let (poff, plen) = self.m.intern_str(s);
                            self.i32_const(poff as i32);
                            self.i64_const(plen as i64);
                            self.op_u32(0x10, self.m.imp("rt", "sn_str_new"));
                        }
                        InterpPart::Expr(e) => {
                            let ety = self.m.ty_of(e);
                            self.emit_expr(e)?;
                            match ety {
                                Type::Str => {}
                                Type::Bool => {
                                    self.op_u32(0x10, self.m.imp("rt", "sn_str_from_bool"));
                                }
                                _ => {
                                    self.op_u32(0x10, self.m.imp("rt", "sn_str_from_i64"));
                                }
                            }
                        }
                    }
                    self.op_u32(0x10, self.m.imp("rt", "sn_str_concat"));
                }
                Ok(())
            }
            ExprKind::Cast { expr, ty } => {
                let src_ty = self.m.ty_of(expr);
                self.emit_expr(expr)?;
                match ty {
                    TypeAst::Str => match src_ty {
                        Type::Str => {}
                        Type::Bool => self.op_u32(0x10, self.m.imp("rt", "sn_str_from_bool")),
                        _ => self.op_u32(0x10, self.m.imp("rt", "sn_str_from_i64")),
                    },
                    TypeAst::Int | TypeAst::Bool => {}
                    _ => return Err("unsupported cast target in in-browser snc_web".into()),
                }
                Ok(())
            }
            ExprKind::List(items) => {
                self.op_u32(0x10, self.m.imp("rt", "sn_list_new"));
                let loc = self.alloc_local(ValType::I32);
                self.op_u32(0x21, loc);
                for it in items {
                    let ivt = val_type_of(&self.m.ty_of(it)).unwrap_or(ValType::I64);
                    self.op_u32(0x20, loc);
                    self.emit_expr(it)?;
                    if ivt == ValType::I32 {
                        self.op(0xAD); // i64.extend_i32_u
                    }
                    self.op_u32(0x10, self.m.imp("rt", "sn_list_push_i64"));
                }
                self.op_u32(0x20, loc);
                Ok(())
            }
            ExprKind::Index { base, index } => {
                let res_vt = val_type_of(&self.m.ty_of(expr)).unwrap_or(ValType::I64);
                self.emit_expr(base)?;
                self.emit_expr(index)?;
                self.op_u32(0x10, self.m.imp("rt", "sn_list_get_i64"));
                if res_vt == ValType::I32 {
                    self.op(0xA7);
                }
                Ok(())
            }
            ExprKind::Call { callee, args, .. } => self.emit_call(callee, args),
            _ => Err("unsupported expression construct in in-browser snc_web".into()),
        }
    }

    fn emit_binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) -> Result<(), String> {
        if op == BinOp::And {
            self.emit_bool_i32(lhs)?;
            self.if_res(ValType::I64);
            self.emit_bool_i32(rhs)?;
            self.op(0xAC);
            self.else_op();
            self.i64_const(0);
            self.end_ctrl();
            return Ok(());
        }
        if op == BinOp::Or {
            self.emit_bool_i32(lhs)?;
            self.if_res(ValType::I64);
            self.i64_const(1);
            self.else_op();
            self.emit_bool_i32(rhs)?;
            self.op(0xAC);
            self.end_ctrl();
            return Ok(());
        }

        let lty = self.m.ty_of(lhs);
        if is_str_ty(&lty) {
            self.emit_expr(lhs)?;
            self.emit_expr(rhs)?;
            match op {
                BinOp::Add => {
                    self.op_u32(0x10, self.m.imp("rt", "sn_str_concat"));
                }
                BinOp::Eq => {
                    self.op_u32(0x10, self.m.imp("rt", "sn_str_eq"));
                }
                BinOp::Ne => {
                    self.op_u32(0x10, self.m.imp("rt", "sn_str_eq"));
                    self.i64_const(1);
                    self.op(0x85); // i64.xor
                }
                BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                    // Z0.4: ordered string comparison via the runtime — the
                    // same lexicographic byte order as the native backend
                    // (was: an "unsupported operator" error here).
                    self.op_u32(0x10, self.m.imp("rt", "sn_str_cmp"));
                    self.i64_const(0);
                    match op {
                        BinOp::Lt => self.op(0x53),
                        BinOp::Gt => self.op(0x55),
                        BinOp::Le => self.op(0x57),
                        _ => self.op(0x59),
                    }
                    self.op(0xAC); // i64.extend_i32_u
                }
                _ => return Err("unsupported string binary operator in in-browser snc_web".into()),
            }
            return Ok(());
        }

        self.emit_expr(lhs)?;
        self.emit_expr(rhs)?;
        match op {
            BinOp::Add => self.op(0x7C),
            BinOp::Sub => self.op(0x7D),
            BinOp::Mul => self.op(0x7E),
            BinOp::Div => self.op(0x7F),
            BinOp::Mod => self.op(0x81),
            BinOp::Pow => self.op_u32(0x10, self.pow_fn_idx),
            BinOp::BitAnd => self.op(0x83),
            BinOp::BitOr => self.op(0x84),
            BinOp::BitXor => self.op(0x85),
            BinOp::Shl => self.op(0x86),
            BinOp::Shr => self.op(0x87),
            BinOp::Eq => {
                self.op(0x51);
                self.op(0xAC);
            }
            BinOp::Ne => {
                self.op(0x52);
                self.op(0xAC);
            }
            BinOp::Lt => {
                self.op(0x53);
                self.op(0xAC);
            }
            BinOp::Gt => {
                self.op(0x55);
                self.op(0xAC);
            }
            BinOp::Le => {
                self.op(0x57);
                self.op(0xAC);
            }
            BinOp::Ge => {
                self.op(0x59);
                self.op(0xAC);
            }
            _ => return Err("unsupported binary operator in in-browser snc_web".into()),
        }
        Ok(())
    }

    fn emit_call(&mut self, callee: &Expr, args: &[Arg]) -> Result<(), String> {
        if let ExprKind::Member { base, name } = &callee.kind {
            let bty = self.m.ty_of(base);
            if name == "length" {
                self.emit_expr(base)?;
                if is_str_ty(&bty) {
                    self.op_u32(0x10, self.m.imp("rt", "sn_str_len"));
                    return Ok(());
                }
                if is_list_ty(&bty) {
                    self.op_u32(0x10, self.m.imp("rt", "sn_list_len"));
                    return Ok(());
                }
            } else if name == "push" && is_list_ty(&bty) && args.len() == 1 {
                let arg_e = match &args[0] {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                };
                let ivt = val_type_of(&self.m.ty_of(arg_e)).unwrap_or(ValType::I64);
                self.emit_expr(base)?;
                self.emit_expr(arg_e)?;
                if ivt == ValType::I32 {
                    self.op(0xAD);
                }
                self.op_u32(0x10, self.m.imp("rt", "sn_list_push_i64"));
                return Ok(());
            }
            return Err(format!("unsupported method call `.{name}` in in-browser snc_web"));
        }

        let ExprKind::Ident(fname) = &callee.kind else {
            return Err("indirect calls are not supported in in-browser snc_web".into());
        };

        if fname == "print" {
            for a in args {
                let e = match a {
                    Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
                };
                let ty = self.m.ty_of(e);
                self.emit_expr(e)?;
                match ty {
                    Type::Str => self.op_u32(0x10, self.m.imp("rt", "sn_print_str")),
                    Type::Bool => self.op_u32(0x10, self.m.imp("rt", "sn_print_bool")),
                    _ => self.op_u32(0x10, self.m.imp("rt", "sn_print_i64")),
                }
            }
            return Ok(());
        }

        for a in args {
            let e = match a {
                Arg::Pos(e) | Arg::Inout(e) | Arg::Named { value: e, .. } => e,
            };
            self.emit_expr(e)?;
        }

        match fname.as_str() {
            "os_print_str" => self.op_u32(0x10, self.m.imp("os", "os_print_str")),
            "os_print_i64" => self.op_u32(0x10, self.m.imp("os", "os_print_i64")),
            "os_draw_rect" => self.op_u32(0x10, self.m.imp("os", "os_draw_rect")),
            "os_draw_text" => self.op_u32(0x10, self.m.imp("os", "os_draw_text")),
            "os_http_get" => self.op_u32(0x10, self.m.imp("os", "os_http_get")),
            _ => {
                let &fidx = self
                    .m
                    .fn_indices
                    .get(fname)
                    .ok_or_else(|| format!("unknown function `{fname}`"))?;
                self.op_u32(0x10, fidx);
            }
        }
        Ok(())
    }

    fn finish(mut self, init_stmts: Option<&[Stmt]>) -> Result<Vec<u8>, String> {
        // Z0.6: the globals-init call used to be emitted HERE — after the
        // body — so `int G = 42; fn main() { print(G) }` read G as 0. The
        // call is now emitted at the START of main's body (see the emit
        // loop); this function only finishes what was already emitted.
        if let Some(stmts) = init_stmts {
            self.emit_stmts(stmts)?;
        }
        if self.is_main && self.ret_vt == Some(ValType::I32) {
            self.i32_const(0);
        }
        self.op(0x0B); // function end

        // Group locals into (count, type) runs
        let mut runs: Vec<(u32, ValType)> = Vec::new();
        for vt in self.locals {
            if let Some(last) = runs.last_mut() {
                if last.1 == vt {
                    last.0 += 1;
                    continue;
                }
            }
            runs.push((1, vt));
        }
        let mut body = Vec::new();
        push_uleb(&mut body, runs.len() as u32);
        for (c, vt) in runs {
            push_uleb(&mut body, c);
            body.push(vt.byte());
        }
        body.extend_from_slice(&self.code);
        Ok(body)
    }
}

fn emit_pow_body() -> Vec<u8> {
    // param 0 = base (i64), param 1 = exp (i64) -> i64; local 2 = acc (i64)
    let mut b = Vec::new();
    push_uleb(&mut b, 1); // 1 local run
    push_uleb(&mut b, 1);
    b.push(ValType::I64.byte());
    b.extend_from_slice(&[0x42, 0x01, 0x21, 0x02]); // acc = 1
    b.extend_from_slice(&[0x02, 0x40]); // block
    b.extend_from_slice(&[0x03, 0x40]); // loop
    b.extend_from_slice(&[0x20, 0x01, 0x42, 0x00, 0x57, 0x0D, 0x01]); // exp <= 0 -> br_if 1
    b.extend_from_slice(&[0x20, 0x02, 0x20, 0x00, 0x7E, 0x21, 0x02]); // acc *= base
    b.extend_from_slice(&[0x20, 0x01, 0x42, 0x01, 0x7D, 0x21, 0x01]); // exp -= 1
    b.extend_from_slice(&[0x0C, 0x00]); // br 0
    b.push(0x0B); // end loop
    b.push(0x0B); // end block
    b.extend_from_slice(&[0x20, 0x02, 0x0B]); // acc, end
    b
}

fn emit_wasm_module(prog: &Program, db: &CheckDb) -> Result<Vec<u8>, String> {
    let mut m = ModuleEmitter::new(db);

    // Runtime & OS imports expected by worker.js
    m.add_import("rt", "sn_str_new", vec![ValType::I32, ValType::I64], Some(ValType::I32));
    m.add_import("rt", "sn_str_concat", vec![ValType::I32, ValType::I32], Some(ValType::I32));
    m.add_import("rt", "sn_str_len", vec![ValType::I32], Some(ValType::I64));
    m.add_import("rt", "sn_str_eq", vec![ValType::I32, ValType::I32], Some(ValType::I64));
    m.add_import("rt", "sn_str_cmp", vec![ValType::I32, ValType::I32], Some(ValType::I64));
    m.add_import("rt", "sn_str_from_i64", vec![ValType::I64], Some(ValType::I32));
    m.add_import("rt", "sn_str_from_bool", vec![ValType::I64], Some(ValType::I32));
    m.add_import("rt", "sn_print_str", vec![ValType::I32], None);
    m.add_import("rt", "sn_print_i64", vec![ValType::I64], None);
    m.add_import("rt", "sn_print_bool", vec![ValType::I64], None);
    m.add_import("rt", "sn_list_new", vec![], Some(ValType::I32));
    m.add_import("rt", "sn_list_push_i64", vec![ValType::I32, ValType::I64], None);
    m.add_import("rt", "sn_list_get_i64", vec![ValType::I32, ValType::I64], Some(ValType::I64));
    m.add_import("rt", "sn_list_len", vec![ValType::I32], Some(ValType::I64));

    m.add_import("os", "os_print_str", vec![ValType::I32], None);
    m.add_import("os", "os_print_i64", vec![ValType::I64], None);
    m.add_import(
        "os",
        "os_draw_rect",
        vec![ValType::I64, ValType::I64, ValType::I64, ValType::I64, ValType::I64],
        None,
    );
    m.add_import(
        "os",
        "os_draw_text",
        vec![ValType::I64, ValType::I64, ValType::I32, ValType::I64],
        None,
    );
    m.add_import("os", "os_http_get", vec![ValType::I32], Some(ValType::I32));

    let imp_count = m.imports.len() as u32;

    // Collect top-level statements (globals) and functions
    let mut user_fns: Vec<&FnItem> = Vec::new();
    let mut top_stmts: Vec<&Stmt> = Vec::new();
    for item in &prog.items {
        match item {
            Item::Fn(f) => user_fns.push(f),
            Item::Stmt(s) => top_stmts.push(s),
            _ => {}
        }
    }

    let mut global_defs: Vec<(String, ValType)> = Vec::new();
    let mut init_assigns: Vec<Stmt> = Vec::new();
    for (gi, s) in top_stmts.iter().enumerate() {
        match s {
            Stmt::Decl { names, value, .. } if names.len() == 1 => {
                let gname = names[0].clone();
                let vt = if let Some(v) = value {
                    val_type_of(&m.ty_of(v)).unwrap_or(ValType::I64)
                } else {
                    ValType::I64
                };
                m.global_indices.insert(gname.clone(), (gi as u32, vt));
                global_defs.push((gname.clone(), vt));
                if let Some(v) = value {
                    init_assigns.push(Stmt::Assign {
                        target: Expr::ident(gname, Span::dummy()),
                        op: AssignOp::Eq,
                        value: v.clone(),
                        span: v.span,
                    });
                }
            }
            _ => init_assigns.push((*s).clone()),
        }
    }

    let has_main = user_fns.iter().any(|f| f.name == "main");
    if !has_main {
        return Err("program has no `fn main()` entrypoint".into());
    }

    // Internal helper functions + user functions
    let mut defined_type_ids: Vec<u32> = Vec::new();
    let pow_fn_idx = imp_count;
    defined_type_ids.push(m.intern_type(vec![ValType::I64, ValType::I64], Some(ValType::I64)));

    let init_fn_idx = if !init_assigns.is_empty() {
        let idx = imp_count + 1;
        defined_type_ids.push(m.intern_type(vec![], None));
        Some(idx)
    } else {
        None
    };

    let mut fn_sigs_resolved: Vec<(Vec<(String, ValType)>, Option<ValType>, bool)> = Vec::new();
    for f in &user_fns {
        let sig = db.funcs.get(&f.name);
        let mut p_list = Vec::new();
        let mut p_vts = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            let vt = sig
                .and_then(|s| s.params.get(i))
                .and_then(|(_, ty, _)| val_type_of(ty))
                .unwrap_or(ValType::I64);
            p_list.push((p.name.clone(), vt));
            p_vts.push(vt);
        }
        let is_main = f.name == "main";
        let ret_vt = if is_main {
            Some(ValType::I32)
        } else {
            sig.and_then(|s| val_type_of(&s.ret))
        };
        let fidx = imp_count + defined_type_ids.len() as u32;
        let tid = m.intern_type(p_vts.clone(), ret_vt);
        defined_type_ids.push(tid);
        m.fn_indices.insert(f.name.clone(), fidx);
        m.fn_sigs.insert(
            f.name.clone(),
            FuncSigKey {
                params: p_vts,
                ret: ret_vt,
            },
        );
        fn_sigs_resolved.push((p_list, ret_vt, is_main));
    }

    // Emit function bodies
    let mut code_bodies: Vec<Vec<u8>> = Vec::new();
    code_bodies.push(emit_pow_body());

    if init_fn_idx.is_some() {
        let mut ctx = FnBodyCtx::new(&mut m, &[], None, pow_fn_idx, None, false);
        ctx.emit_stmts(&init_assigns)?;
        code_bodies.push(ctx.finish(None)?);
    }

    for (i, f) in user_fns.iter().enumerate() {
        let (ref p_list, ret_vt, is_main) = fn_sigs_resolved[i];
        let mut ctx = FnBodyCtx::new(&mut m, p_list, ret_vt, pow_fn_idx, init_fn_idx, is_main);
        // Z0.6: global initializers run BEFORE main's body — the old
        // placement (inside finish, after the body) made `int G = 42;
        // fn main() { print(G) }` print 0.
        if is_main {
            if let Some(init_id) = init_fn_idx {
                ctx.op_u32(0x10, init_id);
            }
        }
        ctx.emit_stmts(&f.body)?;
        code_bodies.push(ctx.finish(None)?);
    }

    // Assemble WASM binary
    let mut wasm = vec![0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];

    // 1. Type Section
    let mut sec_type = Vec::new();
    push_uleb(&mut sec_type, m.types.len() as u32);
    for t in &m.types {
        sec_type.push(0x60);
        push_uleb(&mut sec_type, t.params.len() as u32);
        for &p in &t.params {
            sec_type.push(p.byte());
        }
        if let Some(r) = t.ret {
            sec_type.push(1);
            sec_type.push(r.byte());
        } else {
            sec_type.push(0);
        }
    }
    push_section(&mut wasm, 0x01, &sec_type);

    // 2. Import Section
    let mut sec_imp = Vec::new();
    push_uleb(&mut sec_imp, m.imports.len() as u32);
    for (mod_name, fn_name, tid) in &m.imports {
        push_name(&mut sec_imp, mod_name);
        push_name(&mut sec_imp, fn_name);
        sec_imp.push(0x00);
        push_uleb(&mut sec_imp, *tid);
    }
    push_section(&mut wasm, 0x02, &sec_imp);

    // 3. Function Section
    let mut sec_fn = Vec::new();
    push_uleb(&mut sec_fn, defined_type_ids.len() as u32);
    for &tid in &defined_type_ids {
        push_uleb(&mut sec_fn, tid);
    }
    push_section(&mut wasm, 0x03, &sec_fn);

    // 5. Memory Section (min 4 pages = 256 KiB)
    let mut sec_mem = Vec::new();
    push_uleb(&mut sec_mem, 1);
    sec_mem.push(0x00);
    push_uleb(&mut sec_mem, 4);
    push_section(&mut wasm, 0x05, &sec_mem);

    // 6. Global Section (user globals + immutable __heap_base)
    let heap_base_val = ((4096 + m.data_bytes.len() as u32 + 15) & !15) as i32;
    let heap_global_idx = global_defs.len() as u32;
    let mut sec_glob = Vec::new();
    push_uleb(&mut sec_glob, global_defs.len() as u32 + 1);
    for (_, vt) in &global_defs {
        sec_glob.push(vt.byte());
        sec_glob.push(0x01); // mut
        match vt {
            ValType::I32 => {
                sec_glob.push(0x41);
                push_sleb32(&mut sec_glob, 0);
            }
            ValType::I64 => {
                sec_glob.push(0x42);
                push_sleb64(&mut sec_glob, 0);
            }
        }
        sec_glob.push(0x0B);
    }
    // __heap_base (immutable i32)
    sec_glob.push(ValType::I32.byte());
    sec_glob.push(0x00);
    sec_glob.push(0x41);
    push_sleb32(&mut sec_glob, heap_base_val);
    sec_glob.push(0x0B);
    push_section(&mut wasm, 0x06, &sec_glob);

    // 7. Export Section (`memory`, `__heap_base`, `main`)
    let main_idx = m.fn_indices["main"];
    let mut sec_exp = Vec::new();
    push_uleb(&mut sec_exp, 3);
    push_name(&mut sec_exp, "memory");
    sec_exp.push(0x02);
    push_uleb(&mut sec_exp, 0);
    push_name(&mut sec_exp, "__heap_base");
    sec_exp.push(0x03);
    push_uleb(&mut sec_exp, heap_global_idx);
    push_name(&mut sec_exp, "main");
    sec_exp.push(0x00);
    push_uleb(&mut sec_exp, main_idx);
    push_section(&mut wasm, 0x07, &sec_exp);

    // 10. Code Section
    let mut sec_code = Vec::new();
    push_uleb(&mut sec_code, code_bodies.len() as u32);
    for body in &code_bodies {
        push_uleb(&mut sec_code, body.len() as u32);
        sec_code.extend_from_slice(body);
    }
    push_section(&mut wasm, 0x0A, &sec_code);

    // 11. Data Section
    if !m.data_bytes.is_empty() {
        let mut sec_data = Vec::new();
        push_uleb(&mut sec_data, 1);
        sec_data.push(0x00); // active, memory 0
        sec_data.push(0x41);
        push_sleb32(&mut sec_data, 4096);
        sec_data.push(0x0B);
        push_uleb(&mut sec_data, m.data_bytes.len() as u32);
        sec_data.extend_from_slice(&m.data_bytes);
        push_section(&mut wasm, 0x0B, &sec_data);
    }

    Ok(wasm)
}
