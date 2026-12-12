use super::*;

/// Parse a template literal raw string into literal + substitution parts.
pub(crate) fn parse_template(parser: &Parser, raw: &str) -> Result<Expr> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() && chars[i] == '$' && chars[i + 1] == '{' {
            // Flush literal. An empty one is still a real chunk: the parts
            // alternate literal, expression, literal, …, and a tag such as
            // lit-html counts `strings.length - 1` parts from them.
            parts.push(TemplatePart::Literal(std::mem::take(&mut literal)));
            // Find matching '}'.
            let start = i + 2;
            let mut depth = 1;
            let mut j = start;
            while j < chars.len() && depth > 0 {
                match chars[j] {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            let inner: String = chars[start..j - 1].iter().collect();
            // The hole keeps the keyword context of the template around it.
            let mut sub = parser.nested(&inner)?;
            let expr = sub.parse_expr()?;
            parts.push(TemplatePart::Expr(expr));
            i = j;
        } else {
            literal.push(chars[i]);
            i += 1;
        }
    }
    // The last chunk is always present, even when the template ends with an
    // interpolation: `\`a${x}\`` has the strings `["a", ""]`.
    parts.push(TemplatePart::Literal(literal));
    Ok(Expr::Template(parts))
}
/// Desugar `super(...)` calls in a derived class body to
/// `Parent.apply(this, [args])`. The engine's classes are desugared to plain
/// constructor functions; the parent constructor is a normal function value,
/// so `Function.prototype.apply` runs it with the derived object as `this`.
/// This is what real `RAFTestInvoker extends TestInvoker` needs: the parent
/// constructor installs the sync/async/report callbacks on `this`.
pub(crate) fn desugar_super_stmts(stmts: &mut Vec<Stmt>, parent: &str) {
    for s in stmts.iter_mut() {
        desugar_super_stmt(s, parent);
    }
}

pub(crate) fn desugar_super_stmt(stmt: &mut Stmt, parent: &str) {
    match stmt {
        Stmt::Labeled(_, inner) => desugar_super_stmt(inner, parent),
        Stmt::Expr(e) => *e = desugar_super_expr(std::mem::replace(e, Expr::Undefined), parent),
        Stmt::VarDecl { init, .. } => {
            if let Some(e) = init {
                *e = desugar_super_expr(std::mem::replace(e, Expr::Undefined), parent);
            }
        }
        Stmt::Return(e) => {
            if let Some(expr) = e {
                *expr = desugar_super_expr(std::mem::replace(expr, Expr::Undefined), parent);
            }
        }
        Stmt::If { test, consequent, alternate } => {
            *test = desugar_super_expr(std::mem::replace(test, Expr::Undefined), parent);
            desugar_super_stmt(consequent, parent);
            if let Some(alt) = alternate {
                desugar_super_stmt(alt, parent);
            }
        }
        Stmt::While { test, body } => {
            *test = desugar_super_expr(std::mem::replace(test, Expr::Undefined), parent);
            desugar_super_stmt(body, parent);
        }
        Stmt::DoWhile { body, test } => {
            *test = desugar_super_expr(std::mem::replace(test, Expr::Undefined), parent);
            desugar_super_stmt(body, parent);
        }
        Stmt::With { object, body } => {
            *object = desugar_super_expr(std::mem::replace(object, Expr::Undefined), parent);
            desugar_super_stmt(body, parent);
        }
        Stmt::Switch { discriminant, cases } => {
            *discriminant = desugar_super_expr(std::mem::replace(discriminant, Expr::Undefined), parent);
            for (label, body) in cases {
                if let Some(e) = label {
                    *e = desugar_super_expr(std::mem::replace(e, Expr::Undefined), parent);
                }
                desugar_super_stmts(body, parent);
            }
        }
        Stmt::ForOf { iterable, body, .. } | Stmt::ForIn { object: iterable, body, .. } => {
            *iterable = desugar_super_expr(std::mem::replace(iterable, Expr::Undefined), parent);
            desugar_super_stmt(body, parent);
        }
        Stmt::Block(body) | Stmt::NoScopeBlock(body) => desugar_super_stmts(body, parent),
        Stmt::FunctionDecl { body, .. } => desugar_super_stmts(std::rc::Rc::make_mut(body), parent),
        Stmt::Throw(e) => *e = desugar_super_expr(std::mem::replace(e, Expr::Undefined), parent),
        Stmt::Try { try_block, catch_block, finally_block, .. } => {
            desugar_super_stmts(try_block, parent);
            if let Some(b) = catch_block {
                desugar_super_stmts(b, parent);
            }
            if let Some(b) = finally_block {
                desugar_super_stmts(b, parent);
            }
        }
        Stmt::Export(kind) => {
            if let ExportKind::Decl(s) = kind {
                desugar_super_stmt(s, parent);
            } else if let ExportKind::Default(e) = kind {
                *e = desugar_super_expr(std::mem::replace(e, Expr::Undefined), parent);
            }
        }
        Stmt::Empty | Stmt::Import { .. } | Stmt::Break(_) | Stmt::Continue(_) => {}
    }
}

fn is_super(e: &Expr) -> bool {
    matches!(e, Expr::Ident(n) | Expr::IdentAt(n, _) if n == "super")
}

/// `Parent.prototype`, the base every `super` lookup resolves against.
fn parent_proto(parent: &str) -> Expr {
    Expr::Member {
        object: Box::new(Expr::Ident(parent.to_string())),
        property: Box::new(Expr::String("prototype".to_string())),
        computed: false,
    }
}

/// `super.m(args)` and `super(args)`, the two calls a derived constructor
/// body can make on its parent.
fn desugar_super_call(callee: Box<Expr>, args: Vec<Expr>, line: u32, parent: &str) -> Expr {
    // `super.m(args)` → `Parent.prototype.m.call(this, args...)`, so the
    // parent's method runs with the derived instance as `this`.
    if let Expr::Member { object, property, computed } = callee.as_ref() {
        if is_super(object) {
            let method = Expr::Member {
                object: Box::new(parent_proto(parent)),
                property: Box::new(desugar_super_expr((**property).clone(), parent)),
                computed: *computed,
            };
            let mut call_args = vec![Expr::This];
            call_args.extend(args);
            return Expr::Call {
                callee: Box::new(Expr::Member {
                    object: Box::new(method),
                    property: Box::new(Expr::String("call".to_string())),
                    computed: false,
                }),
                args: call_args,
                line,
            };
        }
    }
    if is_super(&callee) {
        let elems = args.into_iter().map(Some).collect();
        return Expr::Call {
            callee: Box::new(Expr::Member {
                object: Box::new(Expr::Ident(parent.to_string())),
                property: Box::new(Expr::String("apply".to_string())),
                computed: false,
            }),
            args: vec![Expr::This, Expr::Array(elems)],
            line,
        };
    }
    Expr::Call {
        callee: Box::new(desugar_super_expr(*callee, parent)),
        args: args
            .into_iter()
            .map(|a| desugar_super_expr(a, parent))
            .collect(),
        line,
    }
}

/// A bare `super.p` read, and every other member expression.
fn desugar_super_member(object: Box<Expr>, property: Box<Expr>, computed: bool, parent: &str) -> Expr {
    // A bare `super.p` read resolves on the parent prototype. It is a
    // plain property read, so a method taken this way loses the
    // instance's `this` (call it as `super.p(...)` for a bound call).
    if is_super(&object) {
        return Expr::Member {
            object: Box::new(parent_proto(parent)),
            property: Box::new(desugar_super_expr(*property, parent)),
            computed: true,
        };
    }
    Expr::Member {
        object: Box::new(desugar_super_expr(*object, parent)),
        property: Box::new(desugar_super_expr(*property, parent)),
        computed,
    }
}

pub(crate) fn desugar_super_expr(e: Expr, parent: &str) -> Expr {
    match e {
        Expr::Call { callee, args, line } => desugar_super_call(callee, args, line, parent),
        Expr::Member { object, property, computed } => {
            desugar_super_member(object, property, computed, parent)
        }
        Expr::OptionalChain { object, property, computed } => Expr::OptionalChain {
            object: Box::new(desugar_super_expr(*object, parent)),
            property: Box::new(desugar_super_expr(*property, parent)),
            computed,
        },
        Expr::Unary { op, expr } => Expr::Unary {
            op,
            expr: Box::new(desugar_super_expr(*expr, parent)),
        },
        Expr::Update { op, prefix, expr } => Expr::Update {
            op,
            prefix,
            expr: Box::new(desugar_super_expr(*expr, parent)),
        },
        Expr::Binary { op, left, right } => Expr::Binary {
            op,
            left: Box::new(desugar_super_expr(*left, parent)),
            right: Box::new(desugar_super_expr(*right, parent)),
        },
        Expr::Logical { op, left, right } => Expr::Logical {
            op,
            left: Box::new(desugar_super_expr(*left, parent)),
            right: Box::new(desugar_super_expr(*right, parent)),
        },
        Expr::Comma(left, right) => Expr::Comma(
            Box::new(desugar_super_expr(*left, parent)),
            Box::new(desugar_super_expr(*right, parent)),
        ),
        Expr::Assign { op, target, value } => Expr::Assign {
            op,
            target: Box::new(desugar_super_expr(*target, parent)),
            value: Box::new(desugar_super_expr(*value, parent)),
        },
        Expr::Conditional { test, consequent, alternate } => Expr::Conditional {
            test: Box::new(desugar_super_expr(*test, parent)),
            consequent: Box::new(desugar_super_expr(*consequent, parent)),
            alternate: Box::new(desugar_super_expr(*alternate, parent)),
        },
        Expr::OptionalCall { callee, args, line } => Expr::OptionalCall {
            callee: Box::new(desugar_super_expr(*callee, parent)),
            args: args.into_iter().map(|a| desugar_super_expr(a, parent)).collect(),
            line,
        },
        Expr::New { callee, args } => Expr::New {
            callee: Box::new(desugar_super_expr(*callee, parent)),
            args: args
                .into_iter()
                .map(|a| desugar_super_expr(a, parent))
                .collect(),
        },
        Expr::Arrow { params, body, async_ } => {
            let body = match *body {
                ArrowBody::Expr(e) => ArrowBody::Expr(desugar_super_expr(e, parent)),
                ArrowBody::Block(mut b) => {
                    desugar_super_stmts(&mut b, parent);
                    ArrowBody::Block(b)
                }
            };
            Expr::Arrow {
                params,
                body: Box::new(body),
                async_,
            }
        }
        Expr::Await(inner) => Expr::Await(Box::new(desugar_super_expr(*inner, parent))),
        Expr::Yield(inner) => Expr::Yield(Box::new(desugar_super_expr(*inner, parent))),
        Expr::Template(parts) => Expr::Template(
            parts
                .into_iter()
                .map(|p| match p {
                    TemplatePart::Literal(s) => TemplatePart::Literal(s),
                    TemplatePart::Expr(e) => TemplatePart::Expr(desugar_super_expr(e, parent)),
                })
                .collect(),
        ),
        Expr::Spread(inner) => Expr::Spread(Box::new(desugar_super_expr(*inner, parent))),
        Expr::Array(items) => Expr::Array(
            items
                .into_iter()
                .map(|i| i.map(|e| desugar_super_expr(e, parent)))
                .collect(),
        ),
        Expr::Object(props) => Expr::Object(
            props
                .into_iter()
                .map(|(k, v)| (k, desugar_super_expr(v, parent)))
                .collect(),
        ),
        Expr::Function { name, is_method, params, body, async_, generator } => {
            let mut body = body;
            desugar_super_stmts(&mut body, parent);
            Expr::Function {
                name,
                is_method,
                params,
                body,
                async_,
                generator,
            }
        }
        other => other,
    }
}

/// Emit `if (typeof <name> === "undefined") <name> = <expr>;`.
pub(crate) fn if_undefined_assign(name: String, expr: Expr) -> Stmt {
    Stmt::If {
        test: Expr::Binary {
            op: BinaryOp::EqEqEq,
            left: Box::new(Expr::Unary {
                op: UnaryOp::Typeof,
                expr: Box::new(Expr::Ident(name.clone())),
            }),
            right: Box::new(Expr::String("undefined".to_string())),
        },
        consequent: Box::new(Stmt::Expr(Expr::Assign {
            op: AssignOp::Assign,
            target: Box::new(Expr::Ident(name)),
            value: Box::new(expr),
        })),
        alternate: None,
    }
}

/// Keywords are valid property names after `.` and as object literal keys.
/// Emit assignments that destructure `value` (a member of the temp) into the
/// targets of `pattern` (an object/array literal used as an assignment target).
pub(crate) fn destructure_assign_stmts(pattern: &Expr, base: Expr, out: &mut Vec<Stmt>) {
    match pattern {
        Expr::Object(props) => {
            for (key, target) in props {
                if key == "\u{0}spread" || key == "\u{0}computed" {
                    continue;
                }
                let member = Expr::Member {
                    object: Box::new(base.clone()),
                    property: Box::new(Expr::String(key.clone())),
                    computed: false,
                };
                destructure_target(target, member, out);
            }
        }
        Expr::Array(elems) => {
            for (i, el) in elems.iter().enumerate() {
                if let Some(target) = el {
                    if matches!(target, Expr::Spread(_)) {
                        continue;
                    }
                    let member = Expr::Member {
                        object: Box::new(base.clone()),
                        property: Box::new(Expr::Number(i as f64)),
                        computed: true,
                    };
                    destructure_target(target, member, out);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn destructure_target(target: &Expr, value: Expr, out: &mut Vec<Stmt>) {
    match target {
        Expr::Object(_) | Expr::Array(_) => destructure_assign_stmts(target, value, out),
        Expr::Spread(inner) => destructure_target(inner, value, out),
        // `target = default` marker: apply the default when the value is null/undefined.
        Expr::Assign {
            op: AssignOp::Assign,
            target,
            value: default,
        } => {
            let init = Expr::Logical {
                op: LogicalOp::Coalesce,
                left: Box::new(value),
                right: default.clone(),
            };
            out.push(Stmt::Expr(Expr::Assign {
                op: AssignOp::Assign,
                target: target.clone(),
                value: Box::new(init),
            }));
        }
        _ => out.push(Stmt::Expr(Expr::Assign {
            op: AssignOp::Assign,
            target: Box::new(target.clone()),
            value: Box::new(value),
        })),
    }
}

/// The identifier text for a token that may stand in for a name: a plain
/// identifier, or a contextual keyword used as a name (e.g. `function from()`,
/// `{ default: 1 }`). Real bundles use keywords as names constantly.
pub(crate) fn ident_like(k: &TokenKind) -> Option<String> {
    match k {
        TokenKind::Identifier(s) => Some(s.clone()),
        other => keyword_name(other).map(|s| s.to_string()),
    }
}

/// The keywords no binding may use, written plainly or with an escape
/// (`var break`, `var \u{62}reak`). `let`, `await`, `yield`, `static` and the
/// other contextual words are not here: sloppy code binds them.
pub(crate) fn is_reserved_word(name: &str) -> bool {
    matches!(
        name,
        "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "import"
            | "in"
            | "instanceof"
            | "new"
            | "null"
            | "return"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typeof"
            | "var"
            | "void"
            | "while"
            | "with"
    )
}

pub(crate) fn keyword_name(k: &TokenKind) -> Option<&'static str> {
    Some(match k {
        TokenKind::From => "from",
        TokenKind::Async => "async",
        TokenKind::Default => "default",
        TokenKind::This => "this",
        TokenKind::New => "new",
        TokenKind::Function => "function",
        TokenKind::Return => "return",
        TokenKind::If => "if",
        TokenKind::Else => "else",
        TokenKind::Var => "var",
        TokenKind::Let => "let",
        TokenKind::Const => "const",
        TokenKind::While => "while",
        TokenKind::For => "for",
        TokenKind::Break => "break",
        TokenKind::Continue => "continue",
        TokenKind::Switch => "switch",
        TokenKind::Case => "case",
        TokenKind::Throw => "throw",
        TokenKind::Typeof => "typeof",
        TokenKind::Void => "void",
        TokenKind::Delete => "delete",
        TokenKind::Do => "do",
        TokenKind::Await => "await",
        TokenKind::Yield => "yield",
        TokenKind::Import => "import",
        TokenKind::Export => "export",
        TokenKind::True => "true",
        TokenKind::False => "false",
        TokenKind::NullKw => "null",
        TokenKind::Undefined => "undefined",
        _ => return None,
    })
}
