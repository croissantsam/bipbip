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

    /// The operand of a unary operator. It is a UnaryExpression, never a
    /// YieldExpression, so `void yield` in a generator is a SyntaxError.
    fn parse_unary_operand(&mut self) -> Result<Expr> {
        // `@dec class {}`: a decorated class expression. The decorator is read
        // and dropped, like the ones before a declaration.
        if *self.peek() == TokenKind::At {
            self.skip_decorators()?;
        }
        if self.yield_ctx && *self.peek() == TokenKind::Yield {
            return Err(syntax("'yield' cannot be the operand of a unary operator"));
        }
        self.parse_unary()
    }

    pub(crate) fn parse_unary(&mut self) -> Result<Expr> {
        match self.peek() {
            TokenKind::Typeof => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Typeof,
                    expr: Box::new(self.parse_unary_operand()?),
                })
            }
            TokenKind::Await if self.await_op => {
                self.advance();
                Ok(Expr::Await(Box::new(self.parse_unary_operand()?)))
            }
            // Outside async code `await` is an ordinary name, and so is
            // `yield` outside a generator and outside strict code.
            TokenKind::Await
                if self.await_reserved || self.await_ref_blocked || self.await_blocked =>
            {
                Err(syntax("'await' is a reserved word here"))
            }
            TokenKind::Await => self.parse_postfix(),
            TokenKind::Minus => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(self.parse_unary_operand()?),
                })
            }
            TokenKind::Plus => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Plus,
                    expr: Box::new(self.parse_unary_operand()?),
                })
            }
            TokenKind::Not => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(self.parse_unary_operand()?),
                })
            }
            TokenKind::BitNot => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::BitNot,
                    expr: Box::new(self.parse_unary_operand()?),
                })
            }
            TokenKind::Void => {
                self.advance();
                Ok(Expr::Unary {
                    op: UnaryOp::Void,
                    expr: Box::new(self.parse_unary_operand()?),
                })
            }
            TokenKind::Delete => {
                self.advance();
                let expr = self.parse_unary()?;
                // `delete x` on a bare name is an early error in strict code;
                // `delete x.y` stays legal.
                if self.strict {
                    if let Expr::Ident(name) | Expr::IdentAt(name, _) = &expr {
                        if super::target::is_plain_target(name) {
                            return Err(syntax(
                                "delete of an unqualified name is not allowed in strict code",
                            ));
                        }
                    }
                }
                Ok(Expr::Unary {
                    op: UnaryOp::Delete,
                    expr: Box::new(expr),
                })
            }
            TokenKind::Yield if self.yield_ctx => {
                self.advance();
                self.eat(&TokenKind::Star);
                if matches!(self.peek(), TokenKind::Semicolon | TokenKind::RParen | TokenKind::Comma | TokenKind::Eof) {
                    Ok(Expr::Yield(Box::new(Expr::Undefined)))
                } else {
                    Ok(Expr::Yield(Box::new(self.parse_assign()?)))
                }
            }
            TokenKind::Yield if self.strict => Err(syntax(
                "'yield' is a reserved word in strict code",
            )),
            TokenKind::Yield => self.parse_postfix(),
            TokenKind::PlusPlus => {
                self.advance();
                let operand = self.parse_unary()?;
                super::target::check_target(&operand, false, self.strict)?;
                Ok(Expr::Update {
                    op: UpdateOp::Inc,
                    prefix: true,
                    expr: Box::new(operand),
                })
            }
            TokenKind::MinusMinus => {
                self.advance();
                let operand = self.parse_unary()?;
                super::target::check_target(&operand, false, self.strict)?;
                Ok(Expr::Update {
                    op: UpdateOp::Dec,
                    prefix: true,
                    expr: Box::new(operand),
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
                super::target::check_target(&e, false, self.strict)?;
                self.advance();
                Ok(Expr::Update {
                    op: UpdateOp::Inc,
                    prefix: false,
                    expr: Box::new(e),
                })
            }
            TokenKind::MinusMinus => {
                super::target::check_target(&e, false, self.strict)?;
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
                    e = self.optional_call_suffix(e)?;
                }
                TokenKind::QuestionDot if matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::LBracket)) => {
                    e = self.optional_index_suffix(e)?;
                }
                TokenKind::Dot | TokenKind::QuestionDot => {
                    e = self.dot_suffix(e)?;
                }
                TokenKind::Template(raw) => {
                    e = self.tagged_template_suffix(e, raw)?;
                }
                TokenKind::LBracket => {
                    e = self.index_suffix(e)?;
                }
                TokenKind::LParen => {
                    e = self.call_suffix(e, new_mode, &mut created_new)?;
                }
                _ => break,
            }
        }
        Ok((e, created_new))
    }

    /// `?.(args)` — `e?.()` — the argument list stops at `)` or EOF, unlike a
    /// plain call, because the optional form is reached from a running chain.
    fn optional_call_suffix(&mut self, base: Expr) -> Result<Expr> {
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
        Ok(Expr::OptionalCall { callee: Box::new(base), args: argv, line: self.line() })
    }

    /// `?.[index]` — `e?.[i]`.
    fn optional_index_suffix(&mut self, base: Expr) -> Result<Expr> {
        self.advance();
        self.advance();
        let idx = self.parse_expr()?;
        self.expect(&TokenKind::RBracket, "']' after optional computed member")?;
        Ok(Expr::OptionalChain {
            object: Box::new(base),
            property: Box::new(idx),
            computed: true,
        })
    }

    /// `.name` / `?.name` — a literal member. A keyword is a legal property
    /// name here (`e.class`, `e.default`).
    fn dot_suffix(&mut self, base: Expr) -> Result<Expr> {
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
            Ok(Expr::OptionalChain {
                object: Box::new(base),
                property: Box::new(Expr::String(prop)),
                computed: false,
            })
        } else {
            Ok(Expr::Member {
                object: Box::new(base),
                property: Box::new(Expr::String(prop)),
                computed: false,
            })
        }
    }

    /// `` tag`a${x}b` `` — Tagged template: `tag`a${x}b`` is
    /// `tag(strings, x)` where `strings` is the cooked-literal array with its
    /// own `raw` array, as the spec says. lit-html refuses anything else
    /// (`strings.hasOwnProperty` of `raw` must be true). Built here from
    /// existing nodes: `Object.assign(["a", "b"], { raw: ["a", "b"] })`.
    fn tagged_template_suffix(&mut self, base: Expr, raw: String) -> Result<Expr> {
        self.advance();
        let parts = match parse_template(self, &raw)? {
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
        Ok(Expr::Call {
            callee: Box::new(base),
            args,
            line: self.line(),
        })
    }

    /// `[index]` — a computed member.
    fn index_suffix(&mut self, base: Expr) -> Result<Expr> {
        self.advance();
        let idx = self.parse_expr()?;
        self.expect(&TokenKind::RBracket, "']'")?;
        Ok(Expr::Member {
            object: Box::new(base),
            property: Box::new(idx),
            computed: true,
        })
    }

    /// `(args)`: a call, or — in `new_mode`, for the first argument list — the
    /// argument list that closes the `new` expression.
    fn call_suffix(&mut self, base: Expr, new_mode: bool, created_new: &mut bool) -> Result<Expr> {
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
        if new_mode && !*created_new {
            // This argument list belongs to `new`, not to a call.
            *created_new = true;
            Ok(Expr::New {
                callee: Box::new(base),
                args,
            })
        } else {
            Ok(Expr::Call {
                callee: Box::new(base),
                args,
                line: call_line,
            })
        }
    }

    pub(crate) fn parse_primary(&mut self) -> Result<Expr> {
        let tok = self.advance();
        match tok {
            TokenKind::Number(n) => Ok(Expr::Number(n)),
            TokenKind::BigInt(digits) => Ok(Expr::BigInt(digits)),
            TokenKind::String(s) => Ok(Expr::String(s)),
            TokenKind::Template(raw) => parse_template(self, &raw),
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
            TokenKind::Import => self.parse_import_expr(),
            TokenKind::Identifier(s) if s == "class" => self.parse_class_expr(),
            TokenKind::Identifier(s) if s == "super" => self.parse_super(),
            // A contextual keyword used as a plain name: `await` outside async
            // code and `yield` outside a generator are ordinary identifiers.
            TokenKind::Await => Ok(Expr::Ident("await".to_string())),
            TokenKind::Yield => Ok(Expr::Ident("yield".to_string())),
            // `\u0061wait` and `\u0079ield` lex as plain names: the escape
            // does not make a reserved word usable.
            TokenKind::Identifier(s)
                if (s == "await"
                    && (self.await_op
                        || self.await_reserved
                        || self.await_blocked
                        || self.await_ref_blocked))
                    || (s == "yield" && (self.yield_ctx || self.strict)) =>
            {
                Err(syntax(format!("'{s}' is a reserved word here")))
            }
            TokenKind::Identifier(s) => Ok(Expr::IdentAt(
                s,
                self.tokens
                    .get(self.pos.wrapping_sub(1))
                    .map(|t| t.offset)
                    .unwrap_or(0),
            )),
            // `from` is only a keyword inside import/export; elsewhere it is a
            // perfectly ordinary identifier (e.g. `replace(from, to, text)`).
            TokenKind::From => Ok(Expr::IdentAt(
                "from".to_string(),
                self.tokens
                    .get(self.pos.wrapping_sub(1))
                    .map(|t| t.offset)
                    .unwrap_or(0),
            )),
            TokenKind::LParen => self.parse_paren_expr(),
            TokenKind::LBracket => self.parse_array_literal(),
            TokenKind::LBrace => self.parse_object_literal(),
            TokenKind::Async => self.parse_async_function_expr(),
            TokenKind::Function => self.parse_function_expr(),
            TokenKind::New => self.parse_new_expr(),
            _other => Err(syntax(format!(
                "unexpected token at line {} peek={:?}",
                self.line(),
                self.peek()
            ))),
        }
    }

    /// `super`, which the grammar allows only as `super(...)` or as the base
    /// of a member access, and only inside a method with a home object.
    fn parse_super(&mut self) -> Result<Expr> {
        if !self.super_ctx {
            return Err(syntax("'super' is only allowed inside a method"));
        }
        match self.peek() {
            TokenKind::Dot | TokenKind::LBracket => Ok(Expr::Ident("super".to_string())),
            TokenKind::LParen => {
                if !self.super_call_ctx {
                    return Err(syntax(
                        "'super()' is only allowed in a derived class constructor",
                    ));
                }
                Ok(Expr::Ident("super".to_string()))
            }
            _ => Err(syntax(
                "'super' must be followed by an argument list or a member access",
            )),
        }
    }

    /// Dynamic import: `import(...)` or `import.meta`.
    fn parse_import_expr(&mut self) -> Result<Expr> {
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
            } else if self.eat_ident("defer") || self.eat_ident("source") {
                // `import.defer(...)` and `import.source(...)`: the deferred and
                // source-phase forms of a dynamic import. The engine has one
                // loader, so both answer the promise `import(...)` answers.
                self.expect(&TokenKind::LParen, "'(' after the import form")?;
                if *self.peek() == TokenKind::RParen {
                    return Err(syntax("a dynamic import needs a specifier"));
                }
                let mut args = Vec::new();
                while *self.peek() != TokenKind::RParen {
                    args.push(self.parse_assign()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen, "')' after the import form")?;
                Ok(Expr::Call {
                    callee: Box::new(Expr::Ident("import".to_string())),
                    args,
                    line: self.line(),
                })
            } else {
                Err(syntax("expected 'meta' after import."))
            }
        } else {
            Err(syntax("expected '(' or '.' after import"))
        }
    }

    /// A class expression: parse the declaration and wrap it in an IIFE, which
    /// is what gives the desugared constructor its own scope.
    fn parse_class_expr(&mut self) -> Result<Expr> {
        self.pos -= 1; // parse_class_decl consumes the `class` token
        match self.parse_class_decl()? {
            Stmt::FunctionDecl {
                name, params, body, ..
            } => {
                // IIFE so the desugared constructor name is actually
                // bound in a scope (method assignments reference it).
                Ok(Expr::Call {
                    callee: Box::new(Expr::Arrow {
                        params: Vec::new(),
                        body: Box::new(ArrowBody::Block(vec![
                            Stmt::FunctionDecl {
                                name: name.clone(),
                                params,
                                body,
                                async_: false,
                                generator: false,
                            },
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
            other => Ok(Expr::Object(vec![(
                "__class".to_string(),
                Expr::String(format!("{other:?}")),
            )])),
        }
    }

    /// A parenthesised expression, where commas build a sequence expression.
    fn parse_paren_expr(&mut self) -> Result<Expr> {
        let mut e = self.parse_assign()?;
        while *self.peek() == TokenKind::Comma {
            self.advance();
            let right = self.parse_assign()?;
            e = Expr::Comma(Box::new(e), Box::new(right));
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(e)
    }

    /// An array literal, with holes and spread elements.
    fn parse_array_literal(&mut self) -> Result<Expr> {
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

    /// An object literal: plain properties, spreads, shorthand properties and
    /// method/getter/setter shorthands.
    fn parse_object_literal(&mut self) -> Result<Expr> {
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
            props.push(self.parse_object_member()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(Expr::Object(props))
    }

    /// One object member, as the `(key, value)` pair the runtime reads.
    fn parse_object_member(&mut self) -> Result<(String, Expr)> {
        // Object literal modifiers: `get`/`set`, `async`, `*`, in that order.
        let mods = ObjectMemberMods {
            accessor: self.get_set_modifier(),
            is_async: self.async_method_modifier(),
            generator: self.eat(&TokenKind::Star),
        };
        // Computed key `[expr]: value` is encoded as a sentinel
        // key with `[keyExpr, value]` as its value; the runtime
        // evaluates the key expression.
        let (key, mut computed_key) = self.object_key()?;
        // Shorthand with default (destructuring only): `{ a = 1 }`.
        // Encoded as an Assign marker (target = default) so the
        // destructuring layer can apply the default.
        if computed_key.is_none() && *self.peek() == TokenKind::Assign {
            // `{ default = 1 }` binds the name, so a reserved word is an error.
            if crate::parser::desugar::is_reserved_word(&key) {
                return Err(syntax(format!("'{key}' is a reserved word")));
            }
            self.advance();
            let default = self.parse_assign()?;
            let target = Expr::Ident(key.clone());
            return Ok((
                key,
                Expr::Assign {
                    op: AssignOp::Assign,
                    target: Box::new(target),
                    value: Box::new(default),
                },
            ));
        }
        // Method shorthand: `{ f() { ... } }`.
        if *self.peek() == TokenKind::LParen {
            return self.object_method(key, computed_key, mods);
        }
        // Shorthand property: `{ trackHeight }` => key==value name.
        if *self.peek() == TokenKind::Comma || *self.peek() == TokenKind::RBrace {
            // `{ default }` is the name itself, so it must be a legal one.
            if crate::parser::desugar::is_reserved_word(&key) {
                return Err(syntax(format!("'{key}' is a reserved word")));
            }
            return Ok((key.clone(), Expr::Ident(key)));
        }
        self.expect(&TokenKind::Colon, "':' in object literal")?;
        let val = self.parse_assign()?;
        let val = if computed_key.is_some() {
            wrap_computed(val, &mut computed_key)
        } else {
            val
        };
        Ok((key, val))
    }

    /// The key of an object member, either a literal or a computed `[expr]` one
    /// carried as the `\u{0}computed` sentinel plus its expression.
    fn object_key(&mut self) -> Result<(String, Option<Expr>)> {
        if *self.peek() == TokenKind::LBracket {
            self.advance();
            let e = self.parse_expr()?;
            self.expect(&TokenKind::RBracket, "']' after computed key")?;
            return Ok(("\u{0}computed".to_string(), Some(e)));
        }
        let key = match self.advance() {
            // A private name is a class element, never an object key.
            TokenKind::Identifier(s) if s.starts_with('#') => {
                return Err(syntax("a private name is not an object key"))
            }
            TokenKind::Identifier(s) => s,
            TokenKind::String(s) => s,
            TokenKind::Number(n) => n.to_string(),
            TokenKind::BigInt(digits) => digits,
            other => match keyword_name(&other) {
                Some(s) => s.to_string(),
                None => {
                    return Err(syntax(format!(
                        "expected object key at line {}",
                        self.line()
                    )))
                }
            },
        };
        Ok((key, None))
    }

    /// `{ f() { ... } }`, `{ get x() {} }` and `{ set x(v) {} }`.
    fn object_method(
        &mut self,
        key: String,
        mut computed_key: Option<Expr>,
        mods: ObjectMemberMods,
    ) -> Result<(String, Expr)> {
        let outer_strict = self.strict;
        let saved = self.enter_function(mods.is_async, mods.generator);
        // A method has a home object: `super.x` is legal inside it.
        self.super_ctx = true;
        let (params, mut body, info) = self.parse_params()?;
        let (block, body_strict) = self.parse_body_with_directives()?;
        body.extend(block);
        self.check_params(&info, ParamKind::Unique, outer_strict, body_strict, self.pos)?;
        self.leave_function(saved);
        let k = key.clone();
        let f = Expr::Function {
            name: Some(k.clone()),
            is_method: true,
            params,
            body,
            async_: mods.is_async,
            generator: mods.generator,
        };
        // `{ get x(){} }` / `{ set x(v){} }` with a static name:
        // encode as an accessor sentinel so the runtime defines a
        // getter/setter rather than a data property. Computed
        // accessors fall back to a plain method (rare gap).
        if mods.accessor.is_some() && computed_key.is_none() {
            let acc = mods.accessor.unwrap();
            let tag = if acc == "get" { "\u{0}getter" } else { "\u{0}setter" };
            return Ok((
                tag.to_string(),
                Expr::Array(vec![Some(Expr::String(k)), Some(f)]),
            ));
        }
        let f = if computed_key.is_some() {
            wrap_computed(f, &mut computed_key)
        } else {
            f
        };
        Ok((k, f))
    }

    /// `async name(...)` in an object literal, where `async` is a modifier and
    /// not the property name itself (`{ async: 1 }`, `{ async(){} }`).
    fn async_method_modifier(&mut self) -> bool {
        if *self.peek() == TokenKind::Async
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                Some(TokenKind::Identifier(_))
                    | Some(TokenKind::String(_))
                    | Some(TokenKind::Number(_))
                    | Some(TokenKind::BigInt(_))
                    | Some(TokenKind::LBracket)
                    | Some(TokenKind::Star)
                    | Some(TokenKind::From)
                    | Some(TokenKind::Async)
            )
        {
            self.advance();
            true
        } else {
            false
        }
    }

    /// `async function(...)` expression; the `async` token is already consumed.
    fn parse_async_function_expr(&mut self) -> Result<Expr> {
        if *self.peek() != TokenKind::Function {
            return Err(syntax("expected function after async"));
        }
        self.advance();
        let generator = self.eat(&TokenKind::Star);
        let name = match self.peek() {
            TokenKind::Identifier(_) => match self.advance() {
                TokenKind::Identifier(s) => Some(s),
                _ => None,
            },
            _ => None,
        };
        if let Some(name) = &name {
            self.check_function_expression_name(name)?;
        }
        let saved = self.enter_function(true, generator);
        let outer_strict = self.strict;
        let (params, mut body, info) = self.parse_params()?;
        let (block, body_strict) = self.parse_body_with_directives()?;
        body.extend(block);
        self.check_params(&info, ParamKind::Function, outer_strict, body_strict, self.pos)?;
        self.leave_function(saved);
        Ok(Expr::Function {
            name,
            is_method: false,
            params,
            body,
            async_: true,
            generator,
        })
    }

    /// A `function(...)` expression; the `function` token is already consumed.
    fn parse_function_expr(&mut self) -> Result<Expr> {
        let generator = self.eat(&TokenKind::Star); // generator
        let name = ident_like(self.peek()).map(|s| {
            self.advance();
            s
        });
        if let Some(name) = &name {
            self.check_function_expression_name(name)?;
        }
        let saved = self.enter_function(false, generator);
        let outer_strict = self.strict;
        let (params, mut body, info) = self.parse_params()?;
        let (block, body_strict) = self.parse_body_with_directives()?;
        body.extend(block);
        self.check_params(&info, ParamKind::Function, outer_strict, body_strict, self.pos)?;
        self.leave_function(saved);
        Ok(Expr::Function {
            name,
            is_method: false,
            params,
            body,
            async_: false,
            generator,
        })
    }

    /// `new C(args)`, `new C`, and the `new.target` meta-property.
    fn parse_new_expr(&mut self) -> Result<Expr> {
        // `new import(...)` and `new import.defer(...)` are early errors: an
        // import form is a call, never a constructor.
        if *self.peek() == TokenKind::Import {
            return Err(syntax("an import form cannot follow 'new'"));
        }
        // `new.target` is a meta-property: the constructor for a `new`
        // call, undefined in a plain call. The constructor frame binds
        // it under this name; anywhere else the lookup answers
        // undefined.
        if *self.peek() == TokenKind::Dot
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                Some(TokenKind::Identifier(s)) if s == "target"
            )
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
        // `new await` is an early error in async code and in a module: the
        // operand of `new` cannot be the `await` keyword.
        if matches!(&e, Expr::Ident(name) if name == "await")
            && (self.await_op || self.await_reserved)
        {
            return Err(syntax("'await' cannot follow 'new'"));
        }
        if created {
            Ok(e)
        } else {
            Ok(Expr::New {
                callee: Box::new(e),
                args: Vec::new(),
            })
        }
    }
}

/// The modifiers that can come before an object member's key.
struct ObjectMemberMods {
    /// `Some("get")` / `Some("set")` for an accessor shorthand.
    accessor: Option<String>,
    is_async: bool,
    generator: bool,
}

/// A computed key's value is carried as `[keyExpr, value]`, so the runtime can
/// evaluate the key expression where the object is built.
fn wrap_computed(v: Expr, k: &mut Option<Expr>) -> Expr {
    Expr::Array(vec![Some(k.take().unwrap_or(Expr::Undefined)), Some(v)])
}
