use super::*;

/// A class method collected while parsing, before the class is desugared into
/// prototype assignments. Named fields rather than a tuple: `is_async`,
/// `is_static` and `generator` are all `bool`, so threading `generator` through
/// a positional tuple made the three flags indistinguishable.
struct ClassMethod {
    name: String,
    computed: Option<Expr>,
    params: Vec<String>,
    body: Vec<Stmt>,
    is_async: bool,
    is_static: bool,
    /// `Some("get")` / `Some("set")` for `get x(){}` / `set x(v){}`.
    accessor: Option<String>,
    generator: bool,
}

impl Parser {
    pub(crate) fn parse_class_decl(&mut self) -> Result<Stmt> {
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
            // Link `Child.[[Prototype]] = Parent` so the child class inherits
            // the parent's statics (`Child.createProperty()`, the parent's
            // `static` helpers), as `class B extends A` does in a browser.
            extends_prelude.push(Stmt::Expr(Expr::Call {
                callee: Box::new(Expr::Member {
                    object: Box::new(Expr::Ident("Object".to_string())),
                    property: Box::new(Expr::String("setPrototypeOf".to_string())),
                    computed: false,
                }),
                args: vec![
                    Expr::Ident(name.clone()),
                    Expr::Ident(temp.clone()),
                ],
                line: 0,
            }));
            Some(temp)
        } else {
            None
        };
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut constructor = None;
        let mut methods: Vec<ClassMethod> = Vec::new();
        // (name, init, is_static)
        let mut fields: Vec<(String, Option<Expr>, bool)> = Vec::new();
        let mut static_blocks: Vec<Stmt> = Vec::new();
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            // `;` is an empty class element (`class A { m() {}; n() {} }`),
            // valid between methods and after the last one.
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            // `static { ... }` class static initializer block.
            if *self.peek() == TokenKind::Identifier("static".to_string())
                && matches!(self.tokens.get(self.pos + 1).map(|t| &t.kind), Some(TokenKind::LBrace))
            {
                self.advance();
                // A static block runs once at class-definition time, with the
                // class as `this` and its own lexical scope. Inlining its
                // statements would leave `this` bound to the enclosing scope and
                // leak its `let`s into the class's surrounding scope, so emit
                // `(function(){ … }).call(Name)` instead.
                let body = self.parse_block_body()?;
                static_blocks.push(Stmt::Expr(Expr::Call {
                    callee: Box::new(Expr::Member {
                        object: Box::new(Expr::Function {
                            name: None,
                            is_method: false,
                            params: Vec::new(),
                            body,
                            async_: false,
                            generator: false,
                        }),
                        property: Box::new(Expr::String("call".to_string())),
                        computed: false,
                    }),
                    args: vec![Expr::Ident(name.clone())],
                    line: 0,
                }));
                continue;
            }
            // Optional getter/setter or static/async modifiers.
            let is_static = self.eat_ident("static");
            let async_flag = self.eat_ident("async");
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
            let generator = self.eat(&TokenKind::Star);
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
                methods.push(ClassMethod {
                    name: mname,
                    computed: computed_name,
                    params,
                    body,
                    is_async: async_flag,
                    is_static,
                    accessor,
                    generator,
                });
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
        for ClassMethod {
            name: mname,
            computed: computed_name,
            params,
            body: mut mbody,
            is_async: masync,
            is_static,
            accessor,
            generator,
        } in methods
        {
            // `super.m()` / `super.p` inside an *instance* method resolve
            // against the parent prototype, not just inside the constructor.
            // Static methods are left alone: `super` there would mean the
            // parent's statics, which the desugaring does not model.
            if let Some(parent) = &extends {
                if !is_static {
                    desugar_super_stmts(&mut mbody, parent);
                }
            }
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
                        is_method: true,
                        params,
                        body: mbody,
                        async_: masync,
                        generator,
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
                        is_method: true,
                        params,
                        body: mbody,
                        async_: masync,
                        generator,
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
                    is_method: true,
                    params,
                    body: mbody,
                    async_: masync,
                    generator,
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
            generator: false,
        };
        // Prototype inheritance, prototype methods, static members, and static
        // blocks run at class-definition time, right after the class binding
        // is created. `NoScopeBlock` keeps them in the same lexical scope.
        let mut out = Vec::new();
        out.push(decl);
        // `Name.prototype.constructor === Name`, non-enumerable as the spec
        // says. Lit's decorators reach their class through it
        // (`proto.constructor.createProperty(...)`).
        out.push(Stmt::Expr(Expr::Call {
            callee: Box::new(Expr::Member {
                object: Box::new(Expr::Ident("Object".to_string())),
                property: Box::new(Expr::String("defineProperty".to_string())),
                computed: false,
            }),
            args: vec![
                Expr::Member {
                    object: Box::new(Expr::Ident(name.clone())),
                    property: Box::new(Expr::String("prototype".to_string())),
                    computed: false,
                },
                Expr::String("constructor".to_string()),
                Expr::Object(vec![
                    ("value".to_string(), Expr::Ident(name.clone())),
                    ("writable".to_string(), Expr::Bool(true)),
                    ("enumerable".to_string(), Expr::Bool(false)),
                    ("configurable".to_string(), Expr::Bool(true)),
                ]),
            ],
            line: 0,
        }));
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

    pub(crate) fn parse_function_decl(&mut self) -> Result<Stmt> {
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
        let generator = self.eat(&TokenKind::Star); // generator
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
            generator,
        })
    }

    /// Parse a parameter list, returning the positional parameter names plus
    /// prologue statements for default values, destructured parameters, and rest
    /// parameters.
    pub(crate) fn parse_params(&mut self) -> Result<(Vec<String>, Vec<Stmt>)> {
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

    pub(crate) fn parse_block_body(&mut self) -> Result<Vec<Stmt>> {
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut body = Vec::new();
        // Strict code (a module) is marked on every body it contains, so a
        // function keeps `this` undefined when it is called with no receiver.
        if self.strict {
            body.push(Stmt::Expr(Expr::String("use strict".to_string())));
        }
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            body.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(body)
    }
}
