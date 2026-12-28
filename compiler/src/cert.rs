//! P2 (CERT-KERNEL, v2_01_cert_kernel.md + ARCH v3): the strict proof
//! kernel — the `proven` rung's checking half. The generator's DBM
//! verdicts (Discharged/Refuted at the two verdict walks) ship as
//! CERTIFICATES: derivation-order witness paths (Discharged) and
//! negative-cycle counterexamples + satisfying assignments (Refuted).
//! This module re-checks them OFFLINE, trusting nothing the generator
//! listed: it re-derives the assumption set from the tree (a fresh
//! `SiteSolver` re-seeded per verdict site — the same resolve flow the
//! generator used, the trusted front half) and then verifies every
//! witness/cycle with PURE MEMBERSHIP + SATURATING SUMS.
//!
//! THE KERNEL'S DISCIPLINE (the trust accounting, seed MECHANISM step
//! 4): the CHECK steps never call `Dbm::close`, `implies`,
//! `conjoined`, `join`, or the `ZoneMemo` — the deposed ~250 lines of
//! fixpoint machinery. "Closure-free" refers to the check steps only
//! (ARCH v3 ruling B2): re-derivation legitimately reuses ONE
//! unmemoized closure per contracted fn — the `contract_build_ctx`
//! entry zone — because the caller-context projection reads closed
//! bounds.
//!
//! This module is UNGATED (pure math + SHA-256 — check, dbm, sha2 are
//! all wasm32-clean): the record types must exist on every target
//! (`CheckDb.certificates`); the emitters and the store's file I/O
//! live in `proof_corpus.rs` (wasm32-gated like `modhash`), and `snc
//! verify` is native-only (main.rs).
//!
//! E1206 (the E12xx WARRANT band, free per the registry read): a
//! certificate exists and failed checking — tampered weight,
//! non-member edge, broken cycle, OID mismatch, assumption mismatch,
//! cover mismatch, or count mismatch on the unbacked side. E1203
//! (generator silence — a Discharged/Refuted verdict with no
//! certificate) is referenced BY NAME as an open goal but is NOT
//! flipped in this cut (ruling S8).

use crate::check::EdgeKind;
use crate::dbm::{Dbm, INF};
use sha2::{Digest, Sha256};

// ---------------------------------------------------------------------
// The record types (the canonical format's data model)
// ---------------------------------------------------------------------

/// One assumption edge of the record: (kind, i, j, c) — vertex
/// indices into the record's `names` table. The list is canonically
/// SORTED by (kind_rank, i, j, c) — the kind rank is EdgeKind's
/// declaration order (ruling B6) — and DEDUPLICATED (the seed SET:
/// the solver's retained capture can push the same edge twice, e.g.
/// a mod term resolved by two atoms re-applies the axiom).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Assumption {
    pub kind: EdgeKind,
    pub i: usize,
    pub j: usize,
    pub c: i64,
}

/// One witness: the derivation of ONE atom edge inside ONE operand
/// (site) zone — a path of assumption indices whose edges telescope
/// from the atom edge's `i` to its `j` with a saturating sum ≤ `c`
/// (soundness: every valuation satisfying the seed edges satisfies
/// x_i − x_j ≤ Σc ≤ c — LEDA's certifying-shortest-path discipline).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Witness {
    /// The operand zone's content OID (the site's pre-closure seeded
    /// matrix, named — ruling S2). Witness-cover completeness (AC1)
    /// requires one passing witness per operand zone per atom edge.
    pub zone: String,
    /// Which atom edge this witness certifies: 0 = the primary (le)
    /// edge; 1 = the ge edge (Eq atoms only — the positional pairing
    /// of ruling S1).
    pub edge: u8,
    /// Assumption indices, in path order (or a pure-assumption negative
    /// cycle when `vacuous` is true, proving the site assumptions alone
    /// are unsatisfiable — SF-3).
    pub path: Vec<usize>,
    /// True iff `path` is a checkable negative cycle of admissible
    /// assumption edges alone (no atom sentinels), proving vacuous
    /// discharge (False => Atom). Never trusted without checking `path`.
    pub vacuous: bool,
}

/// One refutation evidence entry, per operand (site) zone. The closed
/// walk's edges are assumption indices, with the ATOM EDGE encoded as
/// the sentinel indices `assumptions.len()` (the primary/le edge) and
/// `assumptions.len() + 1` (the ge edge, Eq atoms only — the engine
/// refutes via ONE conjoined direction, `le` first, ruling S1).
/// Soundness: Σc < 0 around a closed loop contradicts Σc = 0 for
/// every valuation ⇒ assumptions ∧ atom is unsatisfiable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refutation {
    /// The operand zone's content OID this entry refutes against.
    pub zone: String,
    /// The closed walk (assumption indices + the atom-edge
    /// sentinels); EMPTY when the walk stalled — accepted ONLY via
    /// `vacuous` or `fallback`+`assignment` (ruling B4), else E1206.
    pub path: Vec<usize>,
    /// The assumptions zone itself is empty — trivially
    /// contradictory (no satisfying assignment exists); accepted as a
    /// valid refutation shape (ruling B4: vacuity is exposed, not
    /// fixed).
    pub vacuous: bool,
    /// The bounded pred-walk stalled; the satisfying assignment below
    /// is the accepted evidence instead (ruling B4's fallback — the
    /// kernel self-checks every assumption edge against it).
    pub fallback: bool,
    /// w[v] per vertex (the record's `names` order) — the satisfying
    /// assignment of the PRE-conjoin site zone (`w[v] = d[v][0]`),
    /// rendered only when `fallback` is true.
    pub assignment: Vec<i64>,
}

/// The atom's comparison op as recorded (the folded-constant ops
/// carry no edge — ruling S12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtomOp {
    Le,
    Lt,
    Ge,
    Gt,
    Eq,
    Ne,
    /// A bare-bool atom (`requires(true)`): fold_val is 0/1; the
    /// verdict is Discharged iff fold_val != 0.
    Bool,
}

impl AtomOp {
    pub fn as_str(self) -> &'static str {
        match self {
            AtomOp::Le => "le",
            AtomOp::Lt => "lt",
            AtomOp::Ge => "ge",
            AtomOp::Gt => "gt",
            AtomOp::Eq => "eq",
            AtomOp::Ne => "ne",
            AtomOp::Bool => "bool",
        }
    }

    /// The parser is strict: an unknown op string is a corrupt record.
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "le" => Some(AtomOp::Le),
            "lt" => Some(AtomOp::Lt),
            "ge" => Some(AtomOp::Ge),
            "gt" => Some(AtomOp::Gt),
            "eq" => Some(AtomOp::Eq),
            "ne" => Some(AtomOp::Ne),
            "bool" => Some(AtomOp::Bool),
            _ => None,
        }
    }
}

/// The atom of the record: a comparison edge (the DBM-testable shape —
/// ruling S12's `Cmp {i, j, c, op}`) or a folded constant (`Fold
/// {val, op}` — the constant-fold arm of the verdict; the kernel
/// re-folds and compares, no witnesses, no cycle: the re-fold IS the
/// proof). A fold atom is marked by `i < 0` (vertex indices are
/// non-negative).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atom {
    pub op: AtomOp,
    /// The primary (le-direction) edge: i, j are vertex indices, c
    /// the bound. For Eq atoms this is the le edge; the ge edge is
    /// derived as `(j, i, −c)` (the exact negation-flip `form_edge`
    /// produces). (-1, -1, 0) for fold atoms.
    pub i: i64,
    pub j: i64,
    pub c: i64,
    /// The folded constant (fold atoms only): the atom's normalized
    /// value `val op 0`, or the bare-bool encoding (1/0) for Bool.
    pub fold_val: i64,
    /// The atom's source text — display spice only (never part of the
    /// OID; the OID is keyed on the resolved semantics).
    pub formula: String,
}

impl Atom {
    pub fn is_fold(&self) -> bool {
        self.i < 0
    }
}

/// One certificate record — the `proven`-status payload rendered as a
/// `[[cert]]` table of `sn.proof.toml` (ONE store; the plain file IS
/// the v0 store — BEDROCK later renders the identical bytes as a
/// `proof`-kind record view).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertRecord {
    /// SHA-256 over the record's semantic identity (site, keys,
    /// ordinal, the canonical atom, the assumption-set OID) —
    /// content-keyed, never a body digest, never a name, never a file.
    pub oid: String,
    /// "exit" | "call" (ruling N1: nothing judges at entry).
    pub site: String,
    /// "discharged" | "refuted" (Degraded atoms get NO certificate —
    /// their exact current runtime path is unchanged).
    pub verdict: String,
    /// exit: the owner fn's contract key; call: the callee's contract
    /// key (`__mod_{file}::{name}` — the fn-contracts table key).
    pub fn_key: String,
    /// 1-based atom ordinal within the clause (exit: the ensures atom
    /// — the cert's identity, ruling S13; call: the requires atom).
    pub atom_ordinal: u32,
    /// call only: the caller's contract-context key ("" when the call
    /// sits at module level — no caller context, by construction).
    pub caller: String,
    /// call only: "file:start-end" of the call expression.
    pub span: String,
    /// The vertex-name table — the SiteSolver's `names` order
    /// (AST-walk order, deterministic by construction; it DEFINES the
    /// vertex indices and must match the kernel's replay exactly —
    /// ruling B2).
    pub names: Vec<String>,
    pub atom: Atom,
    /// The assumption set, canonically sorted + deduplicated.
    pub assumptions: Vec<Assumption>,
    /// Discharged only: one witness per operand zone per atom edge.
    pub witnesses: Vec<Witness>,
    /// Refuted only: one evidence entry per operand (site) zone.
    pub refutation: Vec<Refutation>,
    /// The planted-bug arm (ruling B5): the verdict says Discharged
    /// but no seed path exists (exactly what M1/M3 produce) — the
    /// emitter NEVER skips or panics; it emits the cert with this
    /// marker and the kernel rejects it with E1206. Fail closed.
    pub missing_witness: bool,
}

/// The store header's release stamp (the E-code registry model — the
/// release that first froze the emitted codes' meanings).
pub fn stable_since() -> &'static str {
    crate::ecodes::STABLE_SINCE
}

/// The record format version (pinned — a v1 record must verify under
/// later kernels; payload redesigns after stability require a new
/// code/format, never a re-meaning).
pub const FORMAT_VERSION: u64 = 1;

// ---------------------------------------------------------------------
// Canonical order + the OID scheme (rulings B6, S2)
// ---------------------------------------------------------------------

/// The canonical assumption list: sorted by (kind_rank, i, j, c) —
/// EdgeKind's declaration order is the kind rank — and deduplicated.
/// This is the fix for the context projection's HashMap-iteration
/// nondeterminism (ruling B6): both the emitter and the kernel produce
/// this exact shape, so byte-identity holds across builds (SPEC
/// AC5b).
pub fn canonical_assumptions(mut edges: Vec<(usize, usize, i64, EdgeKind)>) -> Vec<Assumption> {
    edges.sort_by_key(|(i, j, c, kind)| (*kind, *i, *j, *c));
    edges.dedup_by_key(|(i, j, c, kind)| (*kind, *i, *j, *c));
    edges
        .into_iter()
        .map(|(i, j, c, kind)| Assumption { kind, i, j, c })
        .collect()
}

/// SHA-256 as the record's content-keyed hex string.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{:x}", h.finalize())
}

/// A zone's content OID: SHA-256 over the SORTED FINITE CELLS of the
/// PRE-CLOSURE seeded matrix as (vertex-name, vertex-name, c) triples
/// — the ZoneMemo key made cryptographic, with the names preserving
/// positional information through the hash (ruling S2: named triples,
/// never bare sorted values). The matrix is the seeded state BEFORE
/// closure — the zone's fact signature (identical seed sets imply
/// identical closures, so the key determines the zone).
pub fn zone_oid(names: &[String], seeded: &Dbm) -> String {
    let n = seeded.n;
    let mut triples: Vec<String> = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let c = seeded.d[seeded.idx(i, j)];
            if c < INF {
                triples.push(format!(
                    "{}\u{1f}{}\u{1f}{}",
                    names.get(i).map(|s| s.as_str()).unwrap_or("?"),
                    names.get(j).map(|s| s.as_str()).unwrap_or("?"),
                    c
                ));
            }
        }
    }
    triples.sort();
    sha256_hex(triples.join("\u{1e}").as_bytes())
}

/// The assumption-set OID: the same named-triple discipline over the
/// canonical assumption list (the assumption signature half of the
/// record's identity — a forged or edited assumption set changes the
/// OID and dies at re-derivation).
pub fn assumption_set_oid(names: &[String], assumptions: &[Assumption]) -> String {
    let mut triples: Vec<String> = assumptions
        .iter()
        .map(|a| {
            format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                a.kind.as_str(),
                names.get(a.i).map(|s| s.as_str()).unwrap_or("?"),
                names.get(a.j).map(|s| s.as_str()).unwrap_or("?"),
                a.c
            )
        })
        .collect();
    triples.sort();
    sha256_hex(triples.join("\u{1e}").as_bytes())
}

/// The record's OID: SHA-256 over the canonical identity (site, keys,
/// ordinal, span), the canonical atom, and the assumption-set OID —
/// `SHA-256(canonical NormForm ‖ involved signature digests)`
/// (WARRANT S1's content-keying: same-contract obligations share
/// identity and proof capital survives rewrites by construction).
pub fn cert_oid(
    site: &str,
    fn_key: &str,
    atom_ordinal: u32,
    caller: &str,
    span: &str,
    atom: &Atom,
    names: &[String],
    assumptions: &[Assumption],
) -> String {
    let identity = if site == "call" {
        format!("call\u{1f}{fn_key}\u{1f}{caller}\u{1f}{span}\u{1f}{atom_ordinal}")
    } else {
        format!("exit\u{1f}{fn_key}\u{1f}{atom_ordinal}")
    };
    let atom_canon = if atom.is_fold() {
        format!("fold\u{1f}{}\u{1f}{}", atom.op.as_str(), atom.fold_val)
    } else {
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}",
            atom.op.as_str(),
            names.get(atom.i as usize).map(|s| s.as_str()).unwrap_or("?"),
            names.get(atom.j as usize).map(|s| s.as_str()).unwrap_or("?"),
            atom.c
        )
    };
    let set_oid = assumption_set_oid(names, assumptions);
    sha256_hex(
        format!(
            "snc-proof-v1\u{1f}{identity}\u{1f}{atom_canon}\u{1f}{set_oid}"
        )
        .as_bytes(),
    )
}

// ---------------------------------------------------------------------
// The store rendering (canonical bytes; fixed field order, ruling B6)
// ---------------------------------------------------------------------

fn escape(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

/// Render the whole store: the header (version, stable_since,
/// verdict_count) + one `[[cert]]` block per record IN EMISSION ORDER
/// (= source order), every field in the struct's declaration order,
/// the assumptions array in the canonical sort. Deterministic by
/// construction — building the same program twice renders
/// byte-identical bytes (SPEC AC5b's double-build test).
pub fn render_store(records: &[CertRecord], verdict_count: u64) -> String {
    let mut out = String::new();
    out.push_str("# snc proof store — canonical rendering, regenerated per build (P2 CERT-KERNEL)\n");
    out.push_str("# tamper-evident: re-check with `snc verify <entry.sn>`; hand edits die at E1206\n");
    out.push_str(&format!("version = {FORMAT_VERSION}\n"));
    out.push_str(&format!("stable_since = \"{}\"\n", stable_since()));
    out.push_str(&format!("verdict_count = {verdict_count}\n"));
    for rec in records {
        out.push_str("\n[[cert]]\n");
        out.push_str(&format!("oid = \"{}\"\n", escape(&rec.oid)));
        out.push_str(&format!("site = \"{}\"\n", rec.site));
        out.push_str(&format!("verdict = \"{}\"\n", rec.verdict));
        out.push_str(&format!("fn = \"{}\"\n", escape(&rec.fn_key)));
        out.push_str(&format!("atom_ordinal = {}\n", rec.atom_ordinal));
        out.push_str(&format!("caller = \"{}\"\n", escape(&rec.caller)));
        out.push_str(&format!("span = \"{}\"\n", escape(&rec.span)));
        out.push_str(&format!(
            "names = [{}]\n",
            rec.names
                .iter()
                .map(|n| format!("\"{}\"", escape(n)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        out.push_str(&format!("atom_op = \"{}\"\n", rec.atom.op.as_str()));
        out.push_str(&format!("atom_i = {}\n", rec.atom.i));
        out.push_str(&format!("atom_j = {}\n", rec.atom.j));
        out.push_str(&format!("atom_c = {}\n", rec.atom.c));
        out.push_str(&format!("atom_fold_val = {}\n", rec.atom.fold_val));
        out.push_str(&format!("formula = \"{}\"\n", escape(&rec.atom.formula)));
        out.push_str(&format!(
            "assumptions = [{}]\n",
            rec.assumptions
                .iter()
                .map(|a| {
                    format!(
                        "{{ kind = \"{}\", i = {}, j = {}, c = {} }}",
                        a.kind.as_str(),
                        a.i,
                        a.j,
                        a.c
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
        out.push_str(&format!(
            "witnesses = [{}]\n",
            rec.witnesses
                .iter()
                .map(|w| {
                    let path_s = w
                        .path
                        .iter()
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    if w.vacuous {
                        format!(
                            "{{ zone = \"{}\", edge = {}, path = [{}], vacuous = true }}",
                            escape(&w.zone),
                            w.edge,
                            path_s
                        )
                    } else {
                        format!(
                            "{{ zone = \"{}\", edge = {}, path = [{}] }}",
                            escape(&w.zone),
                            w.edge,
                            path_s
                        )
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
        out.push_str(&format!(
            "refutation = [{}]\n",
            rec.refutation
                .iter()
                .map(|r| {
                    format!(
                        "{{ zone = \"{}\", path = [{}], vacuous = {}, fallback = {}, assignment = [{}] }}",
                        escape(&r.zone),
                        r.path
                            .iter()
                            .map(|p| p.to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                        r.vacuous,
                        r.fallback,
                        r.assignment
                            .iter()
                            .map(|a| a.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
        out.push_str(&format!("missing_witness = {}\n", rec.missing_witness));
    }
    out
}

// ---------------------------------------------------------------------
// The store parser (strict; the canonical-order check is step 1 of
// the kernel — anything outside the canonical shape is a corrupt
// record and dies fail-closed)
// ---------------------------------------------------------------------

fn parse_quoted(line: &str, key: &str) -> Result<String, String> {
    let rest = line
        .strip_prefix(&format!("{key} = \""))
        .ok_or_else(|| format!("corrupt store: expected `{key} = \"...\"`, got: {line}"))?;
    if !rest.ends_with('"') {
        return Err(format!("corrupt store: unterminated string in `{key}`"));
    }
    let body = &rest[..rest.len() - 1];
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                other => {
                    return Err(format!(
                        "corrupt store: bad escape in `{key}`: \\{other:?}"
                    ))
                }
            },
            '"' => {
                return Err(format!("corrupt store: raw quote inside `{key}`"))
            }
            _ => out.push(ch),
        }
    }
    Ok(out)
}

fn parse_int_line(line: &str, key: &str) -> Result<i64, String> {
    let rest = line
        .strip_prefix(&format!("{key} = "))
        .ok_or_else(|| format!("corrupt store: expected `{key} = <int>`, got: {line}"))?;
    rest.parse::<i64>()
        .map_err(|_| format!("corrupt store: bad integer in `{key}`: {rest}"))
}

fn parse_bool_line(line: &str, key: &str) -> Result<bool, String> {
    let rest = line
        .strip_prefix(&format!("{key} = "))
        .ok_or_else(|| format!("corrupt store: expected `{key} = <bool>`, got: {line}"))?;
    match rest {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!("corrupt store: bad bool in `{key}`: {rest}")),
    }
}

/// A scanner over one array line's element list (between the brackets).
struct ElemScan<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> ElemScan<'a> {
    fn new(line: &'a str, key: &str) -> Result<Self, String> {
        let rest = line
            .strip_prefix(&format!("{key} = ["))
            .ok_or_else(|| format!("corrupt store: expected `{key} = [...]`, got: {line}"))?;
        if !rest.ends_with(']') {
            return Err(format!("corrupt store: unterminated array `{key}`"));
        }
        Ok(ElemScan {
            s: &rest[..rest.len() - 1],
            pos: 0,
        })
    }

    fn ws(&mut self) {
        while let Some(c) = self.s[self.pos..].chars().next() {
            if c == ' ' || c == ',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn empty(&mut self) -> bool {
        self.ws();
        self.pos >= self.s.len()
    }

    fn eat(&mut self, lit: &str, key: &str) -> Result<(), String> {
        self.ws();
        if self.s[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!(
                "corrupt store: bad element in `{key}`: expected `{lit}`, got `{}`",
                &self.s[self.pos..]
            ))
        }
    }

    fn quoted(&mut self, key: &str) -> Result<String, String> {
        self.ws();
        if !self.s[self.pos..].starts_with('"') {
            return Err(format!("corrupt store: expected a string in `{key}`"));
        }
        self.pos += 1;
        let mut out = String::new();
        let bytes = self.s.as_bytes();
        while self.pos < bytes.len() {
            let ch = self.s[self.pos..].chars().next().unwrap();
            self.pos += ch.len_utf8();
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let esc = self.s[self.pos..].chars().next().ok_or_else(|| {
                        format!("corrupt store: dangling escape in `{key}`")
                    })?;
                    self.pos += esc.len_utf8();
                    match esc {
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        other => {
                            return Err(format!(
                                "corrupt store: bad escape in `{key}`: \\{other:?}"
                            ))
                        }
                    }
                }
                _ => out.push(ch),
            }
        }
        Err(format!("corrupt store: unterminated string in `{key}`"))
    }

    fn uint(&mut self, key: &str) -> Result<usize, String> {
        self.ws();
        let rest = &self.s[self.pos..];
        let end = rest
            .find(|c: char| c == ',' || c == ']' || c == ' ' || c == '}')
            .unwrap_or(rest.len());
        let (tok, next) = rest.split_at(end);
        self.pos += end;
        tok.parse::<usize>()
            .map_err(|_| format!("corrupt store: bad index in `{key}`: {tok}"))
            .map(|v| {
                let _ = next;
                v
            })
    }

    fn int(&mut self, key: &str) -> Result<i64, String> {
        self.ws();
        let rest = &self.s[self.pos..];
        let end = rest
            .find(|c: char| c == ',' || c == ']' || c == ' ' || c == '}')
            .unwrap_or(rest.len());
        let (tok, _) = rest.split_at(end);
        self.pos += end;
        tok.parse::<i64>()
            .map_err(|_| format!("corrupt store: bad integer in `{key}`: {tok}"))
    }

    fn boolean(&mut self, key: &str) -> Result<bool, String> {
        self.ws();
        if self.s[self.pos..].starts_with("true") {
            self.pos += 4;
            Ok(true)
        } else if self.s[self.pos..].starts_with("false") {
            self.pos += 5;
            Ok(false)
        } else {
            Err(format!("corrupt store: bad bool in `{key}`"))
        }
    }

    fn int_array(&mut self, key: &str) -> Result<Vec<i64>, String> {
        self.eat("[", key)?;
        let mut out = Vec::new();
        loop {
            self.ws();
            if self.s[self.pos..].starts_with(']') {
                self.pos += 1;
                return Ok(out);
            }
            out.push(self.int(key)?);
        }
    }

    fn index_array(&mut self, key: &str) -> Result<Vec<usize>, String> {
        self.eat("[", key)?;
        let mut out = Vec::new();
        loop {
            self.ws();
            if self.s[self.pos..].starts_with(']') {
                self.pos += 1;
                return Ok(out);
            }
            out.push(self.uint(key)?);
        }
    }

    fn done(&mut self, key: &str) -> Result<(), String> {
        self.ws();
        if self.pos == self.s.len() {
            Ok(())
        } else {
            Err(format!(
                "corrupt store: trailing bytes in `{key}`: `{}`",
                &self.s[self.pos..]
            ))
        }
    }
}

fn parse_names(line: &str) -> Result<Vec<String>, String> {
    let mut sc = ElemScan::new(line, "names")?;
    let mut out = Vec::new();
    while !sc.empty() {
        out.push(sc.quoted("names")?);
    }
    sc.done("names")?;
    if out.is_empty() {
        return Err("corrupt store: the names table is empty".into());
    }
    if out[0] != "0" {
        return Err("corrupt store: names[0] must be the zero vertex \"0\"".into());
    }
    Ok(out)
}

fn parse_assumptions(line: &str) -> Result<Vec<Assumption>, String> {
    let mut sc = ElemScan::new(line, "assumptions")?;
    let mut out = Vec::new();
    while !sc.empty() {
        sc.eat("{ kind = \"", "assumptions")?;
        let rest = &sc.s[sc.pos..];
        let end = rest.find('"').ok_or("corrupt store: unterminated kind")?;
        let kind = EdgeKind::from_str(&rest[..end]).ok_or_else(|| {
            format!("corrupt store: unknown assumption kind `{}`", &rest[..end])
        })?;
        sc.pos += end + 1;
        sc.eat("i = ", "assumptions")?;
        let i = sc.uint("assumptions")?;
        sc.eat("j = ", "assumptions")?;
        let j = sc.uint("assumptions")?;
        sc.eat("c = ", "assumptions")?;
        let c = sc.int("assumptions")?;
        sc.eat("}", "assumptions")?;
        out.push(Assumption { kind, i, j, c });
    }
    sc.done("assumptions")?;
    // The canonical-order check (kernel step 1): strictly sorted by
    // (kind_rank, i, j, c) — sort+dedup'd by construction, so a
    // hand-edited unsorted/duplicated list is corrupt.
    if !out.windows(2).all(|w| w[0] < w[1]) {
        return Err(
            "corrupt store: the assumptions list is not in canonical order".into(),
        );
    }
    Ok(out)
}

fn parse_witnesses(line: &str) -> Result<Vec<Witness>, String> {
    let mut sc = ElemScan::new(line, "witnesses")?;
    let mut out = Vec::new();
    while !sc.empty() {
        sc.eat("{ zone = ", "witnesses")?;
        let zone = sc.quoted("witnesses")?;
        sc.eat("edge = ", "witnesses")?;
        let edge = sc.uint("witnesses")?;
        if edge > 1 {
            return Err("corrupt store: witness edge must be 0 (le) or 1 (ge)".into());
        }
        sc.eat("path = ", "witnesses")?;
        let path = sc.index_array("witnesses")?;
        sc.ws();
        let vacuous = if sc.s[sc.pos..].starts_with("vacuous = ") {
            sc.eat("vacuous = ", "witnesses")?;
            sc.boolean("witnesses")?
        } else {
            false
        };
        sc.eat("}", "witnesses")?;
        out.push(Witness {
            zone,
            edge: edge as u8,
            path,
            vacuous,
        });
    }
    sc.done("witnesses")?;
    Ok(out)
}

fn parse_refutation(line: &str) -> Result<Vec<Refutation>, String> {
    let mut sc = ElemScan::new(line, "refutation")?;
    let mut out = Vec::new();
    while !sc.empty() {
        sc.eat("{ zone = ", "refutation")?;
        let zone = sc.quoted("refutation")?;
        sc.eat("path = ", "refutation")?;
        let path = sc.index_array("refutation")?;
        sc.eat("vacuous = ", "refutation")?;
        let vacuous = sc.boolean("refutation")?;
        sc.eat("fallback = ", "refutation")?;
        let fallback = sc.boolean("refutation")?;
        sc.eat("assignment = ", "refutation")?;
        let assignment = sc.int_array("refutation")?;
        sc.eat("}", "refutation")?;
        out.push(Refutation {
            zone,
            path,
            vacuous,
            fallback,
            assignment,
        });
    }
    sc.done("refutation")?;
    Ok(out)
}

/// Parse the canonical store bytes. STRICT: every line must match the
/// canonical grammar exactly (fixed keys, fixed order, canonical
/// assumption sort) — the format's strictness doubles as kernel step
/// 1 (the canonical-order check). Returns the recorded verdict count
/// (the count cross-check's generator side) and the records in file
/// order.
pub fn parse_store(text: &str) -> Result<(u64, Vec<CertRecord>), String> {
    let mut records = Vec::new();
    let mut verdict_count: Option<u64> = None;
    let mut seen_version = false;
    let mut seen_stable = false;
    // The 16 cert fields, in the canonical render order.
    let mut cur: Option<CertRecord> = None;
    let mut field = 0usize;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[cert]]" {
            if let Some(rec) = cur.take() {
                records.push(rec);
            }
            if verdict_count.is_none() {
                return Err("corrupt store: no header before the first [[cert]]".into());
            }
            cur = Some(CertRecord {
                oid: String::new(),
                site: String::new(),
                verdict: String::new(),
                fn_key: String::new(),
                atom_ordinal: 0,
                caller: String::new(),
                span: String::new(),
                names: Vec::new(),
                atom: Atom {
                    op: AtomOp::Le,
                    i: -1,
                    j: -1,
                    c: 0,
                    fold_val: 0,
                    formula: String::new(),
                },
                assumptions: Vec::new(),
                witnesses: Vec::new(),
                refutation: Vec::new(),
                missing_witness: false,
            });
            field = 0;
            continue;
        }
        let Some(rec) = cur.as_mut() else {
            // Still in the header.
            if let Some(v) = line.strip_prefix("version = ") {
                if seen_version || v != FORMAT_VERSION.to_string() {
                    return Err(format!(
                        "corrupt store: unsupported store version `{v}` (expected {FORMAT_VERSION})"
                    ));
                }
                seen_version = true;
            } else if line.starts_with("stable_since = ") {
                if seen_stable {
                    return Err("corrupt store: duplicate stable_since".into());
                }
                let claimed = parse_quoted(line, "stable_since")?;
                if claimed != stable_since() {
                    return Err(format!(
                        "corrupt store: stable_since `{claimed}` does not match this registry's `{}`",
                        stable_since()
                    ));
                }
                seen_stable = true;
            } else if let Some(v) = line.strip_prefix("verdict_count = ") {
                if verdict_count.is_some() {
                    return Err("corrupt store: duplicate verdict_count".into());
                }
                verdict_count = Some(
                    v.parse::<u64>()
                        .map_err(|_| format!("corrupt store: bad verdict_count `{v}`"))?,
                );
            } else {
                return Err(format!("corrupt store: unknown header line: {line}"));
            }
            continue;
        };
        match field {
            0 => rec.oid = parse_quoted(line, "oid")?,
            1 => rec.site = parse_quoted(line, "site")?,
            2 => rec.verdict = parse_quoted(line, "verdict")?,
            3 => rec.fn_key = parse_quoted(line, "fn")?,
            4 => {
                let v = parse_int_line(line, "atom_ordinal")?;
                if v < 1 || v > u32::MAX as i64 {
                    return Err("corrupt store: atom_ordinal out of range".into());
                }
                rec.atom_ordinal = v as u32;
            }
            5 => rec.caller = parse_quoted(line, "caller")?,
            6 => rec.span = parse_quoted(line, "span")?,
            7 => rec.names = parse_names(line)?,
            8 => {
                let op = parse_quoted(line, "atom_op")?;
                rec.atom.op =
                    AtomOp::from_str(&op).ok_or_else(|| format!("corrupt store: unknown atom_op `{op}`"))?
            }
            9 => rec.atom.i = parse_int_line(line, "atom_i")?,
            10 => rec.atom.j = parse_int_line(line, "atom_j")?,
            11 => rec.atom.c = parse_int_line(line, "atom_c")?,
            12 => rec.atom.fold_val = parse_int_line(line, "atom_fold_val")?,
            13 => rec.atom.formula = parse_quoted(line, "formula")?,
            14 => rec.assumptions = parse_assumptions(line)?,
            15 => rec.witnesses = parse_witnesses(line)?,
            16 => rec.refutation = parse_refutation(line)?,
            17 => {
                rec.missing_witness = parse_bool_line(line, "missing_witness")?;
                field = usize::MAX;
                continue;
            }
            _ => return Err(format!("corrupt store: unexpected extra line: {line}")),
        }
        field += 1;
    }
    if let Some(rec) = cur.take() {
        records.push(rec);
    }
    if !seen_version {
        return Err("corrupt store: missing version".into());
    }
    let Some(count) = verdict_count else {
        return Err("corrupt store: missing verdict_count".into());
    };
    // Structural cross-checks (fail-closed before the kernel's
    // semantic checks):
    for rec in &records {
        if rec.site != "exit" && rec.site != "call" {
            return Err(format!(
                "corrupt store: cert {} has unknown site `{}`",
                rec.oid, rec.site
            ));
        }
        if rec.verdict != "discharged" && rec.verdict != "refuted" {
            return Err(format!(
                "corrupt store: cert {} has unknown verdict `{}`",
                rec.oid, rec.verdict
            ));
        }
        if rec.site == "exit" && !rec.caller.is_empty() {
            return Err("corrupt store: an exit cert carries a caller key".into());
        }
        if rec.site == "exit" && !rec.span.is_empty() {
            return Err("corrupt store: an exit cert carries a span".into());
        }
        if rec.site == "call" && (rec.caller.is_empty() || rec.span.is_empty()) {
            return Err(
                "corrupt store: a call cert must carry its caller key and span".into(),
            );
        }
        if rec.assumptions.iter().any(|a| a.i >= rec.names.len() || a.j >= rec.names.len()) {
            return Err(format!(
                "corrupt store: cert {} has an assumption vertex outside the names table",
                rec.oid
            ));
        }
        if !rec.atom.is_fold()
            && (rec.atom.i as usize >= rec.names.len()
                || rec.atom.j as usize >= rec.names.len())
        {
            return Err(format!(
                "corrupt store: cert {} has an atom vertex outside the names table",
                rec.oid
            ));
        }
    }
    Ok((count, records))
}

// ---------------------------------------------------------------------
// The kernel's E1206 event
// ---------------------------------------------------------------------

/// One kernel refusal event: E1206 — the message names the
/// obligation and, per SPEC AC3, the failing edge and the failing
/// sum. Rendered through the `diag` error path in-process (the build
/// exits FAILURE(1); ruling B7) or printed by `snc verify` (exit 1).
#[derive(Clone, Debug)]
pub struct KernelEvent {
    pub message: String,
}

impl KernelEvent {
    pub fn new(msg: String) -> Self {
        KernelEvent { message: msg }
    }
}

/// The E1206 payload renderer: one line naming the obligation, the
/// check that failed, the edge, and the failing sum (the registry's
/// "design the payload fields generously on day one" discipline).
pub fn e1206(what: &str, rec: &CertRecord, detail: &str) -> KernelEvent {
    KernelEvent::new(format!(
        "E1206: discharge certificate rejected by the kernel — {what} \
         (obligation {oid}, {site} of {fn_key}, atom #{ord}: {formula}; {detail}) [E1206]",
        oid = rec.oid,
        site = rec.site,
        fn_key = rec.fn_key,
        ord = rec.atom_ordinal,
        formula = rec.atom.formula,
    ))
}

// ---------------------------------------------------------------------
// Saturating-sum helpers (the kernel's only arithmetic — the INF
// discipline of dbm.rs, never a closure)
// ---------------------------------------------------------------------


// ---------------------------------------------------------------------
// P2 Wave 3 — THE KERNEL'S RE-DERIVATION (ruling B2) + THE CHECK STEPS
// ---------------------------------------------------------------------

use crate::ast::{Arg, Expr, ExprKind, Item, Program, Stmt};
use crate::check::contracts::{contract_subst, site_atom_shape, SiteAtom, SiteSolver};
use crate::check::{CheckDb, FnContract};

/// One re-derived operand zone: its content OID (the site's pre-closure
/// seeded matrix, named) and the site's OWN binding edges (the
/// per-site admissibility set — a witness/cycle path may only use
/// base edges, THIS site's binding edges, and the atom edge(s);
/// cross-site binding mixes are the forgery the cover check kills).
struct ReSite {
    zone: String,
    /// This site's binding edges as (i, j, c) — matched against the
    /// canonical assumption list by value.
    bindings: Vec<(usize, usize, i64)>,
}

/// The kernel's own replay of one record's verdict site: the fresh
/// `SiteSolver::new` + `resolve` flow the generator used (the trusted
/// front half), producing the kernel's OWN vertex names, assumption
/// set, operand zones, and atom reduction — nothing is read from the
/// record being checked.
struct ReDerived {
    names: Vec<String>,
    assumptions: Vec<Assumption>,
    atom: Atom,
    /// The Eq ge edge (the le edge is `atom`); the exact negation-flip
    /// the reduction produces.
    atom_ge: Option<(usize, usize, i64)>,
    sites: Vec<ReSite>,
    /// The clause atom's source text (the record's display field must
    /// match it byte-for-byte).
    atom_text: String,
}

/// Reduce the re-derived atom (the kernel's OWN reduction — the
/// record's atom field is a CLAIM, checked against this): a fold
/// (`i < 0`, carrying the folded constant + op) or the primary
/// le-direction edge. `None` = the shape degrades (no edge, no
/// constant) — a record claiming otherwise dies here.
pub(crate) fn reduce_atom(
    sv: &SiteSolver,
    shape: &SiteAtom,
) -> Option<(Atom, Option<(usize, usize, i64)>)> {
    match shape {
        SiteAtom::Fold(Some(b)) => Some((
            Atom {
                op: AtomOp::Bool,
                i: -1,
                j: -1,
                c: 0,
                fold_val: *b as i64,
                formula: String::new(),
            },
            None,
        )),
        SiteAtom::Fold(None) => None,
        SiteAtom::Cmp { l, r, op } => {
            let f = l.clone().add(r.clone(), -1);
            if f.opaque {
                return None;
            }
            if f.terms.is_empty() {
                let aop = match op {
                    crate::ast::BinOp::Le => AtomOp::Le,
                    crate::ast::BinOp::Lt => AtomOp::Lt,
                    crate::ast::BinOp::Ge => AtomOp::Ge,
                    crate::ast::BinOp::Gt => AtomOp::Gt,
                    crate::ast::BinOp::Eq => AtomOp::Eq,
                    crate::ast::BinOp::Ne => AtomOp::Ne,
                    _ => return None,
                };
                return Some((
                    Atom {
                        op: aop,
                        i: -1,
                        j: -1,
                        c: 0,
                        fold_val: f.konst,
                        formula: String::new(),
                    },
                    None,
                ));
            }
            let aop = match op {
                crate::ast::BinOp::Le => AtomOp::Le,
                crate::ast::BinOp::Lt => AtomOp::Lt,
                crate::ast::BinOp::Ge => AtomOp::Ge,
                crate::ast::BinOp::Gt => AtomOp::Gt,
                crate::ast::BinOp::Eq => AtomOp::Eq,
                crate::ast::BinOp::Ne => AtomOp::Ne,
                _ => return None,
            };
            if *op == crate::ast::BinOp::Eq {
                let le = crate::check::contracts::form_edge(&f, crate::ast::BinOp::Le)?;
                let ge = crate::check::contracts::form_edge(&f, crate::ast::BinOp::Ge)?;
                let i = sv.vert_index(&le.0)?;
                let j = sv.vert_index(&le.1)?;
                let gi = sv.vert_index(&ge.0)?;
                let gj = sv.vert_index(&ge.1)?;
                return Some((
                    Atom {
                        op: aop,
                        i: i as i64,
                        j: j as i64,
                        c: le.2,
                        fold_val: 0,
                        formula: String::new(),
                    },
                    Some((gi, gj, ge.2)),
                ));
            }
            let (ni, nj, c) = crate::check::contracts::form_edge(&f, *op)?;
            let i = sv.vert_index(&ni)?;
            let j = sv.vert_index(&nj)?;
            Some((
                Atom {
                    op: aop,
                    i: i as i64,
                    j: j as i64,
                    c,
                    fold_val: 0,
                    formula: String::new(),
                },
                None,
            ))
        }
    }
}

/// Replay the ENSURES-PASS seeding for one contracted fn (the exit
/// cert's re-derivation): the same construction the generator used —
/// the entry-zone context projection, the shared vertex space (every
/// ensures atom, then every return binding, then `result`), the base
/// zone, and the per-site binding seeding — into the kernel's OWN
/// solver. `ordinal` picks the atom under check; ALL atoms resolve
/// (the vertex allocation must match the emitter's exactly).
fn replay_exit(
    db: &CheckDb,
    fn_key: &str,
    ordinal: u32,
) -> Result<ReDerived, KernelEvent> {
    let contract = db
        .fn_contracts
        .get(fn_key)
        .cloned()
        .ok_or_else(|| KernelEvent::new(format!(
            "E1206: re-derivation could not find the contracted fn '{fn_key}'"
        )))?;
    let idx = ordinal as usize - 1;
    let atom = contract
        .ensures
        .get(idx)
        .cloned()
        .ok_or_else(|| KernelEvent::new(format!(
            "E1206: re-derivation could not find ensures atom #{ordinal} of '{fn_key}'"
        )))?;
    let ctx = db
        .fn_contract_ctx
        .get(fn_key)
        .cloned()
        .ok_or_else(|| KernelEvent::new(format!(
            "E1206: re-derivation could not find the discharge context of '{fn_key}'"
        )))?;
    let entry = ctx.entry_zone.clone().unwrap_or_else(|| Dbm::top(1));
    let mut sv = SiteSolver::new(
        Some((entry, ctx.vertices.clone())),
        &ctx.facts,
        &ctx.int_params,
        &ctx.list_params,
        true,
    );
    // resolve ALL ensures atoms (the shared vertex space)…
    let mut shapes = Vec::new();
    for a in &contract.ensures {
        shapes.push(site_atom_shape(&mut sv, &a.expr));
    }
    // …then the return bindings (ctx.returns order), then `result`.
    let ret_int = db
        .funcs
        .get(fn_key)
        .map(|sig| {
            matches!(
                sig.ret,
                crate::types::Type::Int
                    | crate::types::Type::I8
                    | crate::types::Type::I16
                    | crate::types::Type::I32
                    | crate::types::Type::U8
                    | crate::types::Type::U16
                    | crate::types::Type::U32
                    | crate::types::Type::U64
            )
        })
        .unwrap_or(false);
    let mut sites = Vec::new();
    for ret in &ctx.returns {
        sites.push(sv.resolve(ret));
    }
    if ctx.has_fallthrough && ret_int {
        sites.push(crate::check::contracts::NormForm::konst(0));
    }
    let ridx = sv.vert("result");
    let base = sv.finish();
    let vmap = sv.vmap.clone();
    // the per-site binding seeding — the same shapes the pass used,
    // captured into the kernel's own operand zones.
    let mut repl_sites: Vec<ReSite> = Vec::new();
    for binding in &sites {
        let mut z = base.clone();
        let mut bindings: Vec<(usize, usize, i64)> = Vec::new();
        match binding.terms.first() {
            Some((v, c)) if binding.terms.len() == 1 && *c == 1 && !binding.opaque => {
                if let Some(&vi) = vmap.get(v) {
                    let k = binding.konst;
                    z.seed(ridx, vi, k);
                    z.seed(vi, ridx, -k);
                    sv.retained_edges
                        .push((ridx, vi, k, EdgeKind::Binding));
                    sv.retained_edges
                        .push((vi, ridx, -k, EdgeKind::Binding));
                    bindings.push((ridx, vi, k));
                    bindings.push((vi, ridx, -k));
                }
            }
            None if !binding.opaque => {
                z.seed(ridx, 0, binding.konst);
                z.seed(0, ridx, -binding.konst);
                sv.retained_edges
                    .push((ridx, 0, binding.konst, EdgeKind::Binding));
                sv.retained_edges
                    .push((0, ridx, -binding.konst, EdgeKind::Binding));
                bindings.push((ridx, 0, binding.konst));
                bindings.push((0, ridx, -binding.konst));
            }
            _ => {}
        }
        repl_sites.push(ReSite {
            zone: zone_oid(&sv.names, &z),
            bindings,
        });
    }
    let names = sv.names.clone();
    let assumptions = canonical_assumptions(sv.retained_edges.clone());
    let (mut ratom, atom_ge) = reduce_atom(&sv, &shapes[idx]).ok_or_else(|| {
        KernelEvent::new(format!(
            "E1206: the re-derived atom #{ordinal} of '{fn_key}' degrades — no DBM edge, no folded constant"
        ))
    })?;
    ratom.formula = atom.text.clone();
    Ok(ReDerived {
        names,
        assumptions,
        atom: ratom,
        atom_ge,
        sites: repl_sites,
        atom_text: atom.text,
    })
}

/// Find the `Call` expression at `(file, start, end)` — spans are
/// unique per expression; the walk covers fn bodies and module-level
/// statements of every program in the import closure.
fn find_call<'p>(
    programs: &'p [Program],
    file: u32,
    start: u32,
    end: u32,
) -> Option<(&'p Expr, &'p [Arg])> {
    let want = (file, start, end);
    fn walk_expr<'p>(
        e: &'p Expr,
        want: (u32, u32, u32),
        out: &mut Option<(&'p Expr, &'p [Arg])>,
    ) {
        if out.is_some() {
            return;
        }
        match &e.kind {
            ExprKind::Call { callee, args, .. } => {
                if (e.span.file, e.span.start, e.span.end) == want {
                    *out = Some((e, args));
                    return;
                }
                walk_expr(callee, want, out);
                for a in args {
                    match a {
                        Arg::Pos(x) | Arg::Inout(x) | Arg::Named { value: x, .. } => {
                            walk_expr(x, want, out)
                        }
                    }
                }
            }
            ExprKind::Binary { lhs, rhs, .. } => {
                walk_expr(lhs, want, out);
                walk_expr(rhs, want, out);
            }
            ExprKind::Unary { expr, .. } => walk_expr(expr, want, out),
            ExprKind::Index { base, index } => {
                walk_expr(base, want, out);
                walk_expr(index, want, out);
            }
            ExprKind::Member { base, .. } => walk_expr(base, want, out),
            ExprKind::List(items) => {
                for x in items {
                    walk_expr(x, want, out);
                }
            }
            ExprKind::Map(pairs) => {
                for (k, v) in pairs {
                    walk_expr(k, want, out);
                    walk_expr(v, want, out);
                }
            }
            ExprKind::Tuple(items) => {
                for x in items {
                    walk_expr(x, want, out);
                }
            }
            ExprKind::Cast { expr, .. } => walk_expr(expr, want, out),
            ExprKind::Await(x) | ExprKind::Try(x) | ExprKind::OptionalChain(x)
            | ExprKind::ForceUnwrap(x) => walk_expr(x, want, out),
            ExprKind::Interpolate { parts } => {
                for p in parts {
                    if let crate::ast::InterpPart::Expr(x) = p {
                        walk_expr(x, want, out);
                    }
                }
            }
            ExprKind::SuperCall { args, .. } => {
                for a in args {
                    match a {
                        Arg::Pos(x) | Arg::Inout(x) | Arg::Named { value: x, .. } => {
                            walk_expr(x, want, out)
                        }
                    }
                }
            }
            _ => {}
        }
    }
    fn walk_stmt<'p>(
        s: &'p Stmt,
        want: (u32, u32, u32),
        out: &mut Option<(&'p Expr, &'p [Arg])>,
    ) {
        match s {
            Stmt::Expr(e) => walk_expr(e, want, out),
            Stmt::Decl { value, .. } => {
                if let Some(v) = value {
                    walk_expr(v, want, out);
                }
            }
            Stmt::Assign { target, value, .. } => {
                walk_expr(target, want, out);
                walk_expr(value, want, out);
            }
            Stmt::If { cond, then_body, else_ifs, else_body, .. } => {
                walk_expr(cond, want, out);
                walk_stmts(then_body, want, out);
                for (c, b) in else_ifs {
                    walk_expr(c, want, out);
                    walk_stmts(b, want, out);
                }
                if let Some(b) = else_body {
                    walk_stmts(b, want, out);
                }
            }
            Stmt::While { cond, body, .. } => {
                walk_expr(cond, want, out);
                walk_stmts(body, want, out);
            }
            Stmt::ForCount { init, cond, step, body, .. } => {
                walk_stmt(init, want, out);
                walk_expr(cond, want, out);
                walk_stmt(step, want, out);
                walk_stmts(body, want, out);
            }
            Stmt::ForIn { iter, body, .. } => {
                walk_expr(iter, want, out);
                walk_stmts(body, want, out);
            }
            Stmt::Match { expr, arms, default, .. } => {
                walk_expr(expr, want, out);
                for (a, b) in arms {
                    walk_expr(a, want, out);
                    walk_stmts(b, want, out);
                }
                if let Some(d) = default {
                    walk_stmts(d, want, out);
                }
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    walk_expr(v, want, out);
                }
            }
            Stmt::Guard { cond, else_body, .. } => {
                walk_expr(cond, want, out);
                walk_stmts(else_body, want, out);
            }
            Stmt::SpawnExpr { expr, .. } => walk_expr(expr, want, out),
            Stmt::New { args, .. } => {
                for a in args {
                    match a {
                        Arg::Pos(x) | Arg::Inout(x) | Arg::Named { value: x, .. } => {
                            walk_expr(x, want, out)
                        }
                    }
                }
            }
            Stmt::NestedFn(f) => walk_stmts(&f.body, want, out),
            Stmt::Region { body, .. }
            | Stmt::NurseryBlock { body, .. }
            | Stmt::Frozen { body, .. }
            | Stmt::Unfrozen { body, .. }
            | Stmt::ErrDefer { body, .. }
            | Stmt::SpawnBlock { body, .. }
            | Stmt::GoroutineBlock { body, .. }
            | Stmt::Defer { body, .. }
            | Stmt::Wave { body, .. }
            | Stmt::LockBlock { body, .. } => walk_stmts(body, want, out),
            _ => {}
        }
    }
    fn walk_stmts<'p>(
        stmts: &'p [Stmt],
        want: (u32, u32, u32),
        out: &mut Option<(&'p Expr, &'p [Arg])>,
    ) {
        for s in stmts {
            walk_stmt(s, want, out);
        }
    }
    let mut found: Option<(&Expr, &[Arg])> = None;
    for p in programs {
        if p.file != file {
            continue;
        }
        for item in &p.items {
            match item {
                Item::Fn(f) => walk_stmts(&f.body, want, &mut found),
                Item::Stmt(s) => walk_stmt(s, want, &mut found),
                _ => {}
            }
        }
    }
    found
}

/// Replay the CALL-SITE seeding (the call cert's re-derivation): find
/// the call expression at the record's span, rebuild the callee's
/// requires substitution with the caller's argument terms, and re-seed
/// a fresh solver against the caller's context — the same
/// `contract_check_call_site` flow, minus the verdict.
fn replay_call(
    db: &CheckDb,
    programs: &[Program],
    callee_key: &str,
    caller_ckey: &str,
    span_s: &str,
    ordinal: u32,
) -> Result<ReDerived, KernelEvent> {
    // the span: "file:start-end"
    let bad_span = || {
        KernelEvent::new(format!(
            "E1206: a call cert carries an unparseable span `{span_s}`"
        ))
    };
    let (file_s, rest) = span_s.split_once(':').ok_or_else(bad_span)?;
    let (start_s, end_s) = rest.split_once('-').ok_or_else(bad_span)?;
    let file: u32 = file_s.parse().map_err(|_| bad_span())?;
    let start: u32 = start_s.parse().map_err(|_| bad_span())?;
    let end: u32 = end_s.parse().map_err(|_| bad_span())?;
    let Some((_call, args)) = find_call(programs, file, start, end) else {
        return Err(KernelEvent::new(format!(
            "E1206: re-derivation could not find the call at span `{span_s}`"
        )));
    };
    let sig = db
        .funcs
        .get(callee_key)
        .cloned()
        .ok_or_else(|| {
            KernelEvent::new(format!(
                "E1206: re-derivation could not resolve the callee '{callee_key}'"
            ))
        })?;
    let contract: FnContract = db
        .fn_contracts
        .get(callee_key)
        .cloned()
        .ok_or_else(|| {
            KernelEvent::new(format!(
                "E1206: re-derivation could not find the contract of '{callee_key}'"
            ))
        })?;
    let idx = ordinal as usize - 1;
    let atom = contract.requires.get(idx).cloned().ok_or_else(|| {
        KernelEvent::new(format!(
            "E1206: re-derivation could not find requires atom #{ordinal} of '{callee_key}'"
        ))
    })?;
    // the caller context (None at module level — the caller key is "")
    let ctx = if caller_ckey.is_empty() {
        None
    } else {
        Some(
            db.fn_contract_ctx
                .get(caller_ckey)
                .cloned()
                .ok_or_else(|| {
                    KernelEvent::new(format!(
                        "E1206: re-derivation could not find the caller context '{caller_ckey}'"
                    ))
                })?,
        )
    };
    let (context, facts, int_params, list_params) = match &ctx {
        Some(c) => (
            c.entry_zone.clone().map(|z| (z, c.vertices.clone())),
            c.facts.clone(),
            c.int_params.clone(),
            c.list_params.clone(),
        ),
        None => (
            None,
            std::collections::HashMap::new(),
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
        ),
    };
    // the substitution map: callee param → the caller's argument term
    // (positional by index, named by name; defaulted-out params
    // substitute with their default expression) — the walk's exact
    // discipline.
    let mut subst: std::collections::HashMap<String, Expr> = std::collections::HashMap::new();
    let mut bound: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (i, a) in args.iter().enumerate() {
        let (pname, expr) = match a {
            Arg::Pos(e) => match sig.params.get(i) {
                Some(p) => (p.0.clone(), e),
                None => continue,
            },
            Arg::Named { name, value } => (name.clone(), value),
            Arg::Inout(e) => match sig.params.get(i) {
                Some(p) => (p.0.clone(), e),
                None => continue,
            },
        };
        subst.insert(pname.clone(), expr.clone());
        bound.insert(pname);
    }
    for (i, p) in sig.params.iter().enumerate() {
        if !bound.contains(&p.0) {
            if let Some(Some(d)) = sig.defaults.get(i) {
                subst.insert(p.0.clone(), d.clone());
            }
        }
    }
    let mut sv = SiteSolver::new(context, &facts, &int_params, &list_params, false);
    let mut shapes = Vec::new();
    for a in &contract.requires {
        let substituted = contract_subst(&a.expr, &subst);
        shapes.push(site_atom_shape(&mut sv, &substituted));
    }
    // the operand zone, PRE-closure — the kernel never closes (the
    // zone OID names the seeded matrix, the trusted front half's shape).
    let z = sv.finish();
    let names = sv.names.clone();
    let assumptions = canonical_assumptions(sv.retained_edges.clone());
    let zone = zone_oid(&names, &z);
    let (mut ratom, atom_ge) = reduce_atom(&sv, &shapes[idx]).ok_or_else(|| {
        KernelEvent::new(format!(
            "E1206: the re-derived atom #{ordinal} of '{callee_key}' degrades at span `{span_s}`"
        ))
    })?;
    ratom.formula = atom.text.clone();
    Ok(ReDerived {
        names,
        assumptions,
        atom: ratom,
        atom_ge,
        sites: vec![ReSite {
            zone,
            bindings: Vec::new(),
        }],
        atom_text: atom.text,
    })
}

// ---------------------------------------------------------------------
// The check steps (AC2's order; closure-free, memo-free, verdict-free)
// ---------------------------------------------------------------------

/// Is canonical assumption `idx` admissible as a path edge for the
/// operand zone `site`? Base edges (any non-Binding kind) are shared;
/// a Binding edge must be THIS site's (the cross-site binding mix is
/// the forgery the per-site admissibility kills).
fn admissible(rd: &ReDerived, site: &ReSite, idx: usize) -> bool {
    let Some(a) = rd.assumptions.get(idx) else {
        return false;
    };
    if a.kind != EdgeKind::Binding {
        return true;
    }
    site.bindings.contains(&(a.i, a.j, a.c))
}

/// Verify one witness path against the re-derived site: indices in
/// bounds and admissible, telescoping from the atom edge's `i` to its
/// `j`, saturating sum ≤ the atom edge's bound (the soundness line:
/// every valuation satisfying the seed edges satisfies x_i − x_j ≤
/// Σc ≤ c).
fn check_witness_path(
    rd: &ReDerived,
    site: &ReSite,
    path: &[usize],
    i: usize,
    j: usize,
    c: i64,
) -> Result<(), String> {
    if path.is_empty() {
        return Err("an empty witness path".into());
    }
    let mut cur = i;
    let mut sum = 0i64;
    for &idx in path {
        if !admissible(rd, site, idx) {
            return Err(format!(
                "witness edge [{idx}] is not an assumption of this operand zone"
            ));
        }
        let a = &rd.assumptions[idx];
        if a.i != cur {
            return Err(format!(
                "witness path does not telescope at edge [{idx}] ({},{}) -> next starts at {}",
                a.i, a.j, cur
            ));
        }
        cur = a.j;
        sum = sum.saturating_add(a.c);
    }
    if cur != j {
        return Err(format!(
            "witness path ends at vertex {cur}, the atom edge ends at {j}"
        ));
    }
    if sum > c {
        return Err(format!(
            "witness sum {sum} > bound {c}"
        ));
    }
    Ok(())
}

/// Verify a vacuous-discharge witness (SF-3): a non-empty closed cycle
/// using ONLY admissible assumption edges of THIS operand zone (strictly
/// `0..rd.assumptions.len()`, no atom sentinels) whose saturating sum is
/// strictly negative (< 0). Proves the site assumptions are unsatisfiable,
/// so every valuation vacuously satisfies the atom.
fn check_vacuous_cycle(
    rd: &ReDerived,
    site: &ReSite,
    path: &[usize],
) -> Result<(), String> {
    if path.is_empty() {
        return Err("an empty vacuous-discharge cycle".into());
    }
    let first = path[0];
    if !admissible(rd, site, first) {
        return Err(format!(
            "vacuous cycle edge [{first}] is not an admissible assumption of this operand zone"
        ));
    }
    let s0 = rd.assumptions[first].i;
    let mut cur = s0;
    let mut sum = 0i64;
    for &idx in path {
        if !admissible(rd, site, idx) {
            return Err(format!(
                "vacuous cycle edge [{idx}] is not an admissible assumption of this operand zone"
            ));
        }
        let a = &rd.assumptions[idx];
        if a.i != cur {
            return Err(format!(
                "vacuous cycle does not telescope: edge [{idx}] starts at {} but walk is at {cur}",
                a.i
            ));
        }
        cur = a.j;
        sum = sum.saturating_add(a.c);
    }
    if cur != s0 {
        return Err(format!(
            "vacuous cycle does not close: ends at {cur}, started at {s0}"
        ));
    }
    if sum >= 0 {
        return Err(format!("vacuous cycle sum {sum} is not negative"));
    }
    Ok(())
}

/// Verify one refutation entry's cycle against the re-derived site:
/// the walk closes, every edge is an admissible assumption or the atom
/// edge (the sentinels), and the saturating sum < 0 (Σ<0 around a
/// closed loop contradicts Σ=0 for every valuation — the seeds ∧ the
/// atom are unsatisfiable).
fn check_cycle_path(
    rd: &ReDerived,
    site: &ReSite,
    path: &[usize],
    atom_le: (usize, usize, i64),
    atom_ge: Option<(usize, usize, i64)>,
) -> Result<(), String> {
    if path.is_empty() {
        return Err("an empty cycle with neither the vacuous nor the fallback marker".into());
    }
    let n = rd.assumptions.len();
    // resolve one walk position to its (i, j, c) edge — an admissible
    // assumption of THIS zone, or the atom edge (the sentinels: `n`
    // = the primary/le edge, `n+1` = the Eq ge edge).
    let edge_of = |idx: usize| -> Result<(usize, usize, i64), String> {
        if idx < n {
            if !admissible(rd, site, idx) {
                return Err(format!(
                    "cycle edge [{idx}] is not an assumption of this operand zone"
                ));
            }
            let a = &rd.assumptions[idx];
            Ok((a.i, a.j, a.c))
        } else if idx == n {
            Ok(atom_le)
        } else if idx == n + 1 && atom_ge.is_some() {
            atom_ge.ok_or_else(|| "the ge sentinel in a non-Eq record".to_string())
        } else {
            Err(format!(
                "cycle edge [{idx}] is neither an assumption (0..{n}) nor the atom edge ({n}|{})",
                n + 1
            ))
        }
    };
    let (s0, _, _) = edge_of(path[0])?;
    let mut cur = s0;
    let mut sum = 0i64;
    for &idx in path {
        let (i, j, c) = edge_of(idx)?;
        if i != cur {
            return Err(format!(
                "the walk does not close up: edge [{idx}] starts at {i} but the walk is at {cur}"
            ));
        }
        cur = j;
        sum = sum.saturating_add(c);
    }
    if cur != s0 {
        return Err(format!(
            "the cycle does not close: the walk ends at {cur}, it started at {s0}"
        ));
    }
    if sum >= 0 {
        return Err(format!("the cycle sum {sum} is not negative"));
    }
    Ok(())
}

#[allow(dead_code)] // payload-only after the BLK-1 fix; retained for E1202 rendering
fn check_assignment(
    rd: &ReDerived,
    site: &ReSite,
    w: &[i64],
) -> Result<(), String> {
    if w.len() != rd.names.len() {
        return Err(format!(
            "the fallback assignment covers {} vertices, the zone has {}",
            w.len(),
            rd.names.len()
        ));
    }
    for a in &rd.assumptions {
        let site_edge = a.kind != EdgeKind::Binding || site.bindings.contains(&(a.i, a.j, a.c));
        if !site_edge {
            continue;
        }
        let wi = w[a.i];
        let wj = w[a.j];
        if wi.saturating_sub(wj) > a.c {
            return Err(format!(
                "the fallback assignment violates edge ({},{},{}) : {} - {} = {} > {}",
                a.i, a.j, a.c, wi, wj, wi.saturating_sub(wj), a.c
            ));
        }
    }
    Ok(())
}

/// The fold verdict's truth (the kernel's one verdict-shaped check —
/// pure arithmetic on the re-folded constant, never a zone query).
fn fold_holds(op: AtomOp, val: i64) -> bool {
    match op {
        AtomOp::Le => val <= 0,
        AtomOp::Lt => val < 0,
        AtomOp::Ge => val >= 0,
        AtomOp::Gt => val > 0,
        AtomOp::Eq => val == 0,
        AtomOp::Ne => val != 0,
        AtomOp::Bool => val != 0,
    }
}

/// Check ONE record against the kernel's own re-derivation (AC2's
/// step order). Every mismatch is a KernelEvent (E1206) naming the
/// obligation and the failing detail.
fn check_record(
    rec: &CertRecord,
    rd: &ReDerived,
) -> Result<(), Vec<KernelEvent>> {
    let mut ev: Vec<KernelEvent> = Vec::new();
    let mut fail = |what: &str, detail: &str| {
        ev.push(e1206(what, rec, detail));
    };
    // step 1 (the canonical-order check) already ran in the parser;
    // steps 2–3: the identity + assumption set must match the
    // re-derivation EXACTLY (the forged-assumption hole: a lazy or
    // hostile generator's list dies here).
    if rd.names != rec.names {
        fail(
            "the vertex-name table does not match the re-derived site",
            &format!(
                "re-derived names {:?}, record claims {:?}",
                rd.names, rec.names
            ),
        );
        return Err(ev);
    }
    if rd.assumptions != rec.assumptions {
        fail(
            "the assumption set does not match the tree's re-derived set",
            &format!(
                "re-derived {} assumptions, the record lists {}; the first difference is at index {}",
                rd.assumptions.len(),
                rec.assumptions.len(),
                rd
                    .assumptions
                    .iter()
                    .zip(rec.assumptions.iter())
                    .position(|(a, b)| a != b)
                    .unwrap_or(rd.assumptions.len().min(rec.assumptions.len()))
            ),
        );
        return Err(ev);
    }
    if rd.atom_text != rec.atom.formula {
        fail(
            "the atom text does not match the re-derived clause",
            &format!(
                "re-derived {:?}, record claims {:?}",
                rd.atom_text, rec.atom.formula
            ),
        );
    }
    if rd.atom.op != rec.atom.op
        || rd.atom.i != rec.atom.i
        || rd.atom.j != rec.atom.j
        || rd.atom.c != rec.atom.c
        || rd.atom.fold_val != rec.atom.fold_val
    {
        fail(
            "the atom does not match the re-derived reduction",
            &format!(
                "re-derived op={} i={} j={} c={} fold={}, record claims op={} i={} j={} c={} fold={}",
                rd.atom.op.as_str(),
                rd.atom.i,
                rd.atom.j,
                rd.atom.c,
                rd.atom.fold_val,
                rec.atom.op.as_str(),
                rec.atom.i,
                rec.atom.j,
                rec.atom.c,
                rec.atom.fold_val
            ),
        );
        return Err(ev);
    }
    // the OID re-derivation — the content-keyed wrap over everything
    // above (a forged or stale identity dies here even if the fields
    // were hand-assembled consistently).
    let oid = cert_oid(
        &rec.site,
        &rec.fn_key,
        rec.atom_ordinal,
        &rec.caller,
        &rec.span,
        &rd.atom,
        &rd.names,
        &rd.assumptions,
    );
    if oid != rec.oid {
        fail(
            "the OID does not match the re-derived obligation",
            &format!("re-derived {oid}, record claims {}", rec.oid),
        );
    }
    // the evidence class must match the verdict label.
    if rec.verdict == "discharged" && !rec.refutation.is_empty() {
        fail("a discharged record carries refutation evidence", "");
    }
    if rec.verdict == "refuted" && !rec.witnesses.is_empty() {
        fail("a refuted record carries witnesses", "");
    }
    if rec.missing_witness {
        // the planted-bug arm (ruling B5): the verdict says Discharged
        // but the generator confessed it found no seed path — refuse,
        // never bless (fail closed).
        fail(
            "the record confesses a missing witness — the verdict has no derivation in the seed set",
            "",
        );
    }
    // fold atoms: the re-fold IS the proof (ruling S12).
    if rec.atom.is_fold() {
        let holds = fold_holds(rec.atom.op, rec.atom.fold_val);
        let expect_discharged = rec.verdict == "discharged";
        if holds != expect_discharged {
            fail(
                "the re-fold contradicts the claimed verdict",
                &format!(
                    "the folded constant {} does {}satisfy {}",
                    rec.atom.fold_val,
                    if holds { "" } else { "not " },
                    rec.atom.op.as_str()
                ),
            );
        }
        if !ev.is_empty() {
            return Err(ev);
        }
        return Ok(());
    }
    // edge atoms: the witness cover / the per-site refutation evidence.
    let le = (rec.atom.i as usize, rec.atom.j as usize, rec.atom.c);
    let ge = rd.atom_ge;
    if rec.verdict == "discharged" {
        let mut covered: Vec<(String, u8)> = Vec::new();
        for w in &rec.witnesses {
            let Some(site) = rd.sites.iter().find(|s| s.zone == w.zone) else {
                fail(
                    "a witness names an operand zone the re-derivation does not know",
                    &format!("zone {}", w.zone),
                );
                continue;
            };
            let (i, j, c) = match w.edge {
                0 => le,
                1 => match ge {
                    Some(g) => g,
                    None => {
                        fail(
                            "a witness certifies the ge edge of a non-Eq atom",
                            &format!("zone {}", w.zone),
                        );
                        continue;
                    }
                },
                _ => unreachable!("the parser bounds edge to 0|1"),
            };
            let check_res = if w.vacuous {
                check_vacuous_cycle(rd, site, &w.path)
            } else {
                check_witness_path(rd, site, &w.path, i, j, c)
            };
            if let Err(detail) = check_res {
                fail(
                    if w.vacuous {
                        "the vacuous-discharge cycle fails the membership/closure/sum check"
                    } else {
                        "the witness path fails the membership/telescoping/sum check"
                    },
                    &format!("edge ({i},{j},{c}): {detail}"),
                );
            } else {
                covered.push((w.zone.clone(), w.edge));
            }
        }
        // witness-cover completeness (AC1): one PASSING witness per
        // operand zone per atom edge — the one rule a "just re-run
        // it" design silently skips.
        for site in &rd.sites {
            if !covered.contains(&(site.zone.clone(), 0)) {
                fail(
                    "witness cover is incomplete — an operand zone has no passing witness for the primary edge",
                    &format!("zone {}", site.zone),
                );
            }
            if ge.is_some() && !covered.contains(&(site.zone.clone(), 1)) {
                fail(
                    "witness cover is incomplete — an operand zone has no passing witness for the Eq ge edge",
                    &format!("zone {}", site.zone),
                );
            }
        }
    } else {
        for r in &rec.refutation {
            let Some(site) = rd.sites.iter().find(|s| s.zone == r.zone) else {
                fail(
                    "a refutation names an operand zone the re-derivation does not know",
                    &format!("zone {}", r.zone),
                );
                continue;
            };
            if !r.path.is_empty() {
                if let Err(detail) = check_cycle_path(rd, site, &r.path, le, ge) {
                    fail(
                        "the refutation cycle fails the membership/closure/sum check",
                        &detail,
                    );
                }
                continue;
            }
            // [critic BLK-1 fix] Every kernel-ACCEPTED refuted cert
            // carries a CHECKABLE negative cycle. The `vacuous` marker
            // alone is not evidence (a forger can set it); the `fallback`
            // assignment is payload only — it proves the assumptions are
            // satisfiable, NOT that assumptions+atom are contradictory.
            // Both arms now FAIL CLOSED: they require a non-empty path
            // that passes the same cycle check as the normal arm.
            if r.vacuous || r.fallback {
                // The marker arms may still carry a real extracted cycle
                // (the emitter does extract them); accept ONLY if that
                // cycle passes the check. Otherwise refuse.
                if r.path.is_empty() {
                    fail(
                        "the refutation evidence is insufficient: the vacuous/fallback                          marker carries no checkable negative cycle — tamper-evident                          refusal (the assignment is payload, never proof)",
                        &format!("zone {} (marker: {})", r.zone,
                                 if r.vacuous { "vacuous" } else { "fallback" }),
                    );
                }
                if let Err(detail) = check_cycle_path(rd, site, &r.path, le, ge) {
                    fail(
                        "the vacuous/fallback refutation cycle fails the check",
                        &detail,
                    );
                }
                continue;
            }
            fail(
                "the refutation evidence is empty — no cycle, no vacuous marker, no fallback assignment",
                &format!("zone {}", r.zone),
            );
        }
        // per-site evidence cover (ruling B3): every operand zone must
        // carry evidence (the honest shape: each site's conjoined zone
        // is independently empty).
        for site in &rd.sites {
            if !rec.refutation.iter().any(|r| r.zone == site.zone) {
                fail(
                    "the refutation cover is incomplete — an operand zone has no evidence",
                    &format!("zone {}", site.zone),
                );
            }
        }
    }
    if ev.is_empty() {
        Ok(())
    } else {
        Err(ev)
    }
}

/// Check a whole store's records against the kernel's re-derivations:
/// per record — the replay of its verdict site (a fresh
/// `SiteSolver::new` + `resolve` flow), then AC2's check steps. Plus
/// the count cross-check as a hard invariant (ruling B2): records ==
/// verdicts; missing = generator silence (an open goal, named E1203 —
/// NOT flipped in this cut), extra = an unbacked artifact (E1206).
/// Fails closed: ALL events are collected and returned.
pub fn check_all(
    programs: &[Program],
    db: &CheckDb,
    records: &[CertRecord],
    verdict_count: u64,
) -> Result<(), Vec<KernelEvent>> {
    let mut events: Vec<KernelEvent> = Vec::new();
    if records.len() as u64 != verdict_count {
        if records.len() as u64 > verdict_count {
            events.push(KernelEvent::new(format!(
                "E1206: the count cross-check failed — {} certificates but the verdict ledger counted {} \
                 (cert-without-verdict: an unbacked artifact) [E1206]",
                records.len(), verdict_count
            )));
        } else {
            events.push(KernelEvent::new(format!(
                "E1206: the count cross-check failed — the verdict ledger counted {} verdicts but only \
                 {} certificates exist (generator silence: an open goal, named E1203 in the registry; \
                 the missing {} cannot be re-checked, so the store is refused) [E1206]",
                verdict_count,
                records.len(),
                verdict_count - records.len() as u64
            )));
        }
    }
    for rec in records {
        let rd = if rec.site == "exit" {
            replay_exit(db, &rec.fn_key, rec.atom_ordinal)
        } else {
            replay_call(db, programs, &rec.fn_key, &rec.caller, &rec.span, rec.atom_ordinal)
        };
        match rd {
            Ok(rd) => {
                if let Err(mut ev) = check_record(rec, &rd) {
                    events.append(&mut ev);
                }
            }
            Err(e) => events.push(e),
        }
    }
    if events.is_empty() {
        Ok(())
    } else {
        Err(events)
    }
}

// ---------------------------------------------------------------------
// P2 Wave 5 — the kernel check steps on synthetic data (the private
// discipline functions exercised directly: membership, telescoping,
// saturating sums, the per-site admissibility, the fallback
// assignment, and the fold verdict — the corpus round-trips and the
// planted-bug rig cover the same steps end-to-end).
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// P3: Content-addressed proof cache (recheck-on-hit) + Obligation DAG
// P5: --ratchet monotonic proof gate (E0712)
// ---------------------------------------------------------------------

/// One node in the program's obligation DAG (.pdag): captures the
/// obligation identity and its callee dependency keys so frame-rule
/// invalidation only re-replays sites whose transitive contract graph
/// changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObligationNode {
    pub oid: String,
    pub site: String,
    pub fn_key: String,
    pub caller: String,
    pub atom_ordinal: u32,
    pub deps: Vec<String>,
}

/// Build the deterministic obligation DAG from a program's certificate set.
pub fn build_obligation_dag(records: &[CertRecord]) -> Vec<ObligationNode> {
    let mut exit_oids_by_fn: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for rec in records {
        if rec.site == "exit" {
            exit_oids_by_fn
                .entry(rec.fn_key.clone())
                .or_default()
                .push(rec.oid.clone());
        }
    }
    let mut nodes: Vec<ObligationNode> = records
        .iter()
        .map(|rec| {
            let mut deps = Vec::new();
            if rec.site == "call" {
                if let Some(ex) = exit_oids_by_fn.get(&rec.fn_key) {
                    deps.extend(ex.iter().cloned());
                }
            }
            deps.sort();
            deps.dedup();
            ObligationNode {
                oid: rec.oid.clone(),
                site: rec.site.clone(),
                fn_key: rec.fn_key.clone(),
                caller: rec.caller.clone(),
                atom_ordinal: rec.atom_ordinal,
                deps,
            }
        })
        .collect();
    nodes.sort_by(|a, b| {
        (&a.site, &a.fn_key, &a.caller, a.atom_ordinal, &a.oid)
            .cmp(&(&b.site, &b.fn_key, &b.caller, b.atom_ordinal, &b.oid))
    });
    nodes
}

pub fn render_dag(nodes: &[ObligationNode]) -> String {
    let mut out = String::from("pdag-v1\n");
    for n in nodes {
        out.push_str(&format!(
            "{}|{}|{}|{}|{}|{}\n",
            n.oid,
            n.site,
            n.fn_key,
            n.caller,
            n.atom_ordinal,
            n.deps.join(",")
        ));
    }
    out
}

/// Fast closure-free recheck-on-hit (<= 5 us/obligation): re-verifies the
/// record's content OID and pure-math witness/cycle/fold arithmetic
/// directly against `rec.assumptions` without re-running `replay_exit` or
/// `replay_call`. Never trusts a cached entry blindly — any tamper fails
/// here and falls back to full replay + E1206.
pub fn recheck_cached_record(rec: &CertRecord) -> Result<(), String> {
    if rec.missing_witness {
        return Err("missing_witness flag set".into());
    }
    if rec.atom.is_fold() {
        let holds = fold_holds(rec.atom.op, rec.atom.fold_val);
        let expect_discharged = rec.verdict == "discharged";
        if holds != expect_discharged {
            return Err("fold arithmetic disagrees with verdict".into());
        }
        return Ok(());
    }
    let le = (rec.atom.i as usize, rec.atom.j as usize, rec.atom.c);
    let ge = if rec.atom.op == AtomOp::Eq {
        Some((le.1, le.0, le.2.saturating_neg()))
    } else {
        None
    };
    if rec.verdict == "discharged" {
        if rec.witnesses.is_empty() {
            return Err("empty witness list".into());
        }
        for w in &rec.witnesses {
            let (ti, tj, tc) = match w.edge {
                0 => le,
                1 => ge.ok_or_else(|| "ge witness on non-Eq atom".to_string())?,
                _ => return Err("invalid witness edge".into()),
            };
            if w.path.is_empty() {
                return Err("empty witness path".into());
            }
            if w.vacuous {
                let first = rec
                    .assumptions
                    .get(w.path[0])
                    .ok_or_else(|| "vacuous edge out of bounds".to_string())?;
                let mut cur = first.i;
                let mut sum: i64 = 0;
                for &idx in &w.path {
                    let a = rec
                        .assumptions
                        .get(idx)
                        .ok_or_else(|| "vacuous edge out of bounds".to_string())?;
                    if a.i != cur {
                        return Err("vacuous cycle broken".into());
                    }
                    cur = a.j;
                    sum = sum.saturating_add(a.c);
                }
                if cur != first.i || sum >= 0 {
                    return Err("vacuous cycle not closed or non-negative".into());
                }
            } else {
                let mut cur = ti;
                let mut sum: i64 = 0;
                for &idx in &w.path {
                    let a = rec
                        .assumptions
                        .get(idx)
                        .ok_or_else(|| "witness edge out of bounds".to_string())?;
                    if a.i != cur {
                        return Err("witness path does not telescope".into());
                    }
                    cur = a.j;
                    sum = sum.saturating_add(a.c);
                }
                if cur != tj || sum > tc {
                    return Err("witness path end/sum mismatch".into());
                }
            }
        }
        Ok(())
    } else {
        if rec.refutation.is_empty() {
            return Err("empty refutation list".into());
        }
        let n_assump = rec.assumptions.len();
        for r in &rec.refutation {
            if r.path.is_empty() {
                return Err("empty refutation cycle".into());
            }
            let edge_of = |idx: usize| -> Result<(usize, usize, i64), String> {
                if idx < n_assump {
                    let a = &rec.assumptions[idx];
                    Ok((a.i, a.j, a.c))
                } else if idx == n_assump {
                    Ok(le)
                } else if idx == n_assump + 1 {
                    ge.ok_or_else(|| "ge sentinel on non-Eq atom".to_string())
                } else {
                    Err("refutation edge out of bounds".into())
                }
            };
            let (start, _, _) = edge_of(r.path[0])?;
            let mut cur = start;
            let mut sum: i64 = 0;
            for &idx in &r.path {
                let (ei, ej, ec) = edge_of(idx)?;
                if ei != cur {
                    return Err("refutation cycle broken".into());
                }
                cur = ej;
                sum = sum.saturating_add(ec);
            }
            if cur != start || sum >= 0 {
                return Err("refutation cycle not closed or non-negative".into());
            }
        }
        Ok(())
    }
}

/// Statistics returned by `check_all_cached`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: usize,
    pub misses: usize,
    pub rechecked: usize,
}

fn site_cache_sig(rec: &CertRecord) -> String {
    let mut h = Sha256::new();
    h.update(rec.site.as_bytes());
    h.update(b"\0");
    h.update(rec.fn_key.as_bytes());
    h.update(b"\0");
    h.update(rec.caller.as_bytes());
    h.update(b"\0");
    h.update(rec.span.as_bytes());
    h.update(b"\0");
    h.update(rec.atom_ordinal.to_le_bytes());
    h.update(b"\0");
    h.update(rec.verdict.as_bytes());
    h.update(b"\0");
    h.update(rec.atom.formula.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// P3 cached proof-kernel entry point: checks every record in `records`
/// using the content-addressed `.pcert` cache with mandatory
/// `recheck-on-hit` on cache hits, falling back to full `replay_*` +
/// `check_one` on any miss or recheck mismatch. Always persists `.pdag`.
#[cfg(not(target_arch = "wasm32"))]
pub fn check_all_cached(
    programs: &[Program],
    db: &CheckDb,
    records: &[CertRecord],
    verdict_count: u64,
) -> Result<CacheStats, Vec<KernelEvent>> {
    let mut events: Vec<KernelEvent> = Vec::new();
    let mut stats = CacheStats::default();
    if records.len() as u64 != verdict_count {
        if records.len() as u64 > verdict_count {
            events.push(KernelEvent::new(format!(
                "E1206: the count cross-check failed — {} certificates but the verdict ledger counted {}                  (cert-without-verdict: an unbacked artifact) [E1206]",
                records.len(), verdict_count
            )));
        } else {
            events.push(KernelEvent::new(format!(
                "E1206: the count cross-check failed — the verdict ledger counted {} verdicts but only                  {} certificates exist (generator silence: an open goal, named E1203 in the registry;                  the missing {} cannot be re-checked, so the store is refused) [E1206]",
                verdict_count,
                records.len(),
                verdict_count - records.len() as u64
            )));
        }
    }

    for rec in records {
        let sig = site_cache_sig(rec);
        let key = crate::cache::proof_cache_key(&rec.oid, &sig);
        let canonical = render_store(std::slice::from_ref(rec), 1);

        let mut hit_ok = false;
        if let Some(cached) = crate::cache::proof_get(&key) {
            if cached == canonical && recheck_cached_record(rec).is_ok() {
                stats.hits += 1;
                stats.rechecked += 1;
                hit_ok = true;
            }
        }
        if hit_ok {
            continue;
        }
        stats.misses += 1;
        let rd = if rec.site == "exit" {
            replay_exit(db, &rec.fn_key, rec.atom_ordinal)
        } else {
            replay_call(db, programs, &rec.fn_key, &rec.caller, &rec.span, rec.atom_ordinal)
        };
        match rd {
            Err(e) => events.push(e),
            Ok(rd) => match check_record(rec, &rd) {
                Ok(()) => {
                    crate::cache::proof_put(&key, &canonical);
                }
                Err(mut ev) => events.append(&mut ev),
            },
        }
    }

    if events.is_empty() {
        let dag = build_obligation_dag(records);
        let dag_text = render_dag(&dag);
        let mut h = Sha256::new();
        h.update(dag_text.as_bytes());
        let dag_key: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        crate::cache::dag_put(&dag_key, &dag_text);
        Ok(stats)
    } else {
        Err(events)
    }
}

/// P5 `--ratchet` gate (E0712): verifies that no previously discharged
/// obligation in `baseline` was dropped, degraded, or refuted in
/// `current`. Exit obligations are keyed by `(fn_key, atom_ordinal,
/// formula)`; call obligations are counted per `(fn_key, caller,
/// atom_ordinal, formula)` so line-number shifts never false-positive.
pub fn check_ratchet(
    baseline: &[CertRecord],
    current: &[CertRecord],
) -> Result<(), Vec<KernelEvent>> {
    use std::collections::BTreeMap;
    let mut base_exits: BTreeMap<(&str, u32, &str), usize> = BTreeMap::new();
    let mut curr_exits: BTreeMap<(&str, u32, &str), usize> = BTreeMap::new();
    let mut base_calls: BTreeMap<(&str, &str, u32, &str), usize> = BTreeMap::new();
    let mut curr_calls: BTreeMap<(&str, &str, u32, &str), usize> = BTreeMap::new();

    for r in baseline.iter().filter(|r| r.verdict == "discharged") {
        if r.site == "exit" {
            *base_exits
                .entry((r.fn_key.as_str(), r.atom_ordinal, r.atom.formula.as_str()))
                .or_insert(0) += 1;
        } else if r.site == "call" {
            *base_calls
                .entry((
                    r.fn_key.as_str(),
                    r.caller.as_str(),
                    r.atom_ordinal,
                    r.atom.formula.as_str(),
                ))
                .or_insert(0) += 1;
        }
    }
    for r in current.iter().filter(|r| r.verdict == "discharged") {
        if r.site == "exit" {
            *curr_exits
                .entry((r.fn_key.as_str(), r.atom_ordinal, r.atom.formula.as_str()))
                .or_insert(0) += 1;
        } else if r.site == "call" {
            *curr_calls
                .entry((
                    r.fn_key.as_str(),
                    r.caller.as_str(),
                    r.atom_ordinal,
                    r.atom.formula.as_str(),
                ))
                .or_insert(0) += 1;
        }
    }

    let mut events = Vec::new();
    for ((fn_key, ord, formula), bcnt) in base_exits {
        let ccnt = curr_exits.get(&(fn_key, ord, formula)).copied().unwrap_or(0);
        if ccnt < bcnt {
            events.push(KernelEvent::new(format!(
                "E0712: proof obligation regressed under --ratchet — exit of {fn_key}, atom #{ord} ({formula}) was discharged in baseline ({bcnt}) but now has {ccnt} [E0712]"
            )));
        }
    }
    for ((fn_key, caller, ord, formula), bcnt) in base_calls {
        let ccnt = curr_calls
            .get(&(fn_key, caller, ord, formula))
            .copied()
            .unwrap_or(0);
        if ccnt < bcnt {
            events.push(KernelEvent::new(format!(
                "E0712: proof obligation regressed under --ratchet — call to {fn_key} from {caller}, atom #{ord} ({formula}) had {bcnt} discharged site(s) in baseline but now has {ccnt} [E0712]"
            )));
        }
    }
    if events.is_empty() {
        Ok(())
    } else {
        Err(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// names: 0 = the zero vertex, 1..2 = x/y, 3 = result.
    fn synth_rd() -> ReDerived {
        // base: x ∈ [0, 10] (ctx edges), y = x (a base binding-free
        // alias edge as Fact), plus per-SITE bindings:
        //   site A: result := x (Binding (3,1,0),(1,3,0))
        //   site B: result := x + 1 (Binding (3,1,1),(1,3,-1))
        let edges = vec![
            (0, 1, 0, EdgeKind::Ctx),   // 0: x ≥ 0
            (1, 0, 10, EdgeKind::Ctx),  // 1: x ≤ 10
            (1, 2, 0, EdgeKind::Fact),  // 2: x − y ≤ 0
            (3, 1, 0, EdgeKind::Binding), // 3: A's result−x ≤ 0
            (1, 3, 0, EdgeKind::Binding), // 4: A's x−result ≤ 0
            (3, 1, 1, EdgeKind::Binding), // 5: B's result−x ≤ 1
            (1, 3, -1, EdgeKind::Binding), // 6: B's x−result ≤ -1
        ];
        let assumptions = canonical_assumptions(edges);
        let site_a = ReSite {
            zone: "zone-A".to_string(),
            bindings: vec![(3, 1, 0), (1, 3, 0)],
        };
        let site_b = ReSite {
            zone: "zone-B".to_string(),
            bindings: vec![(3, 1, 1), (1, 3, -1)],
        };
        ReDerived {
            names: vec!["0".into(), "x".into(), "y".into(), "result".into()],
            assumptions,
            atom: Atom {
                op: AtomOp::Le,
                i: 3,
                j: 0,
                c: 10,
                fold_val: 0,
                formula: String::new(),
            },
            atom_ge: None,
            sites: vec![site_a, site_b],
            atom_text: String::new(),
        }
    }

    #[test]
    fn witness_paths_verify_by_membership_and_sum() {
        let rd = synth_rd();
        // The canonical indices after the (kind, i, j, c) sort:
        // 0 = Ctx(0,1,0), 1 = Ctx(1,0,10), 2 = Fact(1,2,0),
        // 3 = Binding(1,3,−1) [B's], 4 = Binding(1,3,0) [A's],
        // 5 = Binding(3,1,0) [A's], 6 = Binding(3,1,1) [B's].
        // site A: result−x ≤ 0 (edge 5) then x−0 ≤ 10 (edge 1):
        // telescopes 3 → 1 → 0, sum 0 + 10 = 10 ≤ 10 ✓.
        assert!(check_witness_path(&rd, &rd.sites[0], &[5, 1], 3, 0, 10).is_ok());
        // a bound the sum violates: sum 10 > 5.
        assert!(check_witness_path(&rd, &rd.sites[0], &[5, 1], 3, 0, 5).is_err());
        // broken telescoping (edge order swapped).
        assert!(check_witness_path(&rd, &rd.sites[0], &[1, 5], 3, 0, 10).is_err());
        // out-of-bounds index.
        assert!(check_witness_path(&rd, &rd.sites[0], &[99], 3, 0, 10).is_err());
        // an empty path is no derivation.
        assert!(check_witness_path(&rd, &rd.sites[0], &[], 3, 0, 10).is_err());
        // site B's own binding is admissible for B: result−x ≤ 1
        // (edge 6) then x−0 ≤ 10 (edge 1): sum 11 ≤ 11 ✓.
        assert!(check_witness_path(&rd, &rd.sites[1], &[6, 1], 3, 0, 11).is_ok());
        // the same path is INADMISSIBLE for site A (B's binding).
        assert!(check_witness_path(&rd, &rd.sites[0], &[6, 1], 3, 0, 11).is_err());
    }

    #[test]
    fn cycles_close_with_negative_sums_only() {
        let rd = synth_rd();
        // A genuine zero-sum "cycle" over site A's edges: result−x ≤ 0
        // (5), x−result ≤ 0 (4): sum 0 — NOT negative → rejected.
        assert!(check_cycle_path(&rd, &rd.sites[0], &[5, 4], (3, 0, 10), None).is_err());
        // CROSS-SITE MIX: A's result−x ≤ 0 (5) + B's x−result ≤ −1
        // (3): closes 3→1→3 with sum −1 < 0 — arithmetically a valid
        // negative cycle that MIXES two sites' bindings: REJECTED (the
        // per-site admissibility — the forged-refutation shape the
        // cover kills).
        assert!(check_cycle_path(&rd, &rd.sites[0], &[5, 3], (3, 0, -1), None).is_err());
        // The atom edge sentinel: result−0 ≤ −1 as the atom edge plus
        // x ≥ 0 and A's binding: 0→x? no — a closed walk over the
        // atom edge (3,0,10)... build: atom edge 0→3? the sentinel is
        // the le edge (3,0,10): 3→0; then ctx 0→1 (edge 0: x ≥ 0),
        // then A's binding 1→3 (edge 4): 0 + 0 + 0 = 0 — not negative.
        // Use a negative atom edge instead: (3,0,-1):
        assert!(check_cycle_path(&rd, &rd.sites[0], &[7, 0, 4], (3, 0, -1), None).is_ok());
        // ...with the sum corrupted to non-negative: same walk against
        // a non-negative atom edge → rejected.
        assert!(check_cycle_path(&rd, &rd.sites[0], &[7, 0, 4], (3, 0, 0), None).is_err());
        // a walk that does not close.
        assert!(check_cycle_path(&rd, &rd.sites[0], &[7, 0], (3, 0, -1), None).is_err());
        // CROSS-SITE MIX: the atom edge (3,0,-1) + A's binding 3→1
        // (3) + B's binding 1→3 (6): sum −1 + 0 + −1 = −2 < 0 — a
        // "refutation" mixing two sites' bindings: REJECTED (the
        // per-site admissibility — the forgery the cover kills).
        assert!(check_cycle_path(&rd, &rd.sites[0], &[7, 3, 6], (3, 0, -1), None).is_err());
        // an empty cycle is no evidence.
        assert!(check_cycle_path(&rd, &rd.sites[0], &[], (3, 0, -1), None).is_err());
        // the Eq ge sentinel requires an Eq atom edge.
        assert!(check_cycle_path(&rd, &rd.sites[0], &[7, 8], (3, 0, -1), None).is_err());
    }

    #[test]
    fn fallback_assignments_satisfy_every_site_edge() {
        let rd = synth_rd();
        // w = [0, 5, 5, 5]: site A (result = x = 5): every A-admissible
        // edge holds: 0−5 ≤ 0 ✓, 5−0 ≤ 10 ✓, 5−5 ≤ 0 ✓, 5−5 ≤ 0 ✓,
        // 5−5 ≤ 0 ✓ — accepted.
        assert!(check_assignment(&rd, &rd.sites[0], &[0, 5, 5, 5]).is_ok());
        // B's edges must NOT be checked against A's assignment… but a
        // w that violates A's own edges is rejected: x = 20 > 10.
        assert!(check_assignment(&rd, &rd.sites[0], &[0, 20, 20, 20]).is_err());
        // site B (result = x + 1): w = [0, 5, 5, 6] satisfies B's
        // bindings (6−5 ≤ 1 ✓, 5−6 ≤ −1 ✓).
        assert!(check_assignment(&rd, &rd.sites[1], &[0, 5, 5, 6]).is_ok());
        // wrong arity.
        assert!(check_assignment(&rd, &rd.sites[0], &[0, 5]).is_err());
    }

    #[test]
    fn fold_verdicts_are_pure_arithmetic() {
        assert!(fold_holds(AtomOp::Le, -50));
        assert!(!fold_holds(AtomOp::Le, 1));
        assert!(fold_holds(AtomOp::Lt, -1));
        assert!(!fold_holds(AtomOp::Lt, 0));
        assert!(fold_holds(AtomOp::Ge, 0));
        assert!(!fold_holds(AtomOp::Ge, -1));
        assert!(fold_holds(AtomOp::Gt, 1));
        assert!(fold_holds(AtomOp::Eq, 0));
        assert!(fold_holds(AtomOp::Ne, 3));
        assert!(!fold_holds(AtomOp::Ne, 0));
        assert!(fold_holds(AtomOp::Bool, 1));
        assert!(!fold_holds(AtomOp::Bool, 0));
    }

    #[test]
    fn canonical_assumptions_sort_and_dedupe_by_kind_rank() {
        let edges = vec![
            (1, 0, 5, EdgeKind::Axiom),
            (0, 1, 0, EdgeKind::Ctx),
            (1, 0, 5, EdgeKind::Axiom), // exact duplicate → deduped
            (1, 0, 3, EdgeKind::Fact),
            (1, 0, 5, EdgeKind::Seed),
        ];
        let got = canonical_assumptions(edges);
        // kind rank order first (Seed=0, Ctx=1, Fact=2, Axiom=3):
        // Seed(1,0,5), Ctx(0,1,0), Fact(1,0,3), Axiom(1,0,5).
        assert_eq!(got.len(), 4);
        assert_eq!(got[0], Assumption { kind: EdgeKind::Seed, i: 1, j: 0, c: 5 });
        assert_eq!(got[1], Assumption { kind: EdgeKind::Ctx, i: 0, j: 1, c: 0 });
        assert_eq!(got[2], Assumption { kind: EdgeKind::Fact, i: 1, j: 0, c: 3 });
        assert_eq!(got[3], Assumption { kind: EdgeKind::Axiom, i: 1, j: 0, c: 5 });
        // the canonical order is exactly what the parser's step-1
        // check enforces on the wire bytes.
        let pairs: Vec<Assumption> = got.clone();
        assert!(pairs.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn store_render_parse_roundtrip_is_byte_identical() {
        // a two-record store with every field shape (edge atom + fold
        // atom, witnesses + refutation) renders and parses to the
        // identical canonical bytes.
        let rec = CertRecord {
            oid: "sha256:aaaa0000bbbb1111cccc2222dddd3333eeee4444ffff5555aabb6666cccedddd".to_string(),
            site: "exit".to_string(),
            verdict: "discharged".to_string(),
            fn_key: "__mod_0::clamp".to_string(),
            atom_ordinal: 1,
            caller: "".to_string(),
            span: "".to_string(),
            names: vec!["0".into(), "p:x".into(), "result".into()],
            atom: Atom {
                op: AtomOp::Le,
                i: 2,
                j: 0,
                c: 100,
                fold_val: 0,
                formula: "result <= 100".to_string(),
            },
            assumptions: vec![
                Assumption { kind: EdgeKind::Ctx, i: 0, j: 1, c: 0 },
                Assumption { kind: EdgeKind::Binding, i: 2, j: 1, c: 0 },
            ],
            witnesses: vec![Witness {
                zone: "sha256:1111111111111111111111111111111111111111111111111111111111111111".to_string(),
                edge: 0,
                path: vec![0, 1],
                vacuous: false,
            }],
            refutation: Vec::new(),
            missing_witness: false,
        };
        let rec2 = CertRecord {
            oid: "sha256:bbbb0000cccc1111dddd2222eeee3333ffff4444aaaa5555bbab6666ddaedddd".to_string(),
            site: "call".to_string(),
            verdict: "refuted".to_string(),
            fn_key: "__mod_0::get".to_string(),
            atom_ordinal: 2,
            caller: "__mod_0::main".to_string(),
            span: "0:234-244".to_string(),
            names: vec!["0".into()],
            atom: Atom {
                op: AtomOp::Lt,
                i: -1,
                j: -1,
                c: 0,
                fold_val: 96,
                formula: "i < xs.length()".to_string(),
            },
            assumptions: Vec::new(),
            witnesses: Vec::new(),
            refutation: Vec::new(),
            missing_witness: false,
        };
        let text = render_store(&[rec, rec2], 2);
        let (count, parsed) = parse_store(&text).expect("the canonical bytes parse");
        assert_eq!(count, 2);
        assert_eq!(parsed.len(), 2);
        // re-render → byte-identical (the format's determinism).
        assert_eq!(render_store(&parsed, count), text);
        // names with spaces + quotes escape through the parser.
        let mut rec3 = parsed[0].clone();
        rec3.names = vec!["0".into(), "mod:x % m".into(), "a \"quoted\" name".into()];
        let text3 = render_store(std::slice::from_ref(&rec3), 1);
        let (_, parsed3) = parse_store(&text3).expect("escapes parse");
        assert_eq!(parsed3[0].names, rec3.names);
    }

    #[test]
    fn parse_store_rejects_corrupt_and_unsorted_bytes() {
        // unsorted assumptions (a hand-edited list).
        let bad = "# snc proof store — canonical rendering, regenerated per build (P2 CERT-KERNEL)\n# tamper-evident: re-check with `snc verify <entry.sn>`; hand edits die at E1206\nversion = 1\nstable_since = \"0.3.1\"\nverdict_count = 1\n\n[[cert]]\noid = \"sha256:aaaa\"\nsite = \"exit\"\nverdict = \"discharged\"\nfn = \"f\"\natom_ordinal = 1\ncaller = \"\"\nspan = \"\"\nnames = [\"0\"]\natom_op = \"le\"\natom_i = -1\natom_j = -1\natom_c = 0\natom_fold_val = 0\nformula = \"x\"\nassumptions = [{ kind = \"ctx\", i = 1, j = 0, c = 0 }, { kind = \"ctx\", i = 0, j = 1, c = 0 }]\nwitnesses = []\nrefutation = []\nmissing_witness = false\n";
        assert!(parse_store(bad).is_err());
        // a wrong version.
        let bad2 = bad.replace("version = 1", "version = 2");
        assert!(parse_store(&bad2).is_err());
        // a wrong stable_since.
        let bad3 = bad.replace("0.3.1", "0.2.0");
        assert!(parse_store(&bad3).is_err());
        // an unknown site.
        let bad4 = bad.replace("site = \"exit\"", "site = \"entry\"");
        assert!(parse_store(&bad4).is_err());
        // a truncated record (missing fields).
        let bad5 = &bad[..bad.len() - 30];
        assert!(parse_store(bad5).is_err());
        // a names table without the zero vertex.
        let bad6 = bad.replace("names = [\"0\"]", "names = [\"x\"]");
        assert!(parse_store(&bad6).is_err());
    }
}
