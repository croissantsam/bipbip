//! Imports, sample pages and frame waiters shared by the `process_*` tests.

#![allow(dead_code)]

pub use std::path::PathBuf;
pub use std::time::{Duration, Instant};

pub use swiftforge_browser::{Frame, RendererCommand, Session, SessionState};

pub const PAGE: &str = "<html><head><style>\
div.box { width: 120px; height: 80px; background-color: #ff0000; }\
</style></head><body><div class=\"box\"></div></body></html>";

pub fn command() -> RendererCommand {
    RendererCommand::new(PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")))
        .with_viewport(200, 150)
}

pub fn wait_for_frame(session: &mut Session) -> Frame {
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

pub const TEXT_PAGE: &str = "<html><head><style>\
body { margin: 0; background-color: #ffffff; }\
p { font-size: 48px; color: #0000ff; }\
</style></head><body><p>hello</p></body></html>";

pub const QUERY_PAGE: &str = "<html><head><style>\
body { margin: 0; }\
a { display: block; width: 200px; height: 60px; }\
div.tall { height: 2000px; background-color: #ff0000; }\
</style></head><body>\
<a href='https://site.test/next'>go</a>\
<div class='tall'></div></body></html>";

pub const GREEN_DOC: &str = "<html><body style='margin:0'>\
     <div style='width:100px;height:60px;background-color:#00ff00'></div>\
     </body></html>";

pub fn wait_for(session: &mut Session, mut done: impl FnMut(&Frame) -> bool) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(frame) = session.pump(Duration::from_millis(100)).expect("pump") {
            if done(&frame) {
                return frame;
            }
        }
        if let SessionState::Crashed(reason) = session.state() {
            panic!("renderer died before producing a matching frame: {reason}");
        }
    }
    panic!(
        "no matching frame within 20s; state = {:?}; children = {:?}; console = {:?}",
        session.state(),
        session.child_pids(),
        session.console()
    );
}

pub fn green_pixels(frame: &Frame) -> usize {
    frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count()
}

/// A full-page blue document, so a test can tell it from `PAGE` by its pixels.
pub const BLUE_PAGE: &str = "<html><body style='margin:0;background:#0000ff'></body></html>";
