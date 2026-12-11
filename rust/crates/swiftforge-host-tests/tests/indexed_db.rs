//! `indexedDB` driven from page script: a record written in a transaction is
//! read back in a later one and in a later document of the same origin, no other
//! origin sees it, and a database whose bytes do not fit the quota changes
//! nothing.
//!
//! Every event here is a real task: the engine's timer queue delivers
//! `onsuccess`, `oncomplete` and `onerror` after the statement that started them,
//! so the handlers are assigned the way a page assigns them and the event loop
//! pump is what runs them.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

/// A small per-origin budget, set once for this test binary: each test fills it
/// in a few writes instead of 64 MiB, and one value cannot be a policy of two
/// threads.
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

/// Create `notes` at version 1 with a `pages` store keyed by `id`, then write
/// one record in a readwrite transaction.
const CREATE_AND_WRITE: &str = "\
(function () {
  var open = indexedDB.open('notes', 1);
  open.onupgradeneeded = function (event) {
    event.target.result.createObjectStore('pages', { keyPath: 'id' });
  };
  open.onsuccess = function () {
    var db = open.result;
    var tx = db.transaction('pages', 'readwrite');
    tx.objectStore('pages').put({ id: 1, title: 'first' });
    tx.oncomplete = function () {
      document.getElementById('out').textContent = 'written';
    };
  };
  open.onerror = function () {
    document.getElementById('out').textContent = 'open failed: ' + open.error.name;
  };
})();";

/// Read record 1 of `notes`' `pages` store into the out element.
const READ_ONE: &str = "\
(function () {
  var open = indexedDB.open('notes');
  open.onsuccess = function () {
    var get;
    // A database the page never created has no store, and asking a transaction
    // for one throws — as it does in a browser.
    try {
      get = open.result.transaction('pages').objectStore('pages').get(1);
    } catch (error) {
      document.getElementById('out').textContent = 'missing';
      return;
    }
    get.onsuccess = function () {
      var value = get.result;
      document.getElementById('out').textContent =
        value === undefined ? 'missing' : value.title;
    };
  };
  open.onerror = function () {
    document.getElementById('out').textContent = 'open failed: ' + open.error.name;
  };
})();";

/// The plan's first test: the write and the read are separate transactions, and
/// the read sees what the write committed.
#[test]
fn a_value_written_in_a_transaction_reads_back_in_a_later_transaction() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(&ctx, &mut interp, CREATE_AND_WRITE);
    assert_eq!(out(&ctx), "written", "the upgrade and the put both ran");

    run(&ctx, &mut interp, READ_ONE);
    assert_eq!(out(&ctx), "first", "the later transaction reads the record");
}

/// A database crosses a navigation, as it does in a browser: the next document
/// of the same origin opens it without an upgrade and reads the record.
#[test]
fn a_value_survives_into_a_later_document_of_the_same_origin() {
    let (first, mut interp) = setup("https://app.test/first.html");
    run(&first, &mut interp, CREATE_AND_WRITE);
    assert_eq!(out(&first), "written");

    let (second, mut interp) = setup("https://app.test/second.html");
    run(&second, &mut interp, READ_ONE);
    assert_eq!(
        out(&second),
        "first",
        "the later document reads the record the first one stored"
    );
}

/// The partition is the origin's: another site opens a database of the same name
/// and gets a new one, with no record in it.
#[test]
fn another_origin_never_sees_the_store() {
    let (first, mut interp) = setup("https://app.test/page.html");
    run(&first, &mut interp, CREATE_AND_WRITE);
    assert_eq!(out(&first), "written");

    let (other, mut interp) = setup("https://other.test/page.html");
    run(&other, &mut interp, READ_ONE);
    assert_eq!(
        out(&other),
        "missing",
        "another origin's database of the same name is empty"
    );
}

/// A write that does not fit the 4096-byte budget is refused with
/// `QuotaExceededError`, and neither the record before it nor the records that
/// did fit are lost: a refusal changes nothing.
#[test]
fn a_write_past_the_quota_is_refused_and_changes_nothing() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(function () {
  var open = indexedDB.open('notes', 1);
  open.onupgradeneeded = function (event) {
    event.target.result.createObjectStore('pages', { keyPath: 'id' });
  };
  open.onsuccess = function () {
    var db = open.result;
    var tx = db.transaction('pages', 'readwrite');
    tx.objectStore('pages').put({ id: 1, title: 'keep' });
    tx.oncomplete = function () {
      var chunk = 'x';
      for (var d = 0; d < 14; d++) { chunk = chunk + chunk; }
      var big = db.transaction('pages', 'readwrite');
      var store = big.objectStore('pages');
      var failure = '';
      var stored = 0;
      for (var i = 0; i < 16; i++) {
        var request = store.put({ id: 100 + i, title: chunk });
        request.onerror = function (event) {
          failure = String(event.target.error.name);
        };
        stored++;
      }
      big.oncomplete = function () {
        var read = db.transaction('pages').objectStore('pages').get(1);
        read.onsuccess = function () {
          document.getElementById('out').textContent = [
            failure, read.result.title
          ].join('|');
        };
      };
    };
  };
})();",
    );
    assert_eq!(
        out(&ctx),
        "QuotaExceededError|keep",
        "the oversized write is refused and the earlier record survives"
    );
}

/// An opaque origin gets no database at all: the spec's `SecurityError`, not a
/// bucket every local file shares.
#[test]
fn an_opaque_origin_gets_no_database() {
    let (ctx, mut interp) = setup("file:///tmp/local.html");
    run(
        &ctx,
        &mut interp,
        "\
(function () {
  var open = indexedDB.open('notes', 1);
  open.onsuccess = function () {
    document.getElementById('out').textContent = 'opened';
  };
  open.onerror = function () {
    document.getElementById('out').textContent = open.error.name;
  };
})();",
    );
    assert_eq!(
        out(&ctx),
        "SecurityError",
        "an opaque origin is refused before any record is touched"
    );
}

/// A higher version runs `onupgradeneeded` once, with the old and the new
/// number, and the records of the old version are still there afterwards.
#[test]
fn upgrading_a_version_runs_onupgradeneeded_once_and_keeps_the_old_keys() {
    let (first, mut interp) = setup("https://app.test/first.html");
    run(&first, &mut interp, CREATE_AND_WRITE);
    assert_eq!(out(&first), "written");

    let (second, mut interp) = setup("https://app.test/second.html");
    run(
        &second,
        &mut interp,
        "\
(function () {
  var upgrades = 0;
  var open = indexedDB.open('notes', 2);
  open.onupgradeneeded = function (event) {
    upgrades++;
    event.target.result.createObjectStore('meta');
    document.getElementById('out').textContent = [
      upgrades, event.oldVersion, event.newVersion
    ].join('|');
  };
  open.onsuccess = function () {
    var db = open.result;
    var get = db.transaction('pages').objectStore('pages').get(1);
    get.onsuccess = function () {
      document.getElementById('out').textContent =
        document.getElementById('out').textContent + '|' + get.result.title + '|' + db.version;
    };
  };
})();",
    );
    assert_eq!(
        out(&second),
        "1|1|2|first|2",
        "one upgrade, from version 1 to 2, and the old record still reads"
    );
}

/// Records come back in key order, and a cursor walks that same order: this is
/// what `getAll` and an iteration over a store rely on.
#[test]
fn records_come_back_in_key_order_and_a_cursor_walks_them() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(function () {
  var open = indexedDB.open('notes', 1);
  open.onupgradeneeded = function (event) {
    event.target.result.createObjectStore('pages', { keyPath: 'id' });
  };
  open.onsuccess = function () {
    var db = open.result;
    var tx = db.transaction('pages', 'readwrite');
    var store = tx.objectStore('pages');
    store.put({ id: 10, title: 'ten' });
    store.put({ id: 9, title: 'nine' });
    store.put({ id: 1, title: 'one' });
    tx.oncomplete = function () {
      var all = db.transaction('pages').objectStore('pages').getAll();
      all.onsuccess = function () {
        var order = all.result.map(function (row) { return row.title; }).join(',');
        var walked = [];
        var cursorRequest = db.transaction('pages').objectStore('pages').openCursor();
        cursorRequest.onsuccess = function () {
          var cursor = cursorRequest.result;
          if (!cursor) {
            document.getElementById('out').textContent =
              order + '|' + walked.join(',');
            return;
          }
          walked.push(cursor.value.title);
          cursor.continue();
        };
      };
    };
  };
})();",
    );
    assert_eq!(
        out(&ctx),
        "one,nine,ten|one,nine,ten",
        "`getAll` and the cursor both walk numeric key order, not text order"
    );
}

/// An index answers by its own key path, and a record with no such property is
/// not in the index.
#[test]
fn an_index_answers_by_its_own_key_path() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(function () {
  var open = indexedDB.open('notes', 1);
  open.onupgradeneeded = function (event) {
    var store = event.target.result.createObjectStore('pages', { keyPath: 'id' });
    store.createIndex('byKind', 'kind');
  };
  open.onsuccess = function () {
    var db = open.result;
    var tx = db.transaction('pages', 'readwrite');
    var store = tx.objectStore('pages');
    store.put({ id: 1, kind: 'note', title: 'a' });
    store.put({ id: 2, kind: 'task', title: 'b' });
    store.put({ id: 3, kind: 'note', title: 'c' });
    store.put({ id: 4, title: 'no kind' });
    tx.oncomplete = function () {
      var index = db.transaction('pages').objectStore('pages').index('byKind');
      var found = index.getAll('note');
      found.onsuccess = function () {
        var titles = found.result.map(function (row) { return row.title; }).join(',');
        var counted = index.count('note');
        counted.onsuccess = function () {
          document.getElementById('out').textContent = titles + '|' + counted.result;
        };
      };
    };
  };
})();",
    );
    assert_eq!(
        out(&ctx),
        "a,c|2",
        "the index answers only the records whose own key matches, in primary-key order"
    );
}

/// A key path that names nothing is a `DataError`, and nothing is written: the
/// store does not grow a record with an invented key.
#[test]
fn a_value_without_its_key_path_is_refused() {
    let (ctx, mut interp) = setup("https://app.test/page.html");
    run(
        &ctx,
        &mut interp,
        "\
(function () {
  var open = indexedDB.open('notes', 1);
  open.onupgradeneeded = function (event) {
    event.target.result.createObjectStore('pages', { keyPath: 'id' });
  };
  open.onsuccess = function () {
    var db = open.result;
    var store = db.transaction('pages', 'readwrite').objectStore('pages');
    var request = store.put({ title: 'no id' });
    request.onerror = function () {
      var count = db.transaction('pages').objectStore('pages').count();
      count.onsuccess = function () {
        document.getElementById('out').textContent =
          request.error.name + '|' + count.result;
      };
    };
  };
})();",
    );
    assert_eq!(
        out(&ctx),
        "DataError|0",
        "the record is refused and the store stays empty"
    );
}
