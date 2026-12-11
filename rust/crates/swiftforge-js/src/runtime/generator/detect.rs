//! Whether an expression or statement contains a `yield`.

use super::*;

// ----- Does an expression/statement contain a yield? -----
//
// Nested `function`/arrow bodies are their own execution contexts: a `yield`
// there belongs to another generator (or is a syntax error), never to the body
// being compiled, so the walk stops at those boundaries.

pub(super) fn expr_has_yield(e: &Expr) -> bool {
    match e {
        Expr::Yield(_) => true,
        Expr::Function { .. } | Expr::Arrow { .. } => false,
        Expr::Number(_)
        | Expr::BigInt(_)
        | Expr::String(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Undefined
        | Expr::Ident(_)
        | Expr::IdentAt(_, _)
        | Expr::This => false,
        Expr::Array(elems) => elems
            .iter()
            .flatten()
            .any(|e| expr_has_yield(e)),
        Expr::Object(props) => props.iter().any(|(_, e)| expr_has_yield(e)),
        Expr::Unary { expr, .. } => expr_has_yield(expr),
        Expr::Update { expr, .. } => expr_has_yield(expr),
        Expr::Binary { left, right, .. } => expr_has_yield(left) || expr_has_yield(right),
        Expr::Logical { left, right, .. } => expr_has_yield(left) || expr_has_yield(right),
        Expr::Comma(l, r) => expr_has_yield(l) || expr_has_yield(r),
        Expr::Assign { target, value, .. } => expr_has_yield(target) || expr_has_yield(value),
        Expr::Conditional {
            test,
            consequent,
            alternate,
        } => expr_has_yield(test) || expr_has_yield(consequent) || expr_has_yield(alternate),
        Expr::Call { callee, args, .. } | Expr::OptionalCall { callee, args, .. } => {
            expr_has_yield(callee) || args.iter().any(expr_has_yield)
        }
        Expr::Member {
            object, property, ..
        }
        | Expr::OptionalChain {
            object, property, ..
        } => expr_has_yield(object) || expr_has_yield(property),
        Expr::New { callee, args } => expr_has_yield(callee) || args.iter().any(expr_has_yield),
        // `await` is a suspension point too: the coroutine driver must see it,
        // so an expression that contains one goes through this executor.
        Expr::Await(_) => true,
        Expr::Spread(inner) => expr_has_yield(inner),
        Expr::Template(parts) => parts.iter().any(|p| match p {
            TemplatePart::Literal(_) => false,
            TemplatePart::Expr(e) => expr_has_yield(e),
        }),
    }
}

pub(super) fn stmt_has_yield(s: &Stmt) -> bool {
    match s {
        Stmt::Expr(e) | Stmt::Throw(e) | Stmt::Return(Some(e)) => expr_has_yield(e),
        Stmt::Return(None)
        | Stmt::Empty
        | Stmt::Break(_)
        | Stmt::Continue(_)
        | Stmt::Import { .. }
        | Stmt::Export(_)
        | Stmt::FunctionDecl { .. } => false,
        Stmt::VarDecl { init, .. } => init.as_ref().map(expr_has_yield).unwrap_or(false),
        Stmt::If {
            test,
            consequent,
            alternate,
        } => {
            expr_has_yield(test)
                || stmt_has_yield(consequent)
                || alternate.as_ref().map(|a| stmt_has_yield(a)).unwrap_or(false)
        }
        Stmt::While { test, body } | Stmt::DoWhile { body, test } => {
            expr_has_yield(test) || stmt_has_yield(body)
        }
        Stmt::With { object, body } => expr_has_yield(object) || stmt_has_yield(body),
        Stmt::Switch { discriminant, cases } => {
            expr_has_yield(discriminant)
                || cases.iter().any(|(label, body)| {
                    label.as_ref().map(expr_has_yield).unwrap_or(false)
                        || body.iter().any(stmt_has_yield)
                })
        }
        Stmt::ForOf {
            iterable, body, ..
        }
        | Stmt::ForIn {
            object: iterable,
            body,
            ..
        } => expr_has_yield(iterable) || stmt_has_yield(body),
        Stmt::Block(body) | Stmt::NoScopeBlock(body) => body.iter().any(stmt_has_yield),
        Stmt::Labeled(_, body) => stmt_has_yield(body),
        Stmt::Try {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            try_block.iter().any(stmt_has_yield)
                || catch_block
                    .as_ref()
                    .map(|b| b.iter().any(stmt_has_yield))
                    .unwrap_or(false)
                || finally_block
                    .as_ref()
                    .map(|b| b.iter().any(stmt_has_yield))
                    .unwrap_or(false)
        }
    }
}

pub(super) fn body_has_yield(body: &[Stmt]) -> bool {
    body.iter().any(stmt_has_yield)
}
