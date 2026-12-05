# Layout support matrix

Status: an incremental layout engine. Layout produces a tree of `LayoutBox`
referencing DOM `NodeId`s — a distinct layout tree, not the DOM.

How to read the status column:

- **✅** — implemented in `swiftforge-layout` **and** exercised by an existing
  test (the test name is in Notes).
- **⚠️** — implemented but with no dedicated test, or only partly implemented;
  the Notes say which and where the code lives.
- **❌** — not implemented (and not claimed).

## Box generation

| Feature | Status | Notes |
|---|---|---|
| Block flow (vertical stacking) | ✅ | `blocks_stack_vertically`, `margin_offsets_position` (`swiftforge-layout/tests/layout.rs`) |
| Inline text within a block | ✅ | `a_multiplier_sets_the_pitch` (`line_boxes.rs`), `the_runs_cover_the_text_exactly` (`inline_runs.rs`) |
| Inline formatting across element boundaries | ⚠️ | Styled runs across inline elements work and are tested (`a_bold_span_inside_a_paragraph_stays_bold`, `styling_survives_wrapping` in `swiftforge-page/tests/inline_runs.rs`), but there are no anonymous boxes and no full CSS 2.1 line-box model (`tree/inline.rs` only folds text + inline-tag subtrees) |
| `inline-block` / `inline-flex` | ✅ | `inline-block` is built as a block box and is tested (`inline_block_becomes_a_block_box`, `two_inline_blocks_stack_instead_of_sharing_a_line` in `tests/inline_block.rs`): two of them stack instead of sharing a line. `inline-flex` goes through `build_flex` (`tree/builder.rs`), so its items lay out in a row and keep their own widths (`inline_flex_lays_its_items_out_in_a_row` in `tests/inline_flex.rs`), but the container is block-level: as wide as the line, so two of them stack instead of sharing one (`two_inline_flex_containers_stack_instead_of_sharing_a_line`). Neither is inline-level in the CSS 2.1 sense, and baselines/vertical alignment are not modelled |
| `display: none` | ✅ | `display_none_zero_size` (`layout.rs`) |
| Generated content (`::before`/`::after`) | ✅ | `before_after_content_generated` (`layout.rs`) |
| `<iframe>` box | ✅ | `an_iframe_without_size_uses_the_html_default_300x150`, `a_frame_document_paints_inside_its_box` (`swiftforge-page/tests/iframes.rs`) |
| `<img>` / inline `<svg>` | ✅ | `an_img_paints_its_decoded_pixels` (`swiftforge-page/tests/images.rs`): a `data:` GIF decoded by the loader paints red inside a 40x20 box and nothing outside it; `an_inline_svg_paints_inside_its_box`: a 40x20 `<rect fill="#00ff00">` reaches the canvas in its box; `an_inline_svg_honours_its_view_box`: a rect filling a 10x5 `viewBox` stretches to the whole 40x20 box, far corner included; Fetched, decoded and emitted as paint operations (`swiftforge-page/src/navigation.rs`, `interactive.rs`); the serialized inline SVG carries the `xmlns` the HTML parser does not, restores the camel-case names it lowercases (see below), declares the `xmlns:xlink` namespace an `xlink:href` needs — an undeclared prefix, here or on any other prefixed attribute (`inkscape:label`, …), makes the whole document ill-formed and nothing decodes at all, so attributes under an unknown prefix are dropped rather than written — and is cached under a key derived from its serialized markup, so a re-render reuses the entry while the layout's per-document key can repeat across pages. The process-wide decoded-image cache is bounded to 64 MiB / 512 entries and evicts the oldest insertion first (`ImageStore` in `swiftforge-render/src/software.rs`, tested by `image_cache.rs`); it is FIFO, not LRU, so an image kept on screen may be decoded again after eviction. Markup is serialized from the DOM, so even an auto-closed tag (`<stop/>`) is written back with an explicit end tag; the tokenizer reads `/>` and the parser honours it inside `<svg>` (`a_self_closing_tag_closes_only_foreign_content`), so the following sibling is no longer nested inside it. The name restoration covers SVG 1.1's whole mixed-case list, elements (`foreignObject`, `feGaussianBlur`, `feColorMatrix`, `feFuncA`, `altGlyph`, `animateTransform`, …) as well as attributes (`gradientTransform`, `stdDeviation`, `startOffset`, `markerWidth`, `refX`, …), held as two sorted tables (`SVG_ELEMENT_NAMES`, `SVG_ATTRIBUTE_NAMES` in `interactive.rs`) that the tests iterate, so the tables and the tests cannot drift: `the_svg_name_tables_are_sorted_and_round_trip` asserts every key is lowercase and sorted (the lookup binary-searches it), every name lowercases back to its key, no two keys restore the same name and the lookup finds each one, while `the_svg_names_the_parser_needs_are_restored` fails if a required key is dropped; proved end to end by `an_inline_svg_restores_a_camel_case_attribute` (`gradientTransform="rotate(90)"` turns the red-to-blue gradient vertical, so the bottom of the box is blue) and `an_inline_svg_restores_a_camel_case_filter_element` (a `feGaussianBlur` leaves the pixel just inside the rect's edge neither hard red nor unpainted white); `an_inline_svg_declares_the_xlink_namespace` (`<linearGradient xlink:href="#g">` inherits the stops of the gradient it references, so the box is red to blue, while an `inkscape:label` on the rect is dropped rather than written), and both spellings of a `<use>` reference survive serialization: `an_inline_svg_resolves_a_use_href` and `an_inline_svg_resolves_a_use_xlink_href` clone the referenced rect into their `x=20` box while the `<defs>` original stays unpainted; names SVG 2 added (`meshGradient`, `hatch`, …) still are not. Decoded text and attribute values are XML-escaped on serialization, so a `&` or a `"` coming from `&amp;`/`&quot;` in the source no longer makes the markup ill-formed and un-decodable (`an_inline_svg_escapes_its_decoded_text_and_attributes`). `object-fit` is not modelled |

## Sizing and spacing

| Feature | Status | Notes |
|---|---|---|
| Width resolution (`width`, fill containing block) | ✅ | `width_fills_container`, `explicit_width_and_padding` (`layout.rs`). Percentages resolve through `Value::to_px`, but no test uses `width: %` |
| Height (content) / explicit `height` | ✅ | `height_follows_the_content_of_a_block` (`position.rs`: two 10 px children make a 20 px block), `min_height_grows_an_authored_height` (`min_max_height.rs`), `border_box_takes_the_edges_out_of_the_height` (`box_sizing.rs`) |
| `min-width` / `max-width` / `min-height` / `max-height` | ✅ | `min_width_grows_an_authored_width`, `max_width_caps_an_authored_width` (`min_max_width.rs`); `max_height_caps_an_authored_height`, `a_min_height_still_pushes_what_follows_down` (`min_max_height.rs`) |
| `box-sizing: border-box` | ✅ | `border_box_takes_the_edges_out_of_the_width`, `border_box_applies_to_min_width` (`box_sizing.rs`) |
| `aspect-ratio` | ✅ | `a_width_and_a_ratio_give_the_height`, `an_authored_height_beats_the_ratio` (`aspect_ratio.rs`) |
| Margin / padding / border | ✅ | `margin_offsets_position`, `explicit_width_and_padding` (`layout.rs`), `the_side_longhand_beats_the_side_shorthand` (`border_precedence.rs`); `auto_margins_centre_a_block` (`swiftforge-page/tests/box_shorthand.rs`) covers `margin: auto` on a block |
| `margin: auto` in flex | ✅ | `both_auto_margins_centre_the_item`, `the_margin_shorthand_auto_centres_the_item_too`, `a_single_auto_margin_pushes_the_item_to_the_far_side`, `two_centred_items_share_the_free_space_equally`, `auto_margins_win_over_justify_content` (`tests/flex_auto_margin.rs`): the line's positive free space is split equally between every auto margin on it (two on one item centre it, four across two items give each 50 px), and auto margins take precedence over `justify-content` (`tree.rs`). `margin_auto_left`/`right` are read in `tree/builder.rs` from the longhands and the `auto` shorthand. Only the main axis of a row container is covered: auto margins on a column's items, or on a row item's cross axis, are ignored |
| Margin collapsing | ❌ | No code |
| Intrinsic sizing (`min-content` / `max-content` / `fit-content`) | ✅ | The three keywords are read from `width` and size the box from its content in two passes: one at an intrinsic width to measure, then the real layout at the width that measurement chose (`tree/builder.rs`; `min-content` measures in `tree/inline.rs`, breaking at every word so the widest line is the widest unbreakable piece). the measuring pass is an explicit mode (`Measure::Line` / `Measure::MinContent` in `tree.rs`), not a width sentinel. `max_content_is_the_longest_line_unwrapped`, `fit_content_is_max_content_clamped_to_the_containing_block`, `min_content_is_the_widest_word` (`tests/intrinsic_keywords.rs`): `max-content` is the whole run unwrapped and may overflow the line, `fit-content` is the same width while it fits a 700 px line and the line's 120 px once it does not (max-content overflowing it), `min-content` is the widest word (three one-word lines) — and `a_fit_content_box_paints_only_its_content_width` (`swiftforge-page/tests/fit_content.rs`) renders a green `fit-content` box over a 40 px child inside a 200 px line and finds green at x=20 but white at x=60, so the box paints only as wide as its content. `min-content`/`max-content` are also what an unconstrained flex/grid item is measured at, under the same `width <= 0` path tested by `intrinsic_flex_width_includes_gaps` (`layout.rs`). Percentage sizes inside a measuring pass resolve against the probe width (0), and only `width` takes the keywords — `height`/`min-*`/`max-*` still ignore them |
| Text wrapping | ✅ | `a_line_is_as_wide_as_the_shaper_measures_it`, `wide_glyphs_wrap_where_the_drawn_width_wraps` (`real_text_metrics.rs`) |

## Positioning

| Feature | Status | Notes |
|---|---|---|
| `position: relative` | ✅ | `a_relative_box_still_moves` (`tests/sticky.rs`) |
| `position: absolute` | ✅ | `absolute_positioning_offsets` (`layout.rs`) |
| `position: fixed` | ✅ | `position_fixed_is_out_of_flow_like_absolute` (`tests/position.rs`): out of flow, offsets from the containing block, the following sibling keeps the origin. **Not** anchored to the viewport — `tree.rs` lays it out with `absolute` |
| `position: sticky` | ✅ | `a_sticky_box_stays_at_the_top_while_scrolling`, `a_sticky_box_leaves_with_its_container` (`swiftforge-page/tests/sticky.rs`). Layout keeps the box in flow (`tree.rs`) and the display list paints it offset on scroll |
| `z-index` / stacking contexts | ❌ | The property is not read anywhere in layout; paint order is structural |
| `float` | ❌ | No code |
| Viewport scroll offset | ✅ | Engine-side scroll of a cached layout, not a scroll container (`swiftforge-page/src/interactive.rs`): `scroll_to`/`redraw` only translate the cached display list (no CSS re-parse, cascade or layout) and clamp the offset to the content. `a_scroll_only_redraw_translates_the_content`, `repeated_redraws_at_the_same_offset_are_identical`, `a_scroll_past_the_content_is_clamped` (`swiftforge-page/tests/scroll.rs`) drive that path with no `render()` in between: 200 px of scroll brings the block that followed into the 200 px viewport at y=50, 10 000 px clamps to `content_height - viewport` (700 px) with the last row still painted, and 20 re-rasterizations at an unchanged 33.5 px offset reproduce the canvas byte for byte (the list is translated by the delta, never from the origin), while the un-scrolled offset still shows the first block. `page_at(scroll)` in `page/tests/sticky.rs` covers the same path while painting sticky boxes. A scroll frame reuses the previous frame: `redraw` copies it by whole device pixels and paints only the revealed strip (`page/tests/scroll_damage.rs::scrolling_down_matches_a_full_repaint`, with a step back up, a jump past the viewport, and fractional deltas that add up to the frame a full repaint gives, pixel for pixel). The offset is quantized to whole device pixels — the list is translated by exactly what the copy moves, the leftover fraction waits in `scroll_pending` for the next event — so a slow trackpad scroll neither drifts nor separates the text runs from their boxes. A page that paints a `position: sticky` box falls back to a full repaint, because that box moves with the viewport and its pixels cannot be shifted (`DisplayList::has_sticky_paint`). A `position: fixed` box does not: `tree.rs` lays it out like `absolute`, so it is painted in document coordinates and scrolls with the copied pixels. Text runs are likewise reported only for what the viewport can show (`collect_text_runs_in_viewport` in `swiftforge-render`): a run whose glyph box, narrowed by its `overflow: hidden` clip, misses the viewport is dropped before it reaches the host, which used to shape and draw every line of the document on every scroll frame (`swiftforge-page/tests/text_culling.rs`: 200 paragraphs in a 200 px viewport report a handful, and scrolling replaces them; `swiftforge-render/tests/text_culling.rs`: a 2000 px document in a 200 px viewport, a line past the right edge, a clip that scrolled away, and the slack kept for a line whose glyphs still touch an edge). Still not a scroll container: no element scrolls itself (`overflow: auto`) |

## Flexbox

| Feature | Status | Notes |
|---|---|---|
| Row / column | ✅ | `items_wrap_onto_further_lines` (`flex_wrap.rs`, row), `align_self_works_in_a_column_too` (`align_self.rs`), `flex_grow_proportional` (`layout.rs`) |
| Wrap (`wrap`, `wrap-reverse`) | ✅ | `items_wrap_onto_further_lines`, `without_wrap_items_stay_on_one_line` (`flex_wrap.rs`); `*-reverse` is accepted but items are painted in normal order |
| `flex-grow` / `flex-shrink` / `flex-basis` | ✅ | `flex_grow_distributes_free_space`, `flex_grow_proportional`, `flex_basis_zero_item_grows_into_free_space` (`layout.rs`), `flex_shrink_stops_at_min_width` (`min_max_width.rs`) |
| `justify-content` | ✅ | `flex_start_is_the_default`, `flex_end_packs_the_items_at_the_end`, `center_centres_the_items`, `space_between_pushes_the_items_to_the_edges`, `space_around_gives_half_a_share_at_the_edges`, `space_evenly_gives_every_gap_the_same_size` (`tests/justify_content.rs`). Column containers are covered by `column_flex_end_packs_the_items_at_the_bottom`, `column_center_centres_the_items_vertically`, `column_space_between_pushes_the_items_to_the_edges`, `column_space_around_gives_half_a_share_at_the_edges`, `column_space_evenly_gives_every_gap_the_same_size`, `column_min_height_justifies_the_items_vertically`, which asserts the y positions of the items in a container sized to 200 px by `min-height`, and `column_justification_never_moves_the_items_horizontally` |
| `align-items` / `align-content` / `align-self` | ✅ | `the_short_item_grows_to_its_line`, `flex_start_does_not_stretch` (`align_items_stretch.rs`); `space_between_spreads_the_lines_apart`, `space_evenly_gives_the_edges_the_same_gap_as_the_middle` (`align_content.rs`); `stretch_opts_into_the_container_stretch`, `auto_follows_the_container` (`align_self.rs`) |
| `gap` | ✅ | `flex_basis_zero_item_grows_into_free_space` (`layout.rs`), `a_gap_between_lines_is_counted_once` (`flex_wrap.rs`) |
| `row-gap` / `column-gap` longhands | ✅ | `column_gap_spaces_the_items_of_a_row`, `row_gap_spaces_the_lines_of_a_wrapping_row`, `row_gap_is_the_main_gap_of_a_column`, `the_gap_shorthand_still_sets_both_on_a_row` (`tests/flex_gap_longhands.rs`): on a flex container one longhand is the main-axis gap and the other the cross-axis gap (rows: `column-gap` between items, `row-gap` between lines; columns: the other way round), each falling back to the `gap` shorthand (`tree/flex.rs`, `cross_gap` in `LayoutBox`). A grid container reads the same two longhands in `tree/builder.rs` (`tests/grid_gap.rs`) |
| `order` | ✅ | `tests/flex_order.rs`: items lay out in ascending `order` (ties keep source order), and since the display list walks the layout tree, they paint in that order too. Grid items ignore it |

## Grid and tables

| Feature | Status | Notes |
|---|---|---|
| Grid with explicit `grid-template-columns` (`fr`) | ✅ | `grid_template_columns_fr` (`layout.rs`) asserts `1fr 2fr` of 300 px → 100/200 px. Other track units (`px`, `%`, `auto`, `repeat()`) resolve through the same parser but are untested |
| Basic row-major auto-placement | ✅ | Same test: the second item is placed in the second track by `position_grid` (`tree/grid.rs`) |
| `grid-column` with `span` | ✅ | `a_spanning_item_covers_its_tracks_and_the_column_gaps_between_them`, `a_single_keyword_span_is_a_span_of_one`, `a_span_wider_than_the_grid_is_clamped_to_it`, `a_bare_line_number_is_not_a_span`, `a_spanning_item_that_does_not_fit_wraps_and_is_measured_across_its_tracks` (`tests/grid_span.rs`): `span 2` makes an item 210 px wide across two 100 px tracks and their 10 px gap, pushes the following items past it onto the next row, a bare `span` is one track, and a span wider than the grid is clamped to its column count. Only the span is read (`parse_grid_span` in `tree/grid.rs`, `tree/builder.rs`): a line range such as `grid-column: 1 / 3` sets the span but its start line is not honoured, and a bare line number is a start line, so it spans a single track |
| Grid `gap` / `row-gap` / `column-gap` | ✅ | `column_gap_spaces_the_tracks_apart`, `row_gap_spaces_the_rows_apart`, `column_gap_alone_leaves_no_vertical_space`, `the_gap_shorthand_sets_both` (`tests/grid_gap.rs`): two 100 px tracks in a 300 px container, two 20 px rows, x and y of the items asserted; each longhand is read in `tree/builder.rs` (falling back to `gap`) and applied by `position_grid` (`tree/grid.rs`), so `column-gap` alone leaves `row-gap` at its 0 default |
| `grid-template-areas`, explicit rows, `minmax()` | ❌ | |
| Tables: cells, `colspan`/`rowspan`, `border-collapse` | ✅ | `cells_sit_side_by_side`, `a_colspan_cell_covers_its_columns`, `a_rowspan_cell_covers_its_rows`, `a_collapsed_border_is_painted_once` (`tests/tables.rs`); `cell_backgrounds_paint_side_by_side`, `a_collapsed_border_paints_one_line` (`swiftforge-page/tests/tables.rs`) |

## Painting-relevant geometry

| Feature | Status | Notes |
|---|---|---|
| `overflow: hidden` clipping (incl. rounded clips) | ✅ | `overflow_hidden_is_recorded`, `overflow_clip_also_clips` (`layout/tests/overflow_hidden.rs`); `a_hidden_box_cuts_the_overflow`, `a_child_pushed_past_the_top_is_cut_there` (`page/tests/overflow_hidden.rs`); `a_rounded_hidden_box_crops_the_corners` (`page/tests/rounded_clip.rs`) |
| `box-shadow` | ✅ | `offsets_blur_spread_and_color_are_parsed`, `inset_layers_are_flagged_not_dropped` (`layout/tests/box_shadow.rs`); `the_offsets_move_the_shadow`, `an_inset_spread_paints_a_ring_inside_the_box` (`page/tests/box_shadow.rs`) |
| `outline` | ✅ | `an_outline_paints_a_ring_outside_the_box`, `a_rounded_outline_follows_the_border_radius`, `a_uniform_dashed_outline_runs_one_motif_around_the_ring` (`page/tests/outline.rs`) |
| `border-radius` geometry | ✅ | `a_big_radius_border_is_a_smooth_ring`, `a_square_border_is_untouched` (`page/tests/rounded_border.rs`) |
| `transform` (translate/scale) | ✅ | `transform_translate_offsets`, `transform_scale_scales_box` (`layout.rs`) — the offset/scale is baked into the box rect, so hit-testing sees it, but no test clicks a transformed box |
| Compositing layers / damage tracking | ❌ | Whole-frame software raster |

## Not supported

Floats, margin collapsing, `grid-template-areas`/explicit rows/`minmax()`,
writing modes, bidi, vertical alignment beyond the basics,
fragmentation/pagination, scroll containers, stacking contexts and `z-index`,
and `position: fixed` viewport anchoring.

## Reproducing

```sh
cargo test -p swiftforge-layout
cargo test -p swiftforge-page
```
