//! Frame policies: ancestor checks, CSP, frame-src and header policies.

mod process_support;

use process_support::*;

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
