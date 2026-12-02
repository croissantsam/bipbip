//! End-to-end: the browser side drives the real renderer binary over pipes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use swiftforge_browser::{Frame, RendererCommand, Session, SessionState};

const PAGE: &str = "<html><head><style>\
div.box { width: 120px; height: 80px; background-color: #ff0000; }\
</style></head><body><div class=\"box\"></div></body></html>";

fn command() -> RendererCommand {
    RendererCommand::new(PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")))
        .with_viewport(200, 150)
}

fn wait_for_frame(session: &mut Session) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(frame) = session.pump(Duration::from_millis(250)).expect("pump") {
            return frame;
        }
        if let SessionState::Crashed(reason) = session.state() {
            panic!("renderer died before producing a frame: {reason}");
        }
    }
    panic!("no frame within 20s; state = {:?}", session.state());
}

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
