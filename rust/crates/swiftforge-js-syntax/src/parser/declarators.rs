use super::*;

/// Variable declarators and the destructuring patterns they can bind.
impl Parser {
    /// Parse one `name = expr` or destructuring declarator into statements.
    pub(crate) fn parse_one_declarator(&mut self, kind: VarKind) -> Result<Vec<Stmt>> {
        let unique = self.pos;
        // Object destructuring: { a, b = 1, key: c, ...rest } = expr
        if *self.peek() == TokenKind::LBrace {
            return self.parse_object_destructuring(kind, unique);
        }
        // Array destructuring: [a, b, , c, ...rest, [nested]] = expr
        if *self.peek() == TokenKind::LBracket {
            return self.parse_array_destructuring(kind, unique);
        }
        let name = match self.advance() {
            TokenKind::Identifier(s) => s,
            other => match keyword_name(&other) {
                Some(s) => s.to_string(),
                None => {
                    return Err(syntax(format!(
                        "expected identifier in declaration at line {}",
                        self.line()
                    )))
                }
            },
        };
        self.check_binding(&name)?;
        let init = if self.eat(&TokenKind::Assign) {
            Some(self.parse_assign()?)
        } else {
            None
        };
        Ok(vec![Stmt::VarDecl { kind, name, init }])
    }

    /// `{ a, b = 1, key: c, [expr]: d, ...rest } = expr`.
    fn parse_object_destructuring(&mut self, kind: VarKind, unique: usize) -> Result<Vec<Stmt>> {
        self.advance();
        let tmp = format!("__destructureObj{unique}");
        // (key, varname, default, nested, computed-key-expr)
        let mut props: Vec<(String, Option<String>, Option<Expr>, Vec<Stmt>, Option<Expr>)> =
            Vec::new();
        let mut rest_name: Option<String> = None;
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            // Handle rest element: ...rest
            if *self.peek() == TokenKind::Spread {
                self.advance();
                rest_name = match self.advance() {
                    TokenKind::Identifier(s) => Some(s),
                    _ => {
                        return Err(syntax(format!(
                            "expected identifier after rest in object destructuring at line {}",
                            self.line()
                        )))
                    }
                };
                // A rest property is the last one, with no comma after it.
                break;
            }
            props.push(self.object_pattern_prop(&tmp, kind)?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        let init = if self.eat(&TokenKind::Assign) {
            Some(self.parse_assign()?)
        } else {
            None
        };
        // Keys bound explicitly above; a rest element must exclude them.
        let rest_exclusions: Vec<Expr> = props
            .iter()
            .map(|(key, _n, _d, _ne, computed_key)| match computed_key {
                Some(e) => e.clone(),
                None => Expr::String(key.clone()),
            })
            .collect();
        let mut stmts = vec![Stmt::VarDecl {
            kind,
            name: tmp.clone(),
            init,
        }];
        for prop in props {
            stmts.extend(bind_object_prop(kind, &tmp, prop));
        }
        // Handle rest element: `{ a, ...rest }` binds every own enumerable
        // key of the source **except** the ones destructured above.
        if let Some(rest_name) = rest_name {
            stmts.extend(self.object_rest_stmts(kind, &tmp, rest_name, rest_exclusions));
        }
        Ok(stmts)
    }

    /// One property of an object pattern, before it is turned into statements:
    /// `key`, `key = default`, `key: name`, or `key: {nested}` / `key: [nested]`.
    fn object_pattern_prop(
        &mut self,
        tmp: &str,
        kind: VarKind,
    ) -> Result<(String, Option<String>, Option<Expr>, Vec<Stmt>, Option<Expr>)> {
        // Computed key: `[expr]: name`.
        let computed_key: Option<Expr> = if *self.peek() == TokenKind::LBracket {
            self.advance();
            let e = self.parse_expr()?;
            self.expect(&TokenKind::RBracket, "']' after computed destructuring key")?;
            Some(e)
        } else {
            None
        };
        let key = if computed_key.is_some() {
            String::new()
        } else {
            match self.advance() {
                TokenKind::Identifier(s) => s,
                TokenKind::String(s) => s,
                other => match keyword_name(&other) {
                    Some(s) => s.to_string(),
                    None => {
                        return Err(syntax(format!(
                            "expected identifier in object destructuring at line {}",
                            self.line()
                        )))
                    }
                },
            }
        };
        let mut varname: Option<String> = None;
        let mut nested = Vec::new();
        if self.eat(&TokenKind::Colon) {
            if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                let base = object_prop_base(tmp, &key, &computed_key);
                nested = self.parse_binding_pattern(base, kind)?;
            } else {
                varname = match self.advance() {
                    TokenKind::Identifier(s) => Some(s),
                    _ => {
                        return Err(syntax(format!(
                            "expected identifier after ':' in destructuring at line {}",
                            self.line()
                        )))
                    }
                };
            }
        } else {
            // `{ default }` binds the name itself, so a reserved word is an
            // error; `{ default: d }` above is a property name and is fine.
            if is_reserved_word(&key) {
                return Err(syntax(format!("'{key}' is a reserved word")));
            }
            varname = Some(key.clone());
        }
        let default = if self.eat(&TokenKind::Assign) {
            Some(self.parse_assign()?)
        } else {
            None
        };
        Ok((key, varname, default, nested, computed_key))
    }

    /// `{ a, ...rest }`: the rest object starts empty and a `for..in` copies
    /// every key that is not one of the explicitly bound ones.
    fn object_rest_stmts(
        &self,
        kind: VarKind,
        tmp: &str,
        rest_name: String,
        rest_exclusions: Vec<Expr>,
    ) -> Vec<Stmt> {
        let mut stmts = vec![Stmt::VarDecl {
            kind,
            name: rest_name.clone(),
            init: Some(Expr::Object(vec![])),
        }];
        let kvar = format!("__dk{}", self.pos);
        let key = || Expr::Ident(kvar.clone());
        // `__dk === "a" || __dk === "b"`: true for the keys bound above.
        let excluded = rest_exclusions.into_iter().fold(None, |acc, kexpr| {
            let test = Expr::Binary {
                op: BinaryOp::EqEqEq,
                left: Box::new(key()),
                right: Box::new(kexpr),
            };
            Some(match acc {
                Some(t) => Expr::Logical {
                    op: LogicalOp::Or,
                    left: Box::new(t),
                    right: Box::new(test),
                },
                None => test,
            })
        });
        let copy = Stmt::Expr(Expr::Assign {
            op: AssignOp::Assign,
            target: Box::new(Expr::Member {
                object: Box::new(Expr::Ident(rest_name)),
                property: Box::new(key()),
                computed: true,
            }),
            value: Box::new(Expr::Member {
                object: Box::new(Expr::Ident(tmp.to_string())),
                property: Box::new(key()),
                computed: true,
            }),
        });
        // `for..in` only enumerates the source's own keys, so the rest
        // object inherits nothing; only the explicitly bound keys are
        // skipped — and with no bound keys every key is copied.
        let body = match excluded {
            Some(ex) => Stmt::If {
                test: Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(ex),
                },
                consequent: Box::new(copy),
                alternate: None,
            },
            None => copy,
        };
        stmts.push(Stmt::ForIn {
            var: kvar,
            kind: None,
            object: Expr::Ident(tmp.to_string()),
            body: Box::new(body),
        });
        stmts
    }

    /// `[a, b, , c, ...rest, [nested]] = expr`.
    fn parse_array_destructuring(&mut self, kind: VarKind, unique: usize) -> Result<Vec<Stmt>> {
        self.advance();
        let elements = self.array_pattern_elements(unique, kind)?;
        let init = if self.eat(&TokenKind::Assign) {
            Some(self.parse_assign()?)
        } else {
            None
        };
        let tmp = format!("__destructure{unique}");
        let mut stmts = vec![Stmt::VarDecl {
            kind,
            name: tmp.clone(),
            init,
        }];
        // Every element binds from the same position, after the whole pattern
        // and its initializer were read.
        let line = self.line();
        for (i, elem) in elements.into_iter().enumerate() {
            stmts.extend(array_element_stmts(kind, &tmp, i, elem, line));
        }
        Ok(stmts)
    }

    /// The elements of an array pattern, each one a name, a hole, a nested
    /// pattern or a rest element.
    fn array_pattern_elements(
        &mut self,
        unique: usize,
        kind: VarKind,
    ) -> Result<Vec<ArrayElement>> {
        let mut elements: Vec<ArrayElement> = Vec::new();
        while *self.peek() != TokenKind::RBracket && *self.peek() != TokenKind::Eof {
            if *self.peek() == TokenKind::Comma {
                elements.push(ArrayElement::Name(None, None));
                self.advance();
                continue;
            }
            if *self.peek() == TokenKind::Spread {
                self.advance();
                let rest_index = elements.len();
                // The rest target may be a nested array or object pattern:
                // `[...[a, b]] = …`, `[...{ length }] = …`.
                if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                    let tail = Expr::Call {
                        callee: Box::new(Expr::Member {
                            object: Box::new(Expr::Ident(format!("__destructure{unique}"))),
                            property: Box::new(Expr::String("slice".to_string())),
                            computed: false,
                        }),
                        args: vec![Expr::Number(rest_index as f64)],
                        line: self.line(),
                    };
                    elements.push(ArrayElement::RestPattern(
                        self.parse_binding_pattern(tail, kind)?,
                    ));
                    break;
                }
                let name = match self.advance() {
                    TokenKind::Identifier(s) => s,
                    _ => {
                        return Err(syntax(
                            "expected identifier after rest in array destructuring",
                        ))
                    }
                };
                elements.push(ArrayElement::Rest(name, rest_index));
                // A rest is the last element, with no comma after it.
                break;
            }
            // Check for nested pattern
            if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                let base = Expr::Member {
                    object: Box::new(Expr::Ident(format!("__destructure{unique}"))),
                    property: Box::new(Expr::Number(elements.len() as f64)),
                    computed: true,
                };
                let nested_stmts = self.parse_binding_pattern(base, kind)?;
                let default = if self.eat(&TokenKind::Assign) {
                    Some(self.parse_assign()?)
                } else {
                    None
                };
                elements.push(ArrayElement::Nested(nested_stmts, default));
            } else {
                let nm = match self.advance() {
                    TokenKind::Identifier(s) => s,
                    _ => {
                        return Err(syntax(format!(
                            "expected identifier in array destructuring at line {}",
                            self.line()
                        )))
                    }
                };
                self.check_binding(&nm)?;
                let default = if self.eat(&TokenKind::Assign) {
                    Some(self.parse_assign()?)
                } else {
                    None
                };
                elements.push(ArrayElement::Name(Some(nm), default));
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBracket, "']'")?;
        Ok(elements)
    }
}

/// One element of an array destructuring pattern, before it is turned into
/// statements: a binding name with an optional default, a nested pattern, or a
/// rest element and the index it starts at.
#[derive(Debug)]
enum ArrayElement {
    Name(Option<String>, Option<Expr>), // (name, default)
    Nested(Vec<Stmt>, Option<Expr>),    // (stmts, default) - for nested patterns
    Rest(String, usize),                // (name, index)
    RestPattern(Vec<Stmt>),            // rest target that is itself a pattern
}

/// The `__destructureObjN.key` (or `[keyExpr]`) expression a nested object
/// pattern destructures.
fn object_prop_base(tmp: &str, key: &str, computed_key: &Option<Expr>) -> Expr {
    match computed_key {
        Some(ke) => Expr::Member {
            object: Box::new(Expr::Ident(tmp.to_string())),
            property: Box::new(ke.clone()),
            computed: true,
        },
        None => Expr::Member {
            object: Box::new(Expr::Ident(tmp.to_string())),
            property: Box::new(Expr::String(key.to_string())),
            computed: false,
        },
    }
}

/// The statements one object pattern property binds: the nested pattern's own
/// statements, then the variable, with `??` for its default.
fn bind_object_prop(
    kind: VarKind,
    tmp: &str,
    prop: (String, Option<String>, Option<Expr>, Vec<Stmt>, Option<Expr>),
) -> Vec<Stmt> {
    let (key, varname, default, nested, computed_key) = prop;
    let mut stmts = nested;
    if let Some(varname) = varname {
        let member = match computed_key {
            Some(ke) => Expr::Member {
                object: Box::new(Expr::Ident(tmp.to_string())),
                property: Box::new(ke),
                computed: true,
            },
            None => Expr::Member {
                object: Box::new(Expr::Ident(tmp.to_string())),
                property: Box::new(Expr::String(key)),
                computed: false,
            },
        };
        let init_expr = match default {
            Some(def) => Expr::Logical {
                op: LogicalOp::Coalesce,
                left: Box::new(member),
                right: Box::new(def),
            },
            None => member,
        };
        stmts.push(Stmt::VarDecl {
            kind,
            name: varname,
            init: Some(init_expr),
        });
    }
    stmts
}

/// The statements one array pattern element binds, at index `i` of the temp
/// array.
fn array_element_stmts(
    kind: VarKind,
    tmp: &str,
    i: usize,
    elem: ArrayElement,
    line: u32,
) -> Vec<Stmt> {
    match elem {
        ArrayElement::Name(Some(nm), default) => {
            let member = Expr::Member {
                object: Box::new(Expr::Ident(tmp.to_string())),
                property: Box::new(Expr::Number(i as f64)),
                computed: true,
            };
            let init_expr = match default {
                Some(def) => Expr::Logical {
                    op: LogicalOp::Coalesce,
                    left: Box::new(member),
                    right: Box::new(def),
                },
                None => member,
            };
            vec![Stmt::VarDecl {
                kind,
                name: nm,
                init: Some(init_expr),
            }]
        }
        ArrayElement::Name(None, _) => {
            // Elided element, nothing to declare
            Vec::new()
        }
        ArrayElement::Nested(nested_stmts, _default) => {
            // For nested patterns with defaults, we'd need more complex handling
            // For now, just add the nested statements
            nested_stmts
        }
        ArrayElement::RestPattern(stmts) => stmts,
        ArrayElement::Rest(name, rest_index) => vec![Stmt::VarDecl {
            kind,
            name,
            init: Some(Expr::Call {
                callee: Box::new(Expr::Member {
                    object: Box::new(Expr::Ident(tmp.to_string())),
                    property: Box::new(Expr::String("slice".to_string())),
                    computed: false,
                }),
                args: vec![Expr::Number(rest_index as f64)],
                line,
            }),
        }],
    }
}
