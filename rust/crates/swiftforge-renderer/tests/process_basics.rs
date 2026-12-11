//! Process spawn, viewport, text runs and subresources: the browser drives a separate renderer.

mod process_support;

use process_support::*;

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

