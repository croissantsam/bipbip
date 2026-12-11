use super::*;

impl Parser {
    pub(crate) fn binop(kind: &TokenKind) -> Option<(u8, BinaryOp)> {
        // Binding power, tightest last, as the operator table gives it:
        // `\u0026` binds tighter than `^`, which binds tighter than `|`, and all
        // three sit between `&&` (2) and equality. Shifts bind tighter than the
        // relational operators. One level per operator class, so
        // `2 | 1 \u0026 r` is `2 | (1 \u0026 r)`.
        Some(match kind {
            TokenKind::BitOr => (3, BinaryOp::BitOr),
            TokenKind::BitXor => (4, BinaryOp::BitXor),
            TokenKind::BitAnd => (5, BinaryOp::BitAnd),
            TokenKind::EqEq => (6, BinaryOp::EqEq),
            TokenKind::EqEqEq => (6, BinaryOp::EqEqEq),
            TokenKind::NotEq => (6, BinaryOp::NotEq),
            TokenKind::NotEqEq => (6, BinaryOp::NotEqEq),
            TokenKind::Lt => (7, BinaryOp::Lt),
            TokenKind::Gt => (7, BinaryOp::Gt),
            TokenKind::LtEq => (7, BinaryOp::LtEq),
            TokenKind::GtEq => (7, BinaryOp::GtEq),
            TokenKind::Identifier(s) if s == "in" => (7, BinaryOp::In),
            TokenKind::Identifier(s) if s == "instanceof" => (7, BinaryOp::InstanceOf),
            TokenKind::GtGtGt => (8, BinaryOp::UShr),
            TokenKind::GtGt => (8, BinaryOp::Shr),
            TokenKind::LtLt => (8, BinaryOp::Shl),
            TokenKind::Plus => (9, BinaryOp::Add),
            TokenKind::Minus => (9, BinaryOp::Sub),
            TokenKind::Star => (10, BinaryOp::Mul),
            TokenKind::Slash => (10, BinaryOp::Div),
            TokenKind::Percent => (10, BinaryOp::Mod),
            TokenKind::StarStar => (11, BinaryOp::Pow),
            _ => return None,
        })
    }

    pub(crate) fn parse_unary(&mut self) -> Result<Expr> {
        match self.peek() {
            TokenKind::Typeof => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Typeof,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::Await => {
                self.advance();
                Ok(Expr::Await(Box::new(self.parse_unary()?)))
            }
            TokenKind::Minus => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::Plus => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Plus,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::Not => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::BitNot => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::BitNot,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::Void => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Void,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::Delete => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Delete,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::Yield => {
                self.advance();
                self.eat(&TokenKind::Star);
                if matches!(self.peek(), TokenKind::Semicolon | TokenKind::RParen | TokenKind::Comma | TokenKind::Eof) {
                    Ok(Expr::Yield(Box::new(Expr::Undefined)))
                } else {
                    Ok(Expr::Yield(Box::new(self.parse_assign()?)))
                }
            }
            TokenKind::PlusPlus => {
                self.advance();
                Ok(Expr::Update {
                    op: UpdateOp::Inc,
                    prefix: true,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            TokenKind::MinusMinus => {
                self.advance();
                Ok(Expr::Update {
                    op: UpdateOp::Dec,
                    prefix: true,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            _ => self.parse_postfix(),
        }
    }

    pub(crate) fn parse_postfix(&mut self) -> Result<Expr> {
        let e = self.parse_call_member()?;
        // postfix ++ / --
        match self.peek() {
            TokenKind::PlusPlus => {
                self.advance();
                Ok(Expr::Update {
                    op: UpdateOp::Inc,
                    prefix: false,
                    expr: Box::new(e),
                })
            }
            TokenKind::MinusMinus => {
                self.advance();
                Ok(Expr::Update {
                    op: UpdateOp::Dec,
                    prefix: false,
                    expr: Box::new(e),
                })
            }
            _ => Ok(e),
        }
    }

    pub(crate) fn parse_call_member(&mut self) -> Result<Expr> {
        Ok(self.parse_call_member_mode(false)?.0)
    }

    /// Parse a call/member chain. In `new_mode`, the first argument list
    /// encountered closes the `new` expression itself, and every suffix
    /// after it (`.prop`, `[idx]`, `(args)`, tagged template) applies to the
    /// *result* of `new` — i.e. `new Foo().bar` is `(new Foo()).bar`, never
    /// `new (Foo().bar)`. Returns whether this chain already contains a `new`
    /// expression (so the caller does not wrap it a second time).
    pub(crate) fn parse_call_member_mode(&mut self, new_mode: bool) -> Result<(Expr, bool)> {
        let mut e = self.parse_primary()?;
        let mut created_new = matches!(e, Expr::New { .. });
        loop {
            match self.peek().clone() {
                TokenKind::QuestionDot if matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::LParen)) => {
                    self.advance();
                    self.advance();
                    let mut argv = Vec::new();
                    while *self.peek() != TokenKind::RParen && *self.peek() != TokenKind::Eof {
                        if *self.peek() == TokenKind::Spread {
                            self.advance();
                            let inner = self.parse_assign()?;
                            argv.push(Expr::Spread(Box::new(inner)));
                        } else {
                            argv.push(self.parse_assign()?);
                        }
                        if !self.eat(&TokenKind::Comma) { break; }
                    }
                    self.expect(&TokenKind::RParen, "')' after optional call")?;
                    e = Expr::OptionalCall { callee: Box::new(e), args: argv, line: self.line() };
                }
                TokenKind::QuestionDot if matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::LBracket)) => {
                    self.advance();
                    self.advance();
                    let idx = self.parse_expr()?;
                    self.expect(&TokenKind::RBracket, "']' after optional computed member")?;
                    e = Expr::OptionalChain {
                        object: Box::new(e),
                        property: Box::new(idx),
                        computed: true,
                    };
                }
                TokenKind::Dot | TokenKind::QuestionDot => {
                    let is_q = matches!(self.peek(), TokenKind::QuestionDot);
                    self.advance();
                    let prop = match self.advance() {
                        TokenKind::Identifier(s) => s,
                        other => match keyword_name(&other) {
                            Some(s) => s.to_string(),
                            None => return Err(syntax(format!("expected property name after '.' at line {}", self.line()))),
                        },
                    };
                    if is_q {
                        e = Expr::OptionalChain {
                            object: Box::new(e),
                            property: Box::new(Expr::String(prop)),
                            computed: false,
                        };
                    } else {
                        e = Expr::Member {
                            object: Box::new(e),
                            property: Box::new(Expr::String(prop)),
                            computed: false,
                        };
                    };
                }
                TokenKind::Template(raw) => {
                    // Tagged template: `tag`a${x}b`` is
                    // `tag(strings, x)` where `strings` is the cooked-literal
                    // array with its own `raw` array, as the spec says.
                    // lit-html refuses anything else (`strings.hasOwnProperty`
                    // of `raw` must be true). Built here from existing nodes:
                    // `Object.assign(["a", "b"], { raw: ["a", "b"] })`.
                    self.advance();
                    let parts = match parse_template(&raw)? {
                        Expr::Template(parts) => parts,
                        other => vec![TemplatePart::Expr(other)],
                    };
                    let mut literals: Vec<Option<Expr>> = Vec::new();
                    let mut values: Vec<Expr> = Vec::new();
                    for part in parts {
                        match part {
                            TemplatePart::Literal(text) => literals.push(Some(Expr::String(text))),
                            TemplatePart::Expr(value) => values.push(value),
                        }
                    }
                    let raw_literals = literals.clone();
                    let raw_prop = Expr::Object(vec![(
                        "raw".to_string(),
                        Expr::Array(raw_literals),
                    )]);
                    let strings = Expr::Call {
                        callee: Box::new(Expr::Member {
                            object: Box::new(Expr::Ident("Object".to_string())),
                            property: Box::new(Expr::String("assign".to_string())),
                            computed: false,
                        }),
                        args: vec![Expr::Array(literals), raw_prop],
                        line: self.line(),
                    };
                    let mut args = vec![strings];
                    args.extend(values);
                    e = Expr::Call {
                        callee: Box::new(e),
                        args,
                        line: self.line(),
                    };
                }
                TokenKind::LBracket => {
                    self.advance();
                    let idx = self.parse_expr()?;
                    self.expect(&TokenKind::RBracket, "']'")?;
                    e = Expr::Member {
                        object: Box::new(e),
                        property: Box::new(idx),
                        computed: true,
                    };
                }
                TokenKind::LParen => {
                    let call_line = self.tokens.get(self.pos).map(|t| t.line).unwrap_or(0);
                    self.advance();
                    let mut args = Vec::new();
                    while *self.peek() != TokenKind::RParen {
                        if *self.peek() == TokenKind::Spread {
                            self.advance();
                            let inner = self.parse_assign()?;
                            args.push(Expr::Spread(Box::new(inner)));
                        } else {
                            args.push(self.parse_assign()?);
                        }
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RParen, "')'")?;
                    if new_mode && !created_new {
                        // This argument list belongs to `new`, not to a call.
                        created_new = true;
                        e = Expr::New {
                            callee: Box::new(e),
                            args,
                        };
                    } else {
                        e = Expr::Call {
                            callee: Box::new(e),
                            args,
                            line: call_line,
                        };
                    }
                }
                _ => break,
            }
        }
        Ok((e, created_new))
    }

    pub(crate) fn parse_primary(&mut self) -> Result<Expr> {
        let tok = self.advance();
        match tok {
            TokenKind::Number(n) => Ok(Expr::Number(n)),
            TokenKind::String(s) => Ok(Expr::String(s)),
            TokenKind::Template(raw) => parse_template(&raw),
            TokenKind::Regex(p, flags) => Ok(Expr::Object(vec![
                ("__isRegExp".to_string(), Expr::Bool(true)),
                ("source".to_string(), Expr::String(p)),
                ("flags".to_string(), Expr::String(flags)),
                ("lastIndex".to_string(), Expr::Number(0.0)),
            ])),
            TokenKind::True => Ok(Expr::Bool(true)),
            TokenKind::False => Ok(Expr::Bool(false)),
            TokenKind::NullKw => Ok(Expr::Null),
            TokenKind::Undefined => Ok(Expr::Undefined),
            TokenKind::This => Ok(Expr::This),
            TokenKind::Import => {
                // Dynamic import: import(...) or import.meta
                if self.eat(&TokenKind::LParen) {
                    let arg = self.parse_assign()?;
                    self.expect(&TokenKind::RParen, "')' after import()")?;
                    Ok(Expr::Call {
                        callee: Box::new(Expr::Ident("import".to_string())),
                        args: vec![arg],
                        line: self.line(),
                    })
                } else if self.eat(&TokenKind::Dot) {
                    // import.meta
                    if self.eat_ident("meta") {
                        Ok(Expr::Member {
                            object: Box::new(Expr::Ident("import".to_string())),
                            property: Box::new(Expr::String("meta".to_string())),
                            computed: false,
                        })
                    } else {
                        Err(syntax("expected 'meta' after import."))
                    }
                } else {
                    Err(syntax("expected '(' or '.' after import"))
                }
            }
            TokenKind::Identifier(s) if s == "class" => {
                self.pos -= 1; // parse_class_decl consumes the `class` token
                match self.parse_class_decl()? {
                    Stmt::FunctionDecl { name, params, body, .. } => {
                        // IIFE so the desugared constructor name is actually
                        // bound in a scope (method assignments reference it).
                        Ok(Expr::Call {
                            callee: Box::new(Expr::Arrow {
                                params: Vec::new(),
                                body: Box::new(ArrowBody::Block(vec![
                                    Stmt::FunctionDecl { name: name.clone(), params, body, async_: false, generator: false },
                                    Stmt::Return(Some(Expr::Ident(name))),
                                ])),
                                async_: false,
                            }),
                            args: Vec::new(),
                            line: self.line(),
                        })
                    }
                    Stmt::NoScopeBlock(mut stmts) => {
                        let name = stmts.iter().find_map(|st| match st {
                            Stmt::FunctionDecl { name, .. } => Some(name.clone()),
                            _ => None,
                        });
                        if let Some(name) = name {
                            stmts.push(Stmt::Return(Some(Expr::Ident(name))));
                            Ok(Expr::Call {
                                callee: Box::new(Expr::Arrow {
                                    params: Vec::new(),
                                    body: Box::new(ArrowBody::Block(stmts)),
                                    async_: false,
                                }),
                                args: Vec::new(),
                                line: self.line(),
                            })
                        } else {
                            Ok(Expr::Undefined)
                        }
                    }
                    other => Ok(Expr::Object(vec![("__class".to_string(), Expr::String(format!("{other:?}")))])),
                }
            }
            TokenKind::Identifier(s) => Ok(Expr::IdentAt(s, self.tokens.get(self.pos.wrapping_sub(1)).map(|t| t.offset).unwrap_or(0))),
            // `from` is only a keyword inside import/export; elsewhere it is a
            // perfectly ordinary identifier (e.g. `replace(from, to, text)`).
            TokenKind::From => Ok(Expr::IdentAt("from".to_string(), self.tokens.get(self.pos.wrapping_sub(1)).map(|t| t.offset).unwrap_or(0))),
            TokenKind::LParen => {
                let mut e = self.parse_assign()?;
                while *self.peek() == TokenKind::Comma {
                    self.advance();
                    let right = self.parse_assign()?;
                    e = Expr::Comma(Box::new(e), Box::new(right));
                }
                self.expect(&TokenKind::RParen, "')'")?;
                Ok(e)
            }
            TokenKind::LBracket => {
                let mut elems = Vec::new();
                while *self.peek() != TokenKind::RBracket {
                    if *self.peek() == TokenKind::Comma {
                        self.advance();
                        elems.push(None);
                        continue;
                    }
                    if *self.peek() == TokenKind::Spread {
                        self.advance();
                        let inner = self.parse_assign()?;
                        elems.push(Some(Expr::Spread(Box::new(inner))));
                        self.eat(&TokenKind::Comma);
                        continue;
                    }
                    elems.push(Some(self.parse_assign()?));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket, "']'")?;
                Ok(Expr::Array(elems))
            }
            TokenKind::LBrace => {
                let mut props = Vec::new();
                while *self.peek() != TokenKind::RBrace {
                    // Object spread: { ...expr }
                    if *self.peek() == TokenKind::Spread {
                        self.advance();
                        let inner = self.parse_assign()?;
                        props.push(("\u{0}spread".to_string(), inner));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        continue;
                    }
                    // Getter/setter modifiers (`get [Symbol.x](){}`).
                    let mut accessor: Option<String> = None;
                    for modifier in ["get", "set"] {
                        if *self.peek() == TokenKind::Identifier(modifier.to_string()) {
                            let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
                            let is_name = matches!(next, Some(TokenKind::Identifier(_)) | Some(TokenKind::String(_)) | Some(TokenKind::LBracket))
                                || next.and_then(keyword_name).is_some();
                            if is_name {
                                accessor = Some(modifier.to_string());
                                self.advance();
                            }
                        }
                    }
                    let async_ = if *self.peek() == TokenKind::Async
                        && matches!(
                            self.tokens.get(self.pos + 1).map(|t| &t.kind),
                            Some(TokenKind::Identifier(_)) | Some(TokenKind::String(_)) | Some(TokenKind::Number(_)) | Some(TokenKind::From) | Some(TokenKind::Async)
                        ) {
                        self.advance();
                        true
                    } else {
                        false
                    };
                    // Generator method: `{ *m(){} }`.
                    let generator = self.eat(&TokenKind::Star);
                    // Computed key `[expr]: value` is encoded as a sentinel
                    // key with `[keyExpr, value]` as its value; the runtime
                    // evaluates the key expression.
                    let mut computed_key: Option<Expr> = None;
                    let key = if *self.peek() == TokenKind::LBracket {
                        self.advance();
                        let e = self.parse_expr()?;
                        self.expect(&TokenKind::RBracket, "']' after computed key")?;
                        computed_key = Some(e);
                        "\u{0}computed".to_string()
                    } else {
                        match self.advance() {
                            TokenKind::Identifier(s) => s,
                            TokenKind::String(s) => s,
                            TokenKind::Number(n) => n.to_string(),
                            other => match keyword_name(&other) {
                                Some(s) => s.to_string(),
                                None => return Err(syntax(format!("expected object key at line {}", self.line()))),
                            },
                        }
                    };
                    let wrap_computed = |v: Expr, k: &mut Option<Expr>| Expr::Array(vec![Some(k.take().unwrap_or(Expr::Undefined)), Some(v)]);
                    // Shorthand with default (destructuring only): `{ a = 1 }`.
                    // Encoded as an Assign marker (target = default) so the
                    // destructuring layer can apply the default.
                    if computed_key.is_none() && *self.peek() == TokenKind::Assign {
                        self.advance();
                        let default = self.parse_assign()?;
                        let target = Expr::Ident(key.clone());
                        props.push((
                            key,
                            Expr::Assign {
                                op: AssignOp::Assign,
                                target: Box::new(target),
                                value: Box::new(default),
                            },
                        ));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        continue;
                    }
                    // Method shorthand: `{ f() { ... } }`.
                    if *self.peek() == TokenKind::LParen {
                        let (params, mut body) = self.parse_params()?;
                        body.extend(self.parse_block_body()?);
                        let k = key.clone();
                        let f = Expr::Function {
                            name: Some(k.clone()),
                            is_method: true,
                            params,
                            body,
                            async_: async_,
                            generator,
                        };
                        // `{ get x(){} }` / `{ set x(v){} }` with a static name:
                        // encode as an accessor sentinel so the runtime defines a
                        // getter/setter rather than a data property. Computed
                        // accessors fall back to a plain method (rare gap).
                        if accessor.is_some() && computed_key.is_none() {
                            let acc = accessor.unwrap();
                            let tag = if acc == "get" { "\u{0}getter" } else { "\u{0}setter" };
                            props.push((
                                tag.to_string(),
                                Expr::Array(vec![Some(Expr::String(k)), Some(f)]),
                            ));
                        } else {
                            let f = if computed_key.is_some() { wrap_computed(f, &mut computed_key) } else { f };
                            props.push((k, f));
                        }
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        continue;
                    }
                    // Shorthand property: `{ trackHeight }` => key==value name.
                    if *self.peek() == TokenKind::Comma || *self.peek() == TokenKind::RBrace {
                        props.push((key.clone(), Expr::Ident(key)));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        continue;
                    }
                    self.expect(&TokenKind::Colon, "':' in object literal")?;
                    let val = self.parse_assign()?;
                    let val = if computed_key.is_some() { wrap_computed(val, &mut computed_key) } else { val };
                    props.push((key, val));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBrace, "'}'")?;
                Ok(Expr::Object(props))
            }
            TokenKind::Async => {
                // async function expression (async already consumed).
                if *self.peek() == TokenKind::Function {
                    self.advance();
                    let generator = self.eat(&TokenKind::Star);
                    let name = match self.peek() {
                        TokenKind::Identifier(_) => match self.advance() {
                            TokenKind::Identifier(s) => Some(s),
                            _ => None,
                        },
                        _ => None,
                    };
                    let (params, mut body) = self.parse_params()?;
                    body.extend(self.parse_block_body()?);
                    Ok(Expr::Function {
                        name,
                        is_method: false,
                        params,
                        body,
                        async_: true,
                        generator,
                    })
                } else {
                    Err(syntax("expected function after async"))
                }
            }
            TokenKind::Function => {
                // Function expression (the `function` token was consumed by
                // `parse_primary`'s match).
                let generator = self.eat(&TokenKind::Star); // generator
                let name = ident_like(self.peek()).map(|s| {
                    self.advance();
                    s
                });
                let (params, mut body) = self.parse_params()?;
                body.extend(self.parse_block_body()?);
                Ok(Expr::Function {
                    name,
                    is_method: false,
                    params,
                    body,
                    async_: false,
                    generator,
                })
            }
            TokenKind::New => {
                // `new.target` is a meta-property: the constructor for a `new`
                // call, undefined in a plain call. The constructor frame binds
                // it under this name; anywhere else the lookup answers
                // undefined.
                if *self.peek() == TokenKind::Dot
                    && matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::Identifier(s)) if s == "target")
                {
                    self.advance(); // '.'
                    self.advance(); // 'target'
                    return Ok(Expr::Ident("new.target".to_string()));
                }
                // `new C(args).prop` must parse as `(new C(args)).prop`.
                // The callee chain is parsed in new-mode so that only the
                // first argument list closes the `new`; later suffixes bind
                // to the result. If no argument list was given (`new C`),
                // wrap the callee here.
                let (e, created) = self.parse_call_member_mode(true)?;
                if created {
                    Ok(e)
                } else {
                    Ok(Expr::New {
                        callee: Box::new(e),
                        args: Vec::new(),
                    })
                }
            }
            _other => Err(syntax(format!(
                "unexpected token at line {} peek={:?}",
                self.line(),
                self.peek()
            ))),
        }
    }
}
