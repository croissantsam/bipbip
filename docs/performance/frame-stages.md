# Frame stages — what one mutation frame costs, per pass

Dated log of `rust/crates/swiftforge-bench/tests/frame_stages.rs`. The test
renders ten mutation frames per scenario, prints the median of each stage, and
asserts that a damaged frame is pixel-identical to a full repaint. It measures
fixtures on the developer machine, not a site and not a browser benchmark: **no
Speedometer figure comes from this file.**

```sh
cargo test -p swiftforge-bench --release --test frame_stages -- --nocapture --test-threads=1
```

The cascade stage is split by `swiftforge-css/src/timing.rs`. That split is **off
by default**: a normal frame reads one flag per cascade and takes no clock read.
The test turns it on with `page.set_cascade_timing(true)`, so the `cascade`
totals below include the extra clock reads and are **not** comparable to a run
taken without them. Compare the split, not the totals, across passes.

What the parts mean (the counters as they stand today; the first pass below had
one `setup` counter, which the third pass split in three):

- **tag** — the user agent's presentation for the element's tag.
- **inh** — copying the inherited properties from the parent.
- **cus** — copying the parent's custom properties and applying `@property`
  initial values.
- **match** — deciding which rules apply to each element.
- **apply** — writing the winning declarations, inline `style`, keyframes,
  `var()` resolution and the fallbacks.
- **css** — `collect_css`, which rebuilds the document's `<style>` text and
  compares it to the cached sheet. Always measured.
- **clean** — `cascade` measured on ten further frames with the split **off**,
  so the column above it carries the counters' own cost. Added in the third
  pass; absent from earlier sections.

Append a section per pass. Do not rewrite an earlier one.

## 2026-12-10 — sixth pass: the style cache is free to check, and a text write skips the cascade

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build. All thirteen tests
passed. **The machine had five other agents compiling at the same time**, so the
absolute numbers of this pass are not comparable with the earlier ones — the
layout stage, which no change here touches, rose about 15 % on its own. Compare
only figures taken inside this run.

**Change.** `Document` now carries a style revision (`style_revision()`), shared
with every node's `Attributes` and bumped by an attribute write and by a child
inserted, removed or moved — never by a text write. The style cache compares that
counter instead of hashing the tree, so a hit costs one load and a miss costs
nothing extra. The per-frame signature hash is gone.

| Scenario, same run | cascade | candidates |
|---|---:|---:|
| text write on a ruled page (400 elements, 150 rules), cache hit | **0.03 ms** | 0 |
| class change on the same page, cache miss | **0.71 ms** | 401 |
| `textContent = …` on the same page (replaces the text node) | 0.64 ms | 400 |

The third row is the trap: `textContent = …` removes the old text node and
appends a new one, which is a structural change, so the cache correctly misses.
Only a write that keeps the node (`firstChild.nodeValue = …`, or `set_text`)
is a hit. Making `textContent` reuse its single text child is a `swiftforge-webapi`
change, outside this pass.

**What this does not show.** The ruled page's full cascade is 0.64 to 0.71 ms,
not the 2 to 5 ms of the Google fixture, because it carries 150 rules rather than
1 200. The cache's saving on a large page is therefore **not** measured here; the
ratio (a hit is 5 to 20 times cheaper than a miss on the same page) is.

**Layout is untouched.** It still lays out the whole tree every frame (3.4 to
3.6 ms on Google in this run). Subtree layout reuse is the next step and is not
started.

## 2026-12-10 — fifth pass: the rule index already narrows, so the wildcard is not the lever

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build. All ten tests passed.

Two counters were added to the matching loop, on the same switch as the split:
`rules` (candidate rules the index handed to an element) and `tests` (selectors
actually tested). Both are totals over the walk, printed as counts, not time.

| Scenario | elements | rules | tests | match | rules/element | tests/element |
|---|---:|---:|---:|---:|---:|---:|
| google early | 585 | 76 557 | 170 881 | 2.07 ms | **131** | **292** |
| google early 2x | 585 | 76 557 | 170 881 | 2.16 ms | 131 | 292 |
| cards, sticky | — | 0 | 0 | 0.01 ms | 0 | 0 |

The Google fixture's sheet holds about 1 232 rules. The card and sticky
fixtures use `style` attributes only, so they have no rules to index at all.

**Finding — the wildcard bucket is already small.** `RuleIndex` hands an element
**131 of 1 232 rules**, a 9× cut. A wildcard bucket is visited for every
element, so it can hold **at most 131 rules**; it is not what makes matching
cost 2.07 ms. Reducing it cannot buy more than a fraction of that, and the plan
step "reduce the wildcard bucket" is **not supported by this measurement**.

**Where the matching time goes instead.** 2.07 ms over 76 557 candidate visits
is about **27 ns per rule**, and 12 ns per selector test. The cost is per visit,
not per rule count: the media, `@container` and `@scope` guards, then the
selector match. Cutting that needs cheaper visits or fewer elements to match —
the second is what subtree invalidation does.

**Not measured.** How many of the 131 candidates come from the wildcard bucket
versus a keyed bucket. Only the total is known, and the ceiling above is derived
from it.

## 2026-12-10 — fourth pass: custom properties are shared, not copied

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build. All ten tests passed.

**Change.** `ComputedStyle` now keeps custom properties in a map shared with the
parent (`Rc<PropMap>`), copied only when an element writes one. Inheriting is a
reference-count bump instead of a per-element copy of every `--x` on the path.
The third pass named this as the fix candidate.

| Scenario | cascade | clean | tag | inh | cus | match | apply | css |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| google early | **5.09 ms** | 5.23 | 0.04 | 0.17 | **1.72** | 1.95 | **1.03** | 0.01 |
| google early 2x | 5.14 | 5.07 | 0.04 | 0.18 | 1.74 | 1.96 | 1.04 | 0.01 |
| cards | 1.88 | 1.84 | 0.02 | 0.07 | 0.01 | 0.01 | 1.73 | 0.00 |
| cards 2x | 1.85 | 1.79 | 0.02 | 0.06 | 0.01 | 0.01 | 1.70 | 0.00 |
| cards early | 2.20 | 1.80 | 0.03 | 0.07 | 0.01 | 0.01 | 2.02 | 0.00 |
| cards early 2x | 1.87 | 1.93 | 0.02 | 0.06 | 0.01 | 0.01 | 1.72 | 0.00 |
| cards insert | 1.86 | 1.81 | 0.02 | 0.06 | 0.01 | 0.01 | 1.71 | 0.00 |
| cards insert 2x | 1.86 | 1.79 | 0.02 | 0.06 | 0.01 | 0.01 | 1.70 | 0.00 |
| sticky | 0.12 | 0.10 | 0.01 | 0.02 | 0.00 | 0.00 | 0.08 | 0.00 |
| sticky 2x | 0.12 | 0.10 | 0.01 | 0.01 | 0.00 | 0.00 | 0.08 | 0.00 |

**Finding 1 — a real gain, on the page that had the problem.** `google early`
cascade: **8.08 to 5.09 ms (−37 %)**; frame total 11.63 to 8.16 ms (−30 %).
The card grid is unchanged (1.85 to 1.88 ms, inside noise); its custom map is
empty, so there was nothing to share.

**Finding 2 — the copy fell, and so did the writing.** `cus` went from 3.33 to
**1.72 ms** and `apply` from 2.00 to **1.03 ms**. The second drop was not the
target: custom properties no longer sit in the ordinary property map, so every
hash lookup and insert on that map now does less work.

**Finding 3 — 1.72 ms is still in `cus`, and it is not the copy.** What remains
is per element: one reference-count bump, plus `Rc::make_mut` copying the shared
map for each element that declares a custom property while the parent's copy is
still shared. That second part is not split out yet; no figure is claimed for it.

**Behaviour.** Unchanged: the full workspace suite passed (302 suites, exit 0),
including the `var()` tests, and `cascade::tests::
a_child_without_custom_properties_shares_the_parents_map` pins that a child that
declares none shares the parent's map by reference.

**Claim limit.** One machine, one fixture, ten frames per scenario, medians. The
absolute numbers move by 0.1 to 0.3 ms between passes; the `google early` drop is
about ten times that, so it is the change, not the machine.

## 2026-12-10 — third pass: custom properties are the whole setup, and the clocks are free

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build. All ten tests passed.

`cascade` is now printed twice: with the split on, then `clean` with it off.
`tag`/`inh`/`cus` replace the single `setup` counter.

| Scenario | cascade | clean | tag | inh | cus | match | apply | css |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| google early | 7.69 ms | 7.96 | 0.04 | 0.17 | **3.33** | 1.97 | 2.00 | 0.01 |
| google early 2x | 7.73 | 7.85 | 0.04 | 0.16 | **3.34** | 2.01 | 1.99 | 0.01 |
| cards | 1.85 | 1.89 | 0.02 | 0.06 | 0.01 | 0.01 | 1.71 | 0.00 |
| cards 2x | 1.81 | 1.76 | 0.02 | 0.05 | 0.01 | 0.01 | 1.67 | 0.00 |
| cards early | 2.27 | 1.80 | 0.02 | 0.07 | 0.01 | 0.01 | 2.08 | 0.00 |
| cards early 2x | 1.83 | 1.78 | 0.02 | 0.06 | 0.01 | 0.01 | 1.69 | 0.00 |
| cards insert | 1.80 | 1.86 | 0.02 | 0.06 | 0.01 | 0.01 | 1.66 | 0.00 |
| cards insert 2x | 1.80 | 1.88 | 0.02 | 0.06 | 0.01 | 0.01 | 1.66 | 0.00 |
| sticky | 0.11 | 0.10 | 0.00 | 0.01 | 0.00 | 0.00 | 0.08 | 0.00 |
| sticky 2x | 0.11 | 0.10 | 0.00 | 0.01 | 0.00 | 0.00 | 0.08 | 0.00 |

**Finding 1 — the clocks are free in practice.** `clean` is not lower than the
instrumented column: 7.96 against 7.69 ms on Google, 1.89 against 1.85 on the
card grid. Both differences are inside the run-to-run spread of a ten-frame
median, so the instrumentation's own cost is below the noise floor. The `cascade`
rise seen between the first and second pass (7.55 to 8.2 ms) was **machine
noise, not the counters**, and is retracted here.

**Finding 2 — custom properties are the whole setup.** Of the 3.54 ms the three
setup counters total on Google (0.04 + 0.17 + 3.33), the custom-property copy is
**3.33 ms, 43 % of the cascade stage**. Tag defaults and inheritance together
are 0.21 ms. The card grid has almost no custom properties and shows the same
shape from the other side: its `cus` is 0.01 ms.

**What the code does to earn that.** For every element, the custom-property loop
walks the parent's whole `HashMap<String, Value>`, skips every key that does not
start with `--`, then copies each surviving entry into the child with a newly
allocated key `String` and a cloned value. A page with a design-token theme puts
tens of custom properties on the root, so its whole tree pays for them on every
frame.

**Next.** The fix candidate is to carry the custom properties in one shared,
copy-on-write map per subtree instead of copying them per element, or to copy
only the names the stylesheet's `var()` references can read. Neither is written
yet, and no figure is claimed for either.

## 2026-12-10 — the setup counter: the pre-match half is the cost

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build. All ten tests passed.

| Scenario | cascade | setup | match | apply | css | sum | rest |
|---|---:|---:|---:|---:|---:|---:|---:|
| google early | 8.08 ms | **3.68** | 2.11 | 2.10 | 0.01 | 7.90 | 0.18 |
| google early 2x | 8.14 | 3.66 | 2.14 | 2.14 | 0.02 | 7.96 | 0.18 |
| cards | 1.80 | 0.07 | 0.01 | 1.69 | 0.00 | 1.77 | 0.03 |
| cards 2x | 1.80 | 0.07 | 0.01 | 1.68 | 0.00 | 1.76 | 0.04 |
| cards early | 1.96 | 0.08 | 0.01 | 1.84 | 0.00 | 1.93 | 0.03 |
| cards early 2x | 1.81 | 0.08 | 0.01 | 1.69 | 0.00 | 1.78 | 0.03 |
| cards insert | 1.82 | 0.07 | 0.01 | 1.70 | 0.00 | 1.78 | 0.04 |
| cards insert 2x | 1.83 | 0.07 | 0.01 | 1.72 | 0.00 | 1.80 | 0.03 |
| sticky | 0.10 | 0.02 | 0.00 | 0.08 | 0.00 | 0.10 | 0.00 |
| sticky 2x | 0.11 | 0.02 | 0.00 | 0.08 | 0.00 | 0.10 | 0.01 |

**Finding.** On the real Google fixture (287 KB of markup, 585 elements, 89.6 KB
of CSS in 46 `<style>` blocks, about 1 232 rules) the pre-match setup takes
**3.68 ms of 8.08 ms — 46 % of the cascade stage**. Selector matching and
declaration writing are equal at about 2.1 ms each. `collect_css` is 0.01 ms, so
it is not a cost. The same split, same fixture, without the setup counter, put
2.18 + 2.17 + 0.01 ms inside an 8.39 ms stage and left 4.03 ms unexplained; that
unexplained time is this setup.

**Not measured yet.** How much of the 3.68 ms is tag defaults, how much is
inheritance, and how much is copying the parent's custom properties. The next
counter splits those three.

**What looks expensive, from the code.** The setup is per element and it clones
strings: inherited values are cloned per node, and every custom property of the
parent is copied into the child through a `HashMap<String, Value>`, which
allocates a key `String` and clones the value for each one.

## 2026-12-10 — match/apply split, and collect_css ruled out

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build. All ten tests passed.

| Scenario | cascade | match | apply | css |
|---|---:|---:|---:|---:|
| google early | 8.39 ms | 2.18 | 2.17 | 0.01 |
| google early 2x | 8.31 | 2.15 | 2.12 | 0.02 |
| cards | 1.84 | 0.01 | 1.73 | 0.00 |
| sticky | 0.11 | 0.00 | 0.08 | 0.00 |

**Finding.** On the card grid the matching is free (0.01 ms) and the declaration
writing is the stage. On the Google fixture the two halves are equal, and 48 % of
the stage is in neither: it is the setup, named by the pass above. `collect_css`
costs 10 to 20 microseconds on 89.6 KB, so the rebuild-and-compare step is not
worth optimizing.

## A rejected change, same day

Caching the rule index in `Stylesheet` (one build per sheet instead of per frame)
was measured and **did not help**: `google early` cascade went from 7.55 ms to
7.55 ms and the card grid stayed at 1.76 ms. The change was reverted; the
measurement is kept here so nobody rebuilds it. The dead `rule_order` list it was
bundled with — a per-rule specificity vector computed every frame and never read
— was removed and stays removed.

## 2026-12-10 — the missing 1.5 ms, the SVG loop, and tiled raster

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build, this test alone on an
idle machine:

`cargo test -p swiftforge-bench --release --test frame_stages -- --nocapture --test-threads=1`

| Scenario | cascade | clean | layout | total |
|---|---:|---:|---:|---:|
| google early | 6.51 ms | 6.91 | 0.27 | 6.79 ms |
| google early 2x | 6.09 | 5.90 | 0.23 | 6.34 |
| cards | 1.92 | 1.87 | 1.60 | 3.56 |
| sticky | 0.12 | 0.10 | 0.14 | 0.26 |

The same rows read 10.49 / 10.41 / 3.58 / 0.28 before this pass, and google's
layout was 3.55 ms.

### The 1.5 ms that no counter had

The stage now splits into `walk` + `drop` + `build` + `css`, and the budget
closes: google early is `walk 5.91 + drop 1.00 + build 0.07 = 6.98` against
`clean 6.91`, inside one percent.

**`drop` was the ghost: 1.00 to 1.02 ms**, the release of the previous frame's
585 `ComputedStyle`, each holding a `PropMap = HashMap<String, Value>`. About
17 000 key `String`s are freed per restyle, at 1.8 µs per style. On the card grid,
where no selector applies, the same `drop` is 0.05 ms: the difference is exactly
the number of properties set. The remainder, 0.23 ms, is the frame prologue in
`paint.rs` (`hover_chain`, `focus_chain`, `inline_styles_allowed` called twice,
`context_hash`) and the creation of the styles map.

**`RuleIndex::build` is 0.07 ms**, so the index is not the cost, and caching it
is still not worth doing (see the rejected change above). It moved to
`swiftforge-css/src/rule_index.rs`, which brings `cascade.rs` from 998 to 938
lines; no behaviour changed.

The next change is therefore not in the cascade but in the map: intern property
names as `&'static str` so a key is neither allocated nor freed. That touches
`PropMap`, so it is its own change.

### 3.90 ms of layout that was not layout

Google's layout stage split into `images 0.01 + engine 0.27 + inline svg 3.90 +
copy 0.01`. The engine was never the cost: the page called `cache_image` for
every inline `<svg>` on every frame, and `cache_image` decodes without looking at
its key first. Each icon was re-serialized and re-rasterized sixty times a
second.

The key is a hash of the markup, so a hit means the pixels are the previous
frame's. The loop now skips the decode when the key is present, and lives in
`interactive/svg.rs` (`refresh_inline_svgs`), because `paint.rs` reached 1008
lines. Layout went **3.55 → 0.27 ms** and the frame **10.49 → 6.79 ms**. The
card grid is unchanged at 1.60 ms: it has no `<svg>`.
`tests/images.rs::a_changed_inline_svg_paints_its_new_colour` keeps the trap
shut: after a script changes a `fill`, the key changes and the pixels must.

**Incremental layout is rejected, on this measurement.** The layout engine costs
0.23 ms of the frame, so reusing a subtree can win 0.23 ms at best, against the
risk of a wrong geometry (absolute positions, block stacking, re-wrapping under a
new width). The cost that looked like layout was the SVG loop.

### Tiled raster, wired

`swiftforge-render` paints in row bands past `TILED_MIN_AREA` (8 192 device
pixels) with `cores - 1` workers, and stays serial below it. `paint.rs` calls
`paint_tiles(&mut canvas, &list)` at both raster sites. Mutation frames are
unchanged — 42×22 px of damage, raster 0.02 ms — because the switch keeps them
serial. Measured on a 60-box scene (`--test tile_switch`): 1280×900 at 1x 3.08 →
0.91 ms, 2560×1800 at 2x 13.02 → 3.78 ms with 9 workers. Pixels are compared byte
for byte against the serial path on both sides of the threshold, with and without
damage (`paint_tiles_keeps_the_serial_pixels_on_both_sides_of_the_switch`).

### A rejected change, same day

Writing a declaration only when its key is absent from the map (so `set` does not
re-allocate a key it already has) measured 6.56 → 6.67 ms: inside the noise, and
reverted.

## 2026-12-10 — interned property names, and half of `drop` gone

Hardware: Apple M4, 10 cores, macOS 27.2.1. Release build, this test alone:

`cargo test -p swiftforge-bench --release --test frame_stages -- --nocapture --test-threads=1`

Baseline measured twenty minutes earlier, same command, same machine, before any
edit:

| Scenario | cascade | walk | drop | custom | total |
|---|---:|---:|---:|---:|---:|
| google early | 6.51 ms | 5.91 | 1.00 | 1.73 | 6.79 ms |
| google early 2x | 6.09 | 4.90 | 0.97 | 1.63 | 6.34 |
| cards | 1.92 | 1.87 | 0.05 | 0.01 | 3.56 |

After interning the keys:

| Scenario | cascade | walk | drop | custom | total |
|---|---:|---:|---:|---:|---:|
| google early | **4.71 ms** | 4.12 | **0.51** | **0.93** | **4.91 ms** |
| google early 2x | **5.19** | 4.63 | **0.56** | **1.02** | **5.42** |
| cards | 1.82 | 1.80 | 0.02 | 0.01 | 3.33 |

**What changed.** `PropMap` is `HashMap<&'static str, Value>`; a name goes through
`crate::intern::intern` once per thread and the same pointer comes back after
that (`swiftforge-css/src/intern.rs`). The table is thread-local and holds the
**distinct** names a thread has seen, so it does not grow with the number of
elements or frames. `set` and the custom-property map both use it.

**What fell.** `drop` 1.00 → 0.51 ms, and `cus` (copying the parent's custom
properties) 1.73 → 0.93 ms, because that copy wrote a fresh key per property too.
The cascade is 1.80 ms lighter and the Google frame goes from 6.79 to 4.91 ms
against 10.49 at the start of the day.

**What is left in `drop`.** 0.51 ms is not keys any more: it is the `Value`s,
which still own their `String` (a colour as text, a font list, a length). The
next step on this axis is a `Value` that borrows or interns its text, and that is
a larger change than this one.

**Rejected earlier, still rejected.** Writing a declaration only when the key is
absent measured 6.56 → 6.67 ms before interning; the key no longer costs
anything at `set`, so there is nothing left for that change to save.

## 2026-12-11 — what a frame costs while a transition runs

Not a `frame_stages.rs` pass: this measures `rust/crates/swiftforge-page/tests/transition_cost.rs`,
which pins the animation clock and reads `InteractivePage::last_frame_stages`.
Release build, median of 9 frames, `--test-threads=1`. The page holds N small
blocks of one class; `SF_TRANSITION_CELLS` sets N.

```sh
SF_TRANSITION_CELLS=400  cargo test --release -p swiftforge-page --test transition_cost the_cost -- --nocapture --test-threads=1
SF_TRANSITION_CELLS=1600 cargo test --release -p swiftforge-page --test transition_cost the_cost -- --nocapture --test-threads=1
```

| State | N | cascade | layout | display | raster | total |
|---|---|---|---|---|---|---|
| quiet frame (style cache hit) | 400 | 0.01 | 0.73 | 0.02 | 0.00 | 0.77 ms |
| frame with a transition running | 400 | 0.67 | 0.71 | 0.02 | 0.00 | 1.41 ms |
| full cascade, same page, no transition | 400 | 0.41 | 0.69 | 0.02 | 0.00 | 1.12 ms |
| quiet frame (style cache hit) | 1600 | 0.02 | 2.85 | 0.09 | 0.01 | 2.97 ms |
| frame with a transition running | 1600 | 2.64 | 2.78 | 0.09 | 0.01 | 5.52 ms |
| full cascade, same page, no transition | 1600 | 1.75 | 2.92 | 0.10 | 0.01 | 4.81 ms |

What the rows say:

- A transition step is a full cascade, because the frame drops the style cache
  for it: 0.01 → 0.67 ms at 400 boxes, 0.02 → 2.64 ms at 1600.
- Layout, display and raster do not move. The rule always excluded any change to
  them: the same boxes at the same size.
- The transition engine itself costs the difference to a full cascade reached
  another way (a class toggle): 0.26 ms at 400 boxes and 0.89 ms at 1600, about
  0.5–0.6 µs per element. That is the interpolation and the per-node table.
- The baseline is a class toggle on `<body>`, which changes the document hash and
  so misses the same cache; it is the honest "a full cascade happened" row.
