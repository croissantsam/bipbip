//! Web Storage is bounded: an origin cannot fill memory, and a refused write
//! leaves the store exactly as it was. Phase 5 of ADR 0010.

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup() -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = std::rc::Rc::new(std::cell::RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

/// Defines a 1 MiB `chunk` (2 MiB once counted as UTF-16) and fills
/// `localStorage` until a write is refused. The 5 MiB budget fits two of them,
/// so the third must raise `QuotaExceededError` and stop the loop.
const FILL_LOCAL: &str = "\
var chunk = 'x';
for (var d = 0; d < 20; d++) { chunk = chunk + chunk; }
var refused = false;
for (var i = 0; i < 10; i++) {
  try { localStorage.setItem('k' + i, chunk); }
  catch (e) {
    if (e.name !== 'QuotaExceededError') { throw new Error('unexpected ' + e.name); }
    refused = true;
    break;
  }
}
if (!refused) { throw new Error('the quota was never enforced'); }
";

#[test]
fn a_write_past_the_quota_throws_and_changes_nothing() {
    let (ctx, mut interp) = setup();
    ctx.set_page_url("https://big.example/".into());
    run(&ctx, &mut interp, "localStorage.setItem('keep', 'small');");
    run(
        &ctx,
        &mut interp,
        "\
var chunk = 'x';
for (var d = 0; d < 20; d++) { chunk = chunk + chunk; }
var stored = 0;
var name = '';
for (var i = 0; i < 5; i++) {
  try { localStorage.setItem('c' + i, chunk); stored++; }
  catch (e) { name = e.name; break; }
}
if (stored !== 2) { throw new Error('stored ' + stored); }
if (name !== 'QuotaExceededError') { throw new Error('name ' + name); }
if (localStorage.getItem('keep') !== 'small') { throw new Error('an existing key was lost'); }
if (localStorage.getItem('c2') !== null) { throw new Error('the refused write was stored'); }
",
    );
}

#[test]
fn a_refused_overwrite_leaves_the_previous_value() {
    let (ctx, mut interp) = setup();
    ctx.set_page_url("https://big.example/".into());
    run(&ctx, &mut interp, FILL_LOCAL);
    run(
        &ctx,
        &mut interp,
        "\
var before = localStorage.getItem('k0').length;
var name = 'none';
var proto = 'none';
var kinds = 'none';
var tag = 'none';
try { localStorage.setItem('k0', chunk + chunk); }
catch (e) {
  name = e.name;
  proto = String(Object.getPrototypeOf(e) === Error.prototype);
  kinds = String(e instanceof Error) + '/' + String(e instanceof TypeError);
  tag = Object.prototype.toString.call(e);
}
if (name !== 'QuotaExceededError') { throw new Error('the write was accepted: ' + name); }
// A DOM name with no global constructor falls back to `Error.prototype`.
if (tag !== '[object Error]') { throw new Error('tag ' + tag); }
if (proto !== 'true') { throw new Error('prototype ' + proto); }
if (kinds !== 'true/false') { throw new Error('instanceof ' + kinds); }
if (localStorage.getItem('k0').length !== before) { throw new Error('the previous value changed'); }
// The value being replaced frees its own bytes, so the same size still fits.
localStorage.setItem('k0', chunk);
if (localStorage.getItem('k0').length !== before) { throw new Error('a same-size overwrite failed'); }
",
    );
}

#[test]
fn the_quota_is_per_origin() {
    let (ctx, mut interp) = setup();
    ctx.set_page_url("https://a.example/".into());
    run(&ctx, &mut interp, FILL_LOCAL);

    // A different origin has its own budget: the fill above must not consume it.
    ctx.set_page_url("https://b.example/".into());
    run(
        &ctx,
        &mut interp,
        "\
localStorage.setItem('k0', chunk);
localStorage.setItem('k1', chunk);
if (localStorage.getItem('k1').length !== chunk.length) { throw new Error('b was starved'); }
",
    );
}

#[test]
fn local_and_session_storage_have_separate_budgets() {
    let (ctx, mut interp) = setup();
    ctx.set_page_url("https://a.example/".into());
    run(&ctx, &mut interp, FILL_LOCAL);

    // The two areas never share a backend, so a full `localStorage` must not
    // stop `sessionStorage` from storing the same key.
    run(
        &ctx,
        &mut interp,
        "\
sessionStorage.setItem('k0', chunk);
sessionStorage.setItem('k1', chunk);
if (sessionStorage.getItem('k1').length !== chunk.length) { throw new Error('session was starved'); }
",
    );
}
