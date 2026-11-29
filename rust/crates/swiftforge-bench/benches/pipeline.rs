//! Criterion microbenchmarks for the render pipeline stages. These measure the
//! real engine (parse -> style -> layout -> paint) on representative inputs;
//! they are not Speedometer and do not claim a browser score.

use criterion::{criterion_group, criterion_main, Criterion, BenchmarkId};
use swiftforge_page::{InteractivePage, Viewport};

const SIMPLE: &str = "<html><body><div class='a'><p>hello world</p></div></body></html>";
const CARDS: &str = concat!(
    "<html><body>",
    "<div class='row'>",
    "<div class='card'>A</div><div class='card'>B</div><div class='card'>C</div>",
    "</div></body></html>"
);
const CSS: &str = ":root{--c:#123456} .card{width:180px;height:80px;padding:12px;margin:8px;background-color:var(--c)} .row{display:flex}";

fn bench_pipeline(c: &mut Criterion) {
    let mut group = c.benchmark_group("pipeline");
    for (name, html) in [("simple", SIMPLE), ("cards", CARDS)] {
        group.bench_with_input(BenchmarkId::new("render", name), html, |b, html| {
            b.iter(|| {
                let mut page = InteractivePage::new(html, Viewport { width: 1024.0, height: 768.0 });
                page.add_author_css(CSS);
                page.render();
                page.node_count()
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_pipeline);
criterion_main!(benches);