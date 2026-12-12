use super::*;

impl Parser {
    pub(crate) fn parse_expr(&mut self) -> Result<Expr> {
        let mut e = self.parse_assign()?;
        while *self.peek() == TokenKind::Comma {
            self.advance();
            let right = self.parse_assign()?;
            e = Expr::Comma(Box::new(e), Box::new(right));
        }
        Ok(e)
    }

    pub(crate) fn parse_assign(&mut self) -> Result<Expr> {
        // Arrow functions: async x => ..., x => ..., (a,b) => ...
        if let Some(arrow) = self.try_parse_arrow()? {
            return Ok(arrow);
        }
        let left = self.parse_conditional()?;
        let op = match self.peek() {
            TokenKind::Assign => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::Add),
            TokenKind::MinusEq => Some(AssignOp::Sub),
            TokenKind::StarEq => Some(AssignOp::Mul),
            TokenKind::SlashEq => Some(AssignOp::Div),
            TokenKind::PercentEq => Some(AssignOp::Mod),
            TokenKind::CaretEq => Some(AssignOp::Xor),
            TokenKind::PipeEq => Some(AssignOp::BitOr),
            TokenKind::AmpEq => Some(AssignOp::BitAnd),
            TokenKind::ShlEq => Some(AssignOp::Shl),
            TokenKind::ShrEq => Some(AssignOp::Shr),
            TokenKind::UShrEq => Some(AssignOp::UShr),
            TokenKind::StarStarEq => Some(AssignOp::Pow),
            TokenKind::CoalesceEq => Some(AssignOp::Coalesce),
            TokenKind::OrEq => Some(AssignOp::Or),
            TokenKind::AndEq => Some(AssignOp::And),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            let value = self.parse_assign()?;
            // Destructuring assignment: `({ a, b: c, ...rest } = rhs)` or
            // `([a, , b] = rhs)`. Evaluate `rhs` once into a temp, assign each
            // target, and yield the temp as the expression's value.
            if op == AssignOp::Assign && matches!(left, Expr::Object(_) | Expr::Array(_)) {
                super::target::check_target(&left, true, self.strict)?;
                let tmp = format!("__sfdestr{}", self.pos);
                let mut stmts = Vec::new();
                destructure_assign_stmts(&left, Expr::Ident(tmp.clone()), &mut stmts);
                stmts.push(Stmt::Return(Some(Expr::Ident(tmp.clone()))));
                let f = Expr::Function {
                    name: None,
                    is_method: false,
                    params: vec![tmp],
                    body: stmts,
                    async_: false,
                    generator: false,
                };
                return Ok(Expr::Call {
                    callee: Box::new(f),
                    args: vec![value],
                    line: self.line(),
                });
            }
            super::target::check_target(&left, false, self.strict)?;
            Ok(Expr::Assign {
                op,
                target: Box::new(left),
                value: Box::new(value),
            })
        } else {
            Ok(left)
        }
    }

    pub(crate) fn try_parse_arrow(&mut self) -> Result<Option<Expr>> {
        let start = self.pos;
        let async_ = if *self.peek() == TokenKind::Async {
            self.advance();
            true
        } else {
            false
        };
        // Single identifier param: x =>
        if let TokenKind::Identifier(name) = self.peek().clone() {
            if matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::Arrow)) {
                let start = self.pos;
                self.advance(); // ident
                self.advance(); // =>
                let outer_strict = self.strict;
                let saved = self.enter_arrow(async_);
                let (body, body_strict) = self.parse_arrow_body()?;
                let info = ParamInfo {
                    names: vec![name.clone()],
                    simple: true,
                    duplicates: false,
                    start,
                };
                self.check_params(&info, ParamKind::Unique, outer_strict, body_strict, self.pos)?;
                self.leave_function(saved);
                return Ok(Some(Expr::Arrow {
                    params: vec![name],
                    body: Box::new(body),
                    async_,
                }));
            }
        }
        // ({ a, b }) => ... : destructured single parameter.
        // Also handles ({ a, b } = default) => ...
        if *self.peek() == TokenKind::LParen
            && matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::LBrace) | Some(TokenKind::LBracket))
            && {
                let mut depth = 0i32;
                let mut j = self.pos;
                let mut arrow = false;
                let mut has_comma_at_top = false;
                while j < self.tokens.len() {
                    match self.tokens[j].kind {
                        TokenKind::LParen | TokenKind::LBrace | TokenKind::LBracket => depth += 1,
                        TokenKind::RParen | TokenKind::RBrace | TokenKind::RBracket => {
                            depth -= 1;
                            if depth == 0 {
                                arrow = matches!(self.tokens.get(j + 1).map(|t| &t.kind), Some(TokenKind::Arrow));
                                break;
                            }
                        }
                        TokenKind::Comma if depth == 1 => {
                            has_comma_at_top = true;
                        }
                        TokenKind::Eof => break,
                        _ => {}
                    }
                    j += 1;
                }
                arrow && !has_comma_at_top
            }
        {
            self.advance(); // (
            let start = self.pos - 1;
            let temp = format!("__arrowDestr{}", self.pos);
            let mut prologue = self.parse_binding_pattern(Expr::Ident(temp.clone()), VarKind::Var)?;
            // Handle default value for destructured parameter: ({x} = default)
            if self.eat(&TokenKind::Assign) {
                let default_expr = self.parse_assign()?;
                prologue.insert(0, if_undefined_assign(temp.clone(), default_expr));
            }
            let names = bound_names(&prologue);
            let outer_strict = self.strict;
            self.expect(&TokenKind::RParen, "')' after destructured arrow param")?;
            self.expect(&TokenKind::Arrow, "'=>'")?;
            let saved = self.enter_arrow(async_);
            let (body, body_strict) = self.parse_arrow_body()?;
            let body = match body {
                ArrowBody::Expr(e) => {
                    prologue.push(Stmt::Return(Some(e)));
                    ArrowBody::Block(prologue)
                }
                ArrowBody::Block(mut stmts) => {
                    prologue.append(&mut stmts);
                    ArrowBody::Block(prologue)
                }
            };
            let info = ParamInfo {
                duplicates: has_duplicates(&names),
                names,
                // A destructured parameter is never simple.
                simple: false,
                start,
            };
            self.check_params(&info, ParamKind::Unique, outer_strict, body_strict, self.pos)?;
            self.leave_function(saved);
            return Ok(Some(Expr::Arrow {
                params: vec![temp],
                body: Box::new(body),
                async_,
            }));
        }
        // ( params ) =>
        if *self.peek() == TokenKind::LParen {
            // Look ahead to matching ')' then check for '=>'.
            let mut depth = 0;
            let mut j = self.pos;
            let mut found_arrow = false;
            while j < self.tokens.len() {
                match self.tokens[j].kind {
                    TokenKind::LParen => depth += 1,
                    TokenKind::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            found_arrow = matches!(
                                self.tokens.get(j + 1).map(|t| &t.kind),
                                Some(TokenKind::Arrow)
                            );
                            break;
                        }
                    }
                    TokenKind::Eof => break,
                    _ => {}
                }
                j += 1;
            }
            if found_arrow {
                let outer_strict = self.strict;
                let saved = self.enter_arrow(async_);
                let (params, mut prologue, info) = self.parse_params()?;
                self.expect(&TokenKind::Arrow, "'=>'")?;
                let (body, body_strict) = self.parse_arrow_body()?;
                let body = match body {
                    ArrowBody::Expr(e) => {
                        prologue.push(Stmt::Return(Some(e)));
                        ArrowBody::Block(prologue)
                    }
                    ArrowBody::Block(mut stmts) => {
                        prologue.append(&mut stmts);
                        ArrowBody::Block(prologue)
                    }
                };
                self.check_params(&info, ParamKind::Unique, outer_strict, body_strict, self.pos)?;
                self.leave_function(saved);
                return Ok(Some(Expr::Arrow {
                    params,
                    body: Box::new(body),
                    async_,
                }));
            }
        }
        // Not an arrow; rewind.
        self.pos = start;
        Ok(None)
    }

    /// An arrow body, plus whether a block body holds a Use Strict Directive.
    pub(crate) fn parse_arrow_body(&mut self) -> Result<(ArrowBody, bool)> {
        if *self.peek() == TokenKind::LBrace {
            let (body, strict) = self.parse_body_with_directives()?;
            Ok((ArrowBody::Block(body), strict))
        } else {
            Ok((ArrowBody::Expr(self.parse_assign()?), false))
        }
    }

    pub(crate) fn parse_conditional(&mut self) -> Result<Expr> {
        let test = self.parse_binary(0)?;
        if self.eat(&TokenKind::Question) {
            let consequent = self.parse_assign()?;
            self.expect(&TokenKind::Colon, "':'")?;
            let alternate = self.parse_assign()?;
            Ok(Expr::Conditional {
                test: Box::new(test),
                consequent: Box::new(consequent),
                alternate: Box::new(alternate),
            })
        } else {
            Ok(test)
        }
    }

    pub(crate) fn parse_binary(&mut self, min_prec: u8) -> Result<Expr> {
        let mut left = self.parse_unary()?;
        loop {
            // Logical operators.
            let (prec, is_logical, logical_op) = match self.peek() {
                TokenKind::And => (2u8, true, LogicalOp::And),
                TokenKind::Or => (1u8, true, LogicalOp::Or),
                TokenKind::Coalesce => (1u8, true, LogicalOp::Coalesce),
                _ => (0, false, LogicalOp::And),
            };
            let bin = if !is_logical {
                match Self::binop(self.peek()) {
                    Some((p, op)) => (p, op),
                    None => break,
                }
            } else {
                (prec, BinaryOp::Add)
            };

            if bin.0 < min_prec {
                break;
            }
            if is_logical {
                self.advance();
                let right = self.parse_binary(bin.0 + 1)?;
                left = Expr::Logical {
                    op: logical_op,
                    left: Box::new(left),
                    right: Box::new(right),
                };
            } else {
                self.advance();
                // `**` is the one right-associative binary operator:
                // `2 ** 3 ** 2` is `2 ** (3 ** 2)`.
                let next = if bin.1 == BinaryOp::Pow { bin.0 } else { bin.0 + 1 };
                let right = self.parse_binary(next)?;
                left = Expr::Binary {
                    op: bin.1,
                    left: Box::new(left),
                    right: Box::new(right),
                };
            }
        }
        Ok(left)
    }
}
