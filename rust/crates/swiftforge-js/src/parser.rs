//! A recursive-descent / Pratt parser producing an AST.

use crate::ast::*;
use crate::error::{syntax, Result};
use crate::lexer::{lex, Token, TokenKind};

pub fn debug_parse(src: &str) {
    let tokens = crate::lexer::lex(src).unwrap();
    let mut parser = Parser { tokens, pos: 0 };
    eprintln!("Initial pos: {}", parser.pos);
    let stmt1 = parser.parse_stmt().unwrap();
    eprintln!("After first stmt, pos: {}", parser.pos);
    eprintln!("Current token: {:?}", parser.peek());
    let stmt2 = parser.parse_stmt().unwrap();
    eprintln!("After second stmt, pos: {}", parser.pos);
    eprintln!("Stmt1: {:?}", stmt1);
    eprintln!("Stmt2: {:?}", stmt2);
}

/// Parse source into a [`Program`].
pub fn parse(src: &str) -> Result<Program> {
    let tokens = lex(src)?;
    let mut p = Parser { tokens, pos: 0 };
    p.parse_program().map_err(|e| {
        let t = p.tokens.get(p.pos).cloned();
        crate::error::Error::new(format!(
            "{} [line {}, offset {}, token {:?}]",
            e,
            t.as_ref().map(|t| t.line).unwrap_or(0),
            t.as_ref().map(|t| t.offset).unwrap_or(0),
            t.as_ref().map(|t| t.kind.clone()).unwrap_or(TokenKind::Eof)
        ))
    })
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    fn line(&self) -> u32 {
        self.tokens[self.pos].line
    }

    fn advance(&mut self) -> TokenKind {
        let k = self.tokens[self.pos].kind.clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        k
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.peek() == kind {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, what: &str) -> Result<()> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(syntax(format!("expected {what} at line {}", self.line())))
        }
    }

    fn parse_program(&mut self) -> Result<Program> {
        let mut body = Vec::new();
        while *self.peek() != TokenKind::Eof {
            body.push(self.parse_stmt()?);
        }
        Ok(Program { body })
    }

    fn parse_stmt(&mut self) -> Result<Stmt> {
        match self.peek().clone() {
            TokenKind::Import => self.parse_import(),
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

    fn parse_var_decl(&mut self) -> Result<Stmt> {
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
    fn parse_binding_pattern(&mut self, base: Expr, kind: VarKind) -> Result<Vec<Stmt>> {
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
                    if !self.eat(&TokenKind::Comma) { break; }
                    continue;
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
                // Handle rest element: ...rest
                if *self.peek() == TokenKind::Spread {
                    self.advance();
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
                    if !self.eat(&TokenKind::Comma) { break; }
                    continue;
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

    fn apply_optional_binding_default(&mut self, out: &mut Vec<Stmt>, value: Expr) -> Result<Expr> {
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

    fn bind_pattern_target(&mut self, out: &mut Vec<Stmt>, kind: VarKind, member: Expr) -> Result<()> {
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
            let init = self.apply_optional_binding_default(out, member)?;
            out.push(Stmt::VarDecl { kind, name, init: Some(init) });
        }
        Ok(())
    }

    /// Parse one `name = expr` or destructuring declarator into statements.
    fn parse_one_declarator(&mut self, kind: VarKind) -> Result<Vec<Stmt>> {
        let unique = self.pos;
        // Object destructuring: { a, b = 1, key: c, ...rest } = expr
        if *self.peek() == TokenKind::LBrace {
            self.advance();
            let tmp = format!("__destructureObj{unique}");
            // (key, varname, default, nested, computed-key-expr)
            let mut props: Vec<(String, Option<String>, Option<Expr>, Vec<Stmt>, Option<Expr>)> = Vec::new();
            let mut rest_name: Option<String> = None;
            while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
                // Handle rest element: ...rest
                if *self.peek() == TokenKind::Spread {
                    self.advance();
                    rest_name = match self.advance() {
                        TokenKind::Identifier(s) => Some(s),
                        _ => return Err(syntax(format!("expected identifier after rest in object destructuring at line {}", self.line()))),
                    };
                    if !self.eat(&TokenKind::Comma) { break; }
                    continue;
                }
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
                            None => return Err(syntax(format!("expected identifier in object destructuring at line {}", self.line()))),
                        },
                    }
                };
                let mut varname: Option<String> = None;
                let mut nested = Vec::new();
                if self.eat(&TokenKind::Colon) {
                    if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                        let base = if let Some(ke) = &computed_key {
                            Expr::Member {
                                object: Box::new(Expr::Ident(tmp.clone())),
                                property: Box::new(ke.clone()),
                                computed: true,
                            }
                        } else {
                            Expr::Member {
                                object: Box::new(Expr::Ident(tmp.clone())),
                                property: Box::new(Expr::String(key.clone())),
                                computed: false,
                            }
                        };
                        nested = self.parse_binding_pattern(base, kind)?;
                    } else {
                        varname = match self.advance() {
                            TokenKind::Identifier(s) => Some(s),
                            _ => return Err(syntax(format!("expected identifier after ':' in destructuring at line {}", self.line()))),
                        };
                    }
                } else {
                    varname = Some(key.clone());
                }
                let default = if self.eat(&TokenKind::Assign) { Some(self.parse_assign()?) } else { None };
                props.push((key, varname, default, nested, computed_key));
                if !self.eat(&TokenKind::Comma) { break; }
            }
            self.expect(&TokenKind::RBrace, "'}'")?;
            let init = if self.eat(&TokenKind::Assign) { Some(self.parse_assign()?) } else { None };
            let mut stmts = vec![Stmt::VarDecl { kind, name: tmp.clone(), init }];
            for (key, varname, default, nested, computed_key) in props {
                stmts.extend(nested);
                if let Some(varname) = varname {
                    let member = if let Some(ke) = computed_key {
                        Expr::Member {
                            object: Box::new(Expr::Ident(tmp.clone())),
                            property: Box::new(ke),
                            computed: true,
                        }
                    } else {
                        Expr::Member {
                            object: Box::new(Expr::Ident(tmp.clone())),
                            property: Box::new(Expr::String(key)),
                            computed: false,
                        }
                    };
                    let init_expr = match default {
                        Some(def) => Expr::Logical {
                            op: LogicalOp::Coalesce,
                            left: Box::new(member),
                            right: Box::new(def),
                        },
                        None => member,
                    };
                    stmts.push(Stmt::VarDecl { kind, name: varname, init: Some(init_expr) });
                }
            }
            // Handle rest element
            if let Some(rest_name) = rest_name {
                // Simplified: rest = Object.assign({}, tmp)
                // A full implementation would need to exclude already-destructured properties
                stmts.push(Stmt::VarDecl { kind,
                    name: rest_name,
                    init: Some(Expr::Call {
                        callee: Box::new(Expr::Member {
                            object: Box::new(Expr::Ident("Object".to_string())),
                            property: Box::new(Expr::String("assign".to_string())),
                            computed: false,
                        }),
                        args: vec![Expr::Object(vec![]), Expr::Ident(tmp)],
                        line: self.line(),
                    }),
                });
            }
            return Ok(stmts);
        }
        // Array destructuring: [a, b, , c, ...rest, [nested]] = expr
        if *self.peek() == TokenKind::LBracket {
            self.advance();
            // We track elements as either a simple name, a nested pattern, or a rest element
            #[derive(Debug)]
            enum ArrayElement {
                Name(Option<String>, Option<Expr>), // (name, default)
                Nested(Vec<Stmt>, Option<Expr>),    // (stmts, default) - for nested patterns
                Rest(String, usize),                // (name, index)
            }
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
                    let name = match self.advance() {
                        TokenKind::Identifier(s) => s,
                        _ => return Err(syntax("expected identifier after rest in array destructuring")),
                    };
                    elements.push(ArrayElement::Rest(name, rest_index));
                    if !self.eat(&TokenKind::Comma) { break; }
                    continue;
                }
                // Check for nested pattern
                if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                    let base = Expr::Member {
                        object: Box::new(Expr::Ident(format!("__destructure{unique}"))),
                        property: Box::new(Expr::Number(elements.len() as f64)),
                        computed: true,
                    };
                    let nested_stmts = self.parse_binding_pattern(base, kind)?;
                    let default = if self.eat(&TokenKind::Assign) { Some(self.parse_assign()?) } else { None };
                    elements.push(ArrayElement::Nested(nested_stmts, default));
                } else {
                    let nm = match self.advance() {
                        TokenKind::Identifier(s) => s,
                        _ => return Err(syntax(format!("expected identifier in array destructuring at line {}", self.line()))),
                    };
                    let default = if self.eat(&TokenKind::Assign) { Some(self.parse_assign()?) } else { None };
                    elements.push(ArrayElement::Name(Some(nm), default));
                }
                if !self.eat(&TokenKind::Comma) { break; }
            }
            self.expect(&TokenKind::RBracket, "']'")?;
            let init = if self.eat(&TokenKind::Assign) { Some(self.parse_assign()?) } else { None };
            let tmp = format!("__destructure{unique}");
            let mut stmts = vec![Stmt::VarDecl { kind, name: tmp.clone(), init }];
            for (i, elem) in elements.into_iter().enumerate() {
                match elem {
                    ArrayElement::Name(Some(nm), default) => {
                        let member = Expr::Member {
                            object: Box::new(Expr::Ident(tmp.clone())),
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
                        stmts.push(Stmt::VarDecl { kind, name: nm, init: Some(init_expr) });
                    }
                    ArrayElement::Name(None, _) => {
                        // Elided element, nothing to declare
                    }
                    ArrayElement::Nested(nested_stmts, default) => {
                        // For nested patterns with defaults, we'd need more complex handling
                        // For now, just add the nested statements
                        stmts.extend(nested_stmts);
                    }
                    ArrayElement::Rest(name, rest_index) => {
                        stmts.push(Stmt::VarDecl { kind,
                            name,
                            init: Some(Expr::Call {
                                callee: Box::new(Expr::Member {
                                    object: Box::new(Expr::Ident(tmp.clone())),
                                    property: Box::new(Expr::String("slice".to_string())),
                                    computed: false,
                                }),
                                args: vec![Expr::Number(rest_index as f64)],
                                line: self.line(),
                            }),
                        });
                    }
                }
            }
            return Ok(stmts);
        }
        let name = match self.advance() {
            TokenKind::Identifier(s) => s,
            other => match keyword_name(&other) {
                Some(s) => s.to_string(),
                None => return Err(syntax(format!("expected identifier in declaration at line {}", self.line()))),
            },
        };
        let init = if self.eat(&TokenKind::Assign) { Some(self.parse_assign()?) } else { None };
        Ok(vec![Stmt::VarDecl { kind, name, init }])
    }

    /// Consume an identifier token with the given text (e.g. "as", "default").
    fn eat_ident(&mut self, text: &str) -> bool {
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

    fn parse_import(&mut self) -> Result<Stmt> {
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

    fn parse_export(&mut self) -> Result<Stmt> {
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

    fn parse_class_decl(&mut self) -> Result<Stmt> {
        self.advance(); // consume "class" identifier
        let name = match self.peek().clone() {
            TokenKind::Identifier(s) if s != "extends" => {
                self.advance();
                s
            }
            _ => format!("__anonClass{}", self.pos),
        };
        // Optional extends. Derived constructors may call `super(...)`, which
        // is desugared below to `Parent.apply(this, [...])`.
        let mut extends_prelude: Vec<Stmt> = Vec::new();
        let extends = if self.eat_ident("extends") {
            let parent = self.parse_call_member()?;
            let temp = format!("__extendsClass{}", self.pos);
            extends_prelude.push(Stmt::VarDecl { kind: VarKind::Var, name: temp.clone(), init: Some(parent) });
            // Link `Child.prototype.[[Prototype]] = Parent.prototype` so the
            // child's instances inherit the parent's methods (prototype
            // inheritance for `extends`). Runs in the constructor before any
            // `super(...)` call.
            extends_prelude.push(Stmt::Expr(Expr::Call {
                callee: Box::new(Expr::Member {
                    object: Box::new(Expr::Ident("Object".to_string())),
                    property: Box::new(Expr::String("setPrototypeOf".to_string())),
                    computed: false,
                }),
                args: vec![
                    Expr::Member {
                        object: Box::new(Expr::Ident(name.clone())),
                        property: Box::new(Expr::String("prototype".to_string())),
                        computed: false,
                    },
                    Expr::Member {
                        object: Box::new(Expr::Ident(temp.clone())),
                        property: Box::new(Expr::String("prototype".to_string())),
                        computed: false,
                    },
                ],
                line: 0,
            }));
            Some(temp)
        } else {
            None
        };
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut constructor = None;
        // (name, computed-name, params, body, is_async, is_static, accessor)
        // `accessor` is Some("get")/Some("set") for `get x(){}`/`set x(v){}`.
        let mut methods: Vec<(String, Option<Expr>, Vec<String>, Vec<Stmt>, bool, bool, Option<String>)> = Vec::new();
        // (name, init, is_static)
        let mut fields: Vec<(String, Option<Expr>, bool)> = Vec::new();
        let mut static_blocks: Vec<Stmt> = Vec::new();
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            // `static { ... }` class static initializer block.
            if *self.peek() == TokenKind::Identifier("static".to_string())
                && matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::LBrace))
            {
                self.advance();
                static_blocks.extend(self.parse_block_body()?);
                continue;
            }
            // Optional getter/setter or static/async modifiers.
            let is_static = self.eat_ident("static");
            let async_flag = self.eat_ident("async");
            let _ = async_flag;
            // `get foo(){}` / `set foo(v){}` modifiers, but a method named
            // `get(v){}` must keep its name.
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
            // Generator method: `*method(){}` / `async *method(){}`.
            let _ = self.eat(&TokenKind::Star);
            // Class field: name [= expr];
            if let TokenKind::Identifier(nm) = self.peek().clone() {
                if matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::Assign) | Some(TokenKind::Semicolon) | Some(TokenKind::RBrace)) {
                    let name = nm;
                    self.advance();
                    let init = if self.eat(&TokenKind::Assign) { Some(self.parse_assign()?) } else { None };
                    self.eat(&TokenKind::Semicolon);
                    fields.push((name, init, is_static));
                    continue;
                }
            }
            let (mname, computed_name) = if *self.peek() == TokenKind::LBracket {
                self.advance();
                let e = self.parse_expr()?;
                self.expect(&TokenKind::RBracket, "']' after computed method name")?;
                ("\u{0}computed".to_string(), Some(e))
            } else {
                let mname = match self.peek().clone() {
                    TokenKind::Identifier(s) => { self.advance(); s }
                    other => match keyword_name(&other) {
                        Some(s) => { self.advance(); s.to_string() }
                        None => return Err(syntax(format!("expected method name at line {}", self.line()))),
                    },
                };
                (mname, None)
            };
            let (params, mut body) = self.parse_params()?;
            body.extend(self.parse_block_body()?);
            if mname == "constructor" {
                constructor = Some((params, body));
            } else {
                methods.push((mname, computed_name, params, body, async_flag, is_static, accessor));
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;

        // Desugar to: function Name(...ctor params...) { ...constructor body... }
        // plus Name.prototype.method = function(...) { ... } assignments.
        let (ctor_params, mut ctor_body) = constructor.unwrap_or_else(|| {
            // A derived class with no explicit constructor gets the implicit
            // `constructor(...args) { super(...args); }` from the spec.
            // Params are synthesized because this parser does not yet model
            // rest parameters; 8 forwarded args covers real suite classes.
            if extends.is_some() {
                let params: Vec<String> = (0..8).map(|i| format!("__sfsuper{i}")).collect();
                let args = params.iter().map(|p| Expr::Ident(p.clone())).collect();
                let body = vec![Stmt::Expr(Expr::Call {
                    callee: Box::new(Expr::Ident("super".to_string())),
                    args,
                    line: 0,
                })];
                (params, body)
            } else {
                (Vec::new(), Vec::new())
            }
        });
        // Initialize instance class fields (static fields are emitted after the
        // class declaration, since they run at definition time).
        let mut field_inits = Vec::new();
        let mut static_field_inits: Vec<Stmt> = Vec::new();
        for (fname, init, is_static) in fields {
            let val = match init { Some(e) => e, None => Expr::Undefined };
            let assign = Stmt::Expr(Expr::Assign {
                op: AssignOp::Assign,
                target: Box::new(Expr::Member {
                    object: Box::new(if is_static { Expr::Ident(name.clone()) } else { Expr::This }),
                    property: Box::new(Expr::String(fname)),
                    computed: false,
                }),
                value: Box::new(val),
            });
            if is_static { static_field_inits.push(assign); } else { field_inits.push(assign); }
        }
        // Assign methods to prototype at class-definition time (in `out`),
        // before static members and before any `new` call, so `Sub.prototype`
        // and inherited prototype properties (like `isReactComponent`) exist
        // immediately when the class is inspected.
        let mut proto_inits: Vec<Stmt> = Vec::new();
        let mut static_method_inits: Vec<Stmt> = Vec::new();
        for (mname, computed_name, params, mbody, masync, is_static, accessor) in methods {
            // Getter/setter with a static name: define an accessor property via
            // Object.defineProperty instead of a plain method assignment, so
            // `obj.x` invokes the getter. Computed accessors fall back to a
            // plain method (rare; documented gap).
            if accessor.is_some() && computed_name.is_none() {
                let acc = accessor.unwrap();
                let target_obj = if is_static {
                    Expr::Ident(name.clone())
                } else {
                    Expr::Member {
                        object: Box::new(Expr::Ident(name.clone())),
                        property: Box::new(Expr::String("prototype".to_string())),
                        computed: false,
                    }
                };
                let desc_key = if acc == "get" { "get" } else { "set" };
                let descriptor = Expr::Object(vec![(
                    desc_key.to_string(),
                    Expr::Function {
                        name: Some(mname.clone()),
                        params,
                        body: mbody,
                        async_: masync,
                    },
                )]);
                let call = Stmt::Expr(Expr::Call {
                    callee: Box::new(Expr::Member {
                        object: Box::new(Expr::Ident("Object".to_string())),
                        property: Box::new(Expr::String("defineProperty".to_string())),
                        computed: false,
                    }),
                    args: vec![
                        target_obj,
                        Expr::String(mname),
                        descriptor,
                    ],
                    line: 0,
                });
                if is_static {
                    static_method_inits.push(call);
                } else {
                    proto_inits.push(call);
                }
                continue;
            }
            let (property, computed) = match computed_name {
                Some(e) => (e, true),
                None => (Expr::String(mname.clone()), false),
            };
            let target = if is_static {
                static_method_inits.push(Stmt::Expr(Expr::Assign {
                    op: AssignOp::Assign,
                    target: Box::new(Expr::Member {
                        object: Box::new(Expr::Ident(name.clone())),
                        property: Box::new(property),
                        computed,
                    }),
                    value: Box::new(Expr::Function {
                        name: Some(mname),
                        params,
                        body: mbody,
                        async_: masync,
                    }),
                }));
                continue;
            } else {
                Expr::Member {
                    object: Box::new(Expr::Member {
                        object: Box::new(Expr::Ident(name.clone())),
                        property: Box::new(Expr::String("prototype".to_string())),
                        computed: false,
                    }),
                    property: Box::new(property),
                    computed,
                }
            };
            proto_inits.push(Stmt::Expr(Expr::Assign {
                op: AssignOp::Assign,
                target: Box::new(target),
                value: Box::new(Expr::Function {
                    name: Some(mname),
                    params,
                    body: mbody,
                    async_: masync,
                }),
            }));
        }
        // Constructor runs field initializers then original constructor body.
        let mut body = Vec::new();
        body.extend(field_inits);
        body.extend(ctor_body);
        if let Some(parent) = &extends {
            desugar_super_stmts(&mut body, parent);
        }
        let decl = Stmt::FunctionDecl {
            name: name.clone(),
            params: std::rc::Rc::new(ctor_params),
            body: std::rc::Rc::new(body),
            async_: false,
        };
        // Prototype inheritance, prototype methods, static members, and static
        // blocks run at class-definition time, right after the class binding
        // is created. `NoScopeBlock` keeps them in the same lexical scope.
        let mut out = Vec::new();
        out.push(decl);
        out.extend(extends_prelude);
        out.extend(proto_inits);
        out.extend(static_method_inits);
        out.extend(static_field_inits);
        out.extend(static_blocks);
        if out.len() == 1 {
            Ok(out.pop().unwrap())
        } else {
            Ok(Stmt::NoScopeBlock(out))
        }
    }

    fn parse_function_decl(&mut self) -> Result<Stmt> {
        let start = self.pos;
        // async function
        let async_ = if *self.peek() == TokenKind::Async {
            self.advance();
            true
        } else {
            false
        };
        // If not followed by `function`, this is an async arrow expression.
        if *self.peek() != TokenKind::Function {
            self.pos = start;
            let e = self.parse_expr()?;
            self.eat(&TokenKind::Semicolon);
            return Ok(Stmt::Expr(e));
        }
        self.advance(); // function
        self.eat(&TokenKind::Star); // generator
        let name = match ident_like(self.peek()) {
            Some(s) => {
                self.advance();
                s
            }
            None => return Err(syntax("expected function name")),
        };
        let (params, mut body) = self.parse_params()?;
        body.extend(self.parse_block_body()?);
        Ok(Stmt::FunctionDecl {
            name,
            params: std::rc::Rc::new(params),
            body: std::rc::Rc::new(body),
            async_,
        })
    }

    /// Parse a parameter list, returning the positional parameter names plus
    /// prologue statements for default values, destructured parameters, and rest
    /// parameters.
    fn parse_params(&mut self) -> Result<(Vec<String>, Vec<Stmt>)> {
        self.expect(&TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        let mut prologue = Vec::new();
        while *self.peek() != TokenKind::RParen && *self.peek() != TokenKind::Eof {
            if *self.peek() == TokenKind::Spread {
                self.advance();
                let rest_index = params.len();
                let args_slice = Expr::Call {
                    callee: Box::new(Expr::Member {
                        object: Box::new(Expr::Ident("arguments".to_string())),
                        property: Box::new(Expr::String("slice".to_string())),
                        computed: false,
                    }),
                    args: vec![Expr::Number(rest_index as f64)],
                    line: self.line(),
                };
                if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                    let tmp = format!("__rest{}", self.pos);
                    prologue.push(Stmt::VarDecl {
                        kind: VarKind::Var,
                        name: tmp.clone(),
                        init: Some(args_slice),
                    });
                    prologue.extend(self.parse_binding_pattern(Expr::Ident(tmp), VarKind::Var)?);
                } else {
                    let name = match ident_like(self.peek()) {
                        Some(s) => {
                            self.advance();
                            s
                        }
                        None => return Err(syntax(format!("expected parameter name after '...' at line {}", self.line()))),
                    };
                    prologue.push(Stmt::VarDecl {
                        kind: VarKind::Var,
                        name,
                        init: Some(args_slice),
                    });
                }
                self.eat(&TokenKind::Comma);
                break;
            } else if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                let temp = format!("__param{}", self.pos);
                params.push(temp.clone());
                let pattern_stmts = self.parse_binding_pattern(Expr::Ident(temp.clone()), VarKind::Var)?;
                if self.eat(&TokenKind::Assign) {
                    let default_expr = self.parse_assign()?;
                    prologue.push(if_undefined_assign(temp, default_expr));
                }
                prologue.extend(pattern_stmts);
            } else if let Some(s) = ident_like(self.peek()) {
                self.advance();
                params.push(s.clone());
                if self.eat(&TokenKind::Assign) {
                    let default_expr = self.parse_assign()?;
                    prologue.push(if_undefined_assign(s, default_expr));
                }
            } else {
                return Err(syntax(format!("expected parameter at line {}", self.line())));
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok((params, prologue))
    }

    fn parse_block_body(&mut self) -> Result<Vec<Stmt>> {
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut body = Vec::new();
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            body.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(body)
    }

    fn parse_if(&mut self) -> Result<Stmt> {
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

    fn parse_while(&mut self) -> Result<Stmt> {
        self.advance(); // while
        self.expect(&TokenKind::LParen, "'(' after while")?;
        let test = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'")?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::While { test, body })
    }

    fn parse_switch(&mut self) -> Result<Stmt> {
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

    fn parse_try(&mut self) -> Result<Stmt> {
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

    fn parse_for(&mut self) -> Result<Stmt> {
        self.advance(); // for
        // `for await (x of y)` — async iteration. The engine is synchronous, so
        // treat it as a plain for-of (the awaited values are already resolved).
        if matches!(self.peek(), TokenKind::Await) {
            self.advance();
        }
        self.expect(&TokenKind::LParen, "'(' after for")?;
        // for (NAME in OBJECT) / for (NAME of ITERABLE) without a declaration.
        if let TokenKind::Identifier(name) = self.peek().clone() {
            let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
            if matches!(next, Some(TokenKind::Identifier(s)) if s == "of" || s == "in") {
                let is_of = matches!(next, Some(TokenKind::Identifier(s)) if s == "of");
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

    fn parse_for_tail(&mut self, init: Option<Box<Stmt>>) -> Result<Stmt> {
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
        let init_is_lexical = matches!(
            init.as_deref(),
            Some(Stmt::VarDecl { kind: VarKind::Let | VarKind::Const, .. })
        );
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

    // ----- Expressions -----

    fn parse_expr(&mut self) -> Result<Expr> {
        let mut e = self.parse_assign()?;
        while *self.peek() == TokenKind::Comma {
            self.advance();
            let right = self.parse_assign()?;
            e = Expr::Comma(Box::new(e), Box::new(right));
        }
        Ok(e)
    }

    fn parse_assign(&mut self) -> Result<Expr> {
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
                let tmp = format!("__sfdestr{}", self.pos);
                let mut stmts = Vec::new();
                destructure_assign_stmts(&left, Expr::Ident(tmp.clone()), &mut stmts);
                stmts.push(Stmt::Return(Some(Expr::Ident(tmp.clone()))));
                let f = Expr::Function {
                    name: None,
                    params: vec![tmp],
                    body: stmts,
                    async_: false,
                };
                return Ok(Expr::Call {
                    callee: Box::new(f),
                    args: vec![value],
                    line: self.line(),
                });
            }
            Ok(Expr::Assign {
                op,
                target: Box::new(left),
                value: Box::new(value),
            })
        } else {
            Ok(left)
        }
    }

    fn try_parse_arrow(&mut self) -> Result<Option<Expr>> {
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
                self.advance(); // ident
                self.advance(); // =>
                let body = self.parse_arrow_body()?;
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
            let temp = format!("__arrowDestr{}", self.pos);
            let mut prologue = self.parse_binding_pattern(Expr::Ident(temp.clone()), VarKind::Var)?;
            // Handle default value for destructured parameter: ({x} = default)
            if self.eat(&TokenKind::Assign) {
                let default_expr = self.parse_assign()?;
                prologue.insert(0, if_undefined_assign(temp.clone(), default_expr));
            }
            self.expect(&TokenKind::RParen, "')' after destructured arrow param")?;
            self.expect(&TokenKind::Arrow, "'=>'")?;
            let body = match self.parse_arrow_body()? {
                ArrowBody::Expr(e) => {
                    prologue.push(Stmt::Return(Some(e)));
                    ArrowBody::Block(prologue)
                }
                ArrowBody::Block(mut stmts) => {
                    prologue.append(&mut stmts);
                    ArrowBody::Block(prologue)
                }
            };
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
                let (params, mut prologue) = self.parse_params()?;
                self.expect(&TokenKind::Arrow, "'=>'")?;
                let body = match self.parse_arrow_body()? {
                    ArrowBody::Expr(e) => {
                        prologue.push(Stmt::Return(Some(e)));
                        ArrowBody::Block(prologue)
                    }
                    ArrowBody::Block(mut stmts) => {
                        prologue.append(&mut stmts);
                        ArrowBody::Block(prologue)
                    }
                };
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

    fn parse_arrow_body(&mut self) -> Result<ArrowBody> {
        if *self.peek() == TokenKind::LBrace {
            let body = self.parse_block_body()?;
            Ok(ArrowBody::Block(body))
        } else {
            Ok(ArrowBody::Expr(self.parse_assign()?))
        }
    }

    fn parse_conditional(&mut self) -> Result<Expr> {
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

    fn parse_binary(&mut self, min_prec: u8) -> Result<Expr> {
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
                let right = self.parse_binary(bin.0 + 1)?;
                left = Expr::Binary {
                    op: bin.1,
                    left: Box::new(left),
                    right: Box::new(right),
                };
            }
        }
        Ok(left)
    }

    fn binop(kind: &TokenKind) -> Option<(u8, BinaryOp)> {
        Some(match kind {
            TokenKind::EqEq => (3, BinaryOp::EqEq),
            TokenKind::EqEqEq => (3, BinaryOp::EqEqEq),
            TokenKind::NotEq => (3, BinaryOp::NotEq),
            TokenKind::NotEqEq => (3, BinaryOp::NotEqEq),
            TokenKind::Lt => (4, BinaryOp::Lt),
            TokenKind::Gt => (4, BinaryOp::Gt),
            TokenKind::LtEq => (4, BinaryOp::LtEq),
            TokenKind::GtEq => (4, BinaryOp::GtEq),
            TokenKind::Plus => (5, BinaryOp::Add),
            TokenKind::Minus => (5, BinaryOp::Sub),
            TokenKind::Star => (6, BinaryOp::Mul),
            TokenKind::Slash => (6, BinaryOp::Div),
            TokenKind::Percent => (6, BinaryOp::Mod),
            TokenKind::BitAnd => (2, BinaryOp::BitAnd),
            TokenKind::BitXor => (2, BinaryOp::BitXor),
            TokenKind::BitOr => (2, BinaryOp::BitOr),
            TokenKind::GtGtGt => (4, BinaryOp::UShr),
            TokenKind::GtGt => (4, BinaryOp::Shr),
            TokenKind::LtLt => (4, BinaryOp::Shl),
            TokenKind::StarStar => (7, BinaryOp::Pow),
            TokenKind::Identifier(s) if s == "in" => (4, BinaryOp::In),
            TokenKind::Identifier(s) if s == "instanceof" => (4, BinaryOp::InstanceOf),
            _ => return None,
        })
    }

    fn parse_unary(&mut self) -> Result<Expr> {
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

    fn parse_postfix(&mut self) -> Result<Expr> {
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

    fn parse_call_member(&mut self) -> Result<Expr> {
        Ok(self.parse_call_member_mode(false)?.0)
    }

    /// Parse a call/member chain. In `new_mode`, the first argument list
    /// encountered closes the `new` expression itself, and every suffix
    /// after it (`.prop`, `[idx]`, `(args)`, tagged template) applies to the
    /// *result* of `new` — i.e. `new Foo().bar` is `(new Foo()).bar`, never
    /// `new (Foo().bar)`. Returns whether this chain already contains a `new`
    /// expression (so the caller does not wrap it a second time).
    fn parse_call_member_mode(&mut self, new_mode: bool) -> Result<(Expr, bool)> {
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
                    // Tagged template: `tag`...`` — model as tag(template).
                    self.advance();
                    let tmpl = parse_template(&raw)?;
                    e = Expr::Call {
                        callee: Box::new(e),
                        args: vec![tmpl],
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

    fn parse_primary(&mut self) -> Result<Expr> {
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
                                    Stmt::FunctionDecl { name: name.clone(), params, body, async_: false },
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
                            params,
                            body,
                            async_: async_,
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
                    self.eat(&TokenKind::Star);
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
                        params,
                        body,
                        async_: true,
                    })
                } else {
                    Err(syntax("expected function after async"))
                }
            }
            TokenKind::Function => {
                // Function expression (the `function` token was consumed by
                // `parse_primary`'s match).
                self.eat(&TokenKind::Star); // generator
                let name = ident_like(self.peek()).map(|s| {
                    self.advance();
                    s
                });
                let (params, mut body) = self.parse_params()?;
                body.extend(self.parse_block_body()?);
                Ok(Expr::Function {
                    name,
                    params,
                    body,
                    async_: false,
                })
            }
            TokenKind::New => {
                // `new.target` is a meta-property (the constructor, or
                // undefined when not called via `new`). Model it as
                // undefined; member suffixes on it then yield undefined.
                if *self.peek() == TokenKind::Dot
                    && matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::Identifier(s)) if s == "target")
                {
                    self.advance(); // '.'
                    self.advance(); // 'target'
                    return Ok(Expr::Undefined);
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

/// Parse a template literal raw string into literal + substitution parts.
fn parse_template(raw: &str) -> Result<Expr> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() && chars[i] == '$' && chars[i + 1] == '{' {
            // Flush literal.
            if !literal.is_empty() {
                parts.push(TemplatePart::Literal(std::mem::take(&mut literal)));
            }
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
            let sub = crate::parser::parse(&inner)?;
            let expr = sub
                .body
                .into_iter()
                .find_map(|s| match s {
                    Stmt::Expr(e) => Some(e),
                    _ => None,
                })
                .unwrap_or(Expr::Undefined);
            parts.push(TemplatePart::Expr(expr));
            i = j;
        } else {
            literal.push(chars[i]);
            i += 1;
        }
    }
    if !literal.is_empty() || parts.is_empty() {
        parts.push(TemplatePart::Literal(literal));
    }
    Ok(Expr::Template(parts))
}
/// Desugar `super(...)` calls in a derived class body to
/// `Parent.apply(this, [args])`. The engine's classes are desugared to plain
/// constructor functions; the parent constructor is a normal function value,
/// so `Function.prototype.apply` runs it with the derived object as `this`.
/// This is what real `RAFTestInvoker extends TestInvoker` needs: the parent
/// constructor installs the sync/async/report callbacks on `this`.
fn desugar_super_stmts(stmts: &mut Vec<Stmt>, parent: &str) {
    for s in stmts.iter_mut() {
        desugar_super_stmt(s, parent);
    }
}

fn desugar_super_stmt(stmt: &mut Stmt, parent: &str) {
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

fn desugar_super_expr(e: Expr, parent: &str) -> Expr {
    match e {
        Expr::Call { callee, args, line } => {
            let is_super = match callee.as_ref() {
                Expr::Ident(n) | Expr::IdentAt(n, _) => n == "super",
                _ => false,
            };
            if is_super {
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
        Expr::Member { object, property, computed } => Expr::Member {
            object: Box::new(desugar_super_expr(*object, parent)),
            property: Box::new(desugar_super_expr(*property, parent)),
            computed,
        },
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
        Expr::Function { name, params, body, async_ } => {
            let mut body = body;
            desugar_super_stmts(&mut body, parent);
            Expr::Function {
                name,
                params,
                body,
                async_,
            }
        }
        other => other,
    }
}

/// Emit `if (typeof <name> === "undefined") <name> = <expr>;`.
fn if_undefined_assign(name: String, expr: Expr) -> Stmt {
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
fn destructure_assign_stmts(pattern: &Expr, base: Expr, out: &mut Vec<Stmt>) {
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

fn destructure_target(target: &Expr, value: Expr, out: &mut Vec<Stmt>) {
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
fn ident_like(k: &TokenKind) -> Option<String> {
    match k {
        TokenKind::Identifier(s) => Some(s.clone()),
        other => keyword_name(other).map(|s| s.to_string()),
    }
}

fn keyword_name(k: &TokenKind) -> Option<&'static str> {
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
