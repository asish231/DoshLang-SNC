//! Wave C — Track 3: Purity-Gated `--fuzz-contracts` with Miné 2006 §4.3
//! Octagon Sampling and POSIX `fork()` Isolation.
//!
//! Workflow:
//!   1. Parse the input `.sn` file and discover all top-level functions with
//!      `requires` / `ensures` clauses and integer/bool parameters.
//!   2. Apply the Chronicle purity gate: skip any function marked `@unpure` /
//!      `@grade(unpure|opaque)` or calling side-effecting / IO / non-`@pure`
//!      extern functions, reporting the skip reason explicitly.
//!   3. Seed a Miné octagon (`crate::octagon::Octagon`) from every linear
//!      octagonal atom in `requires(...)` (`x op c`, `x op y`, `x ± y op c`),
//!      and call `Octagon::sample_models(samples, seed)` (Miné §4.3
//!      incremental instantiation) to obtain diverse boundary & interior
//!      concrete inputs guaranteed to satisfy `requires(...)`.
//!   4. Compile the target source (with `fn main` renamed away so it never
//!      collides, plus `@export("sn_fuzz_entry_k")` shims) to LLVM IR via
//!      `driver::compile`, link it with a generated C POSIX `fork()` +
//!      `waitpid()` + `alarm(2)` isolation harness and `runtime.c`, and run
//!      every sampled input in its own forked child process.
//!   5. Report exact counterexamples (function name, concrete parameter
//!      assignment, exit code or fatal signal) or confirm all sampled inputs
//!      satisfied every runtime contract assertion.

use crate::ast::{Arg, BinOp, Expr, ExprKind, FnItem, Item, Program, PurityGrade, Stmt, TypeAst, UnOp};
use crate::driver::{compile, CompileOptions};
use crate::octagon::Octagon;
use crate::parser::Parser;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug)]
pub struct FuzzOptions {
    pub samples: usize,
    pub seed: u64,
    pub clang: String,
}

impl Default for FuzzOptions {
    fn default() -> Self {
        Self {
            samples: 32,
            seed: 0x5EED_C0DE,
            clang: "clang".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FuzzCounterexample {
    pub args: Vec<(String, i64)>,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct FuzzFnReport {
    pub name: String,
    pub status: String, // "passed" | "failed" | "skipped" | "unsat"
    pub reason: Option<String>,
    pub samples_run: usize,
    pub counterexample: Option<FuzzCounterexample>,
}

#[derive(Clone, Debug)]
pub struct FuzzReport {
    pub file: String,
    pub functions: Vec<FuzzFnReport>,
}

impl FuzzReport {
    pub fn passed(&self) -> bool {
        self.functions.iter().all(|f| f.status != "failed")
    }

    pub fn failed_count(&self) -> usize {
        self.functions.iter().filter(|f| f.status == "failed").count()
    }

    pub fn to_json(&self) -> serde_json::Value {
        let fns: Vec<serde_json::Value> = self
            .functions
            .iter()
            .map(|f| {
                let cx = f.counterexample.as_ref().map(|c| {
                    let args: serde_json::Map<String, serde_json::Value> = c
                        .args
                        .iter()
                        .map(|(k, v)| (k.clone(), serde_json::json!(v)))
                        .collect();
                    serde_json::json!({
                        "args": args,
                        "reason": c.reason,
                    })
                });
                serde_json::json!({
                    "name": f.name,
                    "status": f.status,
                    "reason": f.reason,
                    "samples_run": f.samples_run,
                    "counterexample": cx,
                })
            })
            .collect();
        serde_json::json!({
            "file": self.file,
            "passed": self.passed(),
            "failed": self.failed_count(),
            "functions": fns,
        })
    }

    pub fn render_text(&self) -> String {
        let mut out = format!("# snc fuzz-contracts — {}\n", self.file);
        if self.functions.is_empty() {
            out.push_str("no functions with contracts found\n");
            return out;
        }
        for f in &self.functions {
            match f.status.as_str() {
                "passed" => out.push_str(&format!(
                    "  PASS  {} ({} octagon samples, 0 counterexamples)\n",
                    f.name, f.samples_run
                )),
                "skipped" => out.push_str(&format!(
                    "  SKIP  {} ({})\n",
                    f.name,
                    f.reason.as_deref().unwrap_or("ineligible")
                )),
                "unsat" => out.push_str(&format!(
                    "  UNSAT {} ({})\n",
                    f.name,
                    f.reason.as_deref().unwrap_or("unsatisfiable requires")
                )),
                _ => {
                    let cx_str = if let Some(cx) = &f.counterexample {
                        let pairs: Vec<String> =
                            cx.args.iter().map(|(k, v)| format!("{k}={v}")).collect();
                        format!("counterexample ({}) — {}", pairs.join(", "), cx.reason)
                    } else {
                        f.reason.clone().unwrap_or_else(|| "contract failed".into())
                    };
                    out.push_str(&format!(
                        "  FAIL  {} ({} samples) — {}\n",
                        f.name, f.samples_run, cx_str
                    ));
                }
            }
        }
        out
    }
}

fn is_int_like(ty: &TypeAst) -> bool {
    matches!(
        ty,
        TypeAst::Int
            | TypeAst::I8
            | TypeAst::I16
            | TypeAst::I32
            | TypeAst::U8
            | TypeAst::U16
            | TypeAst::U32
            | TypeAst::U64
            | TypeAst::Bool
    )
}

fn is_impure_builtin(name: &str) -> bool {
    name == "print"
        || name == "println"
        || name == "input"
        || name == "sn_panic"
        || name == "panic"
        || name == "exit"
        || name == "time_sleep_ms"
        || name.starts_with("file_")
        || name.starts_with("os_")
        || name.starts_with("http_")
        || name.starts_with("tcp_")
        || name.starts_with("udp_")
        || name.starts_with("env_")
        || name.starts_with("sys_")
}

fn collect_callees_expr(e: &Expr, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Call { callee, args, .. } => {
            if let ExprKind::Ident(n) = &callee.kind {
                out.push(n.clone());
            } else {
                collect_callees_expr(callee, out);
            }
            for a in args {
                match a {
                    Arg::Pos(x) | Arg::Inout(x) | Arg::Named { value: x, .. } => {
                        collect_callees_expr(x, out)
                    }
                }
            }
        }
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_callees_expr(lhs, out);
            collect_callees_expr(rhs, out);
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Cast { expr, .. }
        | ExprKind::Await(expr)
        | ExprKind::Try(expr)
        | ExprKind::OptionalChain(expr)
        | ExprKind::ForceUnwrap(expr) => collect_callees_expr(expr, out),
        ExprKind::Index { base, index } => {
            collect_callees_expr(base, out);
            collect_callees_expr(index, out);
        }
        ExprKind::Member { base, .. } => collect_callees_expr(base, out),
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                collect_callees_expr(x, out);
            }
        }
        ExprKind::Map(ps) => {
            for (k, v) in ps {
                collect_callees_expr(k, out);
                collect_callees_expr(v, out);
            }
        }
        ExprKind::Interpolate { parts } => {
            for p in parts {
                if let crate::ast::InterpPart::Expr(ex) = p {
                    collect_callees_expr(ex, out);
                }
            }
        }
        ExprKind::Lambda { body, .. } => {
            for s in body {
                collect_callees_stmt(s, out);
            }
        }
        _ => {}
    }
}

fn collect_callees_stmt(s: &Stmt, out: &mut Vec<String>) {
    match s {
        Stmt::Decl { value: Some(e), .. } | Stmt::Expr(e) => collect_callees_expr(e, out),
        Stmt::Assign { target, value, .. } => {
            collect_callees_expr(target, out);
            collect_callees_expr(value, out);
        }
        Stmt::Return { value: Some(e), .. } => collect_callees_expr(e, out),
        Stmt::If {
            cond,
            then_body,
            else_ifs,
            else_body,
            ..
        } => {
            collect_callees_expr(cond, out);
            for st in then_body {
                collect_callees_stmt(st, out);
            }
            for (c, b) in else_ifs {
                collect_callees_expr(c, out);
                for st in b {
                    collect_callees_stmt(st, out);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    collect_callees_stmt(st, out);
                }
            }
        }
        Stmt::While { cond, body, .. } => {
            collect_callees_expr(cond, out);
            for st in body {
                collect_callees_stmt(st, out);
            }
        }
        Stmt::ForCount {
            init,
            cond,
            step,
            body,
            ..
        } => {
            collect_callees_stmt(init, out);
            collect_callees_expr(cond, out);
            collect_callees_stmt(step, out);
            for st in body {
                collect_callees_stmt(st, out);
            }
        }
        Stmt::ForIn { iter, body, .. } => {
            collect_callees_expr(iter, out);
            for st in body {
                collect_callees_stmt(st, out);
            }
        }
        Stmt::Match {
            expr,
            arms,
            default,
            ..
        } => {
            collect_callees_expr(expr, out);
            for (pat, body) in arms {
                collect_callees_expr(pat, out);
                for st in body {
                    collect_callees_stmt(st, out);
                }
            }
            if let Some(def) = default {
                for st in def {
                    collect_callees_stmt(st, out);
                }
            }
        }
        Stmt::Guard {
            cond, else_body, ..
        } => {
            collect_callees_expr(cond, out);
            for st in else_body {
                collect_callees_stmt(st, out);
            }
        }
        Stmt::Region { body, .. } | Stmt::Defer { body, .. } | Stmt::ErrDefer { body, .. } => {
            for st in body {
                collect_callees_stmt(st, out);
            }
        }
        _ => {}
    }
}

/// Purity gate for `--fuzz-contracts`: rejects functions annotated `@unpure` /
/// `@grade(unpure|opaque)` or calling side-effecting builtins / impure externs.
fn purity_rejection_reason(f: &FnItem, impure_externs: &HashSet<String>) -> Option<String> {
    if let Some(ch) = &f.chronicle {
        if matches!(ch.grade, Some(PurityGrade::Unpure | PurityGrade::Opaque)) {
            return Some(format!(
                "purity gate: annotated @{}",
                ch.grade.unwrap().as_str()
            ));
        }
    }
    let mut callees = Vec::new();
    for st in &f.body {
        collect_callees_stmt(st, &mut callees);
    }
    for c in callees {
        if is_impure_builtin(&c) {
            return Some(format!("purity gate: calls impure builtin '{c}'"));
        }
        if impure_externs.contains(&c) {
            return Some(format!("purity gate: calls non-pure extern '{c}'"));
        }
    }
    None
}

fn eval_int_const(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(v) => Some(*v),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => eval_int_const(expr).and_then(|v| v.checked_neg()),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum LinTerm {
    Var(usize),
    Diff(usize, usize), // x - y
    Sum(usize, usize),  // x + y
}

fn parse_lin_term(e: &Expr, vars: &HashMap<String, usize>) -> Option<LinTerm> {
    match &e.kind {
        ExprKind::Ident(n) => vars.get(n).copied().map(LinTerm::Var),
        ExprKind::Binary {
            op: BinOp::Sub,
            lhs,
            rhs,
        } => {
            if let (ExprKind::Ident(a), ExprKind::Ident(b)) = (&lhs.kind, &rhs.kind) {
                Some(LinTerm::Diff(*vars.get(a)?, *vars.get(b)?))
            } else {
                None
            }
        }
        ExprKind::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
        } => {
            if let (ExprKind::Ident(a), ExprKind::Ident(b)) = (&lhs.kind, &rhs.kind) {
                Some(LinTerm::Sum(*vars.get(a)?, *vars.get(b)?))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn seed_term_le(oct: &mut Octagon, term: LinTerm, c: i64) {
    match term {
        LinTerm::Var(i) => oct.seed_ub(i, c),
        LinTerm::Diff(i, j) => oct.seed_diff(i, j, c),
        LinTerm::Sum(i, j) => oct.seed_sum_ub(i, j, c),
    }
}

fn seed_term_ge(oct: &mut Octagon, term: LinTerm, c: i64) {
    match term {
        LinTerm::Var(i) => oct.seed_lb(i, c),
        LinTerm::Diff(i, j) => oct.seed_diff(j, i, -c),
        LinTerm::Sum(i, j) => oct.seed_sum_lb(i, j, c),
    }
}

fn seed_requires_expr(oct: &mut Octagon, e: &Expr, vars: &HashMap<String, usize>) {
    let ExprKind::Binary { op, lhs, rhs } = &e.kind else {
        return;
    };
    if *op == BinOp::And {
        seed_requires_expr(oct, lhs, vars);
        seed_requires_expr(oct, rhs, vars);
        return;
    }
    // Case 1: term op const
    if let (Some(term), Some(c)) = (parse_lin_term(lhs, vars), eval_int_const(rhs)) {
        match op {
            BinOp::Le => seed_term_le(oct, term, c),
            BinOp::Lt => seed_term_le(oct, term, c.saturating_sub(1)),
            BinOp::Ge => seed_term_ge(oct, term, c),
            BinOp::Gt => seed_term_ge(oct, term, c.saturating_add(1)),
            BinOp::Eq => {
                seed_term_le(oct, term, c);
                seed_term_ge(oct, term, c);
            }
            _ => {}
        }
        return;
    }
    // Case 2: const op term
    if let (Some(c), Some(term)) = (eval_int_const(lhs), parse_lin_term(rhs, vars)) {
        match op {
            BinOp::Le => seed_term_ge(oct, term, c),
            BinOp::Lt => seed_term_ge(oct, term, c.saturating_add(1)),
            BinOp::Ge => seed_term_le(oct, term, c),
            BinOp::Gt => seed_term_le(oct, term, c.saturating_sub(1)),
            BinOp::Eq => {
                seed_term_le(oct, term, c);
                seed_term_ge(oct, term, c);
            }
            _ => {}
        }
        return;
    }
    // Case 3: var op var
    if let (ExprKind::Ident(a), ExprKind::Ident(b)) = (&lhs.kind, &rhs.kind) {
        if let (Some(&i), Some(&j)) = (vars.get(a), vars.get(b)) {
            match op {
                BinOp::Le => oct.seed_diff(i, j, 0),
                BinOp::Lt => oct.seed_diff(i, j, -1),
                BinOp::Ge => oct.seed_diff(j, i, 0),
                BinOp::Gt => oct.seed_diff(j, i, -1),
                BinOp::Eq => {
                    oct.seed_diff(i, j, 0);
                    oct.seed_diff(j, i, 0);
                }
                _ => {}
            }
        }
    }
}

/// Build an Octagon from a function's `requires(...)` clauses and integer parameter bounds.
pub fn build_requires_octagon(f: &FnItem) -> Octagon {
    let mut oct = Octagon::top(f.params.len());
    let mut vars: HashMap<String, usize> = HashMap::new();
    for (idx, p) in f.params.iter().enumerate() {
        vars.insert(p.name.clone(), idx);
        match p.ty {
            TypeAst::Bool => {
                oct.seed_lb(idx, 0);
                oct.seed_ub(idx, 1);
            }
            TypeAst::U8 => {
                oct.seed_lb(idx, 0);
                oct.seed_ub(idx, 255);
            }
            TypeAst::I8 => {
                oct.seed_lb(idx, -128);
                oct.seed_ub(idx, 127);
            }
            TypeAst::U16 => {
                oct.seed_lb(idx, 0);
                oct.seed_ub(idx, 65535);
            }
            TypeAst::I16 => {
                oct.seed_lb(idx, -32768);
                oct.seed_ub(idx, 32767);
            }
            TypeAst::U32 => {
                oct.seed_lb(idx, 0);
                oct.seed_ub(idx, i32::MAX as i64);
            }
            TypeAst::I32 => {
                oct.seed_lb(idx, i32::MIN as i64);
                oct.seed_ub(idx, i32::MAX as i64);
            }
            TypeAst::U64 => {
                oct.seed_lb(idx, 0);
            }
            _ => {}
        }
    }
    for req in &f.requires {
        seed_requires_expr(&mut oct, req, &vars);
    }
    oct
}

/// Rename `fn main(` to `fn __sn_fuzz_orig_main(` in a temporary source copy so
/// the compiled LLVM IR does not emit a conflicting `@main` entry point.
fn rename_main_for_harness(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 32);
    for line in src.lines() {
        if let Some(pos) = line.find("fn main(") {
            out.push_str(&line[..pos]);
            out.push_str("fn __sn_fuzz_orig_main(");
            out.push_str(&line[pos + "fn main(".len()..]);
        } else if let Some(pos) = line.find("fn main (") {
            out.push_str(&line[..pos]);
            out.push_str("fn __sn_fuzz_orig_main(");
            out.push_str(&line[pos + "fn main (".len()..]);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

struct FuzzTarget {
    name: String,
    param_names: Vec<String>,
    param_types: Vec<TypeAst>,
    samples: Vec<Vec<i64>>,
}

/// Run purity-gated contract fuzzing on a single `.sn` file using Miné §4.3
/// octagon sampling and POSIX `fork()` isolation.
pub fn fuzz_file(input: &Path, opts: &FuzzOptions) -> Result<FuzzReport, String> {
    let src = std::fs::read_to_string(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let prog: Program = Parser::parse_file(0, &src)?;

    let mut impure_externs: HashSet<String> = HashSet::new();
    for item in &prog.items {
        if let Item::Extern(x) = item {
            for ef in &x.funcs {
                let is_pure = ef
                    .chronicle
                    .as_ref()
                    .and_then(|c| c.grade)
                    == Some(PurityGrade::Pure);
                if !is_pure {
                    impure_externs.insert(ef.name.clone());
                }
            }
        }
    }

    let mut reports: Vec<FuzzFnReport> = Vec::new();
    let mut targets: Vec<FuzzTarget> = Vec::new();

    for item in &prog.items {
        let Item::Fn(f) = item else {
            continue;
        };
        if f.requires.is_empty() && f.ensures.is_empty() {
            continue;
        }
        if !f.type_params.is_empty() {
            reports.push(FuzzFnReport {
                name: f.name.clone(),
                status: "skipped".to_string(),
                reason: Some("generic function".to_string()),
                samples_run: 0,
                counterexample: None,
            });
            continue;
        }
        if !f.params.iter().all(|p| is_int_like(&p.ty)) {
            reports.push(FuzzFnReport {
                name: f.name.clone(),
                status: "skipped".to_string(),
                reason: Some("non-integer parameter types".to_string()),
                samples_run: 0,
                counterexample: None,
            });
            continue;
        }
        if let Some(reason) = purity_rejection_reason(f, &impure_externs) {
            reports.push(FuzzFnReport {
                name: f.name.clone(),
                status: "skipped".to_string(),
                reason: Some(reason),
                samples_run: 0,
                counterexample: None,
            });
            continue;
        }

        let oct = build_requires_octagon(f);
        let samples = oct.sample_models(opts.samples, opts.seed);
        if samples.is_empty() {
            reports.push(FuzzFnReport {
                name: f.name.clone(),
                status: "unsat".to_string(),
                reason: Some("unsatisfiable requires octagon (0 concrete models)".to_string()),
                samples_run: 0,
                counterexample: None,
            });
            continue;
        }

        targets.push(FuzzTarget {
            name: f.name.clone(),
            param_names: f.params.iter().map(|p| p.name.clone()).collect(),
            param_types: f.params.iter().map(|p| p.ty.clone()).collect(),
            samples,
        });
    }

    if targets.is_empty() {
        return Ok(FuzzReport {
            file: input.display().to_string(),
            functions: reports,
        });
    }

    // Materialize temporary harness directory
    let tmp_dir = std::env::temp_dir().join(format!(
        "snc_fuzz_contracts_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;

    let result = run_forked_harness(input, &src, &targets, opts, &tmp_dir);
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut executed_reports = result?;
    reports.append(&mut executed_reports);

    Ok(FuzzReport {
        file: input.display().to_string(),
        functions: reports,
    })
}

fn run_forked_harness(
    orig_input: &Path,
    src: &str,
    targets: &[FuzzTarget],
    opts: &FuzzOptions,
    tmp_dir: &Path,
) -> Result<Vec<FuzzFnReport>, String> {
    // 1. Write temporary .sn file with `fn main(` renamed and `@export` wrappers
    let mut harness_sn = rename_main_for_harness(src);
    harness_sn.push_str("\n// --- snc fuzz-contracts generated export shims ---\n");
    for (idx, t) in targets.iter().enumerate() {
        let params: Vec<String> = (0..t.param_names.len())
            .map(|i| format!("int _p{i}"))
            .collect();
        let args: Vec<String> = t
            .param_types
            .iter()
            .enumerate()
            .map(|(i, ty)| match ty {
                TypeAst::Bool => format!("(_p{i} != 0)"),
                TypeAst::Int => format!("_p{i}"),
                TypeAst::I8 => format!("(_p{i} as i8)"),
                TypeAst::I16 => format!("(_p{i} as i16)"),
                TypeAst::I32 => format!("(_p{i} as i32)"),
                TypeAst::U8 => format!("(_p{i} as u8)"),
                TypeAst::U16 => format!("(_p{i} as u16)"),
                TypeAst::U32 => format!("(_p{i} as u32)"),
                TypeAst::U64 => format!("(_p{i} as u64)"),
                _ => format!("_p{i}"),
            })
            .collect();
        harness_sn.push_str(&format!(
            "@export(\"sn_fuzz_entry_{idx}\")\nfn __sn_fuzz_entry_{idx}({}) -> int {{\n    {}({})\n    return 0\n}}\n",
            params.join(", "),
            t.name,
            args.join(", ")
        ));
    }

    // Keep sibling imports working if input lives in a directory with local modules
    let sn_path = tmp_dir.join(
        orig_input
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("fuzz_target.sn"),
    );
    std::fs::write(&sn_path, &harness_sn).map_err(|e| e.to_string())?;
    let ll_path = tmp_dir.join("target.ll");

    let copts = CompileOptions {
        input: sn_path.clone(),
        output: Some(ll_path.clone()),
        emit_llvm: true,
        target: None,
        clang: opts.clang.clone(),
        opt: "0".to_string(),
        libs: Vec::new(),
        coverage: false,
        poison: false,
        freestanding: false,
        no_runtime: false,
        wasm_initial_memory: None,
        debug_info: false,
        certify: false,
        ratchet: false,
    };
    let compiled = compile(&copts)?;
    let has_init_globals = compiled.llvm_ir.contains("define void @sn_init_globals()");

    // Discover the exact LLVM-emitted C symbol for each `__sn_fuzz_entry_{idx}` shim
    let mut entry_syms: Vec<String> = Vec::with_capacity(targets.len());
    for idx in 0..targets.len() {
        let suffix = format!("__sn_fuzz_entry_{idx}");
        let mut found = None;
        for line in compiled.llvm_ir.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("define i64 @") {
                if let Some(sym) = rest.split('(').next() {
                    if sym == suffix || sym.ends_with(&suffix) {
                        found = Some(sym.to_string());
                        break;
                    }
                }
            }
        }
        entry_syms.push(found.unwrap_or_else(|| format!("sn_f_root__{suffix}")));
    }

    // 2. Generate C POSIX fork() + waitpid() + alarm(2) isolation runner
    let mut c_src = String::new();
    c_src.push_str(
        "#include <stdio.h>\n\
         #include <stdint.h>\n\
         #include <stdlib.h>\n\
         #include <unistd.h>\n\
         #include <sys/wait.h>\n\n\
         extern void sn_rt_init(int argc, char **argv);\n",
    );
    if has_init_globals {
        c_src.push_str("extern void sn_init_globals(void);\n");
    }
    for (idx, t) in targets.iter().enumerate() {
        let c_params = if t.param_names.is_empty() {
            "void".to_string()
        } else {
            vec!["int64_t"; t.param_names.len()].join(", ")
        };
        let sym = &entry_syms[idx];
        c_src.push_str(&format!(
            "extern int64_t {sym}({c_params});\n"
        ));
    }
    c_src.push_str(
        "\nint main(int argc, char **argv) {\n\
         \tsn_rt_init(argc, argv);\n",
    );
    if has_init_globals {
        c_src.push_str("\tsn_init_globals();\n");
    }
    c_src.push_str("\tint any_fail = 0;\n");

    for (idx, t) in targets.iter().enumerate() {
        c_src.push_str(&format!("\t/* Function {}: {} */\n\t{{\n", idx, t.name));
        c_src.push_str("\t\tint fn_failed = 0;\n");
        for (si, sample) in t.samples.iter().enumerate() {
            let call_args: Vec<String> = sample.iter().map(|v| format!("{v}LL")).collect();
            let arg_csv: Vec<String> = sample.iter().map(|v| v.to_string()).collect();
            c_src.push_str(&format!(
                "\t\tif (!fn_failed) {{\n\
                 \t\t\tfflush(stdout); fflush(stderr);\n\
                 \t\t\tpid_t pid = fork();\n\
                 \t\t\tif (pid == 0) {{\n\
                 \t\t\t\talarm(2);\n\
                 \t\t\t\t(void){}({});\n\
                 \t\t\t\t_exit(0);\n\
                 \t\t\t}} else if (pid > 0) {{\n\
                 \t\t\t\tint st = 0;\n\
                 \t\t\t\twaitpid(pid, &st, 0);\n\
                 \t\t\t\tif (WIFEXITED(st) && WEXITSTATUS(st) == 0) {{\n\
                 \t\t\t\t}} else if (WIFSIGNALED(st)) {{\n\
                 \t\t\t\t\tprintf(\"FAIL|{idx}|{si}|{}|signal=%d\\n\", WTERMSIG(st));\n\
                 \t\t\t\t\tfn_failed = 1; any_fail = 1;\n\
                 \t\t\t\t}} else {{\n\
                 \t\t\t\t\tprintf(\"FAIL|{idx}|{si}|{}|exit=%d\\n\", WEXITSTATUS(st));\n\
                 \t\t\t\t\tfn_failed = 1; any_fail = 1;\n\
                 \t\t\t\t}}\n\
                 \t\t\t}}\n\
                 \t\t}}\n",
                entry_syms[idx],
                call_args.join(", "),
                arg_csv.join(","),
                arg_csv.join(",")
            ));
        }
        c_src.push_str(&format!(
            "\t\tif (!fn_failed) {{ printf(\"PASS|{idx}|{}\\n\"); }}\n\t}}\n",
            t.samples.len()
        ));
    }
    c_src.push_str("\treturn any_fail ? 1 : 0;\n}\n");

    let c_path = tmp_dir.join("fuzz_runner.c");
    let bin_path = tmp_dir.join("fuzz_runner");
    std::fs::write(&c_path, &c_src).map_err(|e| e.to_string())?;

    let rt_path: PathBuf = crate::driver::runtime_c_path();
    let link = Command::new(&opts.clang)
        .args([
            "-O1",
            "-Wno-override-module",
            ll_path.to_str().unwrap(),
            c_path.to_str().unwrap(),
            rt_path.to_str().unwrap(),
            "-lm",
            "-lpthread",
            "-o",
            bin_path.to_str().unwrap(),
        ])
        .output()
        .map_err(|e| format!("failed to invoke {}: {e}", opts.clang))?;
    if !link.status.success() {
        return Err(format!(
            "fuzz harness link failed:\n{}",
            String::from_utf8_lossy(&link.stderr)
        ));
    }

    let run = Command::new(&bin_path)
        .output()
        .map_err(|e| format!("failed to run fuzz harness: {e}"))?;
    let stdout = String::from_utf8_lossy(&run.stdout);

    let mut out_reports: Vec<FuzzFnReport> = targets
        .iter()
        .map(|t| FuzzFnReport {
            name: t.name.clone(),
            status: "passed".to_string(),
            reason: None,
            samples_run: t.samples.len(),
            counterexample: None,
        })
        .collect();

    for line in stdout.lines() {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() >= 5 && parts[0] == "FAIL" {
            if let (Ok(idx), Ok(si)) = (parts[1].parse::<usize>(), parts[2].parse::<usize>()) {
                if let Some(rep) = out_reports.get_mut(idx) {
                    let t = &targets[idx];
                    let vals = t.samples.get(si).cloned().unwrap_or_default();
                    let pairs: Vec<(String, i64)> = t
                        .param_names
                        .iter()
                        .cloned()
                        .zip(vals.into_iter())
                        .collect();
                    rep.status = "failed".to_string();
                    rep.samples_run = si + 1;
                    rep.counterexample = Some(FuzzCounterexample {
                        args: pairs,
                        reason: parts[4].to_string(),
                    });
                }
            }
        }
    }

    Ok(out_reports)
}

fn collect_sn_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(name, "target" | ".git" | "node_modules" | ".snc_cache") {
                continue;
            }
            collect_sn_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("sn") {
            out.push(p);
        }
    }
}

/// Fuzz all `.sn` files under `root` (or a single `.sn` file if `root` is a file)
/// that declare at least one function with `requires`/`ensures` contracts.
pub fn fuzz_dir(root: &Path, opts: &FuzzOptions) -> Result<Vec<FuzzReport>, String> {
    if root.is_file() {
        return Ok(vec![fuzz_file(root, opts)?]);
    }
    let mut files = Vec::new();
    collect_sn_files(root, &mut files);
    let mut reports = Vec::new();
    for f in files {
        let rep = fuzz_file(&f, opts)?;
        if !rep.functions.is_empty() {
            reports.push(rep);
        }
    }
    Ok(reports)
}
