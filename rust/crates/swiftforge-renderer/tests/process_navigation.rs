//! Navigation and the process model: which tab shares which renderer, and how a stop or a crash leaves the tab.

mod process_support;

use process_support::*;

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
