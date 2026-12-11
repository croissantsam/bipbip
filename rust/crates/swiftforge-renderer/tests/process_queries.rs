//! Page queries the browser answers through the renderer process.

mod process_support;

use process_support::*;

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

