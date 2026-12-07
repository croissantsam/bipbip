//! The browser owns each renderer's limits (ADR 0010): it watches the node
//! count the renderer reports, measures the process's resident memory, and
//! kills a renderer that stops answering. Every one of those ends in the same
//! crash path as a renderer that died on its own — crash page, then reload —
//! so the tab recovers while the browser survives.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use swiftforge_browser::{Frame, RendererCommand, RendererLimits, Session, SessionQuery, SessionState};

fn command() -> RendererCommand {
    RendererCommand::new(PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")))
        .with_viewport(200, 150)
}

fn limits(max_nodes: u32, max_memory_bytes: u64, hang: Duration) -> RendererLimits {
    RendererLimits {
        max_nodes,
        max_memory_bytes,
        hang_timeout: hang,
        ..RendererLimits::default()
    }
}

fn console(session: &Session) -> String {
    session
        .console()
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Pump until `done`, without failing when it never becomes true: the caller
/// asserts what it expected to see (a miss is then reported where it matters).
fn pump_until(session: &mut Session, deadline: Duration, mut done: impl FnMut(&Session) -> bool) {
    let until = Instant::now() + deadline;
    while Instant::now() < until {
        session.pump(Duration::from_millis(25)).expect("pump");
        if done(session) {
            return;
        }
    }
}

fn wait_for_frame(session: &mut Session) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(frame) = session.pump(Duration::from_millis(25)).expect("pump") {
            return frame;
        }
        if let SessionState::Crashed(reason) = session.state() {
            panic!("renderer died before producing a frame: {reason}");
        }
    }
    panic!(
        "no frame within 20s; state = {:?}; console = {}",
        session.state(),
        console(session)
    );
}

/// Normal pages fit the production defaults: the limits are a backstop, not a
/// policy that breaks the engine.
#[test]
fn the_default_limits_do_not_kill_a_normal_page() {
    let mut session = Session::spawn(command()).expect("spawn");
    session
        .load(
            "https://example.test/normal.html",
            b"<html><body><p>normal</p></body></html>",
        )
        .expect("load");
    let frame = wait_for_frame(&mut session);
    assert!(frame.width > 0);
    assert!(matches!(session.state(), SessionState::Idle));
    assert!(!session.is_crash_page());
}

/// The browser sets the node cap; the renderer only reports what it built. A
/// document over the cap costs its process, and the tab gets the crash page.
#[test]
fn the_browser_kills_a_renderer_that_exceeds_its_node_limit() {
    let mut session = Session::spawn(
        command().with_limits(limits(15, 1 << 30, Duration::from_secs(10))),
    )
    .expect("spawn");
    let pid = session.pid();
    let page = format!("<html><body>{}</body></html>", "<p>text</p>".repeat(40));
    session
        .load("https://example.test/many-nodes.html", page.as_bytes())
        .expect("load");

    pump_until(&mut session, Duration::from_secs(20), |session| {
        session.is_crash_page()
    });

    assert!(session.is_crash_page(), "state = {:?}", session.state());
    assert_ne!(
        session.pid(),
        pid,
        "the browser must have killed the process and started another"
    );
    assert!(
        console(&session).contains("node limit"),
        "console = {}",
        console(&session)
    );
    // The shell reads this to say why, and the crash page shows it.
    assert!(
        session.crash_reason().unwrap_or("").contains("node limit"),
        "crash reason = {:?}",
        session.crash_reason()
    );
}

/// CPU is measured by the OS on the child since the document was handed over:
/// a page that spins through its budget is killed, and the reason says so.
#[test]
fn the_browser_kills_a_renderer_that_exceeds_its_cpu_budget() {
    let mut session = Session::spawn(command().with_limits(RendererLimits {
        max_cpu_time: Duration::from_millis(1),
        ..RendererLimits::default()
    }))
    .expect("spawn");
    let pid = session.pid();
    session
        .load(
            "https://example.test/cpu.html",
            b"<html><body><p>cpu</p></body></html>",
        )
        .expect("load");

    pump_until(&mut session, Duration::from_secs(20), |session| {
        matches!(session.state(), SessionState::Crashed(_))
    });
    match session.state() {
        SessionState::Crashed(reason) => {
            assert!(reason.contains("CPU budget"), "{reason}");
        }
        other => panic!("state = {other:?}; console = {}", console(&session)),
    }
    assert_ne!(session.pid(), pid, "a killed renderer is replaced");
    assert!(
        console(&session).contains("CPU budget"),
        "console = {}",
        console(&session)
    );
}

/// Memory is measured by the OS on the child, not self-reported: a renderer
/// over its share is killed even before it paints.
#[test]
fn the_browser_kills_a_renderer_that_exceeds_its_memory_limit() {
    let mut session = Session::spawn(
        command().with_limits(limits(200_000, 1024 * 1024, Duration::from_secs(10))),
    )
    .expect("spawn");
    let pid = session.pid();
    session
        .load(
            "https://example.test/small.html",
            b"<html><body>hi</body></html>",
        )
        .expect("load");

    pump_until(&mut session, Duration::from_secs(20), |session| {
        matches!(session.state(), SessionState::Crashed(_))
    });

    match session.state() {
        SessionState::Crashed(reason) => {
            assert!(reason.contains("memory limit"), "{reason}");
        }
        other => panic!("the renderer should be gone; state = {other:?}"),
    }
    assert_ne!(session.pid(), pid);
    assert!(
        console(&session).contains("memory limit"),
        "console = {}",
        console(&session)
    );
}

/// A renderer that stops answering is killed once its hang timeout passes,
/// instead of leaving the tab waiting on a process that will never reply.
#[test]
fn the_watchdog_kills_a_renderer_that_stops_responding() {
    // Not a renderer at all: it never reads the pipe and never answers.
    let mut session = Session::spawn(
        RendererCommand::new("/bin/sleep")
            .with_args(["600".to_string()])
            .with_viewport(200, 150)
            .with_limits(limits(200_000, 1 << 30, Duration::from_millis(300))),
    )
    .expect("spawn");
    let pid = session.pid();
    session
        .load("https://example.test/hang.html", b"<html></html>")
        .expect("load");

    pump_until(&mut session, Duration::from_secs(10), |session| {
        session.pid() != pid
    });

    assert_ne!(
        session.pid(),
        pid,
        "the stalled renderer must have been killed"
    );
    assert!(
        console(&session).contains("stopped responding"),
        "console = {}",
        console(&session)
    );
}

/// The shell's synchronous path gets the same watchdog: a query that never
/// comes back is a stuck renderer, not a slow one.
#[test]
fn a_query_to_a_stalled_renderer_kills_it() {
    let mut session = Session::spawn(
        RendererCommand::new("/bin/sleep")
            .with_args(["600".to_string()])
            .with_viewport(200, 150)
            .with_limits(limits(200_000, 1 << 30, Duration::from_millis(300))),
    )
    .expect("spawn");
    let pid = session.pid();
    // A document gives the kill something to recover to, as in a real tab.
    session
        .load("https://example.test/hang.html", b"<html></html>")
        .expect("load");

    let answer = session.query(SessionQuery::NodeCount, Duration::from_secs(5));

    assert!(answer.is_err(), "a stalled renderer has no node count");
    assert_ne!(session.pid(), pid, "the watchdog must have killed it");
    assert!(
        console(&session).contains("answering a query"),
        "console = {}",
        console(&session)
    );
}

/// A kill names the limit even when there is no document to recover to: the
/// next read of the dead pipe must not relabel it "pipe closed".
#[test]
fn a_limit_kill_with_no_document_keeps_its_reason() {
    let mut session = Session::spawn(
        RendererCommand::new("/bin/sleep")
            .with_args(["600".to_string()])
            .with_viewport(200, 150)
            .with_limits(limits(200_000, 1 << 30, Duration::from_millis(300))),
    )
    .expect("spawn");

    let answer = session.query(SessionQuery::NodeCount, Duration::from_secs(5));
    assert!(answer.is_err(), "a stalled renderer has no node count");

    // The process is dead and there is nothing to reload, so no recovery runs.
    for _ in 0..5 {
        session.pump(Duration::from_millis(50)).expect("pump");
    }
    match session.state() {
        SessionState::Crashed(reason) => {
            assert!(reason.contains("stopped responding"), "{reason}");
        }
        other => panic!("state = {other:?}"),
    }
}

/// A limit kill takes the whole process, as a crash does: the other tab of that
/// site must notice and recover instead of sitting on a dead renderer.
#[test]
fn a_shared_process_killed_for_a_limit_leaves_the_other_tab_recoverable() {
    let mut big = Session::spawn(
        command().with_limits(limits(15, 1 << 30, Duration::from_secs(10))),
    )
    .expect("spawn big");
    let page = format!("<html><body>{}</body></html>", "<p>text</p>".repeat(40));
    big.load("https://shared.test/many", page.as_bytes())
        .expect("load big");

    let mut other = Session::spawn(command()).expect("spawn other");
    other
        .load(
            "https://shared.test/small",
            b"<html><body><p>small</p></body></html>",
        )
        .expect("load other");
    let other_pid = other.pid();
    assert_eq!(big.pid(), other_pid, "both tabs must share one process");

    // The first tab's document crosses the node cap, so the browser kills the
    // process the second tab lives in too.
    pump_until(&mut big, Duration::from_secs(20), |session| {
        session.is_crash_page()
    });
    assert!(big.is_crash_page(), "state = {:?}", big.state());

    pump_until(&mut other, Duration::from_secs(20), |session| {
        session.is_crash_page()
    });
    assert!(
        other.is_crash_page(),
        "state = {:?}; console = {}",
        other.state(),
        console(&other)
    );
    assert_ne!(
        other.pid(),
        other_pid,
        "the other tab must have a renderer again"
    );
}

/// Silence is only suspicious while an answer is owed: an idle tab owes
/// nothing, so it is never killed for being quiet.
#[test]
fn a_quiet_renderer_is_not_killed() {
    // Two seconds, not 300 ms: the point is silence after the first frame, and
    // a cold renderer start must not be mistaken for one.
    let mut session = Session::spawn(
        command().with_limits(limits(200_000, 1 << 30, Duration::from_secs(2))),
    )
    .expect("spawn");
    let pid = session.pid();
    session
        .load(
            "https://example.test/idle.html",
            b"<html><body><p>idle</p></body></html>",
        )
        .expect("load");
    wait_for_frame(&mut session);

    // Well past the hang timeout, with nothing owed.
    for _ in 0..25 {
        session.pump(Duration::from_millis(100)).expect("pump");
    }

    assert_eq!(
        session.pid(),
        pid,
        "an idle renderer must not be killed; console = {}",
        console(&session)
    );
    assert!(
        matches!(session.state(), SessionState::Idle),
        "state = {:?}",
        session.state()
    );
    assert!(!session.is_crash_page());
}
