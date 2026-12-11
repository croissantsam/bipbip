//! Frame state, shared-memory transport and damage rectangles.

mod process_support;

use process_support::*;

#[test]
fn frame_state_arrives_with_every_frame() {
    use swiftforge_browser::SessionQuery;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", QUERY_PAGE.as_bytes())
        .expect("load");
    wait_for_frame(&mut session);

    // Polled state comes from the frame itself, not from a query.
    let info = session.cached_state().expect("frame state after load");
    assert!(
        info.content_height > 500.0,
        "content height {} for a 2000px page",
        info.content_height
    );
    assert!(info.node_count > 3, "node count {}", info.node_count);
    assert!(!info.has_animations, "the page has no animation");
    assert_eq!(info.scroll_y, 0.0);

    // Scrolling produces a frame whose state carries the new offset.
    session
        .query(SessionQuery::SetScroll(100.0), Duration::from_secs(10))
        .unwrap();
    wait_for_frame(&mut session);
    assert!(
        (session.scroll_y() - 100.0).abs() < 0.5,
        "cached scroll_y {} after scrolling to 100",
        session.scroll_y()
    );
}

#[test]
fn frames_travel_through_shared_memory() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let frame = wait_for_frame(&mut session);
    assert!(
        session.shared_frames(),
        "the renderer should hand its frame buffer over instead of copying pixels"
    );
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the shared frame lost the red box: {red} px");
}

#[test]
fn copied_frames_still_work_when_sharing_is_off() {
    let mut session = Session::spawn(command().with_args(["--no-shared-frames".to_string()]))
        .expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let frame = wait_for_frame(&mut session);

    assert!(
        !session.shared_frames(),
        "with --no-shared-frames the pixels must come over the pipe"
    );
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the copied frame lost the red box: {red} px");
}

#[test]
fn an_unchanged_repaint_damages_nothing() {
    use swiftforge_browser::SessionQuery;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    let before = wait_for_frame(&mut session);

    session
        .query(SessionQuery::Render, Duration::from_secs(10))
        .expect("render");
    let frame = wait_for_frame(&mut session);
    assert!(
        session.last_damage().is_empty(),
        "repainting an unchanged page reported damage: {:?}",
        session.last_damage()
    );
    assert!(
        before.rgba == frame.rgba,
        "an unchanged repaint changed pixels"
    );
    let red = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 5000, "the frame should still show the red box: {red} px");
}

#[test]
fn damage_only_covers_the_changed_area() {
    use swiftforge_browser::SessionQuery;

    const STYLED: &str = "<html><head><style>body{margin:0}div{width:120px;height:80px;background-color:#ff0000}</style></head><body><div id='b'></div></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", STYLED.as_bytes()).expect("load");
    wait_for_frame(&mut session);

    session
        .query(
            SessionQuery::Eval("document.getElementById('b').style.backgroundColor = '#0000ff';".into()),
            Duration::from_secs(10),
        )
        .expect("eval");
    let frame = wait_for_frame(&mut session);

    let damage = session.last_damage();
    assert_eq!(damage.len(), 1, "expected one damaged rect, got {damage:?}");
    let rect = damage[0];
    let area = u64::from(rect.width) * u64::from(rect.height);
    assert!(
        area < 200 * 150 / 2,
        "damage {rect:?} covers {area} px, which is most of the frame"
    );
    let blue = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count();
    assert!(blue > 5000, "the damaged rect was not patched in: {blue} blue px");
}

#[test]
fn damage_keeps_far_apart_changes_separate() {
    use swiftforge_browser::SessionQuery;

    const PAGE: &str = "<html><head><style>
        body{margin:0}
        div{position:absolute;width:20px;height:20px;background-color:#ff0000}
        #a{left:0;top:0}
        #b{left:0;top:130px}
    </style></head><body><div id='a'></div><div id='b'></div></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    wait_for_frame(&mut session);

    session
        .query(
            SessionQuery::Eval(
                "document.getElementById('a').style.backgroundColor = '#00ff00';\
                 document.getElementById('b').style.backgroundColor = '#0000ff';"
                    .into(),
            ),
            Duration::from_secs(10),
        )
        .expect("eval");
    let frame = wait_for_frame(&mut session);

    let damage = session.last_damage().to_vec();
    assert_eq!(damage.len(), 2, "expected two damaged bands, got {damage:?}");
    let covered: u64 = damage
        .iter()
        .map(|r| u64::from(r.width) * u64::from(r.height))
        .sum();
    assert!(
        covered < 200 * 150 / 4,
        "two 20x20 bands covered {covered} px of 30000"
    );
    let green = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count();
    let blue = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count();
    assert!(green > 300 && blue > 300, "patched frame: {green} green, {blue} blue px");
}

#[test]
fn scrolling_damages_the_newly_exposed_band() {
    use swiftforge_browser::SessionQuery;

    const PAGE: &str = "<html><head><style>
        body{margin:0}
        div{background-color:#ffffff}
        #top{position:absolute;left:0;top:0;width:60px;height:60px;background-color:#ff0000}
    </style></head><body><div style='width:200px;height:2000px'></div><div id='top'></div></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.load("https://site.test/", PAGE.as_bytes()).expect("load");
    wait_for_frame(&mut session);

    session
        .query(SessionQuery::SetScroll(40.0), Duration::from_secs(10))
        .expect("scroll");
    let frame = wait_for_frame(&mut session);

    assert!(
        (session.scroll_y() - 40.0).abs() < 0.5,
        "scroll_y is {}",
        session.scroll_y()
    );
    let damage = session.last_damage().to_vec();
    assert_eq!(damage.len(), 1, "expected one band, got {damage:?}");
    let band = damage[0];
    assert_eq!((band.x, band.width), (0, 200), "{band:?}");
    assert!(
        (39..=41).contains(&band.height),
        "scroll of 40 px damaged {} rows",
        band.height
    );
    assert_eq!(band.y as u32 + band.height, 150, "{band:?}");

    // The red box moved up by the scroll delta: rows 0..20 are still red and
    // the box no longer appears lower down.
    let row_colour = |y: usize| -> [u8; 4] {
        let i = (y * 200 + 10) * 4;
        [
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        ]
    };
    assert_eq!(row_colour(0), [255, 0, 0, 255], "top row should be red");
    assert_eq!(row_colour(19), [255, 0, 0, 255], "row 19 should be red");
    assert_eq!(row_colour(25), [255, 255, 255, 255], "row 25 should be white");
}

