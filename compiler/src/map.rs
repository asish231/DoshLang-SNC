//! Wave C (Track 7): `snc map <FILE> [--json]` — strict `parse_only`
//! structural symbol map for instant human/agent navigation without running
//! typechecking, IR lowering, or clang.

use crate::ast::{Item, Program};
use crate::data_ledger::canonical_schema_type;
use crate::parser::Parser;
use crate::span::SourceFile;
use std::path::Path;

pub fn map_file_json(path: &Path) -> Result<serde_json::Value, String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sf = SourceFile::new(0, path.display().to_string(), src.clone());
    let prog = Parser::parse_file(0, &src)?;
    Ok(build_map_json(&sf, &prog))
}

pub fn map_file_text(path: &Path) -> Result<String, String> {
    let v = map_file_json(path)?;
    Ok(render_map_text(&v))
}

pub fn build_map_json(sf: &SourceFile, prog: &Program) -> serde_json::Value {
    let mut uses: Vec<String> = Vec::new();
    let mut functions: Vec<serde_json::Value> = Vec::new();
    let mut blueprints: Vec<serde_json::Value> = Vec::new();
    let mut records: Vec<serde_json::Value> = Vec::new();
    let mut enums: Vec<serde_json::Value> = Vec::new();
    let mut contracts: Vec<serde_json::Value> = Vec::new();
    let mut externs: Vec<serde_json::Value> = Vec::new();
    let mut extensions: Vec<serde_json::Value> = Vec::new();

    for item in &prog.items {
        match item {
            Item::Use(u) => {
                uses.push(u.path.join("."));
            }
            Item::Fn(f) => {
                let (line, _) = sf.loc(f.span.start as usize);
                let params: Vec<serde_json::Value> = f
                    .params
                    .iter()
                    .map(|p| {
                        serde_json::json!({
                            "name": p.name,
                            "type": canonical_schema_type(&p.ty),
                        })
                    })
                    .collect();
                let ret = f
                    .ret
                    .as_ref()
                    .map(canonical_schema_type)
                    .unwrap_or_else(|| "void".to_string());
                functions.push(serde_json::json!({
                    "name": f.name,
                    "line": line,
                    "verified": f.is_verified,
                    "async": f.is_async,
                    "params": params,
                    "ret": ret,
                    "requires": f.requires.len(),
                    "ensures": f.ensures.len(),
                }));
            }
            Item::Blueprint(b) => {
                let (line, _) = sf.loc(b.span.start as usize);
                let fields: Vec<serde_json::Value> = b
                    .fields
                    .iter()
                    .map(|f| {
                        serde_json::json!({
                            "name": f.name,
                            "type": canonical_schema_type(&f.ty),
                        })
                    })
                    .collect();
                let methods: Vec<serde_json::Value> = b
                    .methods
                    .iter()
                    .map(|m| {
                        let (ml, _) = sf.loc(m.span.start as usize);
                        serde_json::json!({
                            "name": m.name,
                            "line": ml,
                        })
                    })
                    .collect();
                blueprints.push(serde_json::json!({
                    "name": b.name,
                    "line": line,
                    "parent": b.parent,
                    "derives": b.derives,
                    "fields": fields,
                    "methods": methods,
                }));
            }
            Item::Record(r) => {
                let (line, _) = sf.loc(r.span.start as usize);
                let fields: Vec<serde_json::Value> = r
                    .fields
                    .iter()
                    .map(|f| {
                        serde_json::json!({
                            "name": f.name,
                            "type": canonical_schema_type(&f.ty),
                        })
                    })
                    .collect();
                records.push(serde_json::json!({
                    "name": r.name,
                    "line": line,
                    "packed": r.packed,
                    "fields": fields,
                }));
            }
            Item::Enum(e) => {
                let (line, _) = sf.loc(e.span.start as usize);
                let variants: Vec<&str> = e.variants.iter().map(|v| v.name.as_str()).collect();
                enums.push(serde_json::json!({
                    "name": e.name,
                    "line": line,
                    "variants": variants,
                }));
            }
            Item::Contract(c) => {
                let (line, _) = sf.loc(c.span.start as usize);
                let methods: Vec<&str> = c.methods.iter().map(|m| m.name.as_str()).collect();
                contracts.push(serde_json::json!({
                    "name": c.name,
                    "line": line,
                    "methods": methods,
                }));
            }
            Item::Extern(x) => {
                let (line, _) = sf.loc(x.span.start as usize);
                let funcs: Vec<&str> = x.funcs.iter().map(|f| f.name.as_str()).collect();
                externs.push(serde_json::json!({
                    "lib": x.lib,
                    "line": line,
                    "funcs": funcs,
                }));
            }
            Item::Extension(ext) => {
                let (line, _) = sf.loc(ext.span.start as usize);
                let methods: Vec<serde_json::Value> = ext
                    .methods
                    .iter()
                    .map(|m| {
                        let (ml, _) = sf.loc(m.span.start as usize);
                        serde_json::json!({
                            "name": m.name,
                            "line": ml,
                        })
                    })
                    .collect();
                extensions.push(serde_json::json!({
                    "type": canonical_schema_type(&ext.ty),
                    "line": line,
                    "methods": methods,
                }));
            }
            Item::Stmt(_) => {}
        }
    }

    serde_json::json!({
        "file": sf.path,
        "mode": "parse_only",
        "uses": uses,
        "functions": functions,
        "blueprints": blueprints,
        "records": records,
        "enums": enums,
        "contracts": contracts,
        "externs": externs,
        "extensions": extensions,
    })
}

pub fn render_map_text(v: &serde_json::Value) -> String {
    let mut out = String::new();
    let file = v["file"].as_str().unwrap_or("?");
    out.push_str(&format!("# snc map (parse_only) — {file}\n"));
    if let Some(uses) = v["uses"].as_array() {
        for u in uses {
            if let Some(s) = u.as_str() {
                out.push_str(&format!("use {s}\n"));
            }
        }
    }
    if let Some(bps) = v["blueprints"].as_array() {
        for b in bps {
            let name = b["name"].as_str().unwrap_or("?");
            let line = b["line"].as_u64().unwrap_or(0);
            let derives: Vec<&str> = b["derives"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                .unwrap_or_default();
            let d_suffix = if derives.is_empty() {
                String::new()
            } else {
                format!(" @derive({})", derives.join(", "))
            };
            let nf = b["fields"].as_array().map(|a| a.len()).unwrap_or(0);
            let nm = b["methods"].as_array().map(|a| a.len()).unwrap_or(0);
            out.push_str(&format!(
                "L{line}: blueprint {name}{d_suffix} ({nf} fields, {nm} methods)\n"
            ));
        }
    }
    if let Some(recs) = v["records"].as_array() {
        for r in recs {
            let name = r["name"].as_str().unwrap_or("?");
            let line = r["line"].as_u64().unwrap_or(0);
            let nf = r["fields"].as_array().map(|a| a.len()).unwrap_or(0);
            out.push_str(&format!("L{line}: record {name} ({nf} fields)\n"));
        }
    }
    if let Some(ens) = v["enums"].as_array() {
        for e in ens {
            let name = e["name"].as_str().unwrap_or("?");
            let line = e["line"].as_u64().unwrap_or(0);
            let nv = e["variants"].as_array().map(|a| a.len()).unwrap_or(0);
            out.push_str(&format!("L{line}: enum {name} ({nv} variants)\n"));
        }
    }
    if let Some(fns) = v["functions"].as_array() {
        for f in fns {
            let name = f["name"].as_str().unwrap_or("?");
            let line = f["line"].as_u64().unwrap_or(0);
            let ret = f["ret"].as_str().unwrap_or("void");
            let params: Vec<String> = f["params"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|p| {
                            format!(
                                "{} {}",
                                p["type"].as_str().unwrap_or("?"),
                                p["name"].as_str().unwrap_or("?")
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.push_str(&format!(
                "L{line}: fn {name}({}) -> {ret}\n",
                params.join(", ")
            ));
        }
    }
    out
}
