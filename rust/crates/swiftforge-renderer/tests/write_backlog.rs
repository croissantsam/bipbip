// A renderer that stops reading cannot be allowed to grow the browser's memory.
//
// The outbox is what makes a full pipe a delay instead of a death, so it has no
// business being unbounded: a process that has stopped reading will not come back
// for a hundred more megabytes either. The bound lives in the engine that owns
// the process (`RendererLimits::max_backlog_bytes`) and it asks nothing of the
// shell: a backlog past the budget is a stall, and a stall already has a path —
// kill, crash page, reload — with the reason on the page.
//
// The other side of the bound matters as much: it is there for a reader that has
// stopped, not one that is merely behind. A page that loads a big document into a
// renderer that is slow but progressing stays under it and keeps its process.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use swiftforge_browser::{RendererCommand, RendererLimits, Session, SessionQuery, SessionState};

fn console(session: &Session) -> String {
    session
        .console()
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn signal(pid: u32, name: &str) {
    let status = Command::new("kill")
        .arg(format!("-{name}"))
        .arg(pid.to_string())
        .status()
        .expect("run kill");
    assert!(status.success(), "kill -{name} {pid}");
}

/// Pump until the renderer paints, failing as soon as it is killed instead.
fn wait_for_frame(session: &mut Session, within: Duration) {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if session
            .pump(Duration::from_millis(25))
            .expect("pump")
            .is_some()
        {
            return;
        }
        assert!(
            !matches!(session.state(), SessionState::Crashed(_)),
            "the renderer died before the page was on screen: {:?}\n{}",
            session.state(),
            console(session)
        );
    }
    panic!("no frame within {within:?}; state = {:?}", session.state());
}

#[test]
fn writes_piling_up_past_the_budget_take_the_crash_path() {
    let mut session = Session::spawn(
        RendererCommand::new("/bin/sleep")
            .with_args(["600".to_string()])
            .with_viewport(200, 150)
            .with_limits(RendererLimits {
                // Long enough that only the backlog can fire: the point is that a
                // write nobody takes is bounded on its own, without the hang
                // timeout (which a query does arm) being the thing that fires.
                hang_timeout: Duration::from_secs(10),
                max_backlog_bytes: 4 * 1024,
                ..RendererLimits::default()
            }),
    )
    .expect("spawn");
    let pid = session.pid();

    // Two documents far larger than any socket buffer: the first fills what room
    // there is, and the second cannot go out at all — it is the arriéré the
    // budget bounds, whatever the tab is doing (this one never finishes loading).
    let body = vec![b'x'; 4 * 1024 * 1024];
    let _ = session.load("https://example.test/one.html", &body);
    let _ = session.load("https://example.test/two.html", &body);

    let started = Instant::now();
    while session.pid() == pid && started.elapsed() < Duration::from_secs(5) {
        let _ = session.pump(Duration::from_millis(5));
    }

    let console = console(&session);
    assert_ne!(
        session.pid(),
        pid,
        "the piled-up writes must have killed it; console = {console}"
    );
    assert!(console.contains("stopped reading"), "console = {console}");
}

/// The budget is many pipefuls, and it is meant for a reader that has stopped,
/// not one that is behind. A real renderer is held with `SIGSTOP` while two
/// large documents wait on it — the first part-written and still the frame in
/// hand, the second queued whole behind it, megabytes the budget sees and does
/// not act on at its default 8 MiB — then let go again. It must finish loading on
/// the same process, and answer a query afterwards, so the whole queue reached it
/// in order.
#[test]
fn the_default_budget_does_not_kill_a_slow_renderer_that_progresses() {
    let mut session = Session::spawn(
        RendererCommand::new(PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")))
            .with_viewport(200, 150),
    )
    .expect("spawn");
    let pid = session.pid();

    session
        .load(
            "https://example.test/ready.html",
            b"<html><body><p>ready</p></body></html>",
        )
        .expect("load ready");
    wait_for_frame(&mut session, Duration::from_secs(20));

    // The renderer stops reading. Nothing here is about silence: the tab owes
    // nothing once it is back at rest, and it is stopped for a fraction of the
    // default 20 s hang timeout.
    signal(pid, "STOP");

    // 12 MiB cannot fit in a socket buffer, so this frame is written part-way
    // and stays the frame in hand; the 6 MiB document behind it is therefore
    // queued whole — and that is what the budget measures. The bulk sits in a
    // comment: the page is big on the wire and trivial to lay out.
    let page = |heading: &str, bytes: usize| {
        format!(
            "<html><body><p>{heading}</p><!--{}--></body></html>",
            "x".repeat(bytes)
        )
    };
    session
        .load(
            "https://example.test/huge.html",
            page("huge", 12 << 20).as_bytes(),
        )
        .expect("load huge");
    session
        .load(
            "https://example.test/queued.html",
            page("queued", 6 << 20).as_bytes(),
        )
        .expect("load queued");
    std::thread::sleep(Duration::from_millis(200));

    // Slow, not stopped: it reads again, and the page must arrive.
    signal(pid, "CONT");
    wait_for_frame(&mut session, Duration::from_secs(60));

    // An answer proves the tail drained in order too, not just the front.
    let nodes = session.query(SessionQuery::NodeCount, Duration::from_secs(60));
    assert!(
        nodes.is_ok(),
        "the renderer never answered after the backlog drained: {:?}\n{}",
        nodes.err(),
        console(&session)
    );
    assert_eq!(session.pid(), pid, "a slow page must keep its process");
    let console = console(&session);
    assert!(
        !console.contains("stopped reading"),
        "the default budget killed a renderer that was progressing; console = {console}"
    );
}
