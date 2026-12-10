//! Run one test262 file and say how it ended.
//!
//! Why a separate binary: the harness is a script of process launches, one per
//! test, so a test that hangs or aborts cannot take the run down with it. This
//! example only evaluates; the frontmatter (`flags`, `negative`) is the
//! script's business, because it must not become a second interpreter of the
//! test source.
//!
//! Exit codes, which `scripts/run-test262.sh` compares against the file's own
//! `negative` block:
//!
//! - `0` — the file ran to completion.
//! - `2` — it did not parse.
//! - `3` — it parsed and threw while running.
//! - `4` — bad usage or an unreadable file (never a test result).

use std::process::ExitCode;

use swiftforge_js::{Context, Interpreter, Value};

struct NoCtx;

impl Context for NoCtx {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _this: &Value,
        _method: &str,
        _args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: test262_run <file> [--module]");
        return ExitCode::from(4);
    };
    let module = args.any(|a| a == "--module");

    let source = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            println!("io: {path}: {e}");
            return ExitCode::from(4);
        }
    };

    // The engine has no module host in this binary, so a module test that
    // needs an import fails here with the engine's own error, as it must.
    let ctx: &'static NoCtx = Box::leak(Box::new(NoCtx));
    let mut interp = Interpreter::new(ctx);

    if module {
        match interp.eval_module_at(&source, "test262.js") {
            Ok(_) => {
                println!("ok");
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!("error: {e}");
                ExitCode::from(3)
            }
        }
    } else {
        let program = match swiftforge_js::parse(&source) {
            Ok(p) => p,
            Err(e) => {
                println!("parse: {e}");
                return ExitCode::from(2);
            }
        };
        match interp.run(&program) {
            Ok(_) => {
                println!("ok");
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!("error: {e}");
                ExitCode::from(3)
            }
        }
    }
}
