// A renderer that stops reading cannot be allowed to grow the browser's memory.
//
// The outbox is what makes a full pipe a delay instead of a death, so it has no
// business being unbounded: a process that has stopped reading will not come back
// for a hundred more megabytes either. The bound lives in the engine that owns
// the process (`RendererLimits::max_backlog_bytes`) and it asks nothing of the
// shell: a backlog past the budget is a stall, and a stall already has a path —
// kill, crash page, reload — with the reason on the page.
//
// `/bin/sleep` stands in for the peer: it never reads the pipe, so every frame
// after the one in hand stays in the outbox for good.

use std::time::{Duration, Instant};

use swiftforge_browser::{RendererCommand, RendererLimits, Session};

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

    let console = session
        .console()
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_ne!(
        session.pid(),
        pid,
        "the piled-up writes must have killed it; console = {console}"
    );
    assert!(console.contains("stopped reading"), "console = {console}");
}
