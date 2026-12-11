//! ES module import/export evaluation.
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    pub(crate)     fn exec_import(&mut self, spec: &str, bindings: &ImportBindings, env: &Env) -> Result<()> {
        // Resolve relative specifiers against the current module URL.
        let resolved = self.resolve_specifier(spec);
        // One lookup per distinct key. For an absolute specifier the resolved
        // URL *is* the specifier, so asking for `spec` after `resolved` asks the
        // context for the same module twice — and when the fetch fails nothing
        // is cached, so that second ask is a second request on the wire.
        let mut source = self.ctx.get_module_source(&resolved);
        if source.is_none() && resolved != spec {
            source = self.ctx.get_module_source(spec);
        }
        let source = source
            .ok_or_else(|| Error::new(format!("module not found: {spec} (resolved {resolved})")))?;
        // Evaluate the imported module with its own URL as the base so its
        // relative imports resolve correctly. Cached by URL so circular
        // imports terminate.
        let prev = (self.current_module.replace(resolved.clone()), self.current_module_rc.take());
        self.current_module_rc = Some(std::rc::Rc::from(resolved.as_str()));
        let exports = self.eval_module_cached(&source, &resolved);
        self.current_module = prev.0;
        self.current_module_rc = prev.1;
        let exports = exports?;
        match bindings {
            ImportBindings::None => {}
            ImportBindings::Default(name) => {
                let def = module_get(&exports, "default");
                env.borrow_mut().define(name.clone(), def);
            }
            ImportBindings::Namespace(ns) => {
                env.borrow_mut().define(ns.clone(), exports);
            }
            ImportBindings::Named(list) => {
                for (imported, local) in list {
                    let v = module_get(&exports, imported);
                    env.borrow_mut().define(local.clone(), v);
                }
            }
        }
        Ok(())
    }

    pub(crate)     fn exec_export(&mut self, kind: &ExportKind, env: &Env) -> Result<()> {
        match kind {
            ExportKind::Decl(stmt) => {
                // Execute the declaration, then export its binding name.
                self.exec_stmt(stmt, env)?;
                let name = match stmt.as_ref() {
                    Stmt::FunctionDecl { name, .. } => Some(name.clone()),
                    Stmt::VarDecl { name, .. } => Some(name.clone()),
                    // A class with static members desugars to a NoScopeBlock
                    // whose first statement is the class FunctionDecl.
                    Stmt::NoScopeBlock(stmts) => stmts.iter().find_map(|s| match s {
                        Stmt::FunctionDecl { name, .. } => Some(name.clone()),
                        Stmt::VarDecl { name, .. } => Some(name.clone()),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some(name) = name {
                    let v = env.borrow().get(&name).unwrap_or(Value::Undefined);
                    self.record_export(name, v);
                }
                Ok(())
            }
            ExportKind::Named(list) => {
                let module_url = self.current_module.clone().unwrap_or_default();
                for (local, exported, off) in list {
                    let v = env.borrow().get(local).unwrap_or(Value::Undefined);
                    self.record_export(exported.clone(), v.clone());
                    // Link minified export name -> original name via source map.
                    if let Some(orig) = self.ctx.get_original_name(&module_url, *off) {
                        if orig != *exported {
                            self.record_export(orig, v);
                        }
                    }
                }
                Ok(())
            }
            ExportKind::Default(expr) => {
                let v = self.eval(expr, env)?;
                self.record_export("default".to_string(), v);
                Ok(())
            }
        }
    }

    pub(crate)     fn eval_module(&mut self, source: &str) -> Result<Value> {
        let program = crate::parser::parse_module(source)?;
        let exports = Value::object();
        let prev = self.module_exports.replace(exports.clone());
        let env = Scope::frame(Some(self.global.clone()));
        self.hoist(&program.body, &env);
        for stmt in &program.body {
            self.exec_stmt(stmt, &env)?;
        }
        self.module_exports = prev;
        Ok(exports)
    }

    /// Evaluate a module once, caching its exports by URL. The cache entry is
    /// inserted before the body executes so that circular imports resolve to
    /// the (possibly still-empty) namespace rather than recursing forever.
    pub(crate)     fn eval_module_cached(&mut self, source: &str, url: &str) -> Result<Value> {
        if let Some(v) = self.module_cache.borrow().get(url).cloned() {
            if crate::debug_flag!("SF_DEBUG_MODLOG") { eprintln!("MODCACHE hit {url}"); }
            return Ok(v);
        }
        if crate::debug_flag!("SF_DEBUG_MODLOG") { eprintln!("MODCACHE eval {url}"); }
        self.last_module = Some(url.to_string());
        let exports = Value::object();
        self.module_cache
            .borrow_mut()
            .insert(url.to_string(), exports.clone());
        let prev = self.module_exports.replace(exports.clone());
        let env = Scope::frame(Some(self.global.clone()));
        let program = crate::parser::parse_module(source)?;
        self.hoist(&program.body, &env);
        let mut err = None;
        for stmt in &program.body {
            if let Err(e) = self.exec_stmt(stmt, &env) {
                err = Some(e);
                break;
            }
        }
        self.module_exports = prev;
        match err {
            Some(e) => Err(e),
            None => Ok(exports),
        }
    }

    pub fn eval_module_at(&mut self, source: &str, url: &str) -> Result<Value> {
        let prev = (self.current_module.replace(url.to_string()), self.current_module_rc.take());
        self.current_module_rc = Some(std::rc::Rc::from(url));
        let r = self.eval_module(source);
        self.current_module = prev.0;
        self.current_module_rc = prev.1;
        r
    }

    /// Evaluate a module once, caching its exports by URL, with `url` as the
    /// current module base for relative-import resolution. Equivalent to
    /// `eval_module_cached` but updates `current_module` around the call.
    ///
    /// The page loader uses this for top-level `<script type="module">` entry
    /// points so a later `import` of the same URL (e.g. a route bundle
    /// importing the entry chunk) reuses the cached namespace instead of
    /// re-evaluating the module — which would run side effects like
    /// `hydrateRoot` a second time.
    pub fn eval_module_cached_url(&mut self, source: &str, url: &str) -> Result<Value> {
        let prev = (self.current_module.replace(url.to_string()), self.current_module_rc.take());
        self.current_module_rc = Some(std::rc::Rc::from(url));
        let r = self.eval_module_cached(source, url);
        self.current_module = prev.0;
        self.current_module_rc = prev.1;
        r
    }

    pub(crate)     fn resolve_specifier(&self, spec: &str) -> String {
        if spec.starts_with("http") || spec.starts_with("file:") {
            return spec.to_string();
        }
        // Fall back to the most recently evaluated module when the current
        // module has been restored (deferred dynamic import during render).
        let base = self
            .current_module
            .as_ref()
            .or(self.last_module.as_ref());
        match base {
            Some(base) => {
                if spec.starts_with('.') {
                    resolve_url(base, spec)
                } else if spec.starts_with('/') {
                    resolve_origin(base, spec)
                } else {
                    spec.to_string()
                }
            }
            None => spec.to_string(),
        }
    }

    pub fn set_current_module(&mut self, url: Option<String>) {
        self.set_module_url(url);
    }

    pub fn current_module_url(&self) -> Option<String> {
        self.current_module.clone()
    }

    pub(crate)     fn record_export(&mut self, name: String, v: Value) {
        if let Some(exp) = &self.module_exports {
            if crate::debug_flag!("SF_MODDBG") { eprintln!("EXPORT {} = {}", name, v.to_string()); }
            exp.as_object().borrow_mut().set(&name, v);
        }
    }
}
