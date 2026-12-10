//! Temporary probe: does the run advance across frames after Start Test?

use swiftforge_net::UreqFetcher;
use swiftforge_page::{navigate, Viewport};

#[test]
fn probe() {
    let url = "https://browserbench.org/Speedometer3.1/";
    let started = std::time::Instant::now();
    let (mut page, _report) = navigate(
        &UreqFetcher::new(),
        url,
        Viewport {
            width: 1780.0,
            height: 900.0,
        },
    )
    .unwrap();
    eprintln!("load took {:?}", started.elapsed());
    page.render();
    eprintln!("render done");
    let t = std::time::Instant::now();
    page.eval_for_test("document.querySelector('.start-tests-button').click()");
    eprintln!("click took {:?}", t.elapsed());
    for round in 0..10 {
        let t = std::time::Instant::now();
        page.render();
        eprintln!(
            "round {round} took {:?} progress={} label={}",
            t.elapsed(),
            page.eval_for_test("String(document.getElementById('progress-completed').value)"),
            page.eval_for_test("document.getElementById('info-label').textContent"),
        );
    }
}
