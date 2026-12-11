//! The cycle collector (`docs/decisions/0042-garbage-collection.md`): the shapes
//! it reclaims, and the live values it must not touch.
//!
//! Every test uses its own interpreter; the registry and the collector's policy
//! are thread-local, so a test sees only its own heap.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::runtime::gc;
use swiftforge_js::{Context, Interpreter, Value};

/// A context with no globals: these tests only need the language.
struct NoCtx;

impl Context for NoCtx {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _this: &Value,
        _method: &str,
        _args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn interpreter() -> Interpreter<'static> {
    // The interpreter borrows its context; leaking one per test keeps the
    // lifetime simple and is what the example probe does too.
    let ctx: &'static NoCtx = Box::leak(Box::new(NoCtx));
    Interpreter::new(ctx)
}

fn run(interp: &mut Interpreter<'_>, src: &str) -> Value {
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

/// The shape from `docs/standards/gc.md`: a constructor declared in the frame it
/// closes over. 100 000 of them are 143 MB of RSS without a collector.
const LEAK: &str = "function make(){ function C(){} C.prototype.marker = 1; } make();";

/// The same program with the cycle broken by hand: nothing is retained.
const CONTROL: &str =
    "function make(){ let C = function(){}; C.prototype.marker = 1; C = null; } make();";

/// The five cycle shapes step 1 must reclaim. The sixth (a suspended generator)
/// is a documented limit: its suspended continuation is a Rust closure the
/// collector cannot see into, so its frame stays reachable.
const SHAPES: &[(&str, &str)] = &[
    (
        "block",
        "function make(){ { function C(){} C.prototype.marker = 1; } }",
    ),
    (
        "class+method",
        "function make(){ class A { m(){ return 1; } } A.prototype.marker = 1; }",
    ),
    (
        "class+static",
        "function make(){ class A { static s(){ return 1; } } A.prototype.marker = 1; }",
    ),
    (
        "object-literal-capture",
        "function make(){ function C(){} const o = { C: C }; C.marker = o; }",
    ),
    (
        "for-of-binding",
        "function make(){ for (const x of [1, 2, 3]) { function C(){} C.prototype.marker = x; } }",
    ),
];

/// The counters follow liveness: a program that retains nothing reclaims
/// nothing, one that retains a cycle reclaims every pass.
#[test]
fn the_counters_follow_the_leaking_program_liveness() {
    // Pin the threshold out of reach so the run itself does not collect: the
    // measurement is about what the counters see, not about the policy. The
    // stress policy collects regardless of the budget, so it is switched off.
    gc::set_stress(false);
    gc::set_threshold(1_000_000);
    let mut leak = interpreter();
    let baseline = leak.gc_stats().containers();
    for _ in 0..2_000 {
        run(&mut leak, LEAK);
    }
    let grown = leak.gc_stats().containers();
    assert!(
        grown > baseline + 4_000,
        "2 000 leaking calls grew the heap from {baseline} to {grown} containers; without growth \
         the test proves nothing"
    );

    gc::set_threshold(10_000);
    let after = leak.collect_garbage();
    assert!(
        after.reclaimed >= 4_000,
        "a collection reclaimed only {} of the {} containers the leak added",
        after.reclaimed,
        grown - baseline
    );
    assert!(
        after.containers() * 4 < grown,
        "a collection left {} of {grown} containers",
        after.containers()
    );
}

/// The witness breaks the cycle by hand, so a collection has nothing to reclaim
/// and the live count does not move: the collector is not guessing.
#[test]
fn the_counters_follow_the_witness_liveness() {
    gc::set_stress(false);
    gc::set_threshold(1_000_000);
    let mut witness = interpreter();
    for _ in 0..2_000 {
        run(&mut witness, CONTROL);
    }
    gc::set_threshold(10_000);
    let before = witness.gc_stats();
    let after = witness.collect_garbage();
    assert_eq!(
        after.reclaimed, before.reclaimed,
        "the witness retains nothing, yet a collection reclaimed something"
    );
    assert!(
        after.containers() <= before.containers(),
        "the live count grew across a collection: {} then {}",
        before.containers(),
        after.containers()
    );
}

/// Under the default policy the leaking program's container count stops
/// growing: every new cycle is reclaimed by a later pass.
#[test]
fn the_default_policy_keeps_the_leaking_program_bounded() {
    let mut interp = interpreter();
    for _ in 0..2_000 {
        run(&mut interp, LEAK);
    }
    let first = interp.gc_stats().containers();
    for _ in 0..2_000 {
        run(&mut interp, LEAK);
    }
    let second = interp.gc_stats().containers();
    assert!(
        second < first + 2_000,
        "the heap crept from {first} to {second} containers over 2 000 more calls"
    );
}

/// Each of the five collectable shapes returns to the interpreter's baseline
/// after a collection, over a second round: the heap does not creep.
#[test]
fn the_five_cycle_shapes_are_reclaimed() {
    for (name, make) in SHAPES {
        let mut interp = interpreter();
        let program = format!("{make} for (let i = 0; i < 500; i++) make();");
        run(&mut interp, &program);
        let baseline = interp.collect_garbage().containers();

        for round in 0..2 {
            for _ in 0..500 {
                run(&mut interp, make);
            }
            let stats = interp.collect_garbage();
            assert!(
                stats.containers() <= baseline,
                "{name}: round {round} left {} containers, baseline {baseline}",
                stats.containers()
            );
        }
    }
}

/// A closure that escaped its frame still reads and writes the frame's bindings
/// after a collection: breaking a cycle must not strip live data.
#[test]
fn a_closure_that_escaped_its_frame_keeps_its_bindings() {
    let mut interp = interpreter();
    run(
        &mut interp,
        "function make(){ let n = 0; function bump(){ n += 1; return n; } return bump; } \
         var K = make(); K(); K();",
    );
    interp.collect_garbage();
    let value = run(&mut interp, "K() + '/' + K() + '/' + typeof K");
    assert_eq!(value.to_string(), "3/4/function");
}

/// A bounded pass examines at most its slice, whatever the size of the heap, and
/// a full pass examines everything: that is the contract the pause rests on.
#[test]
fn a_bounded_pass_examines_only_its_slice() {
    gc::set_stress(false);
    gc::set_threshold(1_000_000);
    let mut interp = interpreter();
    run(
        &mut interp,
        "var keep = []; for (let i = 0; i < 500; i++) { keep.push({ i: i }); } keep;",
    );
    let live = interp.gc_stats().containers();
    assert!(live > 400, "the test needs a heap larger than the slice, got {live}");

    gc::set_slice(50);
    for _ in 0..5 {
        let pass = gc::collect_slice();
        assert!(
            pass.examined <= 50,
            "a bounded pass examined {} candidates, its slice was 50",
            pass.examined
        );
    }

    gc::set_slice(1_000_000);
    let full = gc::collect_slice();
    assert!(
        full.examined >= live,
        "with a slice larger than the heap the pass must examine all of it: {} of {live}",
        full.examined
    );
    gc::set_slice(20_000);
}

/// The documented cost of the bound: a garbage cluster that does not fit in one
/// window is not collected by the bounded passes — as long as one of its
/// containers is outside the window, the pass cannot prove any of them dead. An
/// explicit collection, which walks the whole heap, does reclaim it.
#[test]
fn a_cluster_wider_than_the_window_is_only_reclaimed_by_a_full_pass() {
    gc::set_stress(false);
    gc::set_threshold(1_000_000);
    let mut interp = interpreter();
    // The live set this program reaches (its own globals plus the interpreter's)
    // is the line the full pass has to return to. The count of installed
    // builtins is not what this test measures and it changes whenever a builtin
    // is added, so the line is measured instead of assumed.
    run(&mut interp, LEAK);
    let baseline = interp.collect_garbage().containers();
    for _ in 0..500 {
        run(&mut interp, LEAK);
    }
    let before = interp.gc_stats().containers();

    gc::set_slice(1);
    for _ in 0..40 {
        gc::collect_slice();
    }
    let bounded = interp.gc_stats().containers();
    assert!(
        bounded + 100 > before,
        "a one-candidate window reclaimed {} containers of a two-container cycle",
        before - bounded
    );

    let full = interp.collect_garbage();
    assert!(
        full.containers() <= baseline,
        "the explicit collection left {} containers, baseline {baseline} of {before}",
        full.containers()
    );
    gc::set_slice(20_000);
}

/// The periodic prune has to keep up with the shells a churning heap leaves
/// behind: a dead handle keeps its container's memory reserved, so a prune that
/// only works through the registry at a fixed rate would hold millions of shells
/// on a heap of a million live containers. Measured: at 1 M live containers and
/// 34 M churned allocations this used to reach +1.13 GB of RSS above the live
/// heap; the handles now stay within a few ticks of the live set.
#[test]
fn the_periodic_prune_keeps_up_with_a_churning_heap() {
    gc::set_stress(false);
    gc::set_threshold(1_000_000);
    let mut interp = interpreter();
    run(
        &mut interp,
        "var live = []; for (let i = 0; i < 100000; i++) { live.push({ i: i }); }",
    );
    let _ = interp.gc_stats();

    // 1 000 000 allocations, each short-lived: a shell per allocation.
    for _ in 0..50 {
        run(
            &mut interp,
            "var box = null; for (let j = 0; j < 20000; j++) { box = { j: j }; }",
        );
    }

    let tracked = gc::tracked()[0];
    let live = interp.gc_stats().containers();
    assert!(live > 99_000, "the live set shrank: {live}");
    assert!(
        tracked < live + 16_384,
        "the registry held {tracked} handles for {live} live objects: the prune fell behind"
    );
}

/// The other half of the prune's job: containers dropped all at once leave only
/// old handles, which the rotating sweep reaches instead of the tail. The probe
/// measures 1 M of them cleared in 80 000 allocations with no pass and 60 000
/// with the default policy, i.e. a few allocations per dropped handle; this pins
/// the rate on a set small enough to run in a test.
#[test]
fn the_rotating_sweep_clears_handles_dropped_in_one_go() {
    gc::set_stress(false);
    gc::set_threshold(1_000_000_000);
    let mut interp = interpreter();
    run(
        &mut interp,
        "var gone = []; for (let i = 0; i < 20000; i++) { gone.push({ i: i }); }",
    );
    let held = gc::tracked()[0];
    assert!(held > 19_000, "the dropped set did not register: {held}");
    run(&mut interp, "gone = null;");

    // 40 000 allocations that keep nothing, and no pass: only the sweep runs.
    // Sizing the window by the backlog is what makes this enough: a fixed rate
    // cleared about one handle per eight allocations and left most of them.
    for _ in 0..2 {
        run(
            &mut interp,
            "for (let j = 0; j < 20000; j++) { let o = { j: j }; }",
        );
    }
    let left = gc::tracked()[0];
    assert!(
        left < held / 10,
        "40 000 allocations left {left} of {held} dropped handles in the registry"
    );
}

/// The window is a bound, not a rate: however big the backlog gets, one
/// allocation pays at most the sweep's ceiling plus the tail prune. That is what
/// keeps the accelerated sweep of a mass drop from becoming a pause; `gc.md`
/// ("What the window costs per allocation") has the measured tick times.
#[test]
fn the_prune_tick_never_visits_more_than_its_ceiling() {
    gc::set_stress(false);
    // No pass can prune: every shell below is the tick's work alone.
    gc::set_threshold(1_000_000_000);
    let mut interp = interpreter();
    run(
        &mut interp,
        "var gone = []; for (let i = 0; i < 20000; i++) { gone.push({ i: i }); }",
    );
    run(&mut interp, "gone = null;");

    // 40 000 allocations is where the backlog has sized the window to its
    // ceiling; the counters start at zero so only these ticks count.
    gc::reset_prune_stats();
    for _ in 0..2 {
        run(
            &mut interp,
            "for (let j = 0; j < 20000; j++) { let o = { j: j }; }",
        );
    }

    let stats = gc::prune_stats();
    assert!(stats.ticks > 0, "no prune tick ran");
    // The tail can account for at most 4 096 positions, so anything above that
    // proves the rotating window ran rather than the test measuring nothing.
    assert!(
        stats.visited_max > 4_096,
        "a tick visited only {} positions: the sweep never ran",
        stats.visited_max
    );
    let ceiling = gc::tick_ceiling();
    assert!(
        stats.visited_max <= ceiling,
        "a prune tick visited {} positions, above the {ceiling} ceiling",
        stats.visited_max
    );
}

/// Objects, arrays, prototypes and maps that the program still references are
/// untouched by a collection, and keep their identity.
#[test]
fn live_objects_survive_a_collection() {
    let mut interp = interpreter();
    run(
        &mut interp,
        "var base = { n: 1 }; \
         var child = Object.create(base); child.m = 2; \
         var arr = [1, [2, 3], { k: 'v' }]; \
         var m = new Map([['a', { deep: true }]]); \
         class P { constructor(x){ this.x = x; } get X(){ return this.x; } } \
         var p = new P(7); p.self = p;",
    );
    for _ in 0..3 {
        interp.collect_garbage();
    }
    let value = run(
        &mut interp,
        "child.n === 1 && child.m === 2 && arr[1][1] === 3 && arr[2].k === 'v' \
         && m.get('a').deep === true && p.X === 7 && p.self === p \
         && p instanceof P && Object.getPrototypeOf(child) === base",
    );
    assert!(value.is_truthy(), "live data was disturbed by a collection");
}

/// Promises keep their reactions and their chain across a collection, including a
/// reaction registered before it and run after it.
#[test]
fn a_promise_chain_survives_a_collection() {
    let mut interp = interpreter();
    run(
        &mut interp,
        "var log = []; \
         var holder = {}; \
         var p = new Promise(function(resolve){ holder.resolve = resolve; }); \
         p.then(function(v){ log.push('then:' + v); }).then(function(){ log.push('chained'); });",
    );
    interp.collect_garbage();
    run(&mut interp, "holder.resolve(1);");
    let value = run(&mut interp, "log.join(',')");
    assert_eq!(value.to_string(), "then:1,chained");
}

/// Collecting at every safepoint does not change what a program computes: the
/// same program run with the stress policy and with the default one answers the
/// same thing.
#[test]
fn a_program_computes_the_same_under_stress_collection() {
    const PROGRAM: &str = r#"
        function fib(n){ return n < 2 ? n : fib(n - 1) + fib(n - 2); }
        class Counter {
            constructor(n){ this.n = n; }
            bump(){ return ++this.n; }
            static of(n){ return new Counter(n); }
        }
        const c = Counter.of(1);
        let total = 0;
        for (let i = 0; i < 20; i++) { total += fib(i % 7); }
        const arr = [1, 2, 3].map(function(x){ return x * c.bump(); });
        function makeAdder(k){ return function(v){ return v + k; }; }
        const add5 = makeAdder(5);
        let caught = '';
        try { throw new Error('boom'); } catch (e) { caught = e.name + ':' + e.message; }
        let gen = '';
        for (const v of [1, 2, 3]) { gen += v; }
        function* two(){ yield 1; yield 2; }
        const it = two();
        gen += it.next().value;
        gen += it.next().value;
        const o = { a: 1, b: { c: 2 } };
        total + '|' + arr.join(',') + '|' + add5(1) + '|' + caught + '|' + gen + '|' + o.b.c;
    "#;

    let mut relaxed = interpreter();
    let expected = run(&mut relaxed, PROGRAM).to_string();

    let mut stressed = interpreter();
    gc::set_stress(true);
    let actual = stressed.run(&swiftforge_js::parse(PROGRAM).expect("parse"));
    gc::set_stress(false);
    let actual = actual.expect("run under stress").to_string();
    stressed.collect_garbage();

    assert_eq!(actual, expected, "the stress policy changed the program's answer");
}
