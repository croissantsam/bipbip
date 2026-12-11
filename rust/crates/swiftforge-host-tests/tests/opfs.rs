//! `navigator.storage` driven from page script: a file written by one document
//! is read by a later document of the same origin, and by no other origin.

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

const WRITE: &str = "\
(async function () {
  var root = await navigator.storage.getDirectory();
  var handle = await root.getFileHandle('notes.txt', { create: true });
  var writable = await handle.createWritable();
  await writable.write('hello');
  await writable.close();
  document.getElementById('out').textContent = 'written';
})();";

/// The plan's OPFS test: the bytes a document wrote are there for the next
/// document of the same origin, and `estimate()` counts them.
#[test]
fn a_written_file_is_read_back_in_a_later_document() {
    let (first, mut interp) = setup("https://app.test/first.html");
    run(&first, &mut interp, WRITE);
    assert_eq!(out(&first), "written");

    let (second, mut interp) = setup("https://app.test/second.html");
    run(
        &second,
        &mut interp,
        "\
(async function () {
  var root = await navigator.storage.getDirectory();
  var handle = await root.getFileHandle('notes.txt');
  var file = await handle.getFile();
  var text = await file.text();
  var estimate = await navigator.storage.estimate();
  document.getElementById('out').textContent = [
    text, file.size, estimate.usage >= 5 ? 'counted' : 'uncounted'
  ].join('|');
})();",
    );
    assert_eq!(
        out(&second),
        "hello|5|counted",
        "the later document reads the file back with its size, and the write is charged to the origin's usage"
    );
}

/// The file tree is per origin: another origin opens the same name and finds
/// nothing, and its own write does not touch the first one's file.
#[test]
fn another_origin_never_sees_the_file() {
    let (first, mut interp) = setup("https://app.test/first.html");
    run(&first, &mut interp, WRITE);
    assert_eq!(out(&first), "written");

    let (other, mut interp) = setup("https://other.test/page.html");
    run(
        &other,
        &mut interp,
        "\
(async function () {
  var root = await navigator.storage.getDirectory();
  try {
    await root.getFileHandle('notes.txt');
    document.getElementById('out').textContent = 'leaked';
  } catch (error) {
    document.getElementById('out').textContent = String(error);
  }
})();",
    );
    let answer = out(&other);
    assert!(
        answer.starts_with("NotFoundError"),
        "another origin must not see the file, got {answer:?}"
    );
}

/// A path that climbs out of the origin's tree is refused, and nothing is
/// written: the store's own check is what answers, not a name filter here.
#[test]
fn a_path_that_climbs_out_of_the_tree_is_refused() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(async function () {
  var root = await navigator.storage.getDirectory();
  try {
    await root.getFileHandle('../escape.txt', { create: true });
    document.getElementById('out').textContent = 'written';
  } catch (error) {
    document.getElementById('out').textContent = String(error);
  }
})();",
    );
    let answer = out(&ctx);
    assert!(
        answer.starts_with("TypeError"),
        "a path with `..` must be refused as a TypeError, got {answer:?}"
    );
}

/// A file write past the origin's 4096 bytes is refused when it commits, and the
/// refusal costs nothing: `estimate().usage` is the same before and after, and a
/// file written earlier still reads back. The writable's `write` buffers, so the
/// quota can only be answered by `close`.
#[test]
fn a_write_past_the_quota_is_refused_and_changes_nothing() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(async function () {
  var root = await navigator.storage.getDirectory();
  var keep = await root.getFileHandle('keep.txt', { create: true });
  var kept = await keep.createWritable();
  await kept.write('small');
  await kept.close();
  var chunk = 'x';
  for (var d = 0; d < 10; d++) { chunk = chunk + chunk; }
  var stored = 0;
  var name = 'none';
  var before = 0;
  var after = -1;
  for (var i = 0; i < 64; i++) {
    var handle = await root.getFileHandle('big' + i + '.txt', { create: true });
    before = (await navigator.storage.estimate()).usage;
    try {
      var writable = await handle.createWritable();
      await writable.write(chunk);
      await writable.close();
      stored++;
    } catch (e) {
      name = String(e);
      after = (await navigator.storage.estimate()).usage;
      break;
    }
  }
  var readback = await (await (await root.getFileHandle('keep.txt')).getFile()).text();
  document.getElementById('out').textContent = [
    stored > 0 && stored < 64 ? 'partial' : 'wrong',
    name.split(':')[0],
    readback,
    after === before ? 'unchanged' : 'changed:' + before + '/' + after
  ].join('|');
})();",
    );
    assert_eq!(
        out(&ctx),
        "partial|QuotaExceededError|small|unchanged",
        "the file that does not fit is refused, the usage it would have cost is not charged, and the earlier file survives"
    );
}

/// An opaque origin gets no file system: the spec's `SecurityError`, not a
/// bucket shared by every local file.
#[test]
fn an_opaque_origin_gets_no_files() {
    let (ctx, mut interp) = setup("file:///tmp/local.html");
    run(
        &ctx,
        &mut interp,
        "\
navigator.storage.getDirectory().then(
  function () { document.getElementById('out').textContent = 'opened'; },
  function (error) { document.getElementById('out').textContent = String(error); }
);",
    );
    let answer = out(&ctx);
    assert!(
        answer.starts_with("SecurityError"),
        "an opaque origin must be refused with SecurityError, got {answer:?}"
    );
}
