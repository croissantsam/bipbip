use super::*;

/// Whether a statement is a loop (or the `for`-desugar wrapper — `NoScopeBlock`
/// for `var`/expression inits, `Block` for lexical `let`/`const` inits — that
/// wraps one), so a label on it binds `break`/`continue label` to that loop.
pub(crate) fn is_loop_stmt(s: &Stmt) -> bool {
    match s {
        Stmt::While { .. } | Stmt::DoWhile { .. } | Stmt::ForOf { .. } | Stmt::ForIn { .. } => true,
        Stmt::NoScopeBlock(v) | Stmt::Block(v) => matches!(v.last(), Some(Stmt::While { .. })),
        _ => false,
    }
}

/// The byte offset carried by a call's callee expression, for error reporting.
pub(crate) fn callee_offset(callee: &Expr) -> usize {
    match callee {
        Expr::IdentAt(_, off) => *off,
        Expr::Member { object, .. } => callee_offset(object),
        Expr::OptionalChain { object, .. } => callee_offset(object),
        _ => 0,
    }
}

thread_local! {
    pub(crate) static LAST_CALLEE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Resolve a relative specifier against a base URL (RFC 3986-ish join).
pub(crate) fn resolve_url(base: &str, spec: &str) -> String {
    // Split base into dir + last segment.
    let (dir, _) = match base.rfind('/') {
        Some(i) => (&base[..=i], &base[i + 1..]),
        None => ("", base),
    };
    let joined = format!("{dir}{spec}");
    // Normalize ./ and ../ segments.
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Resolve an absolute-path specifier (`/foo/bar`) against the origin
/// (`scheme://host[:port]`) of `base`, preserving any base path prefix is
/// intentionally dropped (absolute paths are origin-relative).
pub(crate) fn resolve_origin(base: &str, spec: &str) -> String {
    let after_scheme = match base.find("://") {
        Some(i) => &base[i + 3..],
        None => return spec.to_string(),
    };
    let origin_end = after_scheme.find('/').map(|j| j).unwrap_or(after_scheme.len());
    let origin = &base[..base.find("://").unwrap() + 3 + origin_end];
    format!("{origin}{spec}")
}

thread_local! {
    /// Function prototypes: function pointer -> (weak owner, prototype object).
    /// The weak owner is what keeps the entry honest — see `runtime/proto.rs`.
    pub(crate) static FN_PROTOS: std::cell::RefCell<std::collections::HashMap<usize, (std::rc::Weak<Function>, Value)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}
