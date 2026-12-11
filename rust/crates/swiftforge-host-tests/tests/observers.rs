//! `IntersectionObserver` / `ResizeObserver`: entries are computed from the
//! boxes the host published, and delivered by an explicit flush.

use swiftforge_dom::NodeId;
use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, LayoutBoxRect, LayoutSnapshot, WebContext};

const HTML: &str = "<div id='top'>top</div><div id='below'>below</div>";

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(parse(html)));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

/// Run a script; the flush is left to the caller so a test can tell delivery
/// apart from registration.
fn run(interp: &mut Interpreter, js: &str) -> String {
    let prog = swiftforge_js::parse(js).unwrap_or_else(|e| panic!("parse error: {e}"));
    interp
        .run(&prog)
        .unwrap_or_else(|e| panic!("runtime error: {e}"))
        .to_string()
}

fn node(ctx: &WebContext, id: &str) -> NodeId {
    let dom = ctx.state.dom.borrow();
    dom.get_element_by_id(dom.root(), id)
        .unwrap_or_else(|| panic!("no #{id} in the document"))
}

/// Publish a frame: 1024x768 viewport, no scroll, the given border boxes.
fn publish(ctx: &WebContext, revision: u64, boxes: &[(&str, f32, f32, f32, f32)]) {
    publish_scrolled(ctx, revision, 0.0, boxes);
}

fn publish_scrolled(
    ctx: &WebContext,
    revision: u64,
    scroll_y: f32,
    boxes: &[(&str, f32, f32, f32, f32)],
) {
    let rects: Vec<LayoutBoxRect> = boxes
        .iter()
        .map(|(id, x, y, w, h)| LayoutBoxRect {
            document: 0,
            node: node(ctx, id),
            x: *x,
            y: *y,
            width: *w,
            height: *h,
        })
        .collect();
    ctx.set_layout_snapshot(LayoutSnapshot::new(
        revision,
        (1024.0, 768.0),
        (0.0, scroll_y),
        rects,
    ));
}

const OBSERVE: &str = "window.log = [];\
     var io = new IntersectionObserver(function(entries, observer) {\
         for (var i = 0; i < entries.length; i++) {\
             var e = entries[i];\
             window.log.push(e.target.id + '|' + e.isIntersecting + '|'\
                 + Math.round(e.intersectionRatio * 100) + '|'\
                 + Math.round(e.boundingClientRect.top) + '|'\
                 + Math.round(e.rootBounds.height) + '|' + (observer === io));\
         }\
     });\
     io.observe(document.getElementById('top'));\
     io.observe(document.getElementById('below'));";

#[test]
fn intersection_observer_uses_the_host_boxes_and_only_on_change() {
    let (ctx, mut interp) = setup(HTML);
    publish(
        &ctx,
        1,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 1000.0, 1024.0, 200.0)],
    );
    run(&mut interp, OBSERVE);
    // Registration alone reports nothing: a browser queues an observer task.
    assert_eq!(run(&mut interp, "window.log.length"), "0");

    ctx.flush_observers(&mut interp).unwrap();
    // `#top` is inside the 1024x768 viewport, `#below` starts at y=1000.
    assert_eq!(
        run(&mut interp, "window.log.join(',')"),
        "top|true|100|0|768|true,below|false|0|1000|768|true"
    );

    // Same revision: the frame did not move, so the flush reports nothing.
    run(&mut interp, "window.log = []");
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.length"), "0");

    // A new frame that moves `#below` into view reports that target only.
    publish(
        &ctx,
        2,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 200.0, 1024.0, 200.0)],
    );
    run(&mut interp, "window.log = []");
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(
        run(&mut interp, "window.log.join(',')"),
        "below|true|100|200|768|true"
    );

    // Re-observing reports again even though the frame is unchanged.
    run(&mut interp, "window.log = []; io.observe(document.getElementById('top'));");
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(
        run(&mut interp, "window.log.join(',')"),
        "top|true|100|0|768|true"
    );
}

/// The revision identifies the frame: re-publishing different boxes under a
/// revision the flush already consumed reports nothing, a new revision does.
#[test]
fn a_republished_revision_is_treated_as_the_same_frame() {
    let (ctx, mut interp) = setup(HTML);
    publish(
        &ctx,
        1,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 1000.0, 1024.0, 200.0)],
    );
    run(&mut interp, OBSERVE);
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.length"), "2");

    // Same revision with different boxes: the host broke the revision contract,
    // so the flush trusts the frame it already consumed.
    run(&mut interp, "window.log = []");
    publish(
        &ctx,
        1,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 200.0, 1024.0, 200.0)],
    );
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.length"), "0");

    // A new revision reports the box that moved.
    publish(
        &ctx,
        2,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 200.0, 1024.0, 200.0)],
    );
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(
        run(&mut interp, "window.log.join(',')"),
        "below|true|100|200|768|true"
    );
}

#[test]
fn a_scrolled_snapshot_moves_the_viewport_root() {
    let (ctx, mut interp) = setup(HTML);
    publish_scrolled(
        &ctx,
        1,
        0.0,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 1000.0, 1024.0, 200.0)],
    );
    run(&mut interp, OBSERVE);
    ctx.flush_observers(&mut interp).unwrap();
    run(&mut interp, "window.log = []");

    // Scrolling by 950px brings `#below` (y=1000..1200) into the viewport.
    publish_scrolled(
        &ctx,
        2,
        950.0,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 1000.0, 1024.0, 200.0)],
    );
    ctx.flush_observers(&mut interp).unwrap();
    // `#below` enters the viewport and `#top` (0..100) leaves it: both change.
    assert_eq!(
        run(&mut interp, "window.log.join(',')"),
        "top|false|0|0|768|true,below|true|100|1000|768|true"
    );
}

#[test]
fn resize_observer_uses_the_host_boxes_and_only_on_change() {
    let (ctx, mut interp) = setup(HTML);
    publish(&ctx, 1, &[("top", 0.0, 0.0, 1024.0, 100.0)]);
    run(
        &mut interp,
        "window.log = [];\
         var ro = new ResizeObserver(function(entries) {\
             for (var i = 0; i < entries.length; i++) {\
                 var r = entries[i].contentRect;\
                 window.log.push(entries[i].target.id + '|'\
                     + Math.round(r.width) + 'x' + Math.round(r.height) + '|'\
                     + Math.round(r.top));\
             }\
         });\
         ro.observe(document.getElementById('top'));",
    );
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.join(',')"), "top|1024x100|0");

    run(&mut interp, "window.log = []");
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.length"), "0");

    publish(&ctx, 2, &[("top", 0.0, 0.0, 1024.0, 300.0)]);
    run(&mut interp, "window.log = []");
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.join(',')"), "top|1024x300|0");
}

#[test]
fn without_a_host_layout_observers_report_nothing() {
    let (ctx, mut interp) = setup(HTML);
    run(&mut interp, OBSERVE);
    // No snapshot: the web API has no geometry it may trust, so it reports
    // nothing instead of laying the document out a second time.
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.length"), "0");

    publish(&ctx, 1, &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 1000.0, 1.0, 1.0)]);
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(
        run(&mut interp, "window.log.join(',')"),
        "top|true|100|0|768|true,below|false|0|1000|768|true"
    );
}

#[test]
fn unobserve_and_disconnect_stop_delivery() {
    let (ctx, mut interp) = setup(HTML);
    publish(
        &ctx,
        1,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 1000.0, 1024.0, 200.0)],
    );
    run(
        &mut interp,
        "window.log = [];\
         var io = new IntersectionObserver(function(entries) {\
             for (var i = 0; i < entries.length; i++) {\
                 window.log.push(entries[i].target.id);\
             }\
         });\
         var top = document.getElementById('top');\
         var below = document.getElementById('below');\
         io.observe(top); io.observe(below);",
    );
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.join(',')"), "top,below");

    run(&mut interp, "window.log = []; io.unobserve(top);");
    publish(
        &ctx,
        2,
        &[("top", 0.0, 0.0, 1024.0, 100.0), ("below", 0.0, 200.0, 1024.0, 200.0)],
    );
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.join(',')"), "below");

    run(&mut interp, "window.log = []; io.disconnect(); io.observe(top);");
    publish(&ctx, 3, &[("top", 0.0, 0.0, 1024.0, 500.0)]);
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.length"), "0");
    assert_eq!(ctx.has_observers(), false);
}

#[test]
fn observer_api_shape_and_errors() {
    let (_ctx, mut interp) = setup(HTML);
    let shape = run(
        &mut interp,
        "var io = new IntersectionObserver(function(){});\
         var ro = new ResizeObserver(function(){});\
         var no_cb = ''; try { new IntersectionObserver(); } catch (e) { no_cb = e.name; }\
         var bad_threshold = ''; try { new IntersectionObserver(function(){}, { threshold: 2 }); } catch (e) { bad_threshold = e.name; }\
         [typeof IntersectionObserver, typeof ResizeObserver, typeof io.observe,\
          typeof io.unobserve, typeof io.disconnect, typeof io.takeRecords,\
          typeof ro.observe, typeof ro.unobserve, typeof ro.disconnect,\
          Array.isArray(io.takeRecords()), no_cb, bad_threshold].join('|')",
    );
    assert_eq!(
        shape,
        "function|function|function|function|function|function|function|function|function|true|TypeError|RangeError"
    );
}

#[test]
fn event_loop_flushes_observers_after_a_script() {
    let (ctx, mut interp) = setup(HTML);
    publish(&ctx, 1, &[("below", 0.0, 1000.0, 1024.0, 200.0)]);
    let prog = swiftforge_js::parse(
        "window.log = [];\
         new IntersectionObserver(function(entries) {\
             for (var i = 0; i < entries.length; i++) {\
                 window.log.push(entries[i].target.id + ':' + entries[i].isIntersecting);\
             }\
         }).observe(document.getElementById('below'));",
    )
    .unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        run(&mut interp, "window.log.join(',')"),
        "below:false",
        "a pump must deliver the queued observer entries from the host layout"
    );
}

#[test]
fn documented_observer_limits_match_the_engine() {
    let (ctx, mut interp) = setup(HTML);
    // An element `root` is ignored: the root is always the snapshot's viewport.
    assert_eq!(
        run(
            &mut interp,
            "var io = new IntersectionObserver(function () {}, \
                 { root: document.getElementById('top'), rootMargin: '10px 20px' }); \
             String(io.root) + '|' + io.rootMargin"
        ),
        "null|10px 20px 10px 20px"
    );
    // `rootMargin` takes px values only: a percentage throws the documented
    // error, while a unitless value is accepted (JS rejects it).
    assert_eq!(
        run(
            &mut interp,
            "try { new IntersectionObserver(function () {}, { rootMargin: '10%' }); \
                 'accepted' } catch (e) { e.name + ': ' + e.message }"
        ),
        "TypeError: rootMargin must be one to four px values"
    );
    assert_eq!(
        run(
            &mut interp,
            "var loose = new IntersectionObserver(function () {}, { rootMargin: '5' }); \
             loose.rootMargin"
        ),
        "5px 5px 5px 5px"
    );
    // The margin grows the root by those amounts: a box just below the viewport
    // is outside a plain root and inside a root grown by 30 px.
    publish(&ctx, 1, &[("below", 0.0, 790.0, 100.0, 10.0)]);
    run(
        &mut interp,
        "window.marks = []; \
         var plain = new IntersectionObserver(function (es) { \
             window.marks.push('plain:' + es[0].isIntersecting); \
         }); \
         var grown = new IntersectionObserver(function (es) { \
             window.marks.push('grown:' + es[0].isIntersecting); \
         }, { rootMargin: '30px' }); \
         plain.observe(document.getElementById('below')); \
         grown.observe(document.getElementById('below'));",
    );
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(
        run(&mut interp, "window.marks.join(',')"),
        "plain:false,grown:true"
    );
    // `contentRect` is the box the host published, and `takeRecords()` is empty
    // because the flush delivered synchronously (`ResizeObserver` has none).
    publish(&ctx, 2, &[("top", 0.0, 0.0, 120.0, 60.0)]);
    run(
        &mut interp,
        "window.log = []; \
         var ro = new ResizeObserver(function (entries) { \
             window.log.push(Math.round(entries[0].contentRect.width) + 'x' \
                 + Math.round(entries[0].contentRect.height)); \
         }); \
         ro.observe(document.getElementById('top'));",
    );
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.join(',')"), "120x60");
    assert_eq!(
        run(
            &mut interp,
            "typeof ro.takeRecords + '/' + String(io.takeRecords().length)"
        ),
        "undefined/0"
    );
}

/// A node inside an `<iframe>` lives in a nested document (`docKey` > 0) whose
/// boxes the host never publishes, so an observer on it gets the zero rectangle
/// the flush substitutes for a missing box (docs/standards/js.md).
#[test]
fn an_observer_on_a_node_in_an_iframe_gets_a_zero_rectangle() {
    let dir = std::env::temp_dir().join(format!(
        "swiftforge-frame-observer-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("inner.html"), "<div id='inner'>x</div>").unwrap();

    let (ctx, mut interp) = setup("<iframe id='f'></iframe><div id='top'>top</div>");
    *ctx.state.mirror_root.borrow_mut() = dir.to_string_lossy().into_owned();
    // The `src` setter schedules the frame load as a 0 timer; running a script
    // through the event loop pumps it, so this is the real `load_frame` path.
    let prog = swiftforge_js::parse("document.getElementById('f').src = 'inner.html';").unwrap();
    EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    let doc_key = {
        let frames = ctx.state.frames.borrow();
        assert_eq!(frames.len(), 1, "the frame should have loaded");
        frames.values().next().unwrap().doc_key
    };
    assert!(doc_key > 0, "a nested document gets its own docKey");
    {
        let documents = ctx.state.documents.borrow();
        let nested = documents[doc_key].borrow();
        assert!(
            nested.get_element_by_id(nested.root(), "inner").is_some(),
            "the frame document should hold #inner"
        );
    }

    run(
        &mut interp,
        "window.log = []; \
         var io = new IntersectionObserver(function (entries) { \
             var e = entries[0]; \
             window.log.push(Math.round(e.boundingClientRect.width) + 'x' \
                 + Math.round(e.boundingClientRect.height) + '|' \
                 + Math.round(e.rootBounds.height) + '|' + e.isIntersecting + '|' \
                 + Math.round(e.intersectionRatio * 100)); \
         }); \
         io.observe(document.getElementById('f').contentDocument.getElementById('inner'));",
    );
    // The host published a frame for the main document only.
    publish(&ctx, 1, &[("top", 0.0, 0.0, 1024.0, 100.0)]);
    ctx.flush_observers(&mut interp).unwrap();
    assert_eq!(run(&mut interp, "window.log.join(',')"), "0x0|768|false|0");

    let _ = std::fs::remove_dir_all(&dir);
}
