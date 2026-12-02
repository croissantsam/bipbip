use swiftforge_net::UreqFetcher;
use swiftforge_page::{navigate, Viewport};

#[test]
fn zz_header() {
    let (mut page, report) = navigate(
        &UreqFetcher::new(),
        "https://www.croissantlabs.com/en",
        Viewport { width: 1280.0, height: 735.0 },
    )
    .unwrap();
    for _ in 0..300 {
        let _ = page.run_script("0");
    }
    println!("final_url={} failed={:?}", report.final_url, report.failed);
    let vp = page.viewport();
    println!(
        "viewport={}x{} content_h={} items={} runs={}",
        vp.width,
        vp.height,
        page.content_height(),
        page.display_items(),
        page.text_runs().len()
    );
    for r in page.text_runs().iter().filter(|r| r.baseline_y < 140.0).take(40) {
        println!(
            "run y={:.1} x={:.1} size={:.1} c=({},{},{}) {:?}",
            r.baseline_y,
            r.x,
            r.font_size,
            r.color.0,
            r.color.1,
            r.color.2,
            r.text.chars().take(40).collect::<String>()
        );
    }
    for expr in [
        "document.querySelector('header') ? document.querySelector('header').className : 'NO HEADER'",
        "document.querySelector('header') ? document.querySelector('header').children.length : -1",
        "document.querySelector('header') ? document.querySelector('header').getBoundingClientRect().width : -1",
        "document.querySelector('header') ? document.querySelector('header').parentElement.className : '-'",
        "document.querySelector('header ol') ? document.querySelector('header ol').children.length : -1",
        "document.querySelectorAll('header svg').length",
    ] {
        println!("EVAL {expr} => {}", page.eval_for_test(expr));
    }
}
