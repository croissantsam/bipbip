//! Cache Storage driven from page script: `caches.open`, `put`, `match`,
//! `delete`, `keys`, and the origin wall around them.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

/// The quota knob must be set before a test's store exists, and every test in
/// this binary shares the one value so two threads cannot disagree about it.
fn small_quota() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_STORAGE_QUOTA_BYTES", "4096"));
}

/// One store serves the whole process, as it does for a page and its worker, so
/// each test writes under its own origin: two tests on one origin would see each
/// other's entries.
fn setup(url: &str) -> (WebContext, Interpreter<'static>) {
    small_quota();
    let dom = Rc::new(RefCell::new(parse("<div id='out'></div>")));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(url.to_string());
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

fn out(ctx: &WebContext) -> String {
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let node = d.get_element_by_id(root, "out").expect("the out element");
    d.text_content(node)
}

/// The plan's first storage test: a response put under a request is answered by
/// `match` for that same request, and not for one that was never stored.
#[test]
fn a_put_entry_is_read_back_by_its_request() {
    let (ctx, mut interp) = setup("https://read.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
var out = document.getElementById('out');
(async function () {
  var cache = await caches.open('v1');
  await cache.put('/app.js', {
    status: 200,
    text: function () { return Promise.resolve('console.log(1);'); }
  });
  var hit = await cache.match('/app.js');
  var miss = await cache.match('/other.js');
  var body = hit ? await hit.text() : '';
  out.textContent = [hit ? hit.status : 'none', body, miss === undefined ? 'absent' : 'present',
    caches === window.caches ? 'same' : 'split'].join('|');
})();",
    );
    assert_eq!(
        out(&ctx),
        "200|console.log(1);|absent|same",
        "the entry comes back with its status and body, a request never stored answers undefined, and the bare and window names are one object"
    );
}

/// Cache Storage crosses a navigation, so the other half of the plan's question
/// is that a second origin in the same process is still another store.
#[test]
fn a_put_entry_is_never_served_to_another_origin() {
    let (ctx, mut interp) = setup("https://written.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(async function () {
  var cache = await caches.open('v1');
  await cache.put('/secret', {
    status: 200,
    text: function () { return Promise.resolve('app-only'); }
  });
  document.getElementById('out').textContent = 'written';
})();",
    );
    assert_eq!(out(&ctx), "written");

    ctx.set_page_url("https://other.test/page.html".to_string());
    run(
        &ctx,
        &mut interp,
        "\
(async function () {
  var cache = await caches.open('v1');
  var hit = await cache.match('/secret');
  document.getElementById('out').textContent = hit === undefined ? 'absent' : 'leaked: ' + (await hit.text());
})();",
    );
    assert_eq!(
        out(&ctx),
        "absent",
        "a cache with the same name on another origin must not answer with this one's entry"
    );
}

/// Everything else `caches` and `Cache` expose, so each method above is backed by
/// a test rather than by its presence on the object.
#[test]
fn cache_storage_lists_matches_and_deletes_its_entries() {
    let (ctx, mut interp) = setup("https://list.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(async function () {
  var cache = await caches.open('v1');
  await cache.put('/a', { status: 200, text: function () { return Promise.resolve('A'); } });
  var names = await caches.keys();
  var has = await caches.has('v1');
  var across = await caches.match('/a');
  var deleted = await cache.delete('/a');
  var after = await cache.match('/a');
  var removed = await caches.delete('v1');
  var gone = await caches.has('v1');
  document.getElementById('out').textContent = [
    names.join(','), String(has), across ? across.status : 'none',
    String(deleted), after === undefined ? 'absent' : 'present',
    String(removed), String(gone)
  ].join('|');
})();",
    );
    assert_eq!(
        out(&ctx),
        "v1|true|200|true|absent|true|false",
        "keys, has, the storage-wide match, and both deletes answer real state"
    );
}

/// The quota is the point of a budget: once the origin's 4096 bytes are full, a
/// write is refused with `QuotaExceededError`, it is not stored, and the entry
/// already there still reads back. A same-size overwrite still fits, because the
/// bytes it replaces are freed first.
#[test]
fn a_write_past_the_quota_is_refused_and_changes_nothing() {
    let (ctx, mut interp) = setup("https://quota.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(async function () {
  var cache = await caches.open('v1');
  var chunk = 'x';
  for (var d = 0; d < 10; d++) { chunk = chunk + chunk; }
  await cache.put('/keep', { status: 200, body: 'small' });
  var stored = 0;
  var name = 'none';
  for (var i = 0; i < 64; i++) {
    try { await cache.put('/big' + i, { status: 200, body: chunk }); stored++; }
    catch (e) { name = String(e); break; }
  }
  var keep = await cache.match('/keep');
  var refused = await cache.match('/big' + stored);
  var rewrite = 'accepted';
  try { await cache.put('/keep', { status: 200, body: 'small' }); }
  catch (e) { rewrite = String(e); }
  var estimate = await navigator.storage.estimate();
  document.getElementById('out').textContent = [
    stored > 0 && stored < 64 ? 'partial' : 'wrong',
    name.split(':')[0],
    keep ? (await keep.text()) : 'lost',
    refused === undefined ? 'absent' : 'stored',
    rewrite,
    estimate.quota === 4096 ? 'reported' : 'wrong:' + estimate.quota
  ].join('|');
})();",
    );
    assert_eq!(
        out(&ctx),
        "partial|QuotaExceededError|small|absent|accepted|reported",
        "the write that does not fit is refused, leaves the stored entry alone, and the reported quota is the one enforced"
    );
}

/// An opaque origin (`file:`, `data:`) has no storage to share: the spec answers
/// `SecurityError`, and a shared "null" bucket would let one local file read
/// another's entries.
#[test]
fn an_opaque_origin_gets_no_cache_storage() {
    let (ctx, mut interp) = setup("file:///tmp/local.html");
    run(
        &ctx,
        &mut interp,
        "\
caches.open('v1').then(
  function () { document.getElementById('out').textContent = 'opened'; },
  function (error) { document.getElementById('out').textContent = String(error); }
);",
    );
    let answer = out(&ctx);
    assert!(
        answer.starts_with("SecurityError"),
        "an opaque origin's caches.open must reject with SecurityError, got {answer:?}"
    );
}
