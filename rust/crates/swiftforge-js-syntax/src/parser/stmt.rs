use super::*;

impl Parser {
    pub(crate) fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    pub(crate) fn line(&self) -> u32 {
        self.tokens[self.pos].line
    }

    pub(crate) fn advance(&mut self) -> TokenKind {
        let k = self.tokens[self.pos].kind.clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        k
    }

    pub(crate) fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.peek() == kind {
            self.advance();
            true
        } else {
            false
        }
    }

    pub(crate) fn expect(&mut self, kind: &TokenKind, what: &str) -> Result<()> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(syntax(format!("expected {what} at line {}", self.line())))
        }
    }

    pub(crate) fn parse_program(&mut self) -> Result<Program> {
        let mut body = Vec::new();
        let mut directives = true;
        while *self.peek() != TokenKind::Eof {
            let before = self.pos;
            let stmt = self.parse_stmt()?;
            if directives {
                match self.directive_text(before, &stmt) {
                    Some(text) => {
                        // A program-level `"use strict"` makes the whole
                        // script strict, functions it declares included.
                        if text == "use strict" {
                            self.strict = true;
                        }
                    }
                    None => directives = false,
                }
            }
            body.push(stmt);
        }
        if self.strict {
            self.reject_legacy_octal(0, self.tokens.len())?;
        }
        Ok(Program { body })
    }

    pub(crate) fn parse_stmt(&mut self) -> Result<Stmt> {
        match self.peek().clone() {
            // A decorated class: `@dec class C {}` and `@dec export class C {}`.
            TokenKind::At => {
                self.skip_decorators()?;
                self.parse_stmt()
            }
            TokenKind::Import => match self.tokens.get(self.pos + 1).map(|t| &t.kind) {
                // `import(...)` and `import.meta` are expressions, not declarations.
                Some(TokenKind::LParen | TokenKind::Dot) => {
                    let e = self.parse_expr()?;
                    self.eat(&TokenKind::Semicolon);
                    Ok(Stmt::Expr(e))
                }
                _ => self.parse_import(),
            },
            TokenKind::Export => self.parse_export(),
            TokenKind::Let | TokenKind::Const | TokenKind::Var => self.parse_var_decl(),
            TokenKind::Function => self.parse_function_decl(),
            TokenKind::Async => self.parse_function_decl(),
            TokenKind::Identifier(s) if s == "class" => self.parse_class_decl(),
            TokenKind::Return => {
                self.advance();
                if matches!(self.peek(), TokenKind::Semicolon | TokenKind::Eof | TokenKind::RBrace) {
                    self.eat(&TokenKind::Semicolon);
                    Ok(Stmt::Return(None))
                } else {
                    let e = self.parse_expr()?;
                    self.eat(&TokenKind::Semicolon);
                    Ok(Stmt::Return(Some(e)))
                }
            }
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::Do => {
                self.advance();
                let body = Box::new(self.parse_stmt()?);
                self.expect(&TokenKind::While, "'while' after do")?;
                self.expect(&TokenKind::LParen, "'(' after while")?;
                let test = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')'")?;
                self.eat(&TokenKind::Semicolon);
                Ok(Stmt::DoWhile { body, test })
            }
            TokenKind::Switch => self.parse_switch(),
            TokenKind::Identifier(s) if s == "try" => self.parse_try(),
            TokenKind::Identifier(s)
                if s == "with"
                    && matches!(
                        self.tokens.get(self.pos + 1).map(|t| &t.kind),
                        Some(TokenKind::LParen)
                    ) =>
            {
                self.parse_with()
            }
            TokenKind::For => self.parse_for(),
            TokenKind::Throw => {
                self.advance();
                let e = self.parse_expr()?;
                self.eat(&TokenKind::Semicolon);
                Ok(Stmt::Throw(e))
            }
            TokenKind::Break => {
                self.advance();
                let label = match self.peek().clone() {
                    TokenKind::Identifier(s) => { self.advance(); Some(s) }
                    _ => None,
                };
                self.eat(&TokenKind::Semicolon);
                Ok(Stmt::Break(label))
            }
            TokenKind::Continue => {
                self.advance();
                let label = match self.peek().clone() {
                    TokenKind::Identifier(s) => { self.advance(); Some(s) }
                    _ => None,
                };
                self.eat(&TokenKind::Semicolon);
                Ok(Stmt::Continue(label))
            }
            TokenKind::LBrace => {
                self.advance();
                let mut body = Vec::new();
                while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
                    body.push(self.parse_stmt()?);
                }
                self.expect(&TokenKind::RBrace, "'}'")?;
                Ok(Stmt::Block(body))
            }
            TokenKind::Semicolon => {
                self.advance();
                Ok(Stmt::Empty)
            }
            TokenKind::Identifier(_) if matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::Colon)) => {
                // Labeled statement `label: stmt`. The label is preserved so
                // `break label` / `continue label` target this statement.
                let label = match self.peek().clone() {
                    TokenKind::Identifier(s) => s,
                    _ => unreachable!(),
                };
                // A label is not a binding, but a reserved word stays reserved
                // in it: `\u0061wait:` is an error inside async code.
                if label == "await"
                    && (self.await_op
                        || self.await_reserved
                        || self.await_blocked
                        || self.await_ref_blocked)
                {
                    return Err(syntax("'await' is not a valid label here"));
                }
                if label == "yield" && (self.yield_ctx || self.strict) {
                    return Err(syntax("'yield' is not a valid label here"));
                }
                self.advance();
                self.advance();
                let inner = self.parse_stmt()?;
                Ok(Stmt::Labeled(label, Box::new(inner)))
            }
            _ => {
                let e = self.parse_expr()?;
                self.eat(&TokenKind::Semicolon);
                Ok(Stmt::Expr(e))
            }
        }
    }

    pub(crate) fn parse_var_decl(&mut self) -> Result<Stmt> {
        let kind = match self.peek() {
            TokenKind::Let => VarKind::Let,
            TokenKind::Const => VarKind::Const,
            _ => VarKind::Var,
        };
        self.advance(); // let/const/var
        let mut stmts = Vec::new();
        loop {
            stmts.extend(self.parse_one_declarator(kind)?);
            if !self.eat(&TokenKind::Comma) { break; }
        }
        self.eat(&TokenKind::Semicolon);
        if stmts.len() == 1 { Ok(stmts.remove(0)) } else { Ok(Stmt::NoScopeBlock(stmts)) }
    }

    /// Parse a nested `{...}` / `[...]` binding pattern relative to `base`.
    pub(crate) fn parse_binding_pattern(&mut self, base: Expr, kind: VarKind) -> Result<Vec<Stmt>> {
        let mut out = Vec::new();
        // Ensure `base` is evaluated once if it is not already a plain identifier.
        let base_ident = match base {
            Expr::Ident(_) => base,
            other => {
                let tmp = format!("__bindBase{}", self.pos);
                out.push(Stmt::VarDecl {
                    kind: VarKind::Let,
                    name: tmp.clone(),
                    init: Some(other),
                });
                Expr::Ident(tmp)
            }
        };
        if *self.peek() == TokenKind::LBrace {
            self.advance();
            while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                // Handle rest element: ...rest
                if *self.peek() == TokenKind::Spread {
                    self.advance();
                    let name = match ident_like(&self.advance()) {
                        Some(s) => s,
                        None => return Err(syntax("expected identifier after rest in object destructuring")),
                    };
                    // For rest in object destructuring, we use Object.assign to collect remaining properties
                    // This is a simplified desugaring: rest = Object.assign({}, base)
                    // In a real implementation, we'd need to exclude already-destructured properties
                    out.push(Stmt::VarDecl {
                        kind,
                        name,
                        init: Some(Expr::Call {
                            callee: Box::new(Expr::Member {
                                object: Box::new(Expr::Ident("Object".to_string())),
                                property: Box::new(Expr::String("assign".to_string())),
                                computed: false,
                            }),
                            args: vec![Expr::Object(vec![]), base_ident.clone()],
                            line: self.line(),
                        }),
                    });
                    // A rest is the last element, with no comma after it.
                    break;
                }
                let (member, default_key_name) = if *self.peek() == TokenKind::LBracket {
                    self.advance();
                    let key_expr = self.parse_expr()?;
                    self.expect(&TokenKind::RBracket, "']' after computed key in binding pattern")?;
                    self.expect(&TokenKind::Colon, "':' after computed key in binding pattern")?;
                    let member = Expr::Member {
                        object: Box::new(base_ident.clone()),
                        property: Box::new(key_expr),
                        computed: true,
                    };
                    (member, None)
                } else {
                    let key = match self.advance() {
                        TokenKind::Identifier(s) => s,
                        TokenKind::String(s) => s,
                        TokenKind::Number(n) => n.to_string(),
                        TokenKind::BigInt(digits) => digits,
                        other => match keyword_name(&other) {
                            Some(s) => s.to_string(),
                            None => return Err(syntax("expected key in binding pattern")),
                        },
                    };
                    let member = Expr::Member {
                        object: Box::new(base_ident.clone()),
                        property: Box::new(Expr::String(key.clone())),
                        computed: false,
                    };
                    (member, Some(key))
                };
                if default_key_name.is_none() || self.eat(&TokenKind::Colon) {
                    self.bind_pattern_target(&mut out, kind, member)?;
                } else {
                    let name = default_key_name.unwrap();
                    self.check_binding(&name)?;
                    let init = self.apply_optional_binding_default(&mut out, member)?;
                    out.push(Stmt::VarDecl { kind, name, init: Some(init) });
                }
                if !self.eat(&TokenKind::Comma) { break; }
            }
            self.expect(&TokenKind::RBrace, "'}'")?;
        } else if *self.peek() == TokenKind::LBracket {
            self.advance();
            let mut i = 0usize;
            while !matches!(self.peek(), TokenKind::RBracket | TokenKind::Eof) {
                if *self.peek() == TokenKind::Comma {
                    self.advance(); i += 1; continue;
                }
                // Handle rest element: ...rest, whose target may itself be a
                // nested pattern (`[...[a]] = …`).
                if *self.peek() == TokenKind::Spread {
                    self.advance();
                    if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                        let tail = Expr::Call {
                            callee: Box::new(Expr::Member {
                                object: Box::new(base_ident.clone()),
                                property: Box::new(Expr::String("slice".to_string())),
                                computed: false,
                            }),
                            args: vec![Expr::Number(i as f64)],
                            line: self.line(),
                        };
                        out.extend(self.parse_binding_pattern(tail, kind)?);
                        break;
                    }
                    let name = match ident_like(&self.advance()) {
                        Some(s) => s,
                        None => return Err(syntax("expected identifier after rest in array destructuring")),
                    };
                    out.push(Stmt::VarDecl {
                        kind,
                        name,
                        init: Some(Expr::Call {
                            callee: Box::new(Expr::Member {
                                object: Box::new(base_ident.clone()),
                                property: Box::new(Expr::String("slice".to_string())),
                                computed: false,
                            }),
                            args: vec![Expr::Number(i as f64)],
                            line: self.line(),
                        }),
                    });
                    // A rest is the last element, with no comma after it.
                    break;
                }
                let member = Expr::Member {
                    object: Box::new(base_ident.clone()),
                    property: Box::new(Expr::Number(i as f64)),
                    computed: true,
                };
                self.bind_pattern_target(&mut out, kind, member)?;
                if !self.eat(&TokenKind::Comma) { break; }
                i += 1;
            }
            self.expect(&TokenKind::RBracket, "']'")?;
        }
        Ok(out)
    }

    pub(crate) fn apply_optional_binding_default(&mut self, out: &mut Vec<Stmt>, value: Expr) -> Result<Expr> {
        if !self.eat(&TokenKind::Assign) {
            return Ok(value);
        }
        let default_expr = self.parse_assign()?;
        let tmp = format!("__bindVal{}", self.pos);
        out.push(Stmt::VarDecl {
            kind: VarKind::Let,
            name: tmp.clone(),
            init: Some(value),
        });
        Ok(Expr::Conditional {
            test: Box::new(Expr::Binary {
                op: BinaryOp::EqEqEq,
                left: Box::new(Expr::Ident(tmp.clone())),
                right: Box::new(Expr::Undefined),
            }),
            consequent: Box::new(default_expr),
            alternate: Box::new(Expr::Ident(tmp)),
        })
    }

    pub(crate) fn bind_pattern_target(&mut self, out: &mut Vec<Stmt>, kind: VarKind, member: Expr) -> Result<()> {
        if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
            let nested_tmp = format!("__bindNested{}", self.pos);
            let nested_stmts = self.parse_binding_pattern(Expr::Ident(nested_tmp.clone()), kind)?;
            let init = self.apply_optional_binding_default(out, member)?;
            out.push(Stmt::VarDecl {
                kind: VarKind::Let,
                name: nested_tmp,
                init: Some(init),
            });
            out.extend(nested_stmts);
        } else {
            let name = match ident_like(&self.advance()) {
                Some(s) => s,
                None => return Err(syntax("expected name in binding pattern")),
            };
            self.check_binding(&name)?;
            let init = self.apply_optional_binding_default(out, member)?;
            out.push(Stmt::VarDecl { kind, name, init: Some(init) });
        }
        Ok(())
    }

    /// A `get`/`set` modifier before a member name, when the next token really
    /// is a name (`get x(){}`, `{ get [Symbol.x](){} }`) and the method is not
    /// itself called `get` (`get(){}`).
    pub(crate) fn get_set_modifier(&mut self) -> Option<String> {
        let mut accessor: Option<String> = None;
        for modifier in ["get", "set"] {
            if *self.peek() == TokenKind::Identifier(modifier.to_string()) {
                let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
                let is_name = matches!(
                    next,
                    Some(TokenKind::Identifier(_))
                        | Some(TokenKind::String(_))
                        | Some(TokenKind::LBracket)
                        | Some(TokenKind::Number(_))
                        | Some(TokenKind::BigInt(_))
                ) || next.and_then(keyword_name).is_some();
                if is_name {
                    accessor = Some(modifier.to_string());
                    self.advance();
                }
            }
        }
        accessor
    }

    /// Consume an identifier token with the given text (e.g. "as", "default").
    pub(crate) fn eat_ident(&mut self, text: &str) -> bool {
        match (text, self.peek()) {
            ("async", TokenKind::Async) => {
                self.advance();
                true
            }
            (_, TokenKind::Identifier(s)) if s == text => {
                self.advance();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn parse_import(&mut self) -> Result<Stmt> {
        self.advance(); // import
        // Side-effect only: import 'spec'
        if let TokenKind::String(spec) = self.peek().clone() {
            self.advance();
            self.eat(&TokenKind::Semicolon);
            return Ok(Stmt::Import {
                spec,
                bindings: ImportBindings::None,
            });
        }
        let bindings = if self.eat(&TokenKind::Star) {
            self.eat_ident("as");
            let ns = match self.advance() {
                TokenKind::Identifier(s) => s,
                _ => return Err(syntax("expected namespace name")),
            };
            ImportBindings::Namespace(ns)
        } else if *self.peek() == TokenKind::LBrace {
            self.advance();
            let mut named = Vec::new();
            while *self.peek() != TokenKind::RBrace {
                let imported = match self.advance() {
                    TokenKind::Identifier(s) => s,
                    _ => return Err(syntax("expected import name")),
                };
                let local = if self.eat_ident("as") {
                    match self.advance() {
                        TokenKind::Identifier(s) => s,
                        _ => return Err(syntax("expected local name")),
                    }
                } else {
                    imported.clone()
                };
                named.push((imported, local));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBrace, "'}'")?;
            ImportBindings::Named(named)
        } else {
            let default_name = match self.advance() {
                TokenKind::Identifier(s) => s,
                _ => return Err(syntax("expected import binding")),
            };
            ImportBindings::Default(default_name)
        };
        self.expect(&TokenKind::From, "'from'")?;
        let spec = match self.advance() {
            TokenKind::String(s) => s,
            _ => return Err(syntax("expected module specifier string")),
        };
        self.eat(&TokenKind::Semicolon);
        Ok(Stmt::Import { spec, bindings })
    }

    pub(crate) fn parse_export(&mut self) -> Result<Stmt> {
        self.advance(); // export
        // export default <expr>
        if *self.peek() == TokenKind::Default
            || matches!(self.peek(), TokenKind::Identifier(s) if s == "default") {
            self.advance();
            let e = self.parse_assign()?;
            self.eat(&TokenKind::Semicolon);
            return Ok(Stmt::Export(ExportKind::Default(e)));
        }
        // export { a, b as c }
        if *self.peek() == TokenKind::LBrace {
            self.advance();
            let mut named = Vec::new();
            while *self.peek() != TokenKind::RBrace {
                let local_off = self.tokens.get(self.pos).map(|t| t.offset).unwrap_or(0);
                let local = match self.advance() {
                    TokenKind::Identifier(s) => s,
                    _ => return Err(syntax("expected export name")),
                };
                let (exported, exp_off) = if self.eat_ident("as") {
                    let o = self.tokens.get(self.pos).map(|t| t.offset).unwrap_or(0);
                    match self.advance() {
                        TokenKind::Identifier(s) => (s, o),
                        _ => return Err(syntax("expected exported name")),
                    }
                } else {
                    (local.clone(), local_off)
                };
                named.push((local, exported, exp_off));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBrace, "'}'")?;
            self.eat(&TokenKind::Semicolon);
            return Ok(Stmt::Export(ExportKind::Named(named)));
        }
        // export function/let/const/var
        let decl = self.parse_stmt()?;
        Ok(Stmt::Export(ExportKind::Decl(Box::new(decl))))
    }
}
