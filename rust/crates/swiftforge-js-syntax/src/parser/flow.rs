use super::*;

/// True when `stmt` declares a `let`/`const` binding, including the
/// `NoScopeBlock` that a multi-declarator declaration (`let a = 0, b = 1`)
/// becomes. A `for` init that declares lexically has to sit in a block of its
/// own, or its bindings land in the enclosing function scope and shadow a
/// parameter or variable of the same name.
fn declares_lexically(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::VarDecl { kind: VarKind::Let | VarKind::Const, .. } => true,
        Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => inner.iter().any(declares_lexically),
        _ => false,
    }
}

impl Parser {
    pub(crate) fn parse_if(&mut self) -> Result<Stmt> {
        self.advance(); // if
        self.expect(&TokenKind::LParen, "'(' after if")?;
        let test = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'")?;
        let consequent = Box::new(self.parse_stmt()?);
        let alternate = if self.eat(&TokenKind::Else) {
            Some(Box::new(self.parse_stmt()?))
        } else {
            None
        };
        Ok(Stmt::If {
            test,
            consequent,
            alternate,
        })
    }

    pub(crate) fn parse_while(&mut self) -> Result<Stmt> {
        self.advance(); // while
        self.expect(&TokenKind::LParen, "'(' after while")?;
        let test = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'")?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::While { test, body })
    }

    /// `with (expr) stmt`. Sloppy mode only (a module is strict, but the
    /// `Function` constructor's body is not).
    pub(crate) fn parse_with(&mut self) -> Result<Stmt> {
        if self.strict {
            return Err(syntax("'with' is not allowed in strict code"));
        }
        self.advance(); // with
        self.expect(&TokenKind::LParen, "'(' after with")?;
        let object = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'")?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::With { object, body })
    }

    pub(crate) fn parse_switch(&mut self) -> Result<Stmt> {
        self.advance(); // switch
        self.expect(&TokenKind::LParen, "'(' after switch")?;
        let discriminant = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'")?;
        self.expect(&TokenKind::LBrace, "'{' after switch")?;
        let mut cases: Vec<(Option<Expr>, Vec<Stmt>)> = Vec::new();
        while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
            let label = match self.advance() {
                TokenKind::Case => Some(self.parse_expr()?),
                TokenKind::Default => None,
                other => {
                    return Err(syntax(format!("expected case/default in switch, got {other:?}")))
                }
            };
            self.expect(&TokenKind::Colon, "':' after switch label")?;
            let mut body = Vec::new();
            while !matches!(self.peek(), TokenKind::Case | TokenKind::Default | TokenKind::RBrace | TokenKind::Eof) {
                body.push(self.parse_stmt()?);
            }
            cases.push((label, body));
        }
        self.expect(&TokenKind::RBrace, "'}' after switch")?;
        Ok(Stmt::Switch { discriminant, cases })
    }

    pub(crate) fn parse_try(&mut self) -> Result<Stmt> {
        self.advance(); // try (identifier)
        // try block
        self.expect(&TokenKind::LBrace, "'{' after try")?;
        let mut try_block = Vec::new();
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            try_block.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        // optional catch
        let mut catch_param = None;
        let mut catch_block = None;
        if let TokenKind::Identifier(s) = self.peek().clone() {
            if s == "catch" {
                self.advance();
                if *self.peek() == TokenKind::LParen {
                    self.advance();
                    catch_param = match self.advance() {
                        TokenKind::Identifier(s) => Some(s),
                        _ => None,
                    };
                    if let Some(name) = &catch_param {
                        self.check_binding(name)?;
                    }
                    self.expect(&TokenKind::RParen, "')'")?;
                }
                self.expect(&TokenKind::LBrace, "'{' after catch")?;
                let mut cb = Vec::new();
                while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
                    cb.push(self.parse_stmt()?);
                }
                self.expect(&TokenKind::RBrace, "'}'")?;
                catch_block = Some(cb);
            }
        }
        // optional finally
        let mut finally_block = None;
        if let TokenKind::Identifier(s) = self.peek().clone() {
            if s == "finally" {
                self.advance();
                self.expect(&TokenKind::LBrace, "'{' after finally")?;
                let mut fb = Vec::new();
                while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
                    fb.push(self.parse_stmt()?);
                }
                self.expect(&TokenKind::RBrace, "'}'")?;
                finally_block = Some(fb);
            }
        }
        Ok(Stmt::Try {
            try_block,
            catch_param,
            catch_block,
            finally_block,
        })
    }

    pub(crate) fn parse_for(&mut self) -> Result<Stmt> {
        self.advance(); // for
        // `for await (x of y)` — async iteration. The engine is synchronous, so
        // treat it as a plain for-of (the awaited values are already resolved).
        if matches!(self.peek(), TokenKind::Await) {
            if !self.await_op {
                return Err(syntax("'for await' is only allowed in async code"));
            }
            self.advance();
        }
        self.expect(&TokenKind::LParen, "'(' after for")?;
        // for (NAME in OBJECT) / for (NAME of ITERABLE) without a declaration.
        if let TokenKind::Identifier(name) = self.peek().clone() {
            let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
            if matches!(next, Some(TokenKind::Identifier(s)) if s == "of" || s == "in") {
                let is_of = matches!(next, Some(TokenKind::Identifier(s)) if s == "of");
                self.check_binding(&name)?;
                self.advance(); // name
                self.advance(); // of/in
                let iterable = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')'")?;
                let body = Box::new(self.parse_stmt()?);
                return Ok(if is_of {
                    Stmt::ForOf { var: name, kind: None, iterable, body }
                } else {
                    Stmt::ForIn { var: name, kind: None, object: iterable, body }
                });
            }
        }
        // `for ([a] of ITER)` / `for ({a} of ITER)`: a bare pattern, with no
        // declaration keyword, is always a for-of.
        if matches!(self.peek(), TokenKind::LBracket | TokenKind::LBrace) {
            let save = self.pos;
            let temp = format!("__forOfDestructure{}", self.pos);
            if let Ok(mut prelude) = self.parse_binding_pattern(Expr::Ident(temp.clone()), VarKind::Let) {
                if matches!(self.peek(), TokenKind::Identifier(s) if s == "of") {
                    self.advance(); // of
                    let iterable = self.parse_expr()?;
                    self.expect(&TokenKind::RParen, "')'")?;
                    let body = Box::new(self.parse_stmt()?);
                    prelude.push(*body);
                    return Ok(Stmt::ForOf {
                        var: temp,
                        kind: Some(VarKind::Let),
                        iterable,
                        body: Box::new(Stmt::NoScopeBlock(prelude)),
                    });
                }
            }
            self.pos = save;
        }
        // for (const/let/var [a, b] of ITER) / for (const/let/var {a, b} of ITER)
        if matches!(self.peek(), TokenKind::Let | TokenKind::Const | TokenKind::Var)
            && matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::LBracket | TokenKind::LBrace))
        {
            let save_for_destructure = self.pos;
            let var_kind = match self.advance() {
                TokenKind::Let => VarKind::Let,
                TokenKind::Const => VarKind::Const,
                _ => VarKind::Var,
            };
            let temp = format!("__forOfDestructure{}", self.pos);
            if let Ok(mut prelude) = self.parse_binding_pattern(Expr::Ident(temp.clone()), var_kind) {
                if matches!(self.peek(), TokenKind::Identifier(s) if s == "of") {
                    self.advance(); // of
                    let iterable = self.parse_expr()?;
                    self.expect(&TokenKind::RParen, "')'")?;
                    let body = Box::new(self.parse_stmt()?);
                    prelude.push(*body);
                    return Ok(Stmt::ForOf {
                        var: temp,
                        kind: Some(VarKind::Let),
                        iterable,
                        body: Box::new(Stmt::NoScopeBlock(prelude)),
                    });
                }
            }
            self.pos = save_for_destructure;
            let init = Some(Box::new(self.parse_var_decl()?));
            return self.parse_for_tail(init);
        }
        // for (const/let/var NAME of ITER) { ... }
        if matches!(self.peek(), TokenKind::Let | TokenKind::Const | TokenKind::Var) {
            let save = self.pos;
            let var_kind = match self.advance() {
                TokenKind::Let => VarKind::Let,
                TokenKind::Const => VarKind::Const,
                _ => VarKind::Var,
            };
            if let TokenKind::Identifier(name) = self.peek().clone() {
                let kw = self.tokens.get(self.pos + 1).map(|t| &t.kind);
                if matches!(kw, Some(TokenKind::Identifier(s)) if s == "of") {
                    self.advance(); // name
                    self.advance(); // of
                    let iterable = self.parse_expr()?;
                    self.expect(&TokenKind::RParen, "')'")?;
                    let body = Box::new(self.parse_stmt()?);
                    return Ok(Stmt::ForOf { var: name, kind: Some(var_kind), iterable, body });
                }
                if matches!(kw, Some(TokenKind::Identifier(s)) if s == "in") {
                    self.advance(); // name
                    self.advance(); // in
                    let object = self.parse_expr()?;
                    self.expect(&TokenKind::RParen, "')'")?;
                    let body = Box::new(self.parse_stmt()?);
                    return Ok(Stmt::ForIn { var: name, kind: Some(var_kind), object, body });
                }
            }
            self.pos = save;
        }
        // Init (declaration or expression or empty).
        let init = if *self.peek() == TokenKind::Semicolon {
            self.advance();
            None
        } else if matches!(self.peek(), TokenKind::Let | TokenKind::Const | TokenKind::Var) {
            Some(Box::new(self.parse_var_decl()?))
        } else {
            let e = self.parse_expr()?;
            self.expect(&TokenKind::Semicolon, "';' after for init")?;
            Some(Box::new(Stmt::Expr(e)))
        };
        self.parse_for_tail(init)
    }

    pub(crate) fn parse_for_tail(&mut self, init: Option<Box<Stmt>>) -> Result<Stmt> {
        // Test (optional).
        let test = if *self.peek() == TokenKind::Semicolon {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::Semicolon, "';'")?;
        // Update (optional).
        let update = if *self.peek() == TokenKind::RParen {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::RParen, "')'")?;
        let body = Box::new(self.parse_stmt()?);

        // Desugar: init; while (test) { <body>; update; }
        //
        // The body keeps its own `Block` scope, but it must sit inside a
        // `NoScopeBlock` alongside the update: `Block` propagates `Continue`
        // immediately, which would skip `i++` and make `for(;;)` spin forever.
        // `NoScopeBlock` runs the remaining statements (the update) before
        // forwarding the `Continue`, while `Break`/`Return` still short-circuit.
        let mut prefix = Vec::new();
        // A lexical (`let`/`const`) for-init must be scoped to the loop so it
        // does not leak into the enclosing function and shadow an outer binding
        // of the same name (e.g. `for (let i = 0; ...; i++) i()` where `i` is
        // also a parameter holding a function). `var`/expression inits stay
        // function-scoped, so they keep the no-scope wrapper.
        let init_is_lexical = init.as_deref().is_some_and(declares_lexically);
        if let Some(init) = init {
            prefix.push(*init);
        }
        let test_expr = test.unwrap_or(Expr::Bool(true));
        let mut loop_body = Vec::new();
        if let Some(update) = update {
            loop_body.push(Stmt::NoScopeBlock(vec![*body, Stmt::Expr(update)]));
        } else {
            loop_body.push(*body);
        }
        prefix.push(Stmt::While {
            test: test_expr,
            body: Box::new(Stmt::NoScopeBlock(loop_body)),
        });
        if init_is_lexical {
            Ok(Stmt::Block(prefix))
        } else {
            Ok(Stmt::NoScopeBlock(prefix))
        }
    }
}
