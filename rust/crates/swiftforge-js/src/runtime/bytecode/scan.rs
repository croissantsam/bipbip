//! AST scans a function body must pass before it can be compiled.
//!
//! A compiled body keeps its locals in slots. `this` of an arrow and the
//! `arguments` binding belong to the tree walker, so a body that reads either
//! stays there instead of answering a different value.

use crate::ast::*;

/// Whether a body reads `this` (arrow bodies only: a `function` has its own).
pub(super) fn stmt_reads_this(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Expr(e) | Stmt::Throw(e) => expr_reads_this(e),
        Stmt::Return(Some(e)) => expr_reads_this(e),
        Stmt::VarDecl { init: Some(e), .. } => expr_reads_this(e),
        Stmt::If {
            test,
            consequent,
            alternate,
        } => {
            expr_reads_this(test)
                || stmt_reads_this(consequent)
                || alternate.as_ref().is_some_and(|a| stmt_reads_this(a))
        }
        Stmt::While { test, body } | Stmt::DoWhile { body, test } => {
            expr_reads_this(test) || stmt_reads_this(body)
        }
        Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => inner.iter().any(stmt_reads_this),
        _ => false,
    }
}

fn expr_reads_this(e: &Expr) -> bool {
    match e {
        Expr::This => true,
        Expr::Unary { expr, .. } | Expr::Await(expr) | Expr::Yield(expr) | Expr::Spread(expr) => {
            expr_reads_this(expr)
        }
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            expr_reads_this(left) || expr_reads_this(right)
        }
        Expr::Comma(a, b) => expr_reads_this(a) || expr_reads_this(b),
        Expr::Assign { target, value, .. } => expr_reads_this(target) || expr_reads_this(value),
        Expr::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_reads_this(test) || expr_reads_this(consequent) || expr_reads_this(alternate)
        }
        Expr::Member {
            object, property, ..
        } => expr_reads_this(object) || expr_reads_this(property),
        Expr::Call { callee, args, .. } | Expr::New { callee, args } => {
            expr_reads_this(callee) || args.iter().any(expr_reads_this)
        }
        Expr::Array(items) => items.iter().flatten().any(expr_reads_this),
        Expr::Object(props) => props.iter().any(|(_, v)| expr_reads_this(v)),
        _ => false,
    }
}

/// Whether a body names `arguments`: its binding is the walker's own.
pub(super) fn stmt_reads_arguments(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Expr(e) | Stmt::Throw(e) => expr_reads_arguments(e),
        Stmt::Return(Some(e)) => expr_reads_arguments(e),
        Stmt::VarDecl { init: Some(e), .. } => expr_reads_arguments(e),
        Stmt::If {
            test,
            consequent,
            alternate,
        } => {
            expr_reads_arguments(test)
                || stmt_reads_arguments(consequent)
                || alternate.as_ref().is_some_and(|a| stmt_reads_arguments(a))
        }
        Stmt::While { test, body } | Stmt::DoWhile { body, test } => {
            expr_reads_arguments(test) || stmt_reads_arguments(body)
        }
        Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => {
            inner.iter().any(stmt_reads_arguments)
        }
        _ => false,
    }
}

fn expr_reads_arguments(e: &Expr) -> bool {
    match e {
        Expr::Ident(name) | Expr::IdentAt(name, _) => name == "arguments",
        Expr::Unary { expr, .. } | Expr::Await(expr) | Expr::Yield(expr) | Expr::Spread(expr) => {
            expr_reads_arguments(expr)
        }
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            expr_reads_arguments(left) || expr_reads_arguments(right)
        }
        Expr::Comma(a, b) => expr_reads_arguments(a) || expr_reads_arguments(b),
        Expr::Assign { target, value, .. } => {
            expr_reads_arguments(target) || expr_reads_arguments(value)
        }
        Expr::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_reads_arguments(test)
                || expr_reads_arguments(consequent)
                || expr_reads_arguments(alternate)
        }
        Expr::Member {
            object, property, ..
        } => expr_reads_arguments(object) || expr_reads_arguments(property),
        Expr::Call { callee, args, .. } | Expr::New { callee, args } => {
            expr_reads_arguments(callee) || args.iter().any(expr_reads_arguments)
        }
        Expr::Array(items) => items.iter().flatten().any(expr_reads_arguments),
        Expr::Object(props) => props.iter().any(|(_, v)| expr_reads_arguments(v)),
        _ => false,
    }
}

