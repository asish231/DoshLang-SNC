//! Track #11: SN-RP Intake (`E00xx`–`E02xx`) — Lexer, Parser, Attribute,
//! Module-Seam Error Coding & Structured Gap Cards (`H*` / `S*`).
//!
//! Completes the final allocated band of the SNlang E-code catalog:
//!
//! - **E00xx — Lexical & Source Intake (`H*` healing gap cards)**
//!   - `E0001` (`H-LEX-CHAR`): Unexpected or invalid source character
//!   - `E0002` (`H-LEX-STR`): Unterminated string literal or invalid string/Unicode escape
//!   - `E0003` (`H-LEX-NUM`): Invalid numeric or hexadecimal literal
//! - **E01xx — Syntactic Parse & Attribute Intake (`H*` healing gap cards)**
//!   - `E0101` (`H-PARSE-TOKEN`): Unexpected token or missing delimiter/keyword
//!   - `E0102` (`H-PARSE-ATTR`): Unknown or malformed `@attribute` or attribute key/value
//!   - `E0103` (`H-PARSE-DECL`): Malformed declaration, reserved keyword as identifier, or invalid array dimension
//! - **E02xx — Module Seam & Intake Gap Cards (`S*` seam gap cards)**
//!   - `E0201` (`S-MOD-READ`): Source file could not be read from disk
//!   - `E0202` (`S-MOD-MISSING`): Unresolved `use` module import
//!   - `E0203` (`S-GAP-UNHEALED`): Blocking `@gap(id = "S..."|"H...", ...)` or invalid gap card ID
//!
//! Zero runtime overhead: all intake checks run strictly at lex/parse/check time.

use crate::ast::{Item, Program};
use crate::diag::Diagnostics;
use crate::ecodes;

/// Structured SN-RP gap card paired with every `E00xx`–`E02xx` intake diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapCard {
    /// Canonical `H*` (healing) or `S*` (seam) gap card identifier.
    pub gap_id: &'static str,
    /// Stable diagnostic code (`E0001`–`E0203`).
    pub code: &'static str,
    /// `"healing"` (`H*`) or `"seam"` (`S*`).
    pub kind: &'static str,
    /// Actionable intake repair hint.
    pub hint: &'static str,
}

/// Classify a lexer error into an `E00xx` `GapCard`.
pub fn classify_lex_error(message: &str) -> GapCard {
    let m = message.to_ascii_lowercase();
    if m.contains("unterminated")
        || m.contains("\\u{")
        || m.contains("escape")
        || m.contains("string")
    {
        GapCard {
            gap_id: "H-LEX-STR",
            code: "E0002",
            kind: "healing",
            hint: "close the string literal or fix the escape sequence",
        }
    } else if m.contains("hex literal") || m.contains("numeric") || m.contains("number") {
        GapCard {
            gap_id: "H-LEX-NUM",
            code: "E0003",
            kind: "healing",
            hint: "supply valid digits for the numeric or hex literal",
        }
    } else {
        GapCard {
            gap_id: "H-LEX-CHAR",
            code: "E0001",
            kind: "healing",
            hint: "remove or replace the unexpected character",
        }
    }
}

/// Classify a parser error into an `E01xx` `GapCard`.
pub fn classify_parse_error(message: &str) -> GapCard {
    let m = message.to_ascii_lowercase();
    if m.contains("unknown attribute")
        || m.contains("unknown @")
        || m.contains("@budget")
        || m.contains("@belt")
        || m.contains("@proof_gate")
        || m.contains("@epoch")
        || m.contains("@migrate")
        || m.contains("@schema_boundary")
        || m.contains("@grade")
        || m.contains("@tick_budget")
        || m.contains("@observe")
        || m.contains("@well")
        || m.contains("@patch")
        || m.contains("@overlay")
        || m.contains("@attempt")
        || m.contains("@fork")
        || m.contains("@gap")
    {
        GapCard {
            gap_id: "H-PARSE-ATTR",
            code: "E0102",
            kind: "healing",
            hint: "fix the attribute name, key, or literal value",
        }
    } else if m.contains("reserved keyword")
        || m.contains("array dimension must be")
        || m.contains("invalid declaration")
    {
        GapCard {
            gap_id: "H-PARSE-DECL",
            code: "E0103",
            kind: "healing",
            hint: "use a non-reserved identifier or valid declaration form",
        }
    } else {
        GapCard {
            gap_id: "H-PARSE-TOKEN",
            code: "E0101",
            kind: "healing",
            hint: "insert or fix the expected token or delimiter",
        }
    }
}

/// Classify a module-loader / IO seam error into an `E02xx` `GapCard`.
pub fn classify_seam_error(message: &str) -> GapCard {
    let m = message.to_ascii_lowercase();
    if m.contains("cannot find module") {
        GapCard {
            gap_id: "S-MOD-MISSING",
            code: "E0202",
            kind: "seam",
            hint: "create the imported module or add it to sn.toml",
        }
    } else {
        GapCard {
            gap_id: "S-MOD-READ",
            code: "E0201",
            kind: "seam",
            hint: "verify the source file path and read permissions",
        }
    }
}

/// Format an intake error message with its gap card ID and canonical `[E0xxx]`
/// marker while preserving the original prose verbatim (idempotent if already
/// tagged with a registered code).
pub fn tag_intake_error(message: String, card: GapCard) -> String {
    if ecodes::find_in_message(&message).is_some() {
        return message;
    }
    format!("{} (gap: {}) [{}]", message, card.gap_id, card.code)
}

/// Validate `@gap(id = "S..."|"H...", reason = "...", blocking = true|false)`
/// seam/gap cards across all functions in `programs` (`E0203`).
///
/// - Gap card IDs must start with `S` (seam) or `H` (healing) and have length >= 2.
/// - Blocking gap cards (`blocking = true`, the default) or any `@gap` under
///   `SN_INTAKE_STRICT=1` emit `E0203`.
pub fn verify_gap_cards(programs: &[Program], strict: bool, diag: &mut Diagnostics) {
    for p in programs {
        for item in &p.items {
            let Item::Fn(f) = item else { continue };
            let Some(gap) = &f.gap else { continue };
            let valid_id = gap.id.len() >= 2
                && (gap.id.starts_with('S') || gap.id.starts_with('H'));
            if !valid_id {
                diag.error(
                    f.span,
                    format!(
                        "E0203: invalid @gap id '{}' on '{}' — gap card IDs must start with 'S' (seam) or 'H' (healing) (gap: S-GAP-UNHEALED) [E0203]",
                        gap.id, f.name
                    ),
                );
            } else if gap.blocking || strict {
                let reason = if gap.reason.is_empty() {
                    "unhealed intake seam"
                } else {
                    gap.reason.as_str()
                };
                diag.error(
                    f.span,
                    format!(
                        "E0203: unhealed intake gap card '{}' on '{}': {} (gap: {}) [E0203]",
                        gap.id, f.name, reason, gap.id
                    ),
                );
            }
        }
    }
}

/// Default `@gap` verifier invoked from `check::check_programs`.
/// Activates strict mode when `SN_INTAKE_STRICT=1`.
pub fn verify_gap_cards_default(programs: &[Program], diag: &mut Diagnostics) {
    let strict = std::env::var("SN_INTAKE_STRICT")
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
        .unwrap_or(false);
    verify_gap_cards(programs, strict, diag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_all_intake_bands_and_matches_ecodes_registry() {
        let lex_cases = [
            ("1:5: unexpected character '@'", "E0001", "H-LEX-CHAR"),
            ("2:1: unterminated string", "E0002", "H-LEX-STR"),
            ("3:4: invalid hex literal", "E0003", "H-LEX-NUM"),
        ];
        for (msg, code, gid) in lex_cases {
            let c = classify_lex_error(msg);
            assert_eq!(c.code, code);
            assert_eq!(c.gap_id, gid);
            let tagged = tag_intake_error(msg.to_string(), c);
            assert_eq!(ecodes::find_in_message(&tagged).unwrap().code, code);
        }

        let parse_cases = [
            ("1:10: expected RParen, found Eof", "E0101", "H-PARSE-TOKEN"),
            ("unknown attribute '@bogus'", "E0102", "H-PARSE-ATTR"),
            ("2:4: expected identifier, found reserved keyword 'guard'", "E0103", "H-PARSE-DECL"),
        ];
        for (msg, code, gid) in parse_cases {
            let c = classify_parse_error(msg);
            assert_eq!(c.code, code);
            assert_eq!(c.gap_id, gid);
            let tagged = tag_intake_error(msg.to_string(), c);
            assert_eq!(ecodes::find_in_message(&tagged).unwrap().code, code);
        }

        let seam_cases = [
            ("cannot read missing.sn: No such file", "E0201", "S-MOD-READ"),
            ("cannot find module 'foo.bar' imported from main.sn", "E0202", "S-MOD-MISSING"),
        ];
        for (msg, code, gid) in seam_cases {
            let c = classify_seam_error(msg);
            assert_eq!(c.code, code);
            assert_eq!(c.gap_id, gid);
            let tagged = tag_intake_error(msg.to_string(), c);
            assert_eq!(ecodes::find_in_message(&tagged).unwrap().code, code);
        }
    }
}
