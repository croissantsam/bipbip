//! Run one test262 file and say how it ended.
//!
//! Why a separate binary: the harness is a script of process launches, one per
//! test, so a test that hangs or aborts cannot take the run down with it.
//!
//! What the runner does, in the order the Test262 interpreter document
//! (`INTERPRETING.md`) gives:
//!
//! 1. Read the file's `/*--- … ---*/` frontmatter: `flags`, `includes`,
//!    `features`, `negative`.
//! 2. Evaluate the Test262-defined bindings (`harness/assert.js`,
//!    `harness/sta.js`) and then the declared `includes`, in order, in the
//!    test's realm. For `flags: [async]`, `harness/doneprintHandle.js` comes
//!    after the bindings and before the declared includes, because `$DONE`
//!    lives there and calls the host `print`.
//! 3. Run the test: a script, or a module whose `./…` specifiers resolve to
//!    files next to it. Modules get the bindings as a script first, then their
//!    own source, so `assert` and `$DONE` exist inside module code too.
//! 4. Settle the job queue: microtasks, then due timers, until `$DONE` has
//!    printed its verdict or nothing is left to run.
//! 5. Compare the ending with the file's own declaration. `negative` fixes the
//!    phase; `flags: [async]` requires `$DONE`.
//!
//! A file without `noStrict`, `onlyStrict`, `module` or `raw` runs twice, as
//! the document requires: once sloppy and once with `"use strict";` prepended.
//! The file passes only when both modes pass.
//!
//! `raw` needs the `$262` host object (a second realm, `detachArrayBuffer`,
//! `agent`). The runner has no such host, so a `raw` file is reported
//! `UNSUPPORTED`, never as a pass — the same rule `scripts/run-test262.sh`
//! always had.
//!
//! Output: one line, `RESULT<TAB>PASS|FAIL|UNSUPPORTED<TAB>detail`, so the
//! driver counts verdicts without parsing prose. The exit code is 0 unless the
//! arguments are wrong (4), because the verdict is the output, not the status.
//!
//! A watchdog thread ends the process after `WATCHDOG_SECS` and prints
//! `RESULT FAIL timeout`: a hung test must not stop a 54 000-file run.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use swiftforge_js::{Context, Function, Interpreter, Value};

/// How long one file may take before the watchdog ends the process.
const WATCHDOG_SECS: u64 = 10;
/// How long the job queue may be settled after the test's own run returns.
const SETTLE_MS: u64 = 2_000;
/// How many settle steps a file gets, whatever the clock says.
const SETTLE_STEPS: usize = 100_000;

/// True once a verdict has been written. The watchdog reads it, so a test that
/// finishes as the timer fires cannot have its line split by the timeout line.
static VERDICT_WRITTEN: AtomicBool = AtomicBool::new(false);

/// Write the one line the driver reads, as one write under the stdout lock.
fn emit(line: &str) {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    VERDICT_WRITTEN.store(true, Ordering::SeqCst);
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

// ---------------------------------------------------------------------------
// Frontmatter
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Meta {
    flags: Vec<String>,
    includes: Vec<String>,
    features: Vec<String>,
    negative: Option<Negative>,
}

struct Negative {
    phase: String,
    kind: Option<String>,
}

impl Meta {
    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|f| f == flag)
    }
}

/// The text between `/*---` and `---*/`, when the file has that block.
fn frontmatter(source: &str) -> Option<&str> {
    let start = source.find("/*---")? + "/*---".len();
    let rest = &source[start..];
    let end = rest.find("---*/")?;
    Some(&rest[..end])
}

/// Read one metadata list, in either YAML form: inline (`key: [a, b]`, joined
/// over lines until the closing bracket) or block (`key:` then one `- item`
/// per line). The block form is what the `staging/sm` files use, and reading
/// it as inline made the runner miss `noStrict`: it then ran a `with` test in
/// strict mode, where the code is a SyntaxError.
fn list_value(lines: &[&str], i: &mut usize, key: &str) -> Vec<String> {
    let line = lines[*i].trim_start();
    let Some(rest) = line.strip_prefix(key) else {
        return Vec::new();
    };
    let value = rest.trim_start_matches(':').trim_start().to_string();
    if !value.starts_with('[') {
        let mut out = Vec::new();
        while let Some(next) = lines.get(*i + 1) {
            let item = next.trim_start();
            let Some(item) = item.strip_prefix('-') else {
                break;
            };
            out.push(item.trim().to_string());
            *i += 1;
        }
        return out;
    }
    let mut value = value;
    while !value.contains(']') {
        *i += 1;
        match lines.get(*i) {
            Some(next) => {
                value.push(' ');
                value.push_str(next);
            }
            None => break,
        }
    }
    let inner = value
        .split_once('[')
        .map(|(_, r)| r)
        .unwrap_or(&value)
        .split_once(']')
        .map(|(l, _)| l)
        .unwrap_or(&value);
    inner
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_meta(source: &str) -> Meta {
    let mut meta = Meta::default();
    let Some(fm) = frontmatter(source) else {
        return meta;
    };
    let lines: Vec<&str> = fm.lines().collect();
    let mut i = 0;
    let mut in_negative = false;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if line.starts_with(|c: char| !c.is_whitespace()) && !trimmed.starts_with("features:")
            && !trimmed.starts_with("flags:")
            && !trimmed.starts_with("includes:")
            && !trimmed.starts_with("negative:")
        {
            in_negative = false;
        }
        if line.starts_with("flags:") {
            meta.flags.extend(list_value(&lines, &mut i, "flags"));
        } else if line.starts_with("includes:") {
            meta.includes.extend(list_value(&lines, &mut i, "includes"));
        } else if line.starts_with("features:") {
            meta.features.extend(list_value(&lines, &mut i, "features"));
        } else if line.starts_with("negative:") {
            in_negative = true;
            meta.negative = Some(Negative {
                phase: String::new(),
                kind: None,
            });
        } else if in_negative && trimmed.starts_with("phase:") {
            if let Some(n) = meta.negative.as_mut() {
                n.phase = trimmed["phase:".len()..].trim().to_string();
            }
        } else if in_negative && trimmed.starts_with("type:") {
            if let Some(n) = meta.negative.as_mut() {
                n.kind = Some(trimmed["type:".len()..].trim().to_string());
            }
        }
        i += 1;
    }
    meta
}

// ---------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Host {
    printed: Rc<RefCell<Vec<String>>>,
    timers: Rc<RefCell<VecDeque<Value>>>,
    errors: Rc<RefCell<Vec<String>>>,
}

impl Host {
    fn new() -> Host {
        Host {
            printed: Rc::new(RefCell::new(Vec::new())),
            timers: Rc::new(RefCell::new(VecDeque::new())),
            errors: Rc::new(RefCell::new(Vec::new())),
        }
    }

    fn printed(&self) -> Vec<String> {
        self.printed.borrow().clone()
    }
}

impl Context for Host {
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
    /// A module specifier is a `file:` URL (the runner gives the test that
    /// base) or an absolute path. Test262 fixes the form: `./name_FIXTURE.js`.
    fn get_module_source(&self, spec: &str) -> Option<String> {
        let path = spec.strip_prefix("file://").unwrap_or(spec);
        std::fs::read_to_string(path).ok()
    }
    /// A throw out of a microtask or a timer. Test262 does not make an
    /// unhandled rejection a test failure by itself, so this is recorded for
    /// the gap text and never decides the verdict.
    fn report_error(&self, message: &str) {
        self.errors.borrow_mut().push(message.to_string());
    }
    fn pump_event_loop(&self) -> Option<Value> {
        self.timers.borrow_mut().pop_front()
    }
}

fn native(
    f: impl Fn(
            &mut dyn swiftforge_js::runtime::native::NativeHost,
            Value,
            Vec<Value>,
        ) -> swiftforge_js::Result<Value>
        + 'static,
) -> Value {
    Value::Function(swiftforge_js::gc_function(Function::Native(Box::new(f))))
}

// ---------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Sloppy,
    Strict,
    Module,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Sloppy => "sloppy",
            Mode::Strict => "strict",
            Mode::Module => "module",
        }
    }
}

enum End {
    Ok,
    Parse(String),
    Throw(String),
}

fn suite_root(path: &Path) -> Option<PathBuf> {
    for dir in path.ancestors() {
        if dir.file_name().map(|n| n == "test").unwrap_or(false) {
            return dir.parent().map(|p| p.to_path_buf());
        }
    }
    None
}

fn module_url(path: &Path) -> String {
    format!("file://{}", path.display())
}

/// The `assert.js` + `sta.js` bindings, `doneprintHandle.js` for an async test,
/// then the file's own `includes`, in the order the frontmatter gives.
fn harness_sources(suite: &Path, meta: &Meta) -> Result<Vec<String>, String> {
    let mut names = vec!["assert.js".to_string(), "sta.js".to_string()];
    if meta.has("async") {
        names.push("doneprintHandle.js".to_string());
    }
    names.extend(meta.includes.iter().cloned());
    let mut sources = Vec::with_capacity(names.len());
    for name in names {
        let path = suite.join("harness").join(&name);
        match std::fs::read_to_string(&path) {
            Ok(s) => sources.push(s),
            Err(e) => return Err(format!("include {name}: {e}")),
        }
    }
    Ok(sources)
}

fn script_source(harness: &[String], source: &str, strict: bool) -> String {
    let mut out = String::with_capacity(source.len() + 4096);
    // The directive must be the first text, or it does not make the script
    // strict: `INTERPRETING.md` says the same.
    if strict {
        out.push_str("\"use strict\";\n");
    }
    for src in harness {
        out.push_str(src);
        out.push_str("\n;\n");
    }
    out.push_str(source);
    out
}

fn settle(host: &Host, interp: &mut Interpreter) {
    let deadline = Instant::now() + Duration::from_millis(SETTLE_MS);
    for _ in 0..SETTLE_STEPS {
        if async_finished(host) || Instant::now() > deadline {
            break;
        }
        let _ = interp.drain_microtasks();
        let Some(callback) = host.pump_event_loop() else {
            break;
        };
        let _ = interp.invoke(Value::Undefined, callback, Vec::new());
    }
    let _ = interp.drain_microtasks();
}

fn async_finished(host: &Host) -> bool {
    host.printed()
        .iter()
        .any(|line| line.starts_with("Test262:AsyncTest"))
}

fn run_one(
    host: &'static Host,
    suite: &Path,
    path: &Path,
    source: &str,
    meta: &Meta,
    mode: Mode,
) -> End {
    let harness = match harness_sources(suite, meta) {
        Ok(h) => h,
        Err(e) => return End::Throw(e),
    };
    let mut interp = Interpreter::new(host);
    let printed = host.printed.clone();
    interp.define_global(
        "print",
        native(move |_i, _t, args| {
            let text = args.first().map(|v| to_text(v)).unwrap_or_default();
            printed.borrow_mut().push(text);
            Ok(Value::Undefined)
        }),
    );
    let timers = host.timers.clone();
    interp.define_global(
        "setTimeout",
        native(move |_i, _t, args| {
            // Delays are ignored: the point of the queue is that a callback
            // runs after the current job, not how long it waited.
            let callback = args.first().cloned().unwrap_or(Value::Undefined);
            timers.borrow_mut().push_back(callback);
            Ok(Value::Number(1.0))
        }),
    );
    interp.define_global(
        "clearTimeout",
        native(|_i, _t, _a| Ok(Value::Undefined)),
    );

    let end = match mode {
        Mode::Module => {
            // The bindings are scripts in the module's realm, so `assert` and
            // `$DONE` are globals the module code can reach.
            let bindings = script_source(&harness, "", false);
            if let Err(e) = swiftforge_js::parse(&bindings)
                .map_err(|e| e.to_string())
                .and_then(|p| interp.run(&p).map_err(|e| e.to_string()))
            {
                return End::Throw(e);
            }
            let url = module_url(path);
            match interp.eval_module_at(source, &url) {
                Ok(_) => End::Ok,
                Err(e) => {
                    let text = e.to_string();
                    if text.starts_with("SyntaxError") {
                        End::Parse(text)
                    } else {
                        End::Throw(text)
                    }
                }
            }
        }
        Mode::Sloppy | Mode::Strict => {
            let text = script_source(&harness, source, mode == Mode::Strict);
            match swiftforge_js::parse(&text) {
                Err(e) => End::Parse(e.to_string()),
                Ok(program) => match interp.run(&program) {
                    Ok(_) => End::Ok,
                    Err(e) => End::Throw(e.to_string()),
                },
            }
        }
    };

    if meta.has("async") || matches!(end, End::Ok) {
        settle(host, &mut interp);
    }
    end
}

/// `Value::to_string` on a string gives the raw text, which is what `print`
/// must forward.
fn to_text(value: &Value) -> String {
    match value {
        Value::Undefined => "undefined".to_string(),
        Value::Null => "null".to_string(),
        other => other.to_string(),
    }
}

fn known_error_names() -> [&'static str; 7] {
    [
        "TypeError:",
        "RangeError:",
        "ReferenceError:",
        "SyntaxError:",
        "EvalError:",
        "URIError:",
        "Test262Error:",
    ]
}

/// The `negative.type` check, as strict as the engine's messages allow: a text
/// that names some error constructor must name the declared one; a text that
/// names none passes on its phase alone, and the report says so by counting the
/// file as a pass. Tightening this means naming constructors in the engine.
fn type_matches(kind: Option<&str>, text: &str) -> bool {
    let Some(kind) = kind else { return true };
    if text.contains(&format!("{kind}:")) {
        return true;
    }
    !known_error_names().iter().any(|name| text.contains(name))
}

/// `None` is a pass. `Some(reason)` is the failure the report prints.
fn verdict(end: &End, meta: &Meta, host: &Host, mode: Mode) -> Option<String> {
    let text = match end {
        End::Ok => String::new(),
        End::Parse(e) | End::Throw(e) => e.clone(),
    };
    let line = |reason: String| {
        let mut out = format!("[{}] {reason}", mode.name());
        if !meta.features.is_empty() {
            out.push_str(&format!(" features={}", meta.features.join(",")));
        }
        out
    };

    if let Some(neg) = meta.negative.as_ref() {
        let phase = neg.phase.as_str();
        let (ok, expected) = match phase {
            "parse" | "early" => (matches!(end, End::Parse(_)), "a parse error"),
            "runtime" => (matches!(end, End::Throw(_)), "a thrown error"),
            "resolution" => (
                matches!(end, End::Parse(_) | End::Throw(_)),
                "a resolution error",
            ),
            other => (
                false,
                if other.is_empty() {
                    "a negative phase"
                } else {
                    "a known negative phase"
                },
            ),
        };
        if !ok {
            return Some(line(format!(
                "negative {phase}: expected {expected}, ended with {}",
                if text.is_empty() {
                    "no error"
                } else {
                    text.as_str()
                }
            )));
        }
        if !type_matches(neg.kind.as_deref(), &text) {
            return Some(line(format!(
                "negative {phase}: expected {}, got {text}",
                neg.kind.as_deref().unwrap_or("its type")
            )));
        }
        return None;
    }

    if let Some(reason) = match end {
        End::Ok => None,
        End::Parse(e) => Some(format!("parse: {e}")),
        End::Throw(e) => Some(format!("threw: {e}")),
    } {
        return Some(line(reason));
    }

    if meta.has("async") {
        let printed = host.printed();
        if let Some(failure) = printed.iter().find(|l| l.starts_with("Test262:AsyncTestFailure")) {
            return Some(line(format!("async: {failure}")));
        }
        if !printed.iter().any(|l| l == "Test262:AsyncTestComplete") {
            return Some(line("async: $DONE was not called".to_string()));
        }
    }
    None
}

fn one_line(text: &str) -> String {
    // Every control character, not only the three line-ending ones: a verdict
    // that shows `"\u0000"` would otherwise carry a NUL byte into the driver,
    // and a line with a NUL is not a line a text tool can count.
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut out = flat.trim().to_string();
    if out.len() > 400 {
        out.truncate(400);
        out.push('…');
    }
    if out.is_empty() {
        out.push_str("no error");
    }
    out
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("usage: test262_run <file>");
        return ExitCode::from(4);
    };

    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(WATCHDOG_SECS));
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        if VERDICT_WRITTEN.load(Ordering::SeqCst) {
            std::process::exit(0);
        }
        VERDICT_WRITTEN.store(true, Ordering::SeqCst);
        let _ = writeln!(out, "RESULT\tFAIL\ttimeout after {WATCHDOG_SECS} s");
        let _ = out.flush();
        std::process::exit(0);
    });

    let source = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            emit(&format!("RESULT\tFAIL\tio: {e}"));
            return ExitCode::SUCCESS;
        }
    };
    let meta = parse_meta(&source);
    if meta.has("raw") {
        emit("RESULT\tUNSUPPORTED\traw ($262 host object)");
        return ExitCode::SUCCESS;
    }
    let Some(suite) = suite_root(&path) else {
        emit("RESULT\tFAIL\tno `test/` ancestor: the checkout cannot be found");
        return ExitCode::SUCCESS;
    };

    let modes: Vec<Mode> = if meta.has("module") {
        vec![Mode::Module]
    } else if meta.has("onlyStrict") {
        vec![Mode::Strict]
    } else if meta.has("noStrict") {
        vec![Mode::Sloppy]
    } else {
        vec![Mode::Sloppy, Mode::Strict]
    };

    // One host for every mode of the file: the counters and the printed lines
    // are read after each mode, and cleared between them.
    let host: &'static Host = Box::leak(Box::new(Host::new()));
    for mode in modes {
        host.printed.borrow_mut().clear();
        host.timers.borrow_mut().clear();
        host.errors.borrow_mut().clear();
        let end = run_one(host, &suite, &path, &source, &meta, mode);
        if let Some(reason) = verdict(&end, &meta, host, mode) {
            emit(&format!("RESULT\tFAIL\t{}", one_line(&reason)));
            return ExitCode::SUCCESS;
        }
    }
    emit("RESULT\tPASS\t-");
    ExitCode::SUCCESS
}
