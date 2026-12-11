//! End-to-end: the browser side drives the real renderer binary over pipes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use swiftforge_browser::{Frame, RendererCommand, Session, SessionState};

const PAGE: &str = "<html><head><style>\
div.box { width: 120px; height: 80px; background-color: #ff0000; }\
</style></head><body><div class=\"box\"></div></body></html>";

fn command() -> RendererCommand {
    RendererCommand::new(PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")))
        .with_viewport(200, 150)
}

fn wait_for_frame(session: &mut Session) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(frame) = session.pump(Duration::from_millis(250)).expect("pump") {
            return frame;
        }
        if let SessionState::Crashed(reason) = session.state() {
            panic!("renderer died before producing a frame: {reason}");
        }
    }
    panic!("no frame within 20s; state = {:?}", session.state());
}

#[test]
fn renders_in_a_separate_process() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    assert_ne!(
        session.pid(),
        std::process::id(),
        "the renderer must be its own process"
    );

    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let frame = wait_for_frame(&mut session);

    assert_eq!((frame.width, frame.height), (200, 150));
    assert_eq!(frame.rgba.len(), 200 * 150 * 4, "RGBA8 frame");

    // The document actually painted: the red block is somewhere in the frame,
    // and the frame is not a blank canvas.
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 150 && p[1] < 90 && p[2] < 90)
        .count();
    assert!(
        red > 1000,
        "the red box should paint, got {red} red pixels of {}",
        frame.width * frame.height
    );
    assert!(
        frame.rgba.chunks_exact(4).any(|p| p != [255, 255, 255, 255]),
        "frame should not be uniformly white"
    );
    assert_eq!(session.committed_url(), Some("https://site.test/"));
    assert!(matches!(session.state(), SessionState::Idle));
}

#[test]
fn killing_the_renderer_is_contained_and_reload_recovers() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let first = wait_for_frame(&mut session);
    let first_pid = session.pid();

    session.kill().expect("kill");

    // Crash detection: the session notices and reports why.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(session.state(), SessionState::Crashed(_)) {
        assert!(Instant::now() < deadline, "crash was not detected");
        let _ = session.pump(Duration::from_millis(50));
    }

    // Recovery: a fresh renderer renders the same document again.
    session.reload().expect("reload");
    assert_ne!(session.pid(), first_pid, "reload must start a new process");
    let second = wait_for_frame(&mut session);
    assert_eq!(
        (second.width, second.height),
        (first.width, first.height),
        "reloaded frame keeps the viewport"
    );
    assert!(matches!(session.state(), SessionState::Idle));
}

#[test]
fn viewport_resize_reaches_the_renderer() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let frame = wait_for_frame(&mut session);
    assert_eq!(frame.width, 200);

    session.resize(320, 240).expect("resize");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(next) = session.pump(Duration::from_millis(250)).expect("pump") {
            if next.width == 320 {
                assert_eq!(next.height, 240);
                break;
            }
        }
        assert!(Instant::now() < deadline, "resize never rendered");
    }
}

const TEXT_PAGE: &str = "<html><head><style>\
body { margin: 0; background-color: #ffffff; }\
p { font-size: 48px; color: #0000ff; }\
</style></head><body><p>hello</p></body></html>";

#[test]
fn text_runs_reach_the_browser() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", TEXT_PAGE.as_bytes())
        .expect("load");
    let frame = wait_for_frame(&mut session);

    // The canvas itself paints no glyphs (`render_without_text`); text must
    // travel as runs or an out-of-process page shows no words at all.
    assert!(
        !frame.text_runs.is_empty(),
        "a page with text must send glyph runs"
    );
    let joined: String = frame.text_runs.iter().map(|r| r.text.as_str()).collect();
    assert!(joined.contains("hello"), "runs carried {joined:?}");

    let biggest = frame
        .text_runs
        .iter()
        .max_by(|a, b| a.font_size.partial_cmp(&b.font_size).unwrap())
        .expect("a run");
    assert!(biggest.font_size >= 40.0, "font size {}", biggest.font_size);
    assert!(biggest.baseline_y > 0.0, "baseline {}", biggest.baseline_y);
    assert_eq!(
        biggest.color,
        [0, 0, 255],
        "the run should carry the styled colour"
    );
}

#[test]
fn subresources_come_from_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.borrow_mut().push(request.url.clone());
        if request.url.ends_with("/style.css") {
            Ok(ResourceReply::new(
                "text/css",
                b"body { background-color: #00ff00; }".to_vec(),
            ))
        } else if request.url.ends_with("/logo.png") {
            Ok(ResourceReply::new("image/png", vec![0x89u8, b'P', b'N', b'G']))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><head><link rel='stylesheet' href='/style.css'></head>\
              <body><img src='/logo.png'></body></html>",
        )
        .expect("load");

    let frame = wait_for_frame(&mut session);

    // The stylesheet bytes came from the browser, and were applied: the page
    // paints the green background that only the stylesheet asks for.
    let green = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 150 && p[0] < 90 && p[2] < 90)
        .count();
    assert!(
        green > 1000,
        "the browser's stylesheet should paint the page green, got {green} px"
    );

    let seen = seen.borrow();
    assert!(
        seen.iter().any(|u| u == "https://site.test/style.css"),
        "the renderer never asked for the stylesheet: {seen:?}"
    );
    assert!(
        seen.iter().any(|u| u == "https://site.test/logo.png"),
        "the renderer never asked for the image: {seen:?}"
    );
}

const QUERY_PAGE: &str = "<html><head><style>\
body { margin: 0; }\
a { display: block; width: 200px; height: 60px; }\
div.tall { height: 2000px; background-color: #ff0000; }\
</style></head><body>\
<a href='https://site.test/next'>go</a>\
<div class='tall'></div></body></html>";

#[test]
fn queries_round_trip_to_the_renderer() {
    use swiftforge_browser::{SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", QUERY_PAGE.as_bytes())
        .expect("load");
    wait_for_frame(&mut session);

    let t = Duration::from_secs(10);
    assert_eq!(
        session.query(SessionQuery::EvalNumber("1 + 2".into()), t).unwrap(),
        SessionValue::Number(3.0)
    );
    assert_eq!(
        session.query(SessionQuery::EvalString("'a' + 'b'".into()), t).unwrap(),
        SessionValue::Text("ab".into())
    );
    match session.query(SessionQuery::NodeCount, t).unwrap() {
        SessionValue::Number(n) => assert!(n > 3.0, "node count {n}"),
        other => panic!("node count returned {other:?}"),
    }
    assert_eq!(
        session.query(SessionQuery::HasAnimations, t).unwrap(),
        SessionValue::Bool(false)
    );
    match session.query(SessionQuery::ContentHeight, t).unwrap() {
        SessionValue::Number(h) => assert!(h > 500.0, "content height {h}"),
        other => panic!("content height returned {other:?}"),
    }

    // Scrolling goes to the renderer and comes back as state.
    session.query(SessionQuery::SetScroll(100.0), t).unwrap();
    match session.query(SessionQuery::ScrollY, t).unwrap() {
        SessionValue::Number(y) => assert!((y - 100.0).abs() < 0.5, "scroll_y {y}"),
        other => panic!("scroll_y returned {other:?}"),
    }

    // Hit-testing follows the link, exactly what the shell's click path needs.
    // Scroll back first: the link is above the scrolled viewport.
    session.query(SessionQuery::SetScroll(0.0), t).unwrap();
    match session.query(SessionQuery::Click { x: 100.0, y: 30.0 }, t).unwrap() {
        SessionValue::Click(link) => assert_eq!(link.url, "https://site.test/next"),
        other => panic!("click returned {other:?}"),
    }

    // Script errors come back as errors, not as a hang.
    assert!(session
        .query(SessionQuery::EvalNumber("throw new Error('x')".into()), t)
        .is_err());
}

#[test]
fn queries_fail_when_the_renderer_is_gone() {
    use swiftforge_browser::SessionQuery;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    wait_for_frame(&mut session);
    session.kill().expect("kill");

    assert!(
        session
            .query(SessionQuery::NodeCount, Duration::from_secs(2))
            .is_err(),
        "a query against a dead renderer must not hang or succeed"
    );
}

#[test]
fn scripts_run_in_the_renderer() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.borrow_mut().push(request.url.clone());
        if request.url.ends_with("/app.js") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"window.n = 1; document.body.style.backgroundColor = '#00ff00';".to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    // External script first, inline second: the order the document declares.
    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:120px'></div>\
              <script src='/app.js'></script>\
              <script>window.n = window.n + 1;</script></body></html>",
        )
        .expect("load");

    let frame = wait_for_frame(&mut session);
    assert!(
        seen.borrow().iter().any(|u| u == "https://site.test/app.js"),
        "the renderer never asked for the external script: {:?}",
        seen.borrow()
    );
    assert_eq!(
        session
            .query(SessionQuery::EvalNumber("window.n".into()), Duration::from_secs(5))
            .unwrap(),
        SessionValue::Number(2.0),
        "external then inline script should leave window.n == 2"
    );
    let green = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 150 && p[0] < 90 && p[2] < 90)
        .count();
    assert!(
        green > 1000,
        "the browser-supplied script should have painted the page green, got {green} px"
    );
}

#[test]
fn script_fetch_goes_through_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded
            .borrow_mut()
            .push((request.url.clone(), format!("{:?}", request.kind)));
        if request.url.ends_with("/data.txt") {
            Ok(ResourceReply::new(
                "text/plain",
                b"hello from the browser".to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:40px'></div><script>\
              window.text = 'pending';\
              fetch('/data.txt').then(function (r) { return r.text(); })\
                .then(function (t) { window.text = t; });\
              </script></body></html>",
        )
        .expect("load");
    wait_for_frame(&mut session);

    let seen = seen.borrow();
    assert!(
        seen.iter().any(|(url, kind)| url == "https://site.test/data.txt" && kind != "Document"),
        "the renderer never asked the browser for /data.txt: {seen:?}"
    );
    drop(seen);

    let body = session
        .query(
            SessionQuery::EvalString("window.text".into()),
            Duration::from_secs(5),
        )
        .unwrap();
    // The renderer has no network of its own; this text can only come from the
    // browser's answer to its brokered fetch.
    assert_eq!(body, SessionValue::Text("hello from the browser".into()));
    assert!(
        session.console().is_empty(),
        "the fetch path logged errors: {:?}",
        session.console()
    );
}

#[test]
fn module_scripts_load_through_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.borrow_mut().push(request.url.clone());
        if request.url.ends_with("/app.mjs") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"import './dep.mjs';\nwindow.m = 'ok';".to_vec(),
            ))
        } else if request.url.ends_with("/dep.mjs") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"window.dep = 'yes';".to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:40px'></div>\
              <script type='module' src='/app.mjs'></script></body></html>",
        )
        .expect("load");
    wait_for_frame(&mut session);

    let seen = seen.borrow().clone();
    assert!(
        seen.iter().any(|u| u == "https://site.test/app.mjs"),
        "the entry module was never requested: {seen:?}"
    );
    assert!(
        seen.iter().any(|u| u == "https://site.test/dep.mjs"),
        "the imported module was never requested: {seen:?}"
    );

    // Both modules ran: the entry set `m`, the module it imports set `dep`.
    assert_eq!(
        session
            .query(SessionQuery::EvalString("window.m".into()), Duration::from_secs(5))
            .unwrap(),
        SessionValue::Text("ok".into())
    );
    assert_eq!(
        session
            .query(SessionQuery::EvalString("window.dep".into()), Duration::from_secs(5))
            .unwrap(),
        SessionValue::Text("yes".into())
    );
    assert!(
        session.console().is_empty(),
        "module loading logged errors: {:?}",
        session.console()
    );
}


#[test]
fn frame_state_arrives_with_every_frame() {
    use swiftforge_browser::SessionQuery;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", QUERY_PAGE.as_bytes())
        .expect("load");
    wait_for_frame(&mut session);

    // Polled state comes from the frame itself, not from a query.
    let info = session.cached_state().expect("frame state after load");
    assert!(
        info.content_height > 500.0,
        "content height {} for a 2000px page",
        info.content_height
    );
    assert!(info.node_count > 3, "node count {}", info.node_count);
    assert!(!info.has_animations, "the page has no animation");
    assert_eq!(info.scroll_y, 0.0);

    // Scrolling produces a frame whose state carries the new offset.
    session
        .query(SessionQuery::SetScroll(100.0), Duration::from_secs(10))
        .unwrap();
    wait_for_frame(&mut session);
    assert!(
        (session.scroll_y() - 100.0).abs() < 0.5,
        "cached scroll_y {} after scrolling to 100",
        session.scroll_y()
    );
}

#[test]
fn frames_travel_through_shared_memory() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let frame = wait_for_frame(&mut session);
    assert!(
        session.shared_frames(),
        "the renderer should hand its frame buffer over instead of copying pixels"
    );
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the shared frame lost the red box: {red} px");
}

#[test]
fn copied_frames_still_work_when_sharing_is_off() {
    let mut session = Session::spawn(command().with_args(["--no-shared-frames".to_string()]))
        .expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let frame = wait_for_frame(&mut session);

    assert!(
        !session.shared_frames(),
        "with --no-shared-frames the pixels must come over the pipe"
    );
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the copied frame lost the red box: {red} px");
}

#[test]
fn an_unchanged_repaint_damages_nothing() {
    use swiftforge_browser::SessionQuery;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let before = wait_for_frame(&mut session);

    session
        .query(SessionQuery::Render, Duration::from_secs(10))
        .expect("render");
    let frame = wait_for_frame(&mut session);
    assert!(
        session.last_damage().is_empty(),
        "repainting an unchanged page reported damage: {:?}",
        session.last_damage()
    );
    assert!(
        before.rgba == frame.rgba,
        "an unchanged repaint changed pixels"
    );
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the frame should still show the red box: {red} px");
}

#[test]
fn damage_only_covers_the_changed_area() {
    use swiftforge_browser::SessionQuery;

    const STYLED: &str = "<html><head><style>body{margin:0}div{width:120px;height:80px;background-color:#ff0000}</style></head><body><div id='b'></div></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", STYLED.as_bytes()).expect("load");
    wait_for_frame(&mut session);

    session
        .query(
            SessionQuery::Eval("document.getElementById('b').style.backgroundColor = '#0000ff';".into()),
            Duration::from_secs(10),
        )
        .expect("eval");
    let frame = wait_for_frame(&mut session);

    let damage = session.last_damage();
    assert_eq!(damage.len(), 1, "expected one damaged rect, got {damage:?}");
    let rect = damage[0];
    let area = u64::from(rect.width) * u64::from(rect.height);
    assert!(
        area < 200 * 150 / 2,
        "damage {rect:?} covers {area} px, which is most of the frame"
    );
    let blue = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count();
    assert!(blue > 5000, "the damaged rect was not patched in: {blue} blue px");
}

#[test]
fn damage_keeps_far_apart_changes_separate() {
    use swiftforge_browser::SessionQuery;

    const PAGE: &str = "<html><head><style>
        body{margin:0}
        div{position:absolute;width:20px;height:20px;background-color:#ff0000}
        #a{left:0;top:0}
        #b{left:0;top:130px}
    </style></head><body><div id='a'></div><div id='b'></div></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    wait_for_frame(&mut session);

    session
        .query(
            SessionQuery::Eval(
                "document.getElementById('a').style.backgroundColor = '#00ff00';\
                 document.getElementById('b').style.backgroundColor = '#0000ff';"
                    .into(),
            ),
            Duration::from_secs(10),
        )
        .expect("eval");
    let frame = wait_for_frame(&mut session);

    let damage = session.last_damage().to_vec();
    assert_eq!(damage.len(), 2, "expected two damaged bands, got {damage:?}");
    let covered: u64 = damage
        .iter()
        .map(|r| u64::from(r.width) * u64::from(r.height))
        .sum();
    assert!(
        covered < 200 * 150 / 4,
        "two 20x20 bands covered {covered} px of 30000"
    );
    let green = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count();
    let blue = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count();
    assert!(green > 300 && blue > 300, "patched frame: {green} green, {blue} blue px");
}

#[test]
fn scrolling_damages_the_newly_exposed_band() {
    use swiftforge_browser::SessionQuery;

    const PAGE: &str = "<html><head><style>
        body{margin:0}
        div{background-color:#ffffff}
        #top{position:absolute;left:0;top:0;width:60px;height:60px;background-color:#ff0000}
    </style></head><body><div style='width:200px;height:2000px'></div><div id='top'></div></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    wait_for_frame(&mut session);

    session
        .query(SessionQuery::SetScroll(40.0), Duration::from_secs(10))
        .expect("scroll");
    let frame = wait_for_frame(&mut session);

    assert!(
        (session.scroll_y() - 40.0).abs() < 0.5,
        "scroll_y is {}",
        session.scroll_y()
    );
    let damage = session.last_damage().to_vec();
    assert_eq!(damage.len(), 1, "expected one band, got {damage:?}");
    let band = damage[0];
    assert_eq!((band.x, band.width), (0, 200), "{band:?}");
    assert!(
        (39..=41).contains(&band.height),
        "scroll of 40 px damaged {} rows",
        band.height
    );
    assert_eq!(band.y as u32 + band.height, 150, "{band:?}");

    // The red box moved up by the scroll delta: rows 0..20 are still red and
    // the box no longer appears lower down.
    let row_colour = |y: usize| -> [u8; 4] {
        let i = (y * 200 + 10) * 4;
        [
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        ]
    };
    assert_eq!(row_colour(0), [255, 0, 0, 255], "top row should be red");
    assert_eq!(row_colour(19), [255, 0, 0, 255], "row 19 should be red");
    assert_eq!(row_colour(25), [255, 255, 255, 255], "row 25 should be white");
}

#[test]
fn a_cross_site_navigation_starts_a_new_renderer() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://a.test/", PAGE.as_bytes()).expect("load a");
    wait_for_frame(&mut session);
    let first_pid = session.pid();
    let first_site = session.site().map(str::to_string);

    session
        .load("https://b.test/", PAGE.as_bytes())
        .expect("load b");
    let frame = wait_for_frame(&mut session);

    assert_ne!(
        first_pid,
        session.pid(),
        "the renderer survived a cross-site navigation"
    );
    assert_ne!(first_site, session.site().map(str::to_string));
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the new renderer painted nothing: {red} px");
}

#[test]
fn a_same_site_navigation_keeps_the_renderer() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://a.test/one", PAGE.as_bytes()).expect("load one");
    wait_for_frame(&mut session);
    let first_pid = session.pid();

    session
        .load("https://a.test/two", PAGE.as_bytes())
        .expect("load two");
    let frame = wait_for_frame(&mut session);

    assert_eq!(
        first_pid,
        session.pid(),
        "a same-site navigation needlessly replaced the renderer"
    );
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the reused renderer painted nothing: {red} px");
}

#[test]
fn an_iframe_document_is_fetched_through_the_browser_and_painted() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.borrow_mut().push(request.url.clone());
        if request.url.ends_with("/frame.html") {
            Ok(ResourceReply::new(
                "text/html",
                b"<html><body style='margin:0'>\
                  <div style='width:100px;height:60px;background-color:#00ff00'></div>\
                  </body></html>"
                    .to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");
    let frame = wait_for_frame(&mut session);

    // The frame document came from the browser: the renderer has no network of
    // its own, so this is the only way it could have been loaded.
    let seen = seen.borrow().clone();
    assert!(
        seen.iter().any(|url| url == "https://site.test/frame.html"),
        "the frame document was never requested from the browser: {seen:?}"
    );

    let green = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count();
    assert!(
        green > 5000,
        "the browser-supplied frame document did not paint: {green} px"
    );
    // A same-site frame is this document's own: no child process.
    assert!(session.child_pids().is_empty(), "a same-site frame was isolated");
    // Clipped to the 100x60 box: everything below it is the parent's white.
    let below = (70 * 200 + 50) * 4;
    assert_eq!(
        &frame.rgba[below..below + 4],
        &[255, 255, 255, 255],
        "the frame content painted outside its box"
    );
}

#[test]
fn a_click_inside_a_frame_repaints_through_the_renderer() {
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_resource_handler(Box::new(|request| {
        if request.url.ends_with("/frame.html") {
            Ok(ResourceReply::new(
                "text/html",
                b"<html><body style='margin:0'>\
                  <div id='b' style='width:100px;height:60px;background-color:#ff0000'></div>\
                  <script>document.getElementById('b').addEventListener('click', function () {\
                    document.getElementById('b').style.backgroundColor = '#00ff00';\
                  });</script></body></html>"
                    .to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");
    let before = wait_for_frame(&mut session);
    let red = before
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 4000, "the frame starts red: {red} px");

    // The click is inside the frame, so it belongs to the frame's document and
    // the top document must not navigate.
    let value = session
        .query(
            SessionQuery::Click { x: 20.0, y: 20.0 },
            Duration::from_secs(10),
        )
        .expect("click");
    assert_eq!(
        value,
        SessionValue::Null,
        "a click inside a frame must not navigate the top document"
    );

    let after = wait_for_frame(&mut session);
    let green = after
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count();
    assert!(
        green > 4000,
        "the frame's click handler did not reach the shell: {green} green px"
    );
}

const GREEN_DOC: &str = "<html><body style='margin:0'>\
     <div style='width:100px;height:60px;background-color:#00ff00'></div>\
     </body></html>";

fn wait_for(
    session: &mut Session,
    mut done: impl FnMut(&Frame) -> bool,
) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(frame) = session.pump(Duration::from_millis(100)).expect("pump") {
            if done(&frame) {
                return frame;
            }
        }
        if let SessionState::Crashed(reason) = session.state() {
            panic!("renderer died before producing a matching frame: {reason}");
        }
    }
    panic!(
        "no matching frame within 20s; state = {:?}; children = {:?}; console = {:?}",
        session.state(),
        session.child_pids(),
        session.console()
    );
}

fn green_pixels(frame: &Frame) -> usize {
    frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count()
}

#[test]
fn a_cross_site_frame_runs_in_its_own_process_and_is_composited() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let parent_requests: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = parent_requests.clone();
    session.set_resource_handler(Box::new(move |request| {
        seen.borrow_mut().push(request.url.clone());
        Err(format!("no route for {}", request.url))
    }));
    let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
    let loaded = frame_loads.clone();
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        loaded.borrow_mut().push(url.to_string());
        Ok((url.to_string(), ResourceReply::new("text/html", GREEN_DOC)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");
    let frame = wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    // The parent renderer never saw the frame document: it was not fetched by
    // the document's process at all.
    assert!(
        !parent_requests
            .borrow()
            .iter()
            .any(|url| url.contains("frame.test")),
        "the parent renderer fetched the isolated frame: {:?}",
        parent_requests.borrow()
    );
    assert_eq!(
        frame_loads.borrow().as_slice(),
        ["https://frame.test/frame.html"],
        "the browser must load the frame document for the child renderer"
    );

    // The frame has a process of its own, and it is not the parent's.
    let children = session.child_pids();
    assert_eq!(children.len(), 1, "one isolated frame, one child process");
    assert_ne!(children[0], session.pid(), "the frame shares the parent's process");

    // Composited inside the box, and nowhere else.
    assert_eq!(frame.pixel(50, 30), Some([0, 255, 0, 255]));
    assert_eq!(frame.pixel(50, 130), Some([255, 255, 255, 255]));
    assert_eq!(session.child_frame_count(), 1);
}

#[test]
fn a_cross_site_frame_follows_the_parent_scroll() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        Ok((url.to_string(), ResourceReply::new("text/html", GREEN_DOC)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <div style='height:100px;background-color:#ffffff'></div>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              <div style='height:900px;background-color:#ffffff'></div>\
              </body></html>",
        )
        .expect("load");
    let frame = wait_for(&mut session, |frame| green_pixels(frame) > 4000);
    assert_eq!(frame.pixel(50, 130), Some([0, 255, 0, 255]));

    session
        .query(
            swiftforge_browser::SessionQuery::SetScroll(80.0),
            Duration::from_secs(10),
        )
        .expect("scroll");
    let frame = wait_for(&mut session, |frame| {
        frame.pixel(50, 50) == Some([0, 255, 0, 255])
    });
    assert_eq!(
        frame.pixel(50, 130),
        Some([255, 255, 255, 255]),
        "the frame stayed at its old offset"
    );
}

/// A click on an isolated frame's box belongs to the frame: its document handles
/// it at frame-local coordinates, and a link it follows navigates the frame —
/// with the frame's own process, never the tab.
#[test]
fn a_click_inside_an_isolated_frame_navigates_the_frame() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    const LINK_DOC: &str = "<html><body style='margin:0'>\
         <a href='/next.html' style='display:block;width:100px;height:60px;\
         background-color:#00ff00'></a></body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
    let loaded = frame_loads.clone();
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        loaded.borrow_mut().push(url.to_string());
        let doc = if url.ends_with("/next.html") {
            RED_DOC
        } else {
            LINK_DOC
        };
        Ok((url.to_string(), ResourceReply::new("text/html", doc)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    // The click lands inside the frame's box, so it is the frame's.
    let answer = session
        .query(
            SessionQuery::Click { x: 50.0, y: 30.0 },
            Duration::from_secs(10),
        )
        .expect("click");
    assert_eq!(
        answer,
        SessionValue::Null,
        "a click inside a frame must not navigate the tab"
    );

    // The frame followed its own link: its new document is composited in the
    // same box, and the page below the box is untouched.
    let frame = wait_for(&mut session, |frame| {
        frame.pixel(50, 30) == Some([255, 0, 0, 255])
    });
    assert_eq!(frame.pixel(50, 130), Some([255, 255, 255, 255]));
    assert_eq!(
        session.child_frame_count(),
        1,
        "following a link must stay inside the frame's process"
    );
    assert_eq!(
        frame_loads.borrow().as_slice(),
        ["https://frame.test/frame.html", "https://frame.test/next.html"],
        "the browser loads the frame's next document, not the frame's process"
    );
    assert_eq!(
        session.committed_url(),
        Some("https://site.test/"),
        "the tab navigated away from its own document"
    );
}

/// A script inside an isolated frame that navigates itself (`location.assign`)
/// is loaded by the browser: the new document replaces the old one in the same
/// box, in the same frame session, and the tab does not move.
#[test]
fn a_frame_that_navigates_itself_is_loaded_by_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    const NAV_DOC: &str = "<html><body style='margin:0'>\
         <script>location.assign('/next.html')</script>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
    let loaded = frame_loads.clone();
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        loaded.borrow_mut().push(url.to_string());
        let doc = if url.ends_with("/next.html") {
            RED_DOC
        } else {
            NAV_DOC
        };
        Ok((url.to_string(), ResourceReply::new("text/html", doc)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");

    let frame = wait_for(&mut session, |frame| {
        frame.pixel(50, 30) == Some([255, 0, 0, 255])
    });
    assert_eq!(frame.pixel(50, 130), Some([255, 255, 255, 255]));
    assert_eq!(
        session.child_frame_count(),
        1,
        "the frame navigated in a new frame instead of in its own session"
    );
    assert_eq!(
        frame_loads.borrow().as_slice(),
        ["https://frame.test/frame.html", "https://frame.test/next.html"],
        "the browser must load the document the frame asked for"
    );
    assert_eq!(
        session.committed_url(),
        Some("https://site.test/"),
        "the frame's own navigation moved the tab"
    );
}

#[test]
fn a_frame_navigates_itself_by_assigning_location_href() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    const NAV_DOC: &str = "<html><body style='margin:0'>\
         <script>location.href = '/next.html'</script>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
    let loaded = frame_loads.clone();
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        loaded.borrow_mut().push(url.to_string());
        let doc = if url.ends_with("/next.html") {
            RED_DOC
        } else {
            NAV_DOC
        };
        Ok((url.to_string(), ResourceReply::new("text/html", doc)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");

    let frame = wait_for(&mut session, |frame| {
        frame.pixel(50, 30) == Some([255, 0, 0, 255])
    });
    assert_eq!(frame.pixel(50, 130), Some([255, 255, 255, 255]));
    assert_eq!(
        session.child_frame_count(),
        1,
        "the frame navigated in a new frame instead of in its own session"
    );
    assert_eq!(
        frame_loads.borrow().as_slice(),
        ["https://frame.test/frame.html", "https://frame.test/next.html"],
        "the browser must load the document the frame asked for"
    );
    assert_eq!(
        session.committed_url(),
        Some("https://site.test/"),
        "the frame's own navigation moved the tab"
    );
}

/// A wheel over an isolated frame scrolls the frame's own document, not the page
/// it is embedded in.
#[test]
fn a_wheel_over_an_isolated_frame_scrolls_the_frame() {
    use swiftforge_browser::ResourceReply;

    const TALL_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         <div style='width:100px;height:200px;background-color:#0000ff'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        Ok((
            url.to_string(),
            ResourceReply::new("text/html", TALL_DOC),
        ))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              <div style='height:600px;background-color:#ffffff'></div>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    // The wheel is over the frame's box: the frame scrolls by 60 px, so its
    // blue band fills the box.
    assert!(
        session.scroll_child_at(50.0, 30.0, 60.0, Duration::from_secs(5)),
        "the frame did not take the wheel"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let scrolled = session
            .frame()
            .is_some_and(|frame| frame.pixel(50, 30) == Some([0, 0, 255, 255]));
        if scrolled {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the frame's blue band never reached its box"
        );
        session.pump(Duration::from_millis(20)).expect("pump");
    }
    let frame = session.frame().expect("a frame").clone();
    assert_eq!(
        frame.pixel(50, 130),
        Some([255, 255, 255, 255]),
        "the page below the frame moved"
    );
    assert_eq!(
        session.scroll_y(),
        0.0,
        "the page scrolled instead of the frame"
    );

    // Outside the box the frame does not take the scroll: the page does.
    assert!(!session.scroll_child_at(50.0, 500.0, 30.0, Duration::from_secs(5)));
}

#[test]
fn two_tabs_of_one_site_share_a_renderer_process() {
    use swiftforge_browser::{SessionQuery, SessionValue};

    let mut first = Session::spawn(command()).expect("spawn first tab");
    first
        .load("https://shared.test/one", PAGE.as_bytes())
        .expect("load one");
    wait_for_frame(&mut first);

    let mut second = Session::spawn(command()).expect("spawn second tab");
    second
        .load("https://shared.test/two", PAGE.as_bytes())
        .expect("load two");
    let frame = wait_for_frame(&mut second);

    // Process-per-site: the second tab of a site joins the first tab's
    // process instead of spawning one of its own.
    assert_eq!(
        first.pid(),
        second.pid(),
        "two tabs of one site started two renderer processes"
    );
    assert_eq!(second.site(), Some("https://shared.test"));
    assert_eq!(second.committed_url(), Some("https://shared.test/two"));

    // The joined document painted, and it is the second tab's document: a
    // target mix-up would show the first tab's page (or no page) here.
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the joined tab painted nothing: {red} px");

    // Both documents are alive and answer for themselves.
    assert_eq!(
        first
            .query(SessionQuery::EvalNumber("1 + 1".into()), Duration::from_secs(10))
            .unwrap(),
        SessionValue::Number(2.0)
    );
    match second
        .query(SessionQuery::NodeCount, Duration::from_secs(10))
        .unwrap()
    {
        SessionValue::Number(n) => assert!(n > 0.0, "the joined tab has no document"),
        other => panic!("node count returned {other:?}"),
    }
}

#[test]
fn tabs_of_different_sites_get_different_processes() {
    let mut a = Session::spawn(command()).expect("spawn a");
    a.load("https://a.test/", PAGE.as_bytes()).expect("load a");
    wait_for_frame(&mut a);

    let mut b = Session::spawn(command()).expect("spawn b");
    b.load("https://b.test/", PAGE.as_bytes()).expect("load b");
    wait_for_frame(&mut b);

    assert_ne!(
        a.pid(),
        b.pid(),
        "different sites must not share a renderer process"
    );
}

#[test]
fn a_tab_leaving_a_shared_site_does_not_take_the_other_tab_down() {
    use swiftforge_browser::{SessionQuery, SessionValue};

    let mut first = Session::spawn(command()).expect("spawn first tab");
    first
        .load("https://shared.test/a", PAGE.as_bytes())
        .expect("load a");
    wait_for_frame(&mut first);
    let shared_pid = first.pid();

    let mut second = Session::spawn(command()).expect("spawn second tab");
    second
        .load("https://shared.test/b", PAGE.as_bytes())
        .expect("load b");
    wait_for_frame(&mut second);
    assert_eq!(second.pid(), shared_pid, "the second tab did not share");

    // The second tab navigates to another site: its document leaves the shared
    // process, but the process itself must keep serving the first tab.
    second
        .load("https://other.test/", PAGE.as_bytes())
        .expect("load other site");
    wait_for_frame(&mut second);

    assert_ne!(
        second.pid(),
        shared_pid,
        "a cross-site navigation stayed in the old site's process"
    );
    assert_eq!(
        first.pid(),
        shared_pid,
        "leaving the site replaced the process the other tab lives in"
    );
    assert_eq!(
        first
            .query(SessionQuery::EvalNumber("3 + 4".into()), Duration::from_secs(10))
            .unwrap(),
        SessionValue::Number(7.0),
        "the tab left behind stopped answering"
    );
}

#[test]
fn closing_one_tab_keeps_the_shared_process_for_the_other() {
    use swiftforge_browser::{SessionQuery, SessionValue};

    let mut first = Session::spawn(command()).expect("spawn first tab");
    first
        .load("https://shared.test/one", PAGE.as_bytes())
        .expect("load one");
    wait_for_frame(&mut first);
    let pid = first.pid();

    let mut second = Session::spawn(command()).expect("spawn second tab");
    second
        .load("https://shared.test/two", PAGE.as_bytes())
        .expect("load two");
    wait_for_frame(&mut second);
    assert_eq!(second.pid(), pid);

    second.close();
    drop(second);

    // Closing one tab must not take the other tab's renderer with it.
    assert_eq!(first.pid(), pid, "the shared process was replaced");
    assert_eq!(
        first
            .query(SessionQuery::EvalNumber("2 + 2".into()), Duration::from_secs(10))
            .unwrap(),
        SessionValue::Number(4.0),
        "the surviving tab stopped answering"
    );
}

#[test]
fn a_killed_renderer_shows_a_crash_page_and_reload_brings_the_page_back() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://a.test/", PAGE.as_bytes()).expect("load");
    wait_for_frame(&mut session);
    let dead_pid = session.pid();

    let killed = std::process::Command::new("kill")
        .arg("-9")
        .arg(dead_pid.to_string())
        .status()
        .expect("kill the renderer");
    assert!(killed.success(), "kill failed: {killed:?}");

    // The browser notices, starts a fresh renderer and puts the crash page up.
    let crash = wait_for_frame(&mut session);
    assert!(
        session.is_crash_page(),
        "expected the crash page, state = {:?}",
        session.state()
    );
    assert_eq!(session.crashed_url(), Some("https://a.test/"));
    assert_ne!(session.pid(), dead_pid, "the dead renderer was not replaced");
    let banner = crash
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 140 && p[1] < 60 && p[2] < 90)
        .count();
    assert!(banner > 1000, "the crash page painted nothing: {banner} px");

    session.reload().expect("reload");
    let frame = wait_for_frame(&mut session);
    assert!(!session.is_crash_page(), "still showing the crash page");
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the reloaded page painted nothing: {red} px");
}

#[test]
fn a_key_goes_to_the_focused_frame() {
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    // The frame's control repaints its box on `input`: proof that the key
    // reached the frame's own document, not just a process.
    const FORM_DOC: &str = "<html><body style='margin:0'>\
         <input id='i' style='width:100px;height:20px'>\
         <div id='d' style='width:100px;height:60px;background-color:#00ff00'></div>\
         <script>\
           document.getElementById('i').addEventListener('input', function(){\
             document.getElementById('d').setAttribute('style',\
               'width:100px;height:60px;background-color:#0000ff');\
           });\
         </script></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        Ok((url.to_string(), ResourceReply::new("text/html", FORM_DOC)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/form.html' width='100' height='80'></iframe>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    // The click focuses the frame's control (and the frame, for the browser).
    session
        .query(
            SessionQuery::Click { x: 50.0, y: 10.0 },
            Duration::from_secs(10),
        )
        .expect("click");
    assert!(
        session.key("a", Duration::from_secs(10)),
        "the focused frame did not take the key"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let painted = session
            .frame()
            .is_some_and(|frame| frame.pixel(50, 50) == Some([0, 0, 255, 255]));
        if painted {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the frame never saw the key (box still green)"
        );
        session.pump(Duration::from_millis(20)).expect("pump");
    }
    // The page outside the frame did not take it.
    assert_eq!(session.frame().expect("a frame").pixel(50, 120), Some([255, 255, 255, 255]));

    // A click outside the frame gives the keyboard back to the page, which has
    // no focused control: nobody takes the next key.
    session
        .query(
            SessionQuery::Click { x: 50.0, y: 140.0 },
            Duration::from_secs(10),
        )
        .expect("click outside");
    assert!(
        !session.key("b", Duration::from_secs(10)),
        "the page took a key it has no focused control for"
    );
}

#[test]
fn a_form_in_an_isolated_frame_is_submitted_through_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery};

    // The frame's own document holds a one-button search form.
    const FORM_DOC: &str = "<html><body style='margin:0'>\
         <form action='/result.html'>\
           <div style='width:100px;height:20px'>\
             <input type='submit' style='width:100px;height:20px'></div>\
         </form>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
    let loaded = frame_loads.clone();
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        loaded.borrow_mut().push(url.to_string());
        let doc = if url.ends_with("/result.html") {
            RED_DOC
        } else {
            FORM_DOC
        };
        Ok((url.to_string(), ResourceReply::new("text/html", doc)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/form.html' width='100' height='80'></iframe>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    // The click lands on the frame's submit button; the submit is the frame's.
    session
        .query(
            SessionQuery::Click { x: 50.0, y: 10.0 },
            Duration::from_secs(10),
        )
        .expect("click");

    let frame = wait_for(&mut session, |frame| {
        frame.pixel(50, 30) == Some([255, 0, 0, 255])
    });
    assert_eq!(
        frame.pixel(50, 130),
        Some([255, 255, 255, 255]),
        "the button submitted the page instead of its frame"
    );
    assert_eq!(
        frame_loads.borrow().as_slice(),
        ["https://frame.test/form.html", "https://frame.test/result.html"],
        "the browser must fetch what the frame's form asks for"
    );
    assert_eq!(session.child_frame_count(), 1, "the frame restarted");
    assert_eq!(
        session.committed_url(),
        Some("https://site.test/"),
        "the frame's form moved the tab"
    );
}

#[test]
fn a_post_form_in_an_isolated_frame_sends_its_body_through_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery};

    // The frame's form has a named field, so its POST carries a body.
    const FORM_DOC: &str = "<html><body style='margin:0'>\
         <form action='/result.html' method='post'>\
           <div style='width:100px;height:20px'>\
             <input type='submit' name='go' value='send'\
               style='width:100px;height:20px'></div>\
         </form>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    // (url, method, body) as the browser asked for them.
    let requests: Rc<RefCell<Vec<(String, String, Option<String>)>>> = Rc::default();
    let seen = requests.clone();
    session.set_frame_loader(Box::new(move |req| {
        seen.borrow_mut().push((
            req.url.clone(),
            format!("{:?}", req.method),
            req.body.clone(),
        ));
        let doc = if req.url.ends_with("/result.html") {
            RED_DOC
        } else {
            FORM_DOC
        };
        Ok((req.url.clone(), ResourceReply::new("text/html", doc)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/form.html' width='100' height='80'></iframe>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    session
        .query(
            SessionQuery::Click { x: 50.0, y: 10.0 },
            Duration::from_secs(10),
        )
        .expect("click");

    wait_for(&mut session, |frame| {
        frame.pixel(50, 30) == Some([255, 0, 0, 255])
    });
    assert_eq!(
        requests.borrow().as_slice(),
        [
            ("https://frame.test/form.html".to_string(), "Get".to_string(), None),
            (
                "https://frame.test/result.html".to_string(),
                "Post".to_string(),
                Some("go=send".to_string())
            ),
        ],
        "the browser must fetch the frame's form as a POST with its body"
    );
    assert_eq!(session.child_frame_count(), 1, "the frame restarted");
}

#[test]
fn a_frame_that_refuses_its_ancestor_is_not_composited() {
    use swiftforge_browser::ResourceReply;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_frame_loader(Box::new(|req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        let reply = ResourceReply::new("text/html", GREEN_DOC).with_headers(vec![(
            "Content-Security-Policy".to_string(),
            "frame-ancestors 'none'".to_string(),
        )]);
        Ok((url.to_string(), reply))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");

    let mut frame = wait_for_frame(&mut session);
    let deadline = Instant::now() + Duration::from_secs(20);
    let refused = |session: &Session| {
        session
            .console()
            .iter()
            .any(|(_, text)| text.contains("refused to be framed"))
    };
    while Instant::now() < deadline && !refused(&session) {
        if let Some(next) = session.pump(Duration::from_millis(250)).expect("pump") {
            frame = next;
        }
    }

    assert!(
        refused(&session),
        "the refusal must be reported: {:?}",
        session.console()
    );
    assert_eq!(
        session.child_frame_count(),
        0,
        "a refusing document must not become a frame"
    );
    assert!(
        session.child_pids().is_empty(),
        "no renderer process was needed for a refused frame"
    );
    assert_eq!(
        frame.pixel(50, 30),
        Some([255, 255, 255, 255]),
        "the refused frame painted anyway"
    );
}

#[test]
fn a_meta_frame_src_policy_stops_the_isolated_frame() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
    let loaded = frame_loads.clone();

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        loaded.borrow_mut().push(url.to_string());
        Ok((
            url.to_string(),
            ResourceReply::new("text/html", GREEN_DOC),
        ))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><head>\
              <meta http-equiv='Content-Security-Policy' content=\"frame-src 'none'\">\
              </head><body style='margin:0'>\
              <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");

    let mut frame = wait_for_frame(&mut session);
    // Give the renderer time to ask for the frame: a blocked frame is never
    // asked for, so the browser's loader must stay untouched.
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline && frame_loads.borrow().is_empty() {
        if let Some(next) = session.pump(Duration::from_millis(100)).expect("pump") {
            frame = next;
        }
    }

    assert!(
        frame_loads.borrow().is_empty(),
        "a blocked frame must never be fetched by the browser: {:?}",
        frame_loads.borrow()
    );
    assert_eq!(session.child_frame_count(), 0, "the frame was created");
    assert_eq!(
        frame.pixel(50, 30),
        Some([255, 255, 255, 255]),
        "the blocked frame painted anyway"
    );
}

/// A frame document's own `Content-Security-Policy` header travels with it into
/// its process, and blocks its scripts there.
#[test]
fn a_frame_header_policy_blocks_its_scripts() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    const NAV_DOC: &str = "<html><body style='margin:0'>\
         <script>location.href = '/next.html'</script>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let load_frame = |session: &mut Session, refuse: bool| {
        let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
        let loaded = frame_loads.clone();
        session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
            let url = req.url.clone();
            loaded.borrow_mut().push(url.to_string());
            let mut reply = ResourceReply::new(
                "text/html",
                if url.ends_with("/next.html") {
                    RED_DOC
                } else {
                    NAV_DOC
                },
            );
            if refuse && url.ends_with("/frame.html") {
                reply = reply.with_headers(vec![(
                    "Content-Security-Policy".to_string(),
                    "script-src 'none'".to_string(),
                )]);
            }
            Ok((url.to_string(), reply))
        }));
        session
            .load(
                "https://site.test/",
                b"<html><body style='margin:0'>\
                  <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
                  </body></html>",
            )
            .expect("load");
        frame_loads
    };

    // Control: without the header the frame's script navigates the frame.
    let mut loose = Session::spawn(command()).expect("spawn renderer");
    let loads = load_frame(&mut loose, false);
    wait_for(&mut loose, |frame| frame.pixel(50, 30) == Some([255, 0, 0, 255]));
    assert_eq!(
        loads.borrow().as_slice(),
        ["https://frame.test/frame.html", "https://frame.test/next.html"],
        "the frame's script should have navigated it"
    );

    // With `script-src 'none'` the script never runs: the frame keeps its own
    // document and the browser is never asked for another one.
    let mut refusing = Session::spawn(command()).expect("spawn renderer");
    let loads = load_frame(&mut refusing, true);
    wait_for(&mut refusing, |frame| frame.pixel(50, 30) == Some([0, 255, 0, 255]));
    // Give the frame any chance it would have had to navigate.
    for _ in 0..4 {
        refusing.pump(Duration::from_millis(100)).expect("pump");
    }
    assert_eq!(
        loads.borrow().as_slice(),
        ["https://frame.test/frame.html"],
        "a blocked script must not navigate the frame: {:?}",
        loads.borrow()
    );
    assert_eq!(
        refusing.child_frame_count(),
        1,
        "the frame was restarted instead of keeping its document"
    );
}

/// A frame's own policy governs the subresources its process asks for: a
/// refused stylesheet or image is never requested from the browser.
#[test]
fn a_frame_policy_blocks_its_subresource_requests() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    const FRAME_DOC: &str = "<html><head><link rel='stylesheet' href='/s.css'></head>\
         <body style='margin:0'><img src='/a.png'>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";

    let run = |refuse: bool| {
        let mut session = Session::spawn(command()).expect("spawn renderer");
        let seen: Rc<RefCell<Vec<String>>> = Rc::default();
        let recorder = seen.clone();
        session.set_resource_handler(Box::new(move |req| {
            recorder.borrow_mut().push(req.url.clone());
            Ok(ResourceReply::new("text/css", ""))
        }));
        session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
            let url = req.url.clone();
            let mut reply = ResourceReply::new("text/html", FRAME_DOC);
            if refuse {
                reply = reply.with_headers(vec![(
                    "Content-Security-Policy".to_string(),
                    "style-src 'none'; img-src 'none'".to_string(),
                )]);
            }
            Ok((url.to_string(), reply))
        }));
        session
            .load(
                "https://site.test/",
                b"<html><body style='margin:0'>\
                  <iframe src='https://frame.test/frame.html' width='100' height='60'></iframe>\
                  </body></html>",
            )
            .expect("load");
        // A refused `style-src` also removes the frame document's `style`
        // attributes, so the frame is waited for as a frame, not as green.
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && session.child_frame_count() == 0 {
            session.pump(Duration::from_millis(100)).expect("pump");
        }
        // Leave room for the frame to composite and for any request it might
        // still make.
        for _ in 0..6 {
            session.pump(Duration::from_millis(100)).expect("pump");
        }
        let pixel = session.frame().and_then(|frame| frame.pixel(50, 30));
        let console = session
            .console()
            .iter()
            .map(|(_, text)| text.clone())
            .collect::<Vec<_>>()
            .join("\n");
        let requests = seen.borrow().clone();
        (pixel, requests, console)
    };

    // Control: without a policy the frame's process asks for both, and the
    // frame paints its green block.
    let (control_pixel, seen, _) = run(false);
    assert_eq!(
        control_pixel,
        Some([0, 255, 0, 255]),
        "the control frame did not render"
    );
    assert!(
        seen.iter().any(|url| url.ends_with("/s.css")),
        "the frame never asked for its stylesheet: {seen:?}"
    );
    assert!(
        seen.iter().any(|url| url.ends_with("/a.png")),
        "the frame never asked for its image: {seen:?}"
    );

    // With `style-src 'none'; img-src 'none'` neither is requested, and both
    // refusals reach the browser's console.
    let (_, seen, console) = run(true);
    assert!(
        !seen.iter().any(|url| url.ends_with("/s.css")),
        "a blocked stylesheet was requested: {seen:?}"
    );
    assert!(
        !seen.iter().any(|url| url.ends_with("/a.png")),
        "a blocked image was requested: {seen:?}"
    );
    assert!(
        console.contains("CSP: stylesheet blocked by style-src (https://frame.test/s.css)"),
        "the stylesheet refusal must be reported: {console}"
    );
    assert!(
        console.contains("CSP: image blocked by img-src (https://frame.test/a.png)"),
        "the image refusal must be reported: {console}"
    );
}

/// Two levels of isolated frames: the grandchild's `frame-ancestors` must allow
/// the tab too, not only the frame that embeds it directly.
#[test]
fn a_nested_isolated_frame_must_be_allowed_by_every_ancestor() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    const GREEN: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const B_DOC: &str = "<html><body style='margin:0'>\
         <iframe src='https://c.test/c.html' width='100' height='60'></iframe>\
         </body></html>";

    let run = |grandchild_policy: &'static str| {
        let mut session = Session::spawn(command()).expect("spawn renderer");
        let seen: Rc<RefCell<Vec<String>>> = Rc::default();
        let loaded = seen.clone();
        session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
            let url = req.url.clone();
            loaded.borrow_mut().push(url.clone());
            let mut reply = if url.ends_with("/c.html") {
                ResourceReply::new("text/html", GREEN)
            } else {
                ResourceReply::new("text/html", B_DOC)
            };
            if url.ends_with("/c.html") {
                reply = reply.with_headers(vec![(
                    "Content-Security-Policy".to_string(),
                    grandchild_policy.to_string(),
                )]);
            } else {
                // The frame in the middle is allowed by the tab.
                reply = reply.with_headers(vec![(
                    "Content-Security-Policy".to_string(),
                    "frame-ancestors https://site.test".to_string(),
                )]);
            }
            Ok((url, reply))
        }));
        session
            .load(
                "https://site.test/",
                b"<html><body style='margin:0'>\
                  <iframe src='https://b.test/b.html' width='100' height='60'></iframe>\
                  </body></html>",
            )
            .expect("load");
        // Let the frames settle: first b.test, then c.test inside it.
        for _ in 0..20 {
            session.pump(Duration::from_millis(100)).expect("pump");
        }
        let pixel = session.frame().and_then(|frame| frame.pixel(50, 30));
        let urls = seen.borrow().clone();
        (pixel, urls)
    };

    // Allowing only the immediate parent is not enough: the tab is not listed.
    let (pixel, urls) = run("frame-ancestors https://b.test");
    assert!(
        urls.iter().any(|url| url.ends_with("/c.html")),
        "the grandchild was never requested: {urls:?}"
    );
    assert_eq!(
        pixel,
        Some([255, 255, 255, 255]),
        "a grandchild that does not list the tab must be refused"
    );

    // Listing both ancestors lets it render.
    let (pixel, urls) = run("frame-ancestors https://b.test https://site.test");
    assert!(
        urls.iter().any(|url| url.ends_with("/c.html")),
        "the grandchild was never requested: {urls:?}"
    );
    assert_eq!(
        pixel,
        Some([0, 255, 0, 255]),
        "both ancestors listed: the grandchild renders"
    );
}

/// A full-page blue document, so a test can tell it from `PAGE` by its pixels.
const BLUE_PAGE: &str = "<html><body style='margin:0;background:#0000ff'></body></html>";

/// A load that is stopped before its frame is read keeps the tab as it was: the
/// pixels of the first document and the address it committed (ADR 0054).
#[test]
fn a_stop_keeps_the_pixels_and_the_address_the_tab_had() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/one", PAGE.as_bytes())
        .expect("load");
    let first = wait_for_frame(&mut session);
    assert_eq!(session.committed_url(), Some("https://site.test/one"));

    session
        .load("https://site.test/two", BLUE_PAGE.as_bytes())
        .expect("load");
    session.stop().expect("stop");
    assert_eq!(
        session.state(),
        &SessionState::Cancelled,
        "a stopped load is not loading and not idle"
    );

    // Whatever the renderer had already sent is on the pipe by now. Pump long
    // enough for it to arrive, and it must not reach the tab.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let _ = session.pump(Duration::from_millis(20));
    }

    assert_eq!(
        session.state(),
        &SessionState::Cancelled,
        "the stopped document never commits"
    );
    assert_eq!(
        session.committed_url(),
        Some("https://site.test/one"),
        "the address stays on the page that is on screen"
    );
    assert_eq!(
        session.frame().expect("the tab keeps a frame").rgba,
        first.rgba,
        "the pixels are the ones the tab already had"
    );
}

/// The next document after a stop loads normally: a stop is not a broken
/// session.
#[test]
fn a_load_after_a_stop_still_paints() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/one", PAGE.as_bytes())
        .expect("load");
    session.stop().expect("stop");
    session
        .load("https://site.test/two", BLUE_PAGE.as_bytes())
        .expect("load");
    let frame = wait_for_frame(&mut session);
    let blue = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[2] > 150 && p[0] < 90 && p[1] < 90)
        .count();
    assert!(
        blue > 10_000,
        "the document after the stop painted, got {blue} blue pixels"
    );
    assert_eq!(session.committed_url(), Some("https://site.test/two"));
}
