//! Cross-site frames: their own process, compositing, scroll, wheel and self-navigation.

mod process_support;

use process_support::*;

#[test]
fn a_cross_site_frame_runs_in_its_own_process_and_is_composited() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use swiftforge_browser::ResourceReply;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let parent_requests: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = parent_requests.clone();
    session.set_resource_handler(Box::new(move |request| {
        seen.lock().unwrap().push(request.url.clone());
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
            .lock()
            .unwrap()
            .iter()
            .any(|url| url.contains("frame.test")),
        "the parent renderer fetched the isolated frame: {:?}",
        parent_requests.lock().unwrap()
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

