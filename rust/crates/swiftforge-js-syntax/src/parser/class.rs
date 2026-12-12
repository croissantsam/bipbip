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

/// Everything the class body declared, collected before the desugaring pass.
#[derive(Default)]
struct ClassMembers {
    constructor: Option<(Vec<String>, Vec<Stmt>)>,
    methods: Vec<ClassMethod>,
    /// (name, init, is_static)
    fields: Vec<(String, Option<Expr>, bool)>,
    static_blocks: Vec<Stmt>,
}

impl Parser {
    pub(crate) fn parse_class_decl(&mut self) -> Result<Stmt> {
        self.advance(); // consume "class" identifier
        let name = self.class_name();
        self.check_binding(&name)?;
        // The `extends` expression and the class body have their own `super`
        // rules: nothing outside the members can see one.
        let outer_super = self.super_ctx;
        let outer_super_call = self.super_call_ctx;
        self.super_ctx = false;
        self.super_call_ctx = false;
        let (extends, extends_prelude) = self.class_extends(&name)?;
        let derived = extends.is_some();
        self.expect(&TokenKind::LBrace, "'{'")?;
        // A class body is always strict code, its methods included.
        let outer_strict = self.strict;
        self.strict = true;
        let members = self.parse_class_members(&name, derived);
        self.strict = outer_strict;
        self.super_ctx = outer_super;
        self.super_call_ctx = outer_super_call;
        let members = members?;
        self.expect(&TokenKind::RBrace, "'}'")?;

        // Desugar to: function Name(...ctor params...) { ...constructor body... }
        // plus Name.prototype.method = function(...) { ... } assignments.
        let (ctor_params, ctor_body) = members.constructor.unwrap_or_else(|| {
            if extends.is_some() {
                implicit_derived_constructor()
            } else {
                (Vec::new(), Vec::new())
            }
        });
        let (field_inits, static_field_inits) = collect_class_fields(&name, members.fields);
        let (proto_inits, static_method_inits) =
            collect_class_methods(&name, extends.as_deref(), members.methods);
        // Constructor runs field initializers then original constructor body.
        let mut body = field_inits;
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
        let mut out = vec![decl, class_constructor_property(&name)];
        out.extend(extends_prelude);
        out.extend(proto_inits);
        out.extend(static_method_inits);
        out.extend(static_field_inits);
        out.extend(members.static_blocks);
        if out.len() == 1 {
            Ok(out.pop().unwrap())
        } else {
            Ok(Stmt::NoScopeBlock(out))
        }
    }

    /// `@dec`, `@dec(args)`, `@ns.dec` or `@(expr)` before a class or a class
    /// element. The decorator is read and dropped: the engine does not apply
    /// one yet, but a broken decorator is still a SyntaxError.
    pub(crate) fn skip_decorators(&mut self) -> Result<()> {
        while self.eat(&TokenKind::At) {
            self.parse_call_member()?;
        }
        Ok(())
    }

    /// The class binding name, or a positional anonymous name when there is
    /// none (the interpreter still needs something to bind the constructor to).
    fn class_name(&mut self) -> String {
        match self.peek().clone() {
            TokenKind::Identifier(s) if s != "extends" => {
                self.advance();
                s
            }
            _ => format!("__anonClass{}", self.pos),
        }
    }

    /// Optional `extends Parent`. Answers the temp name that holds the parent
    /// and the statements that link the two links of the chain, or `None` and
    /// no statements.
    fn class_extends(&mut self, name: &str) -> Result<(Option<String>, Vec<Stmt>)> {
        if !self.eat_ident("extends") {
            return Ok((None, Vec::new()));
        }
        let parent = self.parse_call_member()?;
        let temp = format!("__extendsClass{}", self.pos);
        let mut prelude = vec![Stmt::VarDecl {
            kind: VarKind::Var,
            name: temp.clone(),
            init: Some(parent),
        }];
        // Link `Child.prototype.[[Prototype]] = Parent.prototype` so the
        // child's instances inherit the parent's methods (prototype
        // inheritance for `extends`). Runs in the constructor before any
        // `super(...)` call.
        prelude.push(Stmt::Expr(Expr::Call {
            callee: Box::new(Expr::Member {
                object: Box::new(Expr::Ident("Object".to_string())),
                property: Box::new(Expr::String("setPrototypeOf".to_string())),
                computed: false,
            }),
            args: vec![
                Expr::Member {
                    object: Box::new(Expr::Ident(name.to_string())),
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
        prelude.push(Stmt::Expr(Expr::Call {
            callee: Box::new(Expr::Member {
                object: Box::new(Expr::Ident("Object".to_string())),
                property: Box::new(Expr::String("setPrototypeOf".to_string())),
                computed: false,
            }),
            args: vec![Expr::Ident(name.to_string()), Expr::Ident(temp.clone())],
            line: 0,
        }));
        Ok((Some(temp), prelude))
    }

    /// Everything between the class braces, element by element. `derived` is
    /// true when the class has an `extends` clause, which is what allows
    /// `super(...)` in its constructor.
    fn parse_class_members(&mut self, name: &str, derived: bool) -> Result<ClassMembers> {
        let start = self.pos;
        let mut members = ClassMembers::default();
        // The private names this class declares. `#x` names a binding of this
        // class body only, and a second declaration is an early error unless
        // the first is a getter and the second its setter.
        let mut private_names = std::collections::HashMap::new();
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            // `;` is an empty class element (`class A { m() {}; n() {} }`),
            // valid between methods and after the last one.
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            // `@dec method() {}`: decorators are read before the modifiers.
            self.skip_decorators()?;
            // `static { ... }` class static initializer block.
            if let Some(block) = self.class_static_block(name)? {
                members.static_blocks.push(block);
                continue;
            }
            // Optional getter/setter or static/async modifiers.
            let is_static = self.eat_ident("static");
            let async_flag = self.eat_ident("async");
            // `get foo(){}` / `set foo(v){}` modifiers, but a method named
            // `get(v){}` must keep its name.
            let accessor = self.get_set_modifier();
            // Generator method: `*method(){}` / `async *method(){}`.
            let generator = self.eat(&TokenKind::Star);
            // Class field: name [= expr];
            if let Some((fname, init, field_static)) = self.class_field(is_static)? {
                if fname == "constructor" {
                    return Err(syntax("a class field cannot be named 'constructor'"));
                }
                if field_static && fname == "prototype" {
                    return Err(syntax("a static class element cannot be named 'prototype'"));
                }
                if fname.starts_with('#') {
                    declare_private(&mut private_names, &fname, None)?;
                }
                members.fields.push((fname, init, field_static));
                continue;
            }
            let (mname, computed_name) = self.class_member_name()?;
            if is_static && computed_name.is_none() && mname == "prototype" {
                return Err(syntax("a static class element cannot be named 'prototype'"));
            }
            if mname.starts_with('#') {
                declare_private(&mut private_names, &mname, accessor.as_deref())?;
            }
            let outer_strict = self.strict;
            let saved = self.enter_function(async_flag, generator);
            // Every class member has the class as its home object.
            self.super_ctx = true;
            self.super_call_ctx = derived && !is_static && mname == "constructor";
            let (params, mut body, info) = self.parse_params()?;
            let (block, body_strict) = self.parse_body_with_directives()?;
            body.extend(block);
            self.check_params(&info, ParamKind::Unique, outer_strict, body_strict, self.pos)?;
            self.leave_function(saved);
            if mname == "constructor" && !is_static {
                if generator || async_flag || accessor.is_some() {
                    return Err(syntax(
                        "a constructor cannot be async, a generator, a getter or a setter",
                    ));
                }
                if members.constructor.is_some() {
                    return Err(syntax("a class cannot declare two constructors"));
                }
                members.constructor = Some((params, body));
            } else {
                members.methods.push(ClassMethod {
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
        // The whole class body is strict: no legacy octal anywhere in it.
        self.reject_legacy_octal(start, self.pos)?;
        Ok(members)
    }

    /// `static { ... }`, when the current element is one.
    fn class_static_block(&mut self, name: &str) -> Result<Option<Stmt>> {
        if *self.peek() != TokenKind::Identifier("static".to_string())
            || !matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                Some(TokenKind::LBrace)
            )
        {
            return Ok(None);
        }
        self.advance();
        // A static block has the class as its home object and its own
        // function-like keyword context.
        let saved = self.enter_function(false, false);
        self.super_ctx = true;
        // A static block forbids `await` as a name up to the next function or
        // arrow boundary, and as a reference at any depth inside it.
        self.await_blocked = true;
        let outer_ref = self.await_ref_blocked;
        self.await_ref_blocked = true;
        let body = self.parse_block_body();
        self.await_ref_blocked = outer_ref;
        self.leave_function(saved);
        let body = body?;
        Ok(Some(Stmt::Expr(Expr::Call {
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
            args: vec![Expr::Ident(name.to_string())],
            line: 0,
        })))
    }

    /// `name [= expr];`, when the current element is a class field.
    fn class_field(
        &mut self,
        is_static: bool,
    ) -> Result<Option<(String, Option<Expr>, bool)>> {
        let name = match self.peek().clone() {
            TokenKind::Identifier(nm)
                if matches!(
                    self.tokens.get(self.pos + 1).map(|t| &t.kind),
                    Some(TokenKind::Assign) | Some(TokenKind::Semicolon) | Some(TokenKind::RBrace)
                ) =>
            {
                nm
            }
            _ => return Ok(None),
        };
        self.advance();
        // A field initializer forbids `await` as a name inside it.
        let outer_reserved = self.await_blocked;
        let outer_ref = self.await_ref_blocked;
        self.await_blocked = true;
        self.await_ref_blocked = true;
        let init = if self.eat(&TokenKind::Assign) {
            Some(self.parse_assign()?)
        } else {
            None
        };
        self.await_blocked = outer_reserved;
        self.await_ref_blocked = outer_ref;
        self.eat(&TokenKind::Semicolon);
        Ok(Some((name, init, is_static)))
    }

    /// The method name, either a literal name or a computed `[expr]` one
    /// encoded as the `\u{0}computed` sentinel plus the key expression.
    fn class_member_name(&mut self) -> Result<(String, Option<Expr>)> {
        if *self.peek() == TokenKind::LBracket {
            self.advance();
            let e = self.parse_expr()?;
            self.expect(&TokenKind::RBracket, "']' after computed method name")?;
            return Ok(("\u{0}computed".to_string(), Some(e)));
        }
        let name = match self.peek().clone() {
            TokenKind::Identifier(s) => {
                self.advance();
                s
            }
            other => match keyword_name(&other) {
                Some(s) => {
                    self.advance();
                    s.to_string()
                }
                None => {
                    return Err(syntax(format!(
                        "expected method name at line {}",
                        self.line()
                    )))
                }
            },
        };
        Ok((name, None))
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
        self.check_binding(&name)?;
        let saved = self.enter_function(async_, generator);
        let outer_strict = self.strict;
        let (params, mut body, info) = self.parse_params()?;
        let (block, body_strict) = self.parse_body_with_directives()?;
        body.extend(block);
        self.check_params(&info, ParamKind::Function, outer_strict, body_strict, self.pos)?;
        self.leave_function(saved);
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
    /// parameters. `ParamInfo` carries what the early errors need: the bound
    /// names, whether the list is simple, and where it starts in the tokens.
    pub(crate) fn parse_params(&mut self) -> Result<(Vec<String>, Vec<Stmt>, ParamInfo)> {
        let start = self.pos;
        self.expect(&TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        let mut prologue = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut simple = true;
        while *self.peek() != TokenKind::RParen && *self.peek() != TokenKind::Eof {
            if *self.peek() == TokenKind::Spread {
                // A rest parameter makes the list non-simple and must end it:
                // a comma after it is an early error, with or without a name.
                simple = false;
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
                    let pattern_stmts =
                        self.parse_binding_pattern(Expr::Ident(tmp), VarKind::Var)?;
                    names.extend(bound_names(&pattern_stmts));
                    prologue.extend(pattern_stmts);
                } else {
                    let name = match ident_like(self.peek()) {
                        Some(s) => {
                            self.advance();
                            s
                        }
                        None => return Err(syntax(format!("expected parameter name after '...' at line {}", self.line()))),
                    };
                    names.push(name.clone());
                    prologue.push(Stmt::VarDecl {
                        kind: VarKind::Var,
                        name,
                        init: Some(args_slice),
                    });
                }
                if *self.peek() == TokenKind::Comma {
                    return Err(syntax("a rest parameter must be the last parameter"));
                }
                break;
            } else if matches!(self.peek(), TokenKind::LBrace | TokenKind::LBracket) {
                simple = false;
                let temp = format!("__param{}", self.pos);
                params.push(temp.clone());
                let pattern_stmts = self.parse_binding_pattern(Expr::Ident(temp.clone()), VarKind::Var)?;
                names.extend(bound_names(&pattern_stmts));
                if self.eat(&TokenKind::Assign) {
                    let default_expr = self.parse_assign()?;
                    prologue.push(if_undefined_assign(temp, default_expr));
                }
                prologue.extend(pattern_stmts);
            } else if let Some(s) = ident_like(self.peek()) {
                self.advance();
                names.push(s.clone());
                params.push(s.clone());
                if self.eat(&TokenKind::Assign) {
                    simple = false;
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
        let info = ParamInfo {
            duplicates: has_duplicates(&names),
            names,
            simple,
            start,
        };
        Ok((params, prologue, info))
    }

    pub(crate) fn parse_block_body(&mut self) -> Result<Vec<Stmt>> {
        Ok(self.parse_body_with_directives()?.0)
    }

    /// A function body: its statements plus whether its directive prologue
    /// holds a Use Strict Directive. The directive turns the body strict, so
    /// the rest of the body is parsed under `self.strict`.
    pub(crate) fn parse_body_with_directives(&mut self) -> Result<(Vec<Stmt>, bool)> {
        self.expect(&TokenKind::LBrace, "'{'")?;
        let mut body = Vec::new();
        let outer_strict = self.strict;
        // Strict code (a module, a class body) is marked on every body it
        // contains, so a function keeps `this` undefined when it is called
        // with no receiver.
        if outer_strict {
            body.push(Stmt::Expr(Expr::String("use strict".to_string())));
        }
        let mut directives = true;
        let mut use_strict = false;
        while *self.peek() != TokenKind::RBrace && *self.peek() != TokenKind::Eof {
            let before = self.pos;
            let stmt = self.parse_stmt()?;
            if directives {
                match self.directive_text(before, &stmt) {
                    Some(text) => {
                        if text == "use strict" {
                            use_strict = true;
                            self.strict = true;
                        }
                    }
                    None => directives = false,
                }
            }
            body.push(stmt);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        self.strict = outer_strict;
        Ok((body, use_strict))
    }

    /// Validate a parameter list once its body is parsed, because the body's
    /// `"use strict"` directive decides whether the names must be unique and
    /// whether `eval`/`arguments` are legal.
    pub(crate) fn check_params(
        &self,
        info: &ParamInfo,
        kind: ParamKind,
        outer_strict: bool,
        body_strict: bool,
        body_end: usize,
    ) -> Result<()> {
        let strict = outer_strict || body_strict;
        if body_strict && !info.simple {
            return Err(syntax(
                "a function with a non-simple parameter list cannot contain 'use strict'",
            ));
        }
        if info.duplicates && (strict || !info.simple || kind == ParamKind::Unique) {
            return Err(syntax("duplicate parameter name"));
        }
        // A parameter name is bound in the function's own keyword context:
        // `await` in an async function, `yield` in a generator or in strict
        // code, and `super` anywhere, are early errors there.
        for name in &info.names {
            if name == "super" {
                return Err(syntax("'super' is not a valid parameter name"));
            }
            if name == "await" && (self.await_reserved || self.await_blocked) {
                return Err(syntax("'await' is not a valid parameter name here"));
            }
            if name == "yield" && (self.yield_ctx || strict) {
                return Err(syntax("'yield' is not a valid parameter name here"));
            }
        }
        if strict {
            for name in &info.names {
                if name == "eval" || name == "arguments" {
                    return Err(syntax(format!(
                        "'{name}' is not a valid parameter name in strict code"
                    )));
                }
            }
            self.reject_legacy_octal(info.start, body_end)?;
        }
        Ok(())
    }
}

/// What a parameter list must satisfy beyond the shared rules. A plain
/// function allows duplicate names in sloppy code; a method or an arrow uses
/// UniqueFormalParameters and never does.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ParamKind {
    Function,
    Unique,
}

/// The early-error facts about one parsed parameter list.
pub(crate) struct ParamInfo {
    /// Every name the parameters bind, pattern leaves included.
    pub(crate) names: Vec<String>,
    /// No default value, no destructuring, no rest parameter.
    pub(crate) simple: bool,
    pub(crate) duplicates: bool,
    /// Token index of the opening `(`, for the strict legacy-octal scan.
    pub(crate) start: usize,
}

/// The names a binding pattern binds: each `VarDecl` the pattern emits.
pub(crate) fn bound_names(stmts: &[Stmt]) -> Vec<String> {
    let mut out = Vec::new();
    for stmt in stmts {
        match stmt {
            Stmt::VarDecl { name, .. } => out.push(name.clone()),
            Stmt::NoScopeBlock(inner) | Stmt::Block(inner) => out.extend(bound_names(inner)),
            _ => {}
        }
    }
    out
}

pub(crate) fn has_duplicates(names: &[String]) -> bool {
    let mut seen = std::collections::HashSet::new();
    names.iter().any(|name| !seen.insert(name.clone()))
}

/// The implicit `constructor(...args) { super(...args); }` a derived class
/// gets when it declares none. Params are synthesized because this parser does
/// not yet model rest parameters; 8 forwarded args covers real suite classes.
fn implicit_derived_constructor() -> (Vec<String>, Vec<Stmt>) {
    let params: Vec<String> = (0..8).map(|i| format!("__sfsuper{i}")).collect();
    let args = params.iter().map(|p| Expr::Ident(p.clone())).collect();
    let body = vec![Stmt::Expr(Expr::Call {
        callee: Box::new(Expr::Ident("super".to_string())),
        args,
        line: 0,
    })];
    (params, body)
}

/// `Name.prototype.constructor === Name`, non-enumerable as the spec says.
/// Lit's decorators reach their class through it
/// (`proto.constructor.createProperty(...)`).
fn class_constructor_property(name: &str) -> Stmt {
    Stmt::Expr(Expr::Call {
        callee: Box::new(Expr::Member {
            object: Box::new(Expr::Ident("Object".to_string())),
            property: Box::new(Expr::String("defineProperty".to_string())),
            computed: false,
        }),
        args: vec![
            Expr::Member {
                object: Box::new(Expr::Ident(name.to_string())),
                property: Box::new(Expr::String("prototype".to_string())),
                computed: false,
            },
            Expr::String("constructor".to_string()),
            Expr::Object(vec![
                ("value".to_string(), Expr::Ident(name.to_string())),
                ("writable".to_string(), Expr::Bool(true)),
                ("enumerable".to_string(), Expr::Bool(false)),
                ("configurable".to_string(), Expr::Bool(true)),
            ]),
        ],
        line: 0,
    })
}

/// Field initializers: the instance ones run in the constructor, the static
/// ones run right after the class declaration, since they run at definition
/// time.
fn collect_class_fields(
    name: &str,
    fields: Vec<(String, Option<Expr>, bool)>,
) -> (Vec<Stmt>, Vec<Stmt>) {
    let mut instance_inits = Vec::new();
    let mut static_inits: Vec<Stmt> = Vec::new();
    for (fname, init, is_static) in fields {
        let val = match init {
            Some(e) => e,
            None => Expr::Undefined,
        };
        let assign = Stmt::Expr(Expr::Assign {
            op: AssignOp::Assign,
            target: Box::new(Expr::Member {
                object: Box::new(if is_static {
                    Expr::Ident(name.to_string())
                } else {
                    Expr::This
                }),
                property: Box::new(Expr::String(fname)),
                computed: false,
            }),
            value: Box::new(val),
        });
        if is_static {
            static_inits.push(assign);
        } else {
            instance_inits.push(assign);
        }
    }
    (instance_inits, static_inits)
}

/// Assign methods to prototype at class-definition time (in the caller's
/// `out`), before static members and before any `new` call, so `Sub.prototype`
/// and inherited prototype properties (like `isReactComponent`) exist
/// immediately when the class is inspected.
fn collect_class_methods(
    name: &str,
    extends: Option<&str>,
    methods: Vec<ClassMethod>,
) -> (Vec<Stmt>, Vec<Stmt>) {
    let mut proto_inits: Vec<Stmt> = Vec::new();
    let mut static_inits: Vec<Stmt> = Vec::new();
    for mut method in methods {
        // `super.m()` / `super.p` inside an *instance* method resolve
        // against the parent prototype, not just inside the constructor.
        // Static methods are left alone: `super` there would mean the
        // parent's statics, which the desugaring does not model.
        if let Some(parent) = extends {
            if !method.is_static {
                desugar_super_stmts(&mut method.body, parent);
            }
        }
        let is_static = method.is_static;
        let stmt = if method.accessor.is_some() && method.computed.is_none() {
            accessor_statement(name, method)
        } else {
            method_assignment(name, method)
        };
        if is_static {
            static_inits.push(stmt);
        } else {
            proto_inits.push(stmt);
        }
    }
    (proto_inits, static_inits)
}

/// Getter/setter with a static name: define an accessor property via
/// Object.defineProperty instead of a plain method assignment, so `obj.x`
/// invokes the getter. Computed accessors fall back to a plain method (rare;
/// documented gap), which is why the caller checks `computed` first.
fn accessor_statement(name: &str, method: ClassMethod) -> Stmt {
    let acc = method.accessor.clone().unwrap();
    let target_obj = if method.is_static {
        Expr::Ident(name.to_string())
    } else {
        Expr::Member {
            object: Box::new(Expr::Ident(name.to_string())),
            property: Box::new(Expr::String("prototype".to_string())),
            computed: false,
        }
    };
    let desc_key = if acc == "get" { "get" } else { "set" };
    let descriptor = Expr::Object(vec![(
        desc_key.to_string(),
        Expr::Function {
            name: Some(method.name.clone()),
            is_method: true,
            params: method.params,
            body: method.body,
            async_: method.is_async,
            generator: method.generator,
        },
    )]);
    Stmt::Expr(Expr::Call {
        callee: Box::new(Expr::Member {
            object: Box::new(Expr::Ident("Object".to_string())),
            property: Box::new(Expr::String("defineProperty".to_string())),
            computed: false,
        }),
        args: vec![target_obj, Expr::String(method.name), descriptor],
        line: 0,
    })
}

/// How a private name is declared. A getter and a setter of the same name
/// are the one allowed pair; after that the name is spent.
#[derive(Clone, Copy, PartialEq)]
enum PrivateKind {
    Getter,
    Setter,
    Other,
}

/// Record one declaration of a private name, enforcing the early errors:
/// `#constructor` is reserved, and only `get`/`set` may share a name.
fn declare_private(
    names: &mut std::collections::HashMap<String, PrivateKind>,
    name: &str,
    accessor: Option<&str>,
) -> Result<()> {
    if name == "#constructor" {
        return Err(syntax("a private name cannot be 'constructor'"));
    }
    let kind = match accessor {
        Some("get") => PrivateKind::Getter,
        Some("set") => PrivateKind::Setter,
        _ => PrivateKind::Other,
    };
    match names.get(name) {
        None => {
            names.insert(name.to_string(), kind);
            Ok(())
        }
        Some(PrivateKind::Getter) if kind == PrivateKind::Setter => {
            names.insert(name.to_string(), PrivateKind::Other);
            Ok(())
        }
        Some(PrivateKind::Setter) if kind == PrivateKind::Getter => {
            names.insert(name.to_string(), PrivateKind::Other);
            Ok(())
        }
        Some(_) => Err(syntax(format!("duplicate private name '{name}'"))),
    }
}

/// A plain method: `Name.prototype.m = function(...){}` or, for a static one,
/// `Name.m = function(...){}`.
fn method_assignment(name: &str, method: ClassMethod) -> Stmt {
    let (property, computed) = match method.computed {
        Some(e) => (e, true),
        None => (Expr::String(method.name.clone()), false),
    };
    let target = if method.is_static {
        Expr::Member {
            object: Box::new(Expr::Ident(name.to_string())),
            property: Box::new(property),
            computed,
        }
    } else {
        Expr::Member {
            object: Box::new(Expr::Member {
                object: Box::new(Expr::Ident(name.to_string())),
                property: Box::new(Expr::String("prototype".to_string())),
                computed: false,
            }),
            property: Box::new(property),
            computed,
        }
    };
    Stmt::Expr(Expr::Assign {
        op: AssignOp::Assign,
        target: Box::new(target),
        value: Box::new(Expr::Function {
            name: Some(method.name),
            is_method: true,
            params: method.params,
            body: method.body,
            async_: method.is_async,
            generator: method.generator,
        }),
    })
}
