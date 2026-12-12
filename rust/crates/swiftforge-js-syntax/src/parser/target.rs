//! Early errors for assignment targets.
//!
//! The grammar admits only a reference on the left of `=` (and of a compound
//! assignment or an update): a name, a member, or — for plain `=` — a
//! destructuring pattern whose leaves are references. Everything else is a
//! `SyntaxError` before the program runs, which is what a `negative: parse`
//! test asserts.

use super::*;

/// One assignment target check. `allow_pattern` is true only where the
/// grammar expects a destructuring pattern: the left of a plain `=`. In
/// strict code, `eval` and `arguments` are not assignable.
pub(crate) fn check_target(e: &Expr, allow_pattern: bool, strict: bool) -> Result<()> {
    match e {
        Expr::Ident(name) | Expr::IdentAt(name, _) if is_plain_target(name) => {
            if strict && (name == "eval" || name == "arguments") {
                return Err(syntax(format!(
                    "'{name}' is not an assignment target in strict code"
                )));
            }
            Ok(())
        }
        Expr::Member { object, .. } if !chain_has_optional(object) => Ok(()),
        Expr::Array(elems) if allow_pattern => check_array_pattern(elems, strict),
        Expr::Object(props) if allow_pattern => check_object_pattern(props, strict),
        _ => Err(syntax("invalid assignment target")),
    }
}

/// A name a reference may start with. `new.target` is one expression, not a
/// variable, and `#x` is a private name, not a binding.
pub(crate) fn is_plain_target(name: &str) -> bool {
    name != "new.target" && name != "super" && !name.starts_with('#')
}

/// True when the reference spine holds an optional chain. `a?.b.c` is not a
/// reference even though its top node is a member: the chain owns the rest.
fn chain_has_optional(e: &Expr) -> bool {
    match e {
        Expr::OptionalChain { .. } | Expr::OptionalCall { .. } => true,
        Expr::Member { object, .. } => chain_has_optional(object),
        Expr::Call { callee, .. } => chain_has_optional(callee),
        _ => false,
    }
}

fn check_array_pattern(elems: &[Option<Expr>], strict: bool) -> Result<()> {
    for (i, el) in elems.iter().enumerate() {
        let Some(el) = el else { continue };
        match el {
            Expr::Spread(inner) => {
                if i + 1 != elems.len() {
                    return Err(syntax(
                        "a rest element must be the last element of a pattern",
                    ));
                }
                check_target(inner, false, strict)?;
            }
            other => check_element(other, strict)?,
        }
    }
    Ok(())
}

fn check_object_pattern(props: &[(String, Expr)], strict: bool) -> Result<()> {
    for (i, (key, val)) in props.iter().enumerate() {
        match key.as_str() {
            // `{ ...rest }`: the rest target is a reference and comes last.
            "\u{0}spread" => {
                if i + 1 != props.len() {
                    return Err(syntax("a rest property must be the last property of a pattern"));
                }
                check_target(val, false, strict)?;
            }
            // `{ [expr]: target }` is carried as `[keyExpr, target]`.
            "\u{0}computed" => {
                if let Expr::Array(parts) = val {
                    if let Some(Some(target)) = parts.get(1) {
                        check_element(target, strict)?;
                    }
                }
            }
            _ => check_element(val, strict)?,
        }
    }
    Ok(())
}

/// A pattern element: a target, a nested pattern, or `target = default`.
fn check_element(e: &Expr, strict: bool) -> Result<()> {
    match e {
        Expr::Assign { op: AssignOp::Assign, target, .. } => check_target(target, true, strict),
        _ => check_target(e, true, strict),
    }
}
