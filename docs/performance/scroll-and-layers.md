# Scroll frames and composited layers — what one scroll step costs, per pass

Dated log of `rust/crates/swiftforge-bench/tests/scroll_frame.rs`. The test
scrolls a painted page ten times in three rounds, at 1x and 2x, and prints per
step: the frame time, the paint ops in the list, the ops whose bounds overlapped
a repainted region, and the number of repainted regions. **No Speedometer figure
comes from this file.** This is plan step 6b: the layer structure and the
measured scroll frame, not the GPU backend.

```sh
cargo test -p swiftforge-bench --release --test scroll_frame -- --nocapture
```

Three pages, each with a `position: sticky` header and a `position: fixed` box:

- **cheap** — 60 rows of solid fill and text. A full repaint has almost no work
  to do here.
- **heavy** — 40 cards, each a gradient, a rounded border and a shadow.
- **dense** — 400 such cards.

Append a section per pass. Do not rewrite an earlier one.

## 2026-12-11 — anchored boxes are layers, so a scroll stops repainting the content

Hardware: Apple M4, macOS 27.2.1, `rustc 1.97.1`, release profile. **The machine
was loaded** (load average 22 to 33; other streams were building in the same
checkout), and two runs of the same binary moved a median by up to 2×. The
medians below are therefore **not a speed claim**; the op counts are the finding
this pass rests on, because they are the same on every run.

### What changed

`DisplayList` already recorded the item ranges of a `position: fixed` subtree, a
`position: sticky` box and a turned box. `DisplayList::anchored_layers()` now
names the first two as layers with the rect each one covers
(`swiftforge-display/src/layers.rs`). `InteractivePage::redraw` uses them:

- the content's pixels are copied by the scroll delta, as for a page with no
  anchored box;
- each anchored layer is repainted where it sits, plus the strip its stale
  pixels landed in after the copy (one strip `|step|` rows tall on the side the
  copy moved them to), and everything under that strip in the same pass;
- the frame still reports `last_frame_is_full()`, because the host cannot patch
  a band of a frame whose rows moved. The engine's own account is
  `last_scroll_paint() -> Option<(painted ops, regions)>`, which is what the
  test prints.

Before this change, one anchored box forced a full repaint on every step, and
`DisplayList::has_fixed_paint()`/`has_sticky_paint()` existed only to say so.

### The run

| Scenario | Ops in the list | Ops painted per step, before | after | Median before (best of 3) | Median after (best of 3) |
|---|---:|---:|---:|---:|---:|
| cheap 1x | 183 | 183 | **13** | 1.810 ms | 2.885 ms |
| heavy 1x | 163 | 163 | **10** | 2.087 | 2.104 |
| dense 1x | 1 603 | 1 603 | **10** | 2.574 | 3.165 |
| cheap 2x | 183 | 183 | **16** | 4.443 | 6.283 |
| heavy 2x | 163 | 163 | **13** | 5.186 | 6.283 |
| dense 2x | 1 603 | 1 603 | **13** | 4.942 | 6.686 |

The two columns come from the same test file, the same pages, the same command
and the same machine, with the engine's source reverted for the "before" run and
restored for the "after" run, back to back. Both runs report 10 scroll frames per
round; every frame copied the pixels and repainted only the regions listed.

**Finding 1 — the content is no longer repainted.** 1 603 ops become 10 at 1x,
and 183 become 13. The painted ops are the two anchored layers, the text rows in
the revealed strip, and the content under an anchored layer's strip. That is what
"This layer is composited, not repainted" means in a number, and it does not
change from run to run.

**Finding 2 — the wall time did not fall, and this pass makes no speed claim.**
In the paired run the copied frames look 0.0 to 1.8 ms slower; a later run of
the same "after" binary alone put cheap 1x at 1.94 ms and dense 2x at 4.48 ms,
inside the "before" band. The load on the machine is larger than the difference
between the two policies. What the frame saves in paint ops, it pays in one
whole-canvas copy (`copy_scrolled`: 1.9 MB at 1x, 7.7 MB at 2x), so the trade is
worth it only when the ops not painted cost more than the copy — which these
fixtures do not show. Compare only the op counts across passes; compare the
medians only inside one run.

**Finding 3 — the same pages were already on the copy path before the change
when they had no anchored box**, so this pass extends an existing policy to
anchored pages instead of introducing a new one. That is why a regression here
would be a regression of the engine's scroll policy, not of a layer feature.

### Behaviour

Pixels are unchanged, and that is tested, not assumed:
`swiftforge-page/tests/compositor.rs::a_fixed_layer_scrolls_by_copy_and_repaints_only_itself`,
`a_sticky_layer_scrolls_by_copy_and_repaints_only_itself`,
`both_anchored_layers_are_repainted_and_nothing_else_is` and
`a_scroll_at_device_scale_two_matches_a_full_repaint` compare every copied frame
with a full repaint of the same document at the same offset, byte for byte, at 1x
and 2x. `a_page_without_anchored_paint_repaints_only_the_revealed_strip` keeps
the old path honest, and `page/tests/scroll_damage.rs` still passes unchanged.
The layer model itself is pinned by `swiftforge-display/tests/layers.rs`:
`a_fixed_subtree_is_a_layer_that_does_not_move`,
`the_content_ranges_leave_out_the_layers`, `a_turned_box_is_its_own_layer`.

### What is still missing (step 6b)

- **No pixel cache per layer.** An anchored layer is repainted from its ops on
  every scroll step; a real compositor keeps its pixels and blits them. This
  pass names the layer and the damage; the cache is the next change.
- **`opacity` groups, video and canvas are not layers.** They cross the list as
  ordinary ops in paint order (`swiftforge-display/src/layers.rs` says so).
- **A turned box is named but not moved.** `LayerKind::Turned` is reported and no
  scroll frame repaints only its rect; the plan's
  `a_transform_animation_repaints_only_its_layer` has no test yet.
- **The Metal backend is still a probe.** `swiftforge-gpu` draws solid `FillRect`
  behind an off-by-default feature, is not wired into the shell, and no pixel or
  time comparison with the software raster runs in this file
  (`swiftforge-oracle/tests/metal_matches_software.rs` does not exist).
- **No Speedometer run for this change.** Plan step 6c needs 20 of 20 suites in
  one dated run; the last full run is 14 of 20
  (`speedometer-run.md`, 2026-12-10, fifth run) and it predates this pass.
