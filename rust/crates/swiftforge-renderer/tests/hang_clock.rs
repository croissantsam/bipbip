// The hang clock may only be refreshed by traffic that reached the renderer.
//
// A frame the pipe has no room for waits in the transport's outbox and `send`
// returns at once. Counting that as "the renderer was spoken to" would push the
// hang budget forward on every deferred write, and a renderer that stopped
// reading would never be reported: the tab would sit on a dead page for as long
// as anything kept trying to talk to it. This pins the clock to what actually
// went out.
//
// `/bin/sleep` stands in for the peer: it never reads the pipe and never answers,
// which is exactly a renderer that has stopped responding.

use std::time::{Duration, Instant};

use swiftforge_browser::{RendererCommand, RendererLimits, Session, SessionQuery};

fn stalled_session(hang: Duration) -> Session {
    Session::spawn(
        RendererCommand::new("/bin/sleep")
            .with_args(["600".to_string()])
            .with_viewport(200, 150)
            .with_limits(RendererLimits {
                hang_timeout: hang,
                ..RendererLimits::default()
            }),
    )
    .expect("spawn")
}

#[test]
fn a_deferred_write_does_not_push_the_hang_clock_forward() {
    let mut session = stalled_session(Duration::from_secs(1));
    let pid = session.pid();

    // A document many pipes long cannot be delivered to a process that never
    // reads it. Its first small message does reach the pipe (the renderer really
    // was spoken to, so the clock starts there) and the rest waits in the outbox,
    // leaving the pipe full for everything after it.
    let _ = session.load(
        "https://example.test/hang.html",
        &vec![b'x'; 4 * 1024 * 1024],
    );
    let _ = session.pump(Duration::from_millis(50));
    std::thread::sleep(Duration::from_millis(500));

    // A message sent now cannot reach the pipe at all: it is deferred behind the
    // document. The clock must not move for it, so the kill has to land on the
    // budget measured from the last traffic that actually went out.
    let started = Instant::now();
    let _ = session.query(SessionQuery::NodeCount, Duration::from_secs(2));
    let waited = started.elapsed();

    assert_ne!(session.pid(), pid, "the watchdog must still have fired");
    assert!(
        waited < Duration::from_millis(900),
        "the deferred write pushed the hang clock forward: the kill took {waited:?}"
    );
}
