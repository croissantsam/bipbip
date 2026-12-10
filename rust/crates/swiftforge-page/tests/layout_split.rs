//! Where the layout stage's time goes, on the same page the frame benchmark
//! uses. The stage also carries the `<img>` sizing, the inline `<svg>` cache and
//! two deep clones of the tree; this test splits those three out, so a change to
//! the layout engine is judged against the part that actually lays out.
//!
//! ```sh
//! cargo test -p swiftforge-page --release --test layout_split -- --nocapture
//! ```

use swiftforge_page::{InteractivePage, Viewport};

const GOOGLE_HTML: &str = include_str!("../../swiftforge-bench/tests/google_home.html");
const FRAMES: usize = 10;

/// Toggle a small fixed box: a real mutation frame, not the "nothing changed"
/// path, which skips most of the pipeline.
const TICK: &str = "\
var d = document.getElementById('sf-split');
if (!d) {\
  d = document.createElement('div');\
  d.id = 'sf-split';\
  d.setAttribute('style', 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#ff0000');\
  document.body.appendChild(d);\
}\
window.__split = !window.__split;\
d.setAttribute('style', window.__split\
  ? 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#ff0000'\
  : 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#0000ff');\
'ok'";

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).expect("no NaN in a timing"));
    v[v.len() / 2]
}

#[test]
fn the_layout_stage_says_where_its_time_goes() {
    let mut page = InteractivePage::new(
        GOOGLE_HTML,
        Viewport {
            width: 800.0,
            height: 600.0,
        },
    );
    let _ = page.render();
    let mut images = Vec::new();
    let mut tree = Vec::new();
    let mut svg = Vec::new();
    let mut copy = Vec::new();
    let mut stage = Vec::new();
    for _ in 0..FRAMES {
        page.run_script(TICK).expect("the tick");
        let _ = page.render();
        let s = page.last_frame_stages();
        images.push(s.layout_images);
        tree.push(s.layout_tree);
        svg.push(s.layout_svg);
        copy.push(s.layout_copy);
        stage.push(s.layout);
    }
    let (images, tree) = (median(images), median(tree));
    let (svg, copy) = (median(svg), median(copy));
    let stage = median(stage);
    println!(
        "layout {stage:6.2} ms = images {images:5.2} + tree {tree:5.2} + svg {svg:5.2} + copy {copy:5.2}"
    );
    // The parts must explain the whole stage, within the five clock reads.
    let parts = images + tree + svg + copy;
    assert!(
        parts <= stage + 0.5,
        "the split sums to {parts:.2} ms, more than the {stage:.2} ms stage"
    );
    assert!(stage > 0.0, "the stage was not measured");
}
