//! Track #10: Stable diagnostic re-coding for checker errors (`E03xx`–`E06xx`).
//!
//! Every compile-time error emitted by `compiler/src/check/` that does not
//! already carry a canonical `[CODE]` marker is deterministically classified
//! into one of 12 stable codes across the four checker bands:
//!
//! - **E03xx — Name Resolution, Scope & Declaration**
//!   - `E0301`: Unknown identifier, variable, type, blueprint, enum, contract, or module
//!   - `E0302`: Duplicate declaration or redefinition
//!   - `E0303`: Invalid `self`, visibility, variance, or declaration modifier
//! - **E04xx — Type Checking, Inference & Conversion**
//!   - `E0401`: Type mismatch in assignment, return, condition, literal, or conversion
//!   - `E0402`: Invalid operator, indexing, or non-hashable map key type
//!   - `E0403`: Generic type-argument count or contract/trait bound violation
//! - **E05xx — Calls, Arity, Members & Control Flow**
//!   - `E0501`: Function/method call arity mismatch or non-callable target
//!   - `E0502`: Unknown field, method, or enum variant on a receiver type
//!   - `E0503`: Invalid control flow, assignment target, const mutation, or pattern/match error
//! - **E06xx — Ownership, Borrowing, Captures & Concurrency**
//!   - `E0601`: Use-after-move or use-after-free ownership violation
//!   - `E0602`: Borrow-checker conflict, container invalidation, or lifetime/scope escape
//!   - `E0603`: Immutable closure capture or `spawn`/concurrency data-race hazard
//!
//! Zero runtime overhead: `tag_uncoded_diagnostics` returns immediately on the
//! clean path (`diag.errors.is_empty()`), and preserves every message's
//! original prose verbatim while appending the canonical trailing `[E0xxx]`.

use crate::diag::Diagnostics;
use crate::ecodes;

/// Deterministically classify an uncoded checker error message into its stable
/// `E03xx`–`E06xx` diagnostic code.
pub fn classify_check_error(message: &str) -> &'static str {
    let m = message.to_ascii_lowercase();

    // --- Band E06xx: Ownership, Borrowing, Captures & Concurrency ----------
    // E0601: Use-after-move / use-after-free
    if m.contains("use of moved")
        || m.contains("use of freed")
        || m.contains("moved value")
        || m.contains("moved ref")
        || m.contains("own<t> moves")
        || m.contains("already freed")
        || m.contains("double free")
    {
        return "E0601";
    }

    // E0603: Closure capture immutability or spawn/concurrency hazard
    if m.contains("captured outer variable")
        || m.contains("captured variables are immutable")
        || m.contains("data race hazard")
        || m.contains("to spawn")
        || m.contains("in spawn")
        || m.contains("without locking")
        || m.contains("without synchronization")
        || m.contains("cannot capture")
    {
        return "E0603";
    }

    // E0602: Borrow-checker conflict, container invalidation, lifetime escape
    if m.contains("already mutably borrowed")
        || m.contains("already borrowed")
        || m.contains("cannot mutably borrow")
        || m.contains("while borrowed")
        || m.contains("after borrow was taken")
        || m.contains("shrunk or cleared after borrow")
        || m.contains("outlives declaring scope")
        || m.contains("borrow")
        || m.contains("dangling")
        || m.contains("as 'inout'")
    {
        return "E0602";
    }

    // --- Band E03xx: Name Resolution, Scope & Declaration ------------------
    // E0302: Duplicate declaration / redefinition
    if m.contains("duplicate ")
        || m.contains("already defined")
        || m.contains("already declared")
        || m.contains("redefinition")
    {
        return "E0302";
    }

    // E0303: Invalid `self`, visibility, variance, or declaration modifier
    if m.contains("'self' not allowed")
        || m.contains("self outside method")
        || m.contains("covariant type parameter")
        || m.contains("cannot have default parameters")
        || m.contains("contract clauses on")
        || m.contains("is private")
        || m.contains("cannot access private")
        || m.contains("not exported")
    {
        return "E0303";
    }

    // --- Band E04xx (E0403): Generics & Contract/Trait Bounds --------------
    if m.contains("type argument")
        || m.contains("type arguments")
        || m.contains("does not satisfy bound")
        || m.contains("does not implement contract")
        || m.contains("does not match contract")
        || m.contains("parameter types do not match contract")
    {
        return "E0403";
    }

    // --- Band E05xx: Calls, Arity, Members & Control Flow ------------------
    // E0502: Unknown field, method, or enum variant on receiver
    if m.contains("unknown method")
        || m.contains("unknown field")
        || m.contains("unknown variant")
        || m.contains("has no field")
        || m.contains("has no method")
        || m.contains("has no member")
        || m.contains("no field '")
        || m.contains("no method '")
    {
        return "E0502";
    }

    // E0501: Call arity mismatch or non-callable target
    if m.contains("expects ") && (m.contains("arg") || m.contains("param"))
        || m.contains("too many arguments")
        || m.contains("too few arguments")
        || m.contains("wrong number of arguments")
        || m.contains("not callable")
        || m.contains("cannot call")
        || m.contains("missing argument")
        || m.contains("arity")
    {
        return "E0501";
    }

    // E0301: Unknown identifier / type / blueprint / enum / contract / module
    if m.contains("unknown name")
        || m.contains("unknown variable")
        || m.contains("unknown type")
        || m.contains("unknown blueprint")
        || m.contains("unknown enum")
        || m.contains("unknown contract")
        || m.contains("unknown module")
        || m.contains("unknown function")
        || m.contains("undeclared")
        || m.contains("not found")
    {
        return "E0301";
    }

    // E0503: Invalid assignment target, const mutation, control flow, match/pattern
    if m.contains("invalid assignment target")
        || m.contains("cannot assign to const")
        || m.contains("cannot assign to function")
        || m.contains("cannot assign to blueprint")
        || m.contains("cannot assign to contract")
        || m.contains("cannot assign to unknown")
        || m.contains("cannot mutate const")
        || m.contains("outside loop")
        || m.contains("outside a loop")
        || m.contains("non-exhaustive")
        || m.contains("match arm")
        || m.contains("tuple declaration")
    {
        return "E0503";
    }

    // --- Band E04xx: Operators/Indexing (E0402) vs Type Mismatch (E0401) ---
    if m.contains("cannot negate")
        || m.contains("not requires bool")
        || m.contains("bitwise")
        || m.contains("index must be")
        || m.contains("map key must be")
        || m.contains("cannot index")
        || m.contains("not a valid hashable")
        || m.contains("cannot apply")
        || m.contains("cannot compare")
        || m.contains("invalid operator")
        || m.contains("requires integer")
        || m.contains("requires numeric")
    {
        return "E0402";
    }

    // E0401: General type mismatch, return type, condition type, literal/cast
    "E0401"
}

/// Append canonical trailing `[E0xxx]` markers to every uncoded error in `diag`.
///
/// Diagnostics that already carry a registered code marker (such as `[E0701]`,
/// `[E0803]`, `[E-ESCAPE]`, `[E1501]`, `[E9002]`, `[E0750]`) are left untouched.
pub fn tag_uncoded_diagnostics(diag: &mut Diagnostics) {
    if diag.errors.is_empty() {
        return;
    }
    for d in &mut diag.errors {
        if ecodes::find_in_message(&d.message).is_none() {
            let code = classify_check_error(&d.message);
            d.message.push_str(" [");
            d.message.push_str(code);
            d.message.push(']');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;

    #[test]
    fn classifies_all_twelve_e03xx_to_e06xx_codes_and_matches_registry() {
        let cases: &[(&str, &str)] = &[
            ("unknown name 'foo'", "E0301"),
            ("unknown contract 'Printable'", "E0301"),
            ("duplicate function 'bar'", "E0302"),
            ("duplicate field 'x'", "E0302"),
            ("'self' not allowed in a static method", "E0303"),
            ("covariant type parameter 'T' cannot appear in method parameter position", "E0303"),
            ("cannot assign str to int", "E0401"),
            ("if condition must be bool", "E0401"),
            ("function 'f' must return a value of type 'int' on all paths", "E0401"),
            ("list index must be int", "E0402"),
            ("map key type 'list<int>' is not a valid hashable primitive", "E0402"),
            ("blueprint 'Box' expects 1 type arguments, got 2", "E0403"),
            ("type argument 'str' does not satisfy bound 'Numeric' on 'T'", "E0403"),
            ("function 'add' expects 2 arguments, got 1", "E0501"),
            ("unknown method 'foo' for type 'int'", "E0502"),
            ("invalid assignment target: expected variable, field, index, or tuple", "E0503"),
            ("cannot assign to const 'PI'", "E0503"),
            ("use of moved value 'x': value was transferred over channel", "E0601"),
            ("use of freed pointer 'p'", "E0601"),
            ("'v' is already mutably borrowed by 'r'", "E0602"),
            ("cannot assign address of local 'x': target outlives declaring scope", "E0602"),
            ("cannot assign to captured outer variable 'n': captured variables are immutable snapshots", "E0603"),
            ("cannot pass reference of type '&int' to spawn: data race hazard", "E0603"),
        ];

        for &(msg, expected) in cases {
            let got = classify_check_error(msg);
            assert_eq!(got, expected, "classification mismatch for: {msg}");
            let tagged = format!("{msg} [{got}]");
            let entry = ecodes::find_in_message(&tagged)
                .unwrap_or_else(|| panic!("code {got} must be registered in ecodes::REGISTRY"));
            assert_eq!(entry.code, expected);
        }
    }

    #[test]
    fn tag_uncoded_diagnostics_preserves_existing_codes_and_tags_uncoded() {
        let mut diag = Diagnostics::default();
        diag.error(Span::dummy(), "unknown name 'ghost'");
        diag.error(Span::dummy(), "E0701: contract atom failed [E0701]");
        diag.error(Span::dummy(), "affine escape [E-ESCAPE]");

        tag_uncoded_diagnostics(&mut diag);

        assert_eq!(diag.errors[0].message, "unknown name 'ghost' [E0301]");
        assert_eq!(diag.errors[1].message, "E0701: contract atom failed [E0701]");
        assert_eq!(diag.errors[2].message, "affine escape [E-ESCAPE]");
    }
}
