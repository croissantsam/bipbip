// An idle tab is bounded too.
//
// The hang timeout only applies to a document the renderer owes, so an idle tab
// that stops reading would otherwise grow the browser's outbox for as long as
// anything kept writing. The backlog budget covers that case: it is checked on
// every pump, whatever the tab is doing, and a backlog past it is a reader that
// has stopped — the crash path, kill and crash page and reload, with the reason
// on the page.
//
// This is the real renderer, stopped with SIGSTOP after it has gone idle: it
// cannot read and cannot answer, and no load is in flight to arm the watchdog.

use std::process::Command;
use std::time::{Duration, Instant};

use swiftforge_browser::{RendererCommand, RendererLimits, Session, SessionQuery, SessionState};

fn signal(pid: u32, name: &str) {
    let status = Command::new("kill")
        .arg(format!("-{name}"))
        .arg(pid.to_string())
        .status()
        .expect("run kill");
    assert!(status.success(), "kill -{name} {pid}");
}

/// Pump until the renderer has painted its document.
fn wait_for_frame(session: &mut Session) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if session.pump(Duration::from_millis(25)).expect("pump").is_some() {
            return;
        }
        assert!(
            !matches!(session.state(), SessionState::Crashed(_)),
            "the renderer died before its first frame: {:?}",
            session.state()
        );
    }
    panic!("no frame within 20 s; state = {:?}", session.state());
}

#[test]
fn an_idle_tab_whose_writes_pile_up_takes_the_crash_path() {
    let mut session = Session::spawn(
        RendererCommand::new(std::path::PathBuf::from(env!(
            "CARGO_BIN_EXE_swiftforge-renderer"
        )))
        .with_viewport(200, 150)
        .with_limits(RendererLimits {
            // Nothing here may be explained by silence: the watchdog needs a
            // document in flight and ten seconds, and this tab owes nothing.
            hang_timeout: Duration::from_secs(10),
            max_backlog_bytes: 64,
            ..RendererLimits::default()
        }),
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
    assert!(
        matches!(session.state(), SessionState::Idle),
        "the tab must be at rest for this to be about an idle tab: {:?}",
        session.state()
    );

    // The renderer stops reading, and nothing is loaded to make it owed an
    // answer: only the writes themselves can say it has stopped.
    signal(pid, "STOP");

    // Scripts big enough that the first cannot fit in the pipe and the rest
    // cannot go out at all — queued behind the one in hand, past the 64-byte
    // budget.
    let script = format!("/* {} */ 0", "x".repeat(1024 * 1024));
    let started = Instant::now();
    while session.pid() == pid && started.elapsed() < Duration::from_secs(5) {
        let _ = session.query(SessionQuery::Eval(script.clone()), Duration::from_millis(50));
    }

    let console = session
        .console()
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_ne!(
        session.pid(),
        pid,
        "an idle tab past its backlog budget must be killed; console = {console}"
    );
    assert!(console.contains("stopped reading"), "console = {console}");
}
