//! Memory probe for the JavaScript engine: RSS and the collector's counters for
//! a leaking program, a witness, the six cycle shapes, a sustained run and a
//! sampled long run.
//!
//! ```sh
//! cargo run --release -p swiftforge-js --example gc_probe -- leak 100000
//! cargo run --release -p swiftforge-js --example gc_probe -- control 100000
//! cargo run --release -p swiftforge-js --example gc_probe -- shapes 100000
//! cargo run --release -p swiftforge-js --example gc_probe -- sustained 60
//! cargo run --release -p swiftforge-js --example gc_probe -- watch 3600 /tmp/gc-watch.csv
//! ```
//!
//! `SF_GC_STATS=1` makes the collector print its counters on every pass;
//! `SF_GC_THRESHOLD=<n>` moves the collection threshold and `SF_GC_STRESS=1`
//! collects at every safepoint. Every number this prints comes from the process'
//! own RSS (`ps -o rss=`) and from `Interpreter::gc_stats()`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use swiftforge_js::{Context, GcStats, Interpreter, Value};

// `--features mimalloc` swaps the system allocator for mimalloc, to measure the
// one-off release of a mass drop against libmalloc.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct Ctx {
    _log: Rc<RefCell<Vec<String>>>,
}

impl Context for Ctx {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _o: &Value, _k: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _o: &Value, _k: &str, _v: Value) -> bool {
        false
    }
    fn call_method(&self, _t: &Value, _m: &str, _a: Vec<Value>) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn rss_kb() -> u64 {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
}

/// The program measured by `docs/standards/gc.md`: a constructor declared in the
/// frame it closes over, so `frame -> C -> closure -> frame` outlives the call.
const LEAK: &str = "function make(){ function C(){} C.prototype.marker = 1; } make();";
/// The witness: the same shape with the cycle broken by hand, so nothing is
/// retained and the RSS must not move.
const CONTROL: &str =
    "function make(){ let C = function(){}; C.prototype.marker = 1; C = null; } make();";

/// The six shapes step 1 of the plan has to reclaim (`docs/standards/gc.md`).
/// The last one is a documented limit: a generator's suspended state lives in a
/// host table keyed by the generator object's uid, which the collector cannot
/// see into, so it stays reachable.
const SHAPES: &[(&str, &str)] = &[
    (
        "block",
        "function make(){ { function C(){} C.prototype.marker = 1; } } make();",
    ),
    (
        "class+method",
        "function make(){ class A { m(){ return 1; } } A.prototype.marker = 1; } make();",
    ),
    (
        "class+static",
        "function make(){ class A { static s(){ return 1; } } A.prototype.marker = 1; } make();",
    ),
    (
        "object-literal-capture",
        "function make(){ function C(){} const o = { C: C }; C.marker = o; } make();",
    ),
    (
        "for-of-binding",
        "function make(){ for (const x of [1, 2, 3]) { function C(){} C.prototype.marker = x; } } make();",
    ),
    (
        "suspended-generator",
        "function make(){ function* g(){ yield 1; } const it = g(); it.next(); } make();",
    ),
];

fn interp() -> Interpreter<'static> {
    let ctx: &'static Ctx = Box::leak(Box::new(Ctx {
        _log: Rc::new(RefCell::new(Vec::new())),
    }));
    Interpreter::new(ctx)
}

fn print_stats(label: &str, s: &GcStats) {
    println!("{label}: {s}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let scenario = args.get(1).cloned().unwrap_or_else(|| "leak".into());
    let n: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(100_000);

    match scenario.as_str() {
        "shapes" => shapes(n),
        "sustained" => sustained(n as u64),
        "watch" => watch(n as u64, args.get(3).cloned()),
        "pause" => pause(n),
        "churn" => churn(n, args.get(3).and_then(|s| s.parse().ok()).unwrap_or(10.0)),
        "drop" => drop_all(n),
        "drain" => drain(n),
        "leak" | "control" => run_program(&scenario, n, if scenario == "control" { CONTROL } else { LEAK }),
        other => {
            eprintln!(
                "unknown scenario {other}: use leak | control | shapes | sustained | watch | pause"
            );
            std::process::exit(2);
        }
    }

    #[cfg(feature = "count-alloc")]
    println!("allocs={}", swiftforge_js::allocation_calls());
}

/// Run `src` `n` times, printing RSS a quarter of the way each time.
fn run_program(label: &str, n: usize, src: &str) {
    let mut interp = interp();
    let prog = swiftforge_js::parse(src).expect("parse");
    let start = Instant::now();
    for _ in 0..1_000 {
        interp.run(&prog).expect("warmup");
    }
    let base = rss_kb();
    println!("scenario={label} base_rss_kb={base}");

    let mut done = 0usize;
    let step = (n / 4).max(1);
    while done < n {
        let this = step.min(n - done);
        for _ in 0..this {
            interp.run(&prog).expect("run");
        }
        done += this;
        let rss = rss_kb();
        println!(
            "calls={done} rss_kb={rss} delta_kb={} per_call_bytes={:.0}",
            rss.saturating_sub(base),
            (rss.saturating_sub(base) as f64 * 1024.0) / done as f64
        );
    }
    let elapsed = start.elapsed();
    let stats = interp.gc_stats();
    print_stats("stats", &stats);
    println!(
        "FINAL scenario={label} calls={n} elapsed_ms={} allocations_per_s={}",
        elapsed.as_millis(),
        (stats.allocations as f64 / elapsed.as_secs_f64()) as u64
    );
}

/// Each shape on its own interpreter: live containers after the run, after an
/// explicit collection, and the RSS the run grew.
fn shapes(n: usize) {
    println!("shape,rss_delta_kb,containers_after_run,containers_after_collect,reclaimed,allocations");
    for (name, src) in SHAPES {
        let mut interp = interp();
        let prog = swiftforge_js::parse(src).expect("parse");
        for _ in 0..100 {
            interp.run(&prog).expect("warmup");
        }
        let base = rss_kb();
        let before = interp.gc_stats();
        for _ in 0..n {
            interp.run(&prog).expect("run");
        }
        let after_run = interp.gc_stats();
        let after_collect = interp.collect_garbage();
        let rss = rss_kb();
        println!(
            "{name},{},{},{},{},{}",
            rss.saturating_sub(base),
            after_run.containers(),
            after_collect.containers(),
            after_collect.reclaimed - before.reclaimed,
            after_collect.allocations
        );
    }
}

/// A big live heap under allocation pressure: does the windowed prune keep up
/// with the shells the churn leaves behind?
///
/// The registry's dead handles are dropped `PRUNE_EVERY` allocations at a time,
/// at a fixed visit rate. If that rate fell behind the death rate, the dead
/// shells would pile up and the RSS would climb while the live set stayed put —
/// this scenario holds `live` containers alive and churns for `seconds`, printing
/// the RSS every 500 ms. A flat RSS under churn is the whole claim.
fn churn(live: usize, seconds: f64) {
    let mut interp = interp();
    let build = format!("var live = []; for (let i = 0; i < {live}; i++) live.push({{ tag: i }});");
    interp
        .run(&swiftforge_js::parse(&build).expect("parse"))
        .expect("build");
    let churn = swiftforge_js::parse(
        "var box = null; for (let j = 0; j < 20000; j++) { box = { j: j, s: 'x' }; }",
    )
    .expect("parse");
    let base = rss_kb();
    println!("scenario=churn live={live} base_rss_kb={base} seconds={seconds}");
    println!("t_s,rss_kb,delta_kb,allocations,objects,functions,scopes");
    let start = Instant::now();
    let mut rounds = 0u64;
    let mut next = 0.0f64;
    while start.elapsed().as_secs_f64() < seconds {
        interp.run(&churn).expect("run");
        rounds += 1;
        let t = start.elapsed().as_secs_f64();
        if t >= next {
            let rss = rss_kb();
            let tracked = swiftforge_js::runtime::gc::tracked();
            println!(
                "{t:.1},{rss},{},{},{},{},{} ",
                rss as i64 - base as i64,
                rounds * 20_000,
                tracked[0],
                tracked[1],
                tracked[2]
            );
            next = t + 0.5;
        }
    }
    let rss = rss_kb();
    println!(
        "FINAL rss_kb={rss} delta_kb={} allocations={}",
        rss as i64 - base as i64,
        rounds * 20_000
    );
    let tracked = swiftforge_js::runtime::gc::tracked();
    println!(
        "tracked objects={} functions={} scopes={} promises={}",
        tracked[0], tracked[1], tracked[2], tracked[3]
    );
    let prune = swiftforge_js::runtime::gc::prune_stats();
    println!(
        "prune ticks={} mean_us={:.1} max_us={:.1} scan_us_max={:.1} drop_us_max={:.1}",
        prune.ticks,
        prune.nanos_total as f64 / prune.ticks.max(1) as f64 / 1e3,
        prune.max_us(),
        prune.scan_nanos_max as f64 / 1e3,
        prune.drop_nanos_max as f64 / 1e3
    );
    print_stats("stats", &interp.gc_stats());
}

/// The case churn does not cover: `live` containers dropped **all at once**, so
/// every dead handle is old and only the rotating sweep can reach it.
///
/// Prints the allocation index at which the registry's object handles fall below
/// a hundredth of the retained set (that is where the `Rc` boxes are finally
/// released), then the RSS, every 500 000 allocations. `SF_GC_THRESHOLD` pins the
/// collection budget: pinned high, no pass runs and the number is the rotating
/// sweep alone; at the default the bounded passes prune windows too.
///
/// Each 20 000-allocation batch is timed, and the prune's own counters are read
/// between batches, so the run also answers what the growing window costs: the
/// mean nanoseconds per allocation of the sweep phase versus the stable phase
/// after it, and the longest single prune tick — the worst one allocation paid.
fn drop_all(live: usize) {
    use swiftforge_js::runtime::gc;

    #[derive(Default)]
    struct Phase {
        allocs: u64,
        nanos: u64,
        prune_nanos_total: u64,
        prune_nanos_max: u64,
        prune_scan_nanos_max: u64,
        prune_drop_nanos_max: u64,
        visited_max: usize,
        ticks: u64,
    }

    let mut interp = interp();
    let build = format!("var live = []; for (let i = 0; i < {live}; i++) live.push({{ tag: i }});");
    interp
        .run(&swiftforge_js::parse(&build).expect("parse"))
        .expect("build");
    let _ = interp.gc_stats();
    let held = gc::tracked()[0];
    let base = rss_kb();

    // One statement, so nothing of the set is retained anywhere: the array, then
    // its elements, go together.
    interp
        .run(&swiftforge_js::parse("live = null;").expect("parse"))
        .expect("drop");
    let after_drop = rss_kb();
    println!(
        "scenario=drop live={live} handles={held} base_rss_kb={base} rss_after_drop_kb={after_drop}"
    );
    println!("allocations,rss_kb,object_handles,ns_per_alloc");

    // Allocation pressure that keeps nothing: only the collector's own schedule
    // decides when the shells go.
    let churn = swiftforge_js::parse(
        "for (let j = 0; j < 20000; j++) { let o = { j: j }; }",
    )
    .expect("parse");
    let mut allocations = 0u64;
    let mut next_report = 0u64;
    let mut cleared_at: Option<u64> = None;
    let mut sweep = Phase::default();
    let mut stable = Phase::default();
    while allocations < 40_000_000 {
        gc::reset_prune_stats();
        let allocated_before = gc::allocated();
        let started = Instant::now();
        interp.run(&churn).expect("run");
        let batch_nanos = started.elapsed().as_nanos() as u64;
        let allocated = gc::allocated() - allocated_before;
        let prune = gc::prune_stats();
        allocations += 20_000;
        let phase = if cleared_at.is_some() { &mut stable } else { &mut sweep };
        phase.allocs += allocated;
        phase.nanos += batch_nanos;
        phase.prune_nanos_total += prune.nanos_total;
        phase.prune_nanos_max = phase.prune_nanos_max.max(prune.nanos_max);
        phase.prune_scan_nanos_max = phase.prune_scan_nanos_max.max(prune.scan_nanos_max);
        phase.prune_drop_nanos_max = phase.prune_drop_nanos_max.max(prune.drop_nanos_max);
        phase.visited_max = phase.visited_max.max(prune.visited_max);
        phase.ticks += prune.ticks;
        let handles = gc::tracked()[0];
        if cleared_at.is_none() {
            // Only the sweep phase: every batch, so an outlier tick is visible.
            println!(
                "sweep_batch nominal={allocations} allocs={allocated} \
                 ns_per_alloc={:.0} ticks={} prune_us_total={:.1} prune_us_max={:.1} \
                 scan_us_max={:.1} drop_us_max={:.1} visited_max={} rss_kb={}",
                batch_nanos as f64 / allocated as f64,
                prune.ticks,
                prune.nanos_total as f64 / 1e3,
                prune.max_us(),
                prune.scan_nanos_max as f64 / 1e3,
                prune.drop_nanos_max as f64 / 1e3,
                prune.visited_max,
                rss_kb()
            );
        }
        if cleared_at.is_none() && handles * 100 < held {
            cleared_at = Some(allocations);
            println!(
                "cleared allocations={allocations} rss_kb={} handles={handles}",
                rss_kb()
            );
        }
        if allocations >= next_report {
            println!(
                "{allocations},{},{handles},{:.0}",
                rss_kb(),
                batch_nanos as f64 / allocated as f64
            );
            next_report = allocations + 500_000;
        }
        if let Some(at) = cleared_at {
            if allocations >= at + 4_000_000 {
                break;
            }
        }
    }
    println!(
        "FINAL allocations={allocations} cleared_at={} rss_kb={} handles={}",
        cleared_at.map(|a| a.to_string()).unwrap_or_else(|| "not reached".into()),
        rss_kb(),
        gc::tracked()[0]
    );
    let report_phase = |name: &str, p: &Phase| {
        let per_alloc = if p.allocs == 0 {
            0.0
        } else {
            p.nanos as f64 / p.allocs as f64
        };
        let prune_per_alloc = if p.allocs == 0 {
            0.0
        } else {
            p.prune_nanos_total as f64 / p.allocs as f64
        };
        let prune_share = if p.nanos == 0 {
            0.0
        } else {
            p.prune_nanos_total as f64 * 100.0 / p.nanos as f64
        };
        println!(
            "PHASE {name} allocs={} ns_per_alloc={per_alloc:.0} \
             prune_ns_per_alloc={prune_per_alloc:.1} prune_share={prune_share:.1}% \
             prune_ticks={} prune_visited_max={} prune_us_max={:.1} \
             scan_us_max={:.1} drop_us_max={:.1}",
            p.allocs,
            p.ticks,
            p.visited_max,
            p.prune_nanos_max as f64 / 1e3,
            p.prune_scan_nanos_max as f64 / 1e3,
            p.prune_drop_nanos_max as f64 / 1e3
        );
    };
    report_phase("sweep", &sweep);
    report_phase("stable", &stable);
    print_stats("stats", &interp.gc_stats());
}

/// The same mass drop, drained by bounded passes (`gc::collect_slice`) instead of
/// the rotating sweep: every pass prunes its own window of the registry, so the
/// `Rc` boxes are released there. One line per pass answers whether the allocator's
/// one-off follows the volume freed or the code that frees it.
fn drain(live: usize) {
    use swiftforge_js::runtime::gc;

    let mut interp = interp();
    let build = format!("var live = []; for (let i = 0; i < {live}; i++) live.push({{ tag: i }});");
    interp
        .run(&swiftforge_js::parse(&build).expect("parse"))
        .expect("build");
    let _ = interp.gc_stats();
    let held = gc::tracked()[0];
    interp
        .run(&swiftforge_js::parse("live = null;").expect("parse"))
        .expect("drop");
    println!("scenario=drain live={live} handles={held} base_rss_kb={}", rss_kb());
    println!("pass,ms,examined,handles_before,handles_after,freed,rss_kb");

    let mut worst_ms = 0.0f64;
    let mut worst_pass = 0usize;
    let mut worst_handles = 0usize;
    let mut worst_freed = 0usize;
    let mut freed = 0usize;
    let mut stale = 0usize;
    let mut pass = 0usize;
    loop {
        let before = gc::tracked()[0];
        let started = Instant::now();
        let stats = gc::collect_slice();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let after = gc::tracked()[0];
        freed += before - after;
        println!(
            "{pass},{ms:.1},{},{before},{after},{freed},{}",
            stats.examined,
            rss_kb()
        );
        if ms > worst_ms {
            worst_ms = ms;
            worst_pass = pass;
            worst_handles = before;
            worst_freed = freed;
        }
        pass += 1;
        // Nothing left to prune: two windows in a row found no dead handle. The
        // global built-ins stay live, so the count never reaches zero.
        stale = if after == before { stale + 1 } else { 0 };
        if stale >= 2 || pass > 2_000 {
            break;
        }
    }
    println!(
        "FINAL passes={pass} worst_ms={worst_ms:.1} worst_pass={worst_pass} \
         handles_before_worst={worst_handles} freed_before_worst={worst_freed} handles_left={}",
        gc::tracked()[0]
    );
    print_stats("stats", &interp.gc_stats());
}

/// What a pass costs when `live` containers are retained while the heap keeps
/// allocating. `SF_GC_SLICE` decides how many candidates one automatic pass may
/// examine (`100000000` makes every pass a full walk): the pause has to follow
/// the slice, not the size of the heap.
fn pause(live: usize) {
    use swiftforge_js::runtime::gc;

    let mut interp = interp();
    let build = format!("var live = []; for (let i = 0; i < {live}; i++) live.push({{}});");
    interp.run(&swiftforge_js::parse(&build).expect("parse")).expect("build");
    let containers = interp.gc_stats().containers();

    // Automatic passes first, so the pass timings below belong to them alone:
    // a pinned allocation budget makes them fire while the heap keeps changing.
    gc::set_threshold(10_000);
    let leak = swiftforge_js::parse(LEAK).expect("parse");
    for _ in 0..5_000 {
        interp.run(&leak).expect("run");
    }
    let auto = interp.gc_stats();

    // Then one explicit pass, which always walks the whole heap.
    let started = Instant::now();
    let full = interp.collect_garbage();
    let wall_ms = started.elapsed().as_secs_f64() * 1000.0;

    println!(
        "live,{live},{}|{},{:.2},{:.2},{:.2},{:.2}",
        containers,
        auto.examined,
        auto.pass_ms_max(),
        full.pass_ms_last(),
        full.examined,
        wall_ms
    );
    println!(
        "  automatic_passes={} slice_candidates={} max_pass_ms={:.2} full_pass_ms={:.2} \
         full_wall_ms={wall_ms:.2} examined={} containers={containers}",
        auto.collections,
        auto.examined,
        auto.pass_ms_max(),
        full.pass_ms_last(),
        full.examined
    );
    print_stats("stats", &interp.gc_stats());
}

/// The long run: the leak program as fast as the machine goes, with the compiler
/// runner stopping the process before it eats the machine.
fn sustained(seconds: u64) {
    let mut interp = interp();
    let prog = swiftforge_js::parse(LEAK).expect("parse");
    for _ in 0..1_000 {
        interp.run(&prog).expect("warmup");
    }
    let base = rss_kb();
    println!("scenario=sustained base_rss_kb={base} budget_s={seconds}");
    let start = Instant::now();
    let mut calls = 0u64;
    let mut last = start;
    while start.elapsed().as_secs() < seconds {
        interp.run(&prog).expect("run");
        calls += 1;
        if calls % 20_000 == 0 && rss_kb() > 700 * 1024 {
            println!("STOP memory guard at 700 MB");
            break;
        }
        if last.elapsed().as_secs() >= 10 {
            last = Instant::now();
            let rss = rss_kb();
            println!(
                "t={}s calls={calls} rss_kb={rss} delta_kb={} per_call_bytes={:.0}",
                start.elapsed().as_secs(),
                rss.saturating_sub(base),
                (rss.saturating_sub(base) as f64 * 1024.0) / calls as f64
            );
        }
    }
    let rss = rss_kb();
    println!(
        "FINAL t={}s calls={calls} rss_kb={rss} delta_kb={} per_call_bytes={:.0}",
        start.elapsed().as_secs(),
        rss.saturating_sub(base),
        (rss.saturating_sub(base) as f64 * 1024.0) / calls as f64
    );
    print_stats("stats", &interp.gc_stats());
}

/// The sampled harness: RSS every 10 s into a CSV, with the collector's counters,
/// and a non-zero exit when the process grows abnormally (more than 64 MB above
/// the first post-warmup sample, or past the renderer's 1 GiB cap).
fn watch(seconds: u64, csv: Option<String>) {
    let mut interp = interp();
    let prog = swiftforge_js::parse(LEAK).expect("parse");
    for _ in 0..1_000 {
        interp.run(&prog).expect("warmup");
    }
    let base = rss_kb();
    let mut lines = vec![
        "t_s,rss_kb,delta_kb,calls,objects,functions,scopes,promises".to_string(),
    ];
    println!("scenario=watch base_rss_kb={base} seconds={seconds}");
    let start = Instant::now();
    let mut calls = 0u64;
    let mut first_delta: Option<u64> = None;
    let mut last_sample = start;
    let mut failed = false;
    while start.elapsed().as_secs() < seconds {
        interp.run(&prog).expect("run");
        calls += 1;
        if last_sample.elapsed().as_secs() < 10 {
            continue;
        }
        last_sample = Instant::now();
        let rss = rss_kb();
        let delta = rss.saturating_sub(base);
        let s = interp.gc_stats();
        let line = format!(
            "{},{rss},{delta},{calls},{},{},{},{}",
            start.elapsed().as_secs(),
            s.objects,
            s.functions,
            s.scopes,
            s.promises
        );
        println!("{line}");
        lines.push(line);
        let reference = *first_delta.get_or_insert(delta);
        if delta > reference + 64 * 1024 || rss > 1024 * 1024 {
            println!("FAIL growth: delta_kb={delta} reference_kb={reference}");
            failed = true;
            break;
        }
    }
    if let Some(path) = csv {
        if let Err(e) = std::fs::write(&path, lines.join("\n") + "\n") {
            eprintln!("could not write {path}: {e}");
        } else {
            println!("csv={path}");
        }
    }
    let s = interp.gc_stats();
    print_stats("stats", &s);
    println!(
        "FINAL calls={calls} elapsed_s={} result={}",
        Duration::from_secs(start.elapsed().as_secs()).as_secs(),
        if failed { "FAILED" } else { "ok" }
    );
    if failed {
        std::process::exit(1);
    }
}
