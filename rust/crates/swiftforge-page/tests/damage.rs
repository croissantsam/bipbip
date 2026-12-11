//! The damage verifier on a real frame (ADR 0055, D7).
//!
//! The render crate proves the verifier names a wrong rect. This proves the
//! other half: the page runs it on a normal mutation frame and finds no gap, so
//! the verifier is wired and does not cry wolf.

use swiftforge_page::{InteractivePage, Viewport};

#[test]
fn the_verifier_finds_no_gap_in_a_real_mutation_frame() {
    std::env::set_var("SF_VERIFY_DAMAGE", "1");
    let html = "<html><body style=\"margin:0\"><div id=\"a\" style=\"width:40px;\
                height:40px;background:#ff0000\"></div><div style=\"height:600px\"></div>\
                </body></html>";
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 200.0,
            height: 200.0,
        },
    );
    page.render();
    let _ = page.run_script("document.getElementById('a').style.background = '#0000ff'");
    page.render();

    assert!(
        page.last_damage().is_some(),
        "the second frame is a diff, which is the path the verifier guards"
    );
    assert_eq!(
        page.last_damage_error(),
        None,
        "a correct patch leaves no pixel the full repaint would have painted"
    );
}
