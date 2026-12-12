# CSS support matrix

Status: an incremental, spec-shaped subset — **not** a conformance claim.
"Supported" means the behaviour is implemented **and** exercised by a test in
`swiftforge-css/tests/` (tokenizer, parser, cascade), `swiftforge-layout/tests/`
(geometry), `swiftforge-page/tests/` (end-to-end paint) or, where named,
`swiftforge-display/tests/`. `⚠️` marks something the code implements but no
test asserts; unsupported syntax is ignored, never faked. Test names in Notes
are the evidence for the row.

## Selectors

| Selector | Status | Notes |
|---|---|---|
| Type (`p`), class (`.x`), id (`#a`) | ✅ | `css.rs::class_selector_and_specificity`, `id_beats_class`, `descendant_selector` |
| Universal (`*`) | ✅ | `matrix_gaps.rs::the_universal_selector_matches_every_element` (every element matches), `a_type_selector_beats_the_universal_one` (`*` has zero specificity) |
| Descendant (`.a .b`) | ✅ | `css.rs::descendant_selector` |
| Child (`>`) | ✅ | `css.rs::child_combinator_matches` |
| Adjacent (`+`) / general (`~`) sibling | ✅ | `selectors_extra.rs::adjacent_sibling_matches_only_the_next_element` (only the next element), `general_sibling_matches_every_later_element`, `general_sibling_does_not_match_an_earlier_element` |
| `[attr]` (presence) | ✅ | `selectors_extra.rs::attribute_presence_matches_any_value` (the value does not matter), `attribute_presence_matches_an_empty_value`, `attribute_presence_does_not_match_a_missing_attribute`; counts as (0,1,0) in specificity (`attribute_selector_counts_in_specificity`) |
| `[attr=value]` | ✅ | `selectors_extra.rs::attribute_exact_value_matches_quoted`, `attribute_exact_value_matches_unquoted`, `attribute_value_mismatch_does_not_match`; quotes optional. `[attr=""]` is a real empty value, distinct from presence (`attribute_empty_value_matches_only_an_empty_attribute`) |
| Attribute operators `~=` / `\|=` / `^=` / `$=` / `*=` | ✅ | `selectors_full.rs::includes_matches_one_word_of_a_list`, `dash_match_takes_the_value_and_its_language_subtags`, `prefix_suffix_and_substring_match_the_edges_of_the_value`; an empty value never matches (`an_empty_includes_or_substring_value_never_matches`), and the `i` flag compares ASCII case-insensitively (`the_i_flag_makes_the_comparison_case_insensitive`) |
| `:root` | ✅ | `m5.rs::css_variable_basic` (a `:root` rule's custom property resolves) |
| `:first-child` | ✅ | `m5.rs::pseudo_first_child` |
| `:last-child` | ✅ | `selectors_extra.rs::last_child_matches_only_the_last_element` |
| `:nth-child(An+B)` | ✅ | `selectors_full.rs::an_b_odd_and_even_pick_alternating_siblings`, `an_b_with_a_step_and_an_offset_matches_the_right_positions` (`2n+1`, `3n`, `-n+2`); a bare integer still works (`cascade_extra.rs::nth_child_matches`), and `:nth-last-child` counts from the end (`nth_last_child_counts_from_the_end`) |
| `:not(selector-list)` | ✅ | `selectors_extra.rs::not_simple_selector_negates_a_class`, `not_simple_selector_negates_a_type`, `not_with_an_attribute_argument_is_a_real_negation`; `selectors_full.rs::not_takes_a_full_selector_list`, `not_with_an_attribute_argument_now_works`. A whole selector list is negated, and the specificity is the most specific argument's (`not_carries_the_specificity_of_its_argument`) |
| `:hover` | ✅ | `swiftforge-page/tests/hover_rules.rs` |
| `:active` | ⚠️ | `selectors_full.rs::hover_and_active_read_their_own_chains`; driven by `set_active_chain`, which the page does not set yet (a press has no event of its own in the shell) |
| `:popover-open` | ✅ | The one popover `showPopover()` or a `popovertarget` click opened; the UA default hides a `[popover]` element until it matches. The page sets it before every cascade from the document's popover record (`swiftforge-page/tests/popover.rs::a_popover_opens_above_its_anchor_and_closes_on_escape`) |
| `:focus`, `:focus-visible`, `:focus-within` | ✅ | `selectors_full.rs::focus_matches_the_set_focus_chain`, `focus_within_matches_an_ancestor_of_the_focused_element`; the page rebuilds the chain from the element a click or a Tab focused (`InteractivePage::focus_chain`, `swiftforge-page/tests/focus_order.rs::tab_moves_focus_to_the_next_focusable_element`) |
| `:target` | ⚠️ | `selectors_full.rs::target_matches_the_element_the_fragment_points_at`, `pseudo_elements.rs::a_target_rule_matches_only_the_element_the_url_names` (the target moves and clears with `set_target`); the hook exists, but the page does not map the URL fragment onto it yet |
| `:scope` | ⚠️ | `pseudo_elements.rs::a_scope_rule_matches_the_element_the_caller_named`; `set_scope` names the root, and with none named `:scope` is the document's root element. The page does not pass a query scope to `querySelector` yet |
| `:checked`, `:disabled`, `:enabled`, `:required`, `:optional` | ✅ | `selectors_full.rs::checked_matches_a_checked_input_and_a_selected_option`, `disabled_and_enabled_split_on_the_attribute`; read from the `checked`/`selected`/`disabled`/`required` attributes the form layer maintains |
| `:visited` | ✅ | `selectors_full.rs::a_visited_link_takes_the_visited_colour`, `swiftforge-page/tests/visited_links.rs::a_link_the_session_visited_paints_in_the_visited_colour`. The embedder hands the page its session history (`InteractivePage::set_session_history`), the page hands it to the cascade before every frame (`swiftforge_css::set_visited_links`), and a relative `href` resolves against the document's URL. Limit: every declaration a `:visited` rule carries applies; a browser restricts `:visited` to colour to protect history privacy |
| `:is()`, `:where()` | ✅ | `selectors_full.rs::is_matches_any_selector_of_its_list`, `is_keeps_a_space_inside_its_argument`, `where_contributes_no_specificity_but_is_does`; `:where()` contributes no specificity, `:is()` carries its most specific argument's |
| `:has()` | ✅ | `selectors_full.rs::has_checks_descendants_and_children`, `has_checks_the_next_sibling`; descendant, `>`, `+` and `~`. A complex relative selector (`:has(> .a .b)`) is matched against the candidate subtree as a whole, so the leading combinator is not re-anchored |
| `:empty`, `:only-child`, `:first-of-type` / `:last-of-type` / `:only-of-type`, `:nth-of-type` / `:nth-last-of-type` | ✅ | `selectors_full.rs::empty_means_no_children_and_no_text`, `only_child_requires_a_single_element_sibling`, `of_type_pseudo_classes_ignore_other_tags`; `:empty` counts whitespace text as content, as CSS does |
| `::before` / `::after` | ✅ | `swiftforge-layout/tests/layout.rs::before_after_content_generated` |
| `::marker`, `::placeholder` | ⚠️ | `pseudo_elements.rs::a_marker_rule_reaches_the_list_item_and_not_the_paragraph_next_to_it`, `a_placeholder_rule_reaches_the_control_and_leaves_its_own_text_colour_alone`. The declarations are stored under a per-pseudo key (`__marker:`, `__placeholder:`) and never overwrite the element's own property; `::marker` matches an `li` and `::placeholder` an `input`/`textarea`, so the rule reaches no other element. A list item paints its marker in the gutter its padding leaves — `•` in a `ul`/`menu`, `n.` in an `ol` (`page/tests/pseudo_paint.rs::a_list_item_paints_its_marker_before_its_text`, `a_marker_rule_colours_the_bullet_and_not_the_text`, `an_ordered_list_numbers_its_items`) — and `list-style-type: none` paints none. `::placeholder` paints its text in the rule's `color` (`page/tests/pseudo_paint.rs::a_placeholder_paints_its_colour`), and the muted grey is only the default. **Gap:** `li` is the only list item recognised — an element made `display: list-item` by author CSS is not matched |
| `::first-line`, `::first-letter`, `::selection`, `::backdrop` | ⚠️ | `pseudo_elements.rs::a_first_line_rule_reaches_the_block_and_not_an_inline_span`, `a_first_letter_rule_reaches_the_block_and_leaves_its_text_colour_alone`, `a_selection_rule_reaches_a_text_holder_and_not_a_replaced_element`. The declarations are stored under a per-pseudo key (`__first-line:`, `__first-letter:`, `__selection:`) and never overwrite the element's own property; `::first-line`/`::first-letter` match a block container only (an inline span has neither), and `::selection` matches a box that has text of its own (not an image or a control). `::first-line` recolours the runs of the block's first line and `::first-letter` splits the first character into its own run so it can take its own colour (`page/tests/pseudo_paint.rs::a_first_line_rule_colours_only_the_first_line`, `a_first_letter_rule_colours_the_first_letter_only`); the colours reach the child text box that paints the glyphs. `::selection` paints a selected range: its `color` recolours the selected glyphs and its `background-color` paints the band (`page/tests/pseudo_paint.rs::a_selected_range_takes_the_selection_colour`, `a_selected_range_takes_the_selection_background`). `::backdrop` belongs to an open `<dialog>`; a modal one fills the viewport behind the dialog in the rule's `background-color`, and the dialog paints above every stacking context on the page (`page/tests/dialog.rs::show_modal_puts_the_dialog_in_the_top_layer_and_inerts_the_rest`). **Gap:** only `color` is applied — a `::first-letter` `font-size`/`font-weight` paints nothing yet, a `::selection` rule reaches a text block, not a replaced control, and a `::backdrop` rule reads `background-color` only |

## At-rules

| At-rule | Status | Notes |
|---|---|---|
| `@media (min-width: …)` | ✅ | `m5.rs::media_query_min_width_applies` |
| `@media (max-width: …)` | ✅ | `selectors_extra.rs::media_max_width_applies_only_below_the_threshold` (matches at 400 px, not at 800 px, and still at the 600 px threshold) |
| `@keyframes` | ✅ | `at_rules.rs::keyframes_interpolate_against_the_animation_clock` (half-way is half way), `animation_timing_function_eases_each_segment`, `steps_quantize_the_fraction`, `keyframes.rs::keyframes_final_state_applied`. Sampled against the animation clock, eased per segment with `linear`/`ease`/`ease-in`/`ease-out`/`ease-in-out`/`cubic-bezier()`/`steps()`, and a multi-offset frame (`0%, 50%`) becomes one frame per offset |
| Nested rules (CSS nesting) | ✅ | `cascade_extra.rs::nesting_descendant` |
| `@supports (…)` | ✅ | `supports.rs` unit tests and `at_rules.rs::supports_applies_a_condition_the_engine_meets`, `supports_skips_a_property_the_engine_does_not_implement`, `supports_skips_a_function_the_engine_does_not_implement`, `supports_composes_with_not_and_and_and_or`, `supports_selector_asks_the_selector_parser`. The answer comes from the property and function lists the engine implements, not from an assumption |
| `@layer` | ✅ | `at_rules.rs::a_later_layer_wins_at_equal_specificity`, `an_unlayered_rule_beats_every_layer`, `a_layer_statement_fixes_the_order_before_the_blocks_appear`, `important_reverses_the_layer_order`, `a_normal_layered_rule_does_not_beat_an_unlayered_important_one`. A named layer keeps one index for the whole sheet, `@layer a, b;` fixes the order, and `!important` reverses it. Nested layers and `revert-layer` are not implemented |
| `@media` other features | ✅ | `at_rules.rs::orientation_follows_the_viewport_shape`, `a_medium_only_applies_to_its_own_output`, `screen_and_a_width_feature_both_have_to_hold`, `prefers_color_scheme_reads_the_context`, `prefers_reduced_motion_reads_the_context`, `height_features_are_evaluated`, `nested_media_blocks_must_both_match`, `color_scheme.rs::a_dark_scheme_selects_the_dark_media_query`, `color_scheme.rs::match_media_reports_the_scheme_the_host_named`: `orientation`, `prefers-color-scheme`, `prefers-reduced-motion`, `prefers-contrast` (no-preference/more/less/custom), `forced-colors` (active/none), `min`/`max-height`, the `screen`/`print`/`all` media types, and nested blocks. `prefers-color-scheme` follows the host theme through `sf_page_set_color_scheme`, not only a hand-built `MediaContext`; the two contrast features read `MediaContext::prefers_contrast` and `MediaContext::forced_colors` (`pseudo_elements.rs::a_prefers_contrast_query_follows_the_host_preference`, `a_forced_colors_query_follows_the_host_flag`), and no shell call sets them yet |
| `@font-face` | ⚠️ | A face whose `src` is a `data:` URL is decoded and registered with the platform text system before the cascade runs (`swiftforge-page/src/interactive/fonts.rs`), so its declared family is the face layout measures and the shell paints: `swiftforge-text/tests/webfonts.rs::a_registered_face_is_used_for_its_family`, `swiftforge-page/tests/webfonts.rs::a_face_from_a_data_url_is_used_for_its_family`, `a_loaded_face_measures_the_same_on_the_next_frame`. A declared face that did not load is still dropped from `font-family`, so the next family applies (`pseudo_elements.rs::a_font_face_that_never_loads_falls_back_to_the_next_family`, `a_family_no_font_face_declares_is_left_alone`); a `data:` URL keeps its `;base64` separator (`font_faces.rs::a_data_url_source_keeps_the_semicolon_inside_the_url`). An `http(s)` source is fetched by a navigation before the first cascade (`swiftforge-page/tests/webfonts.rs::a_face_fetched_over_http_is_used_for_its_family`). **Gaps:** only one face per family loads, and a `@font-face` nested inside `@media`/`@layer` is not collected |
| `@container` | ⚠️ | The block is kept with its condition and applies only when the subject's nearest container, as the layout stage reports it, satisfies it: `at_rules.rs::a_container_query_matches_by_the_containers_own_width` (a 600px container satisfies `min-width: 500px` on a 100px viewport; 400px does not; a query that names a container only matches a container with that `container-name`; with no measured container nothing applies). A feature this engine cannot read skips the block (`a_container_query_this_engine_cannot_read_skips_the_block`). **Gap:** the page's layout stage does not measure containers and call `cascade_with_container` yet, so on a live page the block still does not apply |
| `@property` | ⚠️ | `at_rules.rs::a_registered_property_does_not_inherit_and_falls_back_to_its_initial_value`, `a_registered_property_inherits_unless_it_says_otherwise`. `inherits` and `initial-value` are honoured; `syntax` is parsed and **not** enforced, so a value that does not fit the syntax is accepted |
| `@scope` | ⚠️ | `at_rules.rs::a_scoped_rule_reaches_only_the_descendants_of_its_root`. The inner rules apply only where a scope root is a strict ancestor (the implicit `:where(:scope)` descendant prefix), and the root adds no specificity. A nested `@scope` and a `to (…)` limit are **not** implemented: the block is skipped instead of applied past its limit (`a_scope_limit_skips_the_block_instead_of_reaching_past_it`) |
| `@starting-style` | ⚠️ | `at_rules.rs::a_starting_style_block_is_read_and_leaves_the_resting_style_alone`. Read and skipped: it says where an entry transition starts, and the engine runs no transitions on insertion, so applying it as the resting style would be a fake |

## Properties

### Display / positioning

| Property | Status | Notes |
|---|---|---|
| `display: block` | ✅ | `layout.rs::blocks_stack_vertically` |
| `display: inline` | ✅ | `style_flags.rs::an_authored_inline_display_keeps_the_span_in_the_text_flow` (an authored inline span joins the paragraph's text and gets no box of its own) |
| `display: none` | ✅ | `layout.rs::display_none_zero_size` |
| `display: flex` | ✅ | `m5.rs::flex_row_places_children_side_by_side` |
| `display: grid` | ✅ | `layout.rs::grid_template_columns_fr` |
| `display: table` | ✅ | `swiftforge-layout/tests/tables.rs` (rows, cells, collapse, colspan/rowspan); painting in `page/tests/tables.rs` |
| `display: inline-block` | ✅ | `swiftforge-layout/tests/inline_block.rs::inline_block_becomes_a_block_box`, `two_inline_blocks_stack_instead_of_sharing_a_line`. Built as a **block box** (`tree/builder.rs`): two of them stack instead of sharing a line |
| `display: inline-flex` / `inline-grid` / `inline-table` | ✅ | `inline_containers.rs::an_inline_flex_container_places_its_children_in_a_row`, `an_inline_grid_container_places_its_children_in_tracks`, `an_inline_table_goes_through_the_table_layout`; routed to the flex/grid/table code (`builder.rs`) |
| `float: left` / `float: right` | ✅ | `swiftforge-layout/tests/float.rs::a_left_float_puts_the_block_after_it_on_its_right`, `a_right_float_puts_the_block_after_it_on_its_left`, `the_lines_beside_a_float_are_narrower_than_the_ones_under_it`, `float_none_leaves_the_before_layout_alone`. A float leaves the vertical flow, takes a shrink-to-fit width at the left or right edge of its block's content box, and the boxes and text lines beside it are narrowed; the text box is split where the room changes side (`tree/floats.rs`, `tree/inline.rs::rebreak_text`). Limits: a float whose content fills the block takes the block's width (no intrinsic max-content pass), the re-broken text uses `white-space: normal`, a float inside a grid item or a fixed box is not floated, and `clear` is not implemented. The paint is `swiftforge-page/tests/float.rs::a_left_float_paints_beside_the_block_after_it` (red float at the left, green block beside it on the same rows, blue block under it taking the left edge back), `a_right_float_paints_beside_the_block_after_it` for the other edge, and `float_none_paints_the_block_after_it_on_the_next_line` as the control |
| `position: relative` | ✅ | `sticky.rs::a_relative_box_still_moves` |
| `position: absolute` | ✅ | `layout.rs::absolute_positioning_offsets` |
| `position: sticky` | ✅ | `swiftforge-layout/tests/sticky.rs::a_sticky_box_stays_where_the_flow_put_it`; scroll behaviour in `page/tests/sticky.rs` |
| `position: fixed` | ✅ | `swiftforge-layout/tests/position.rs::a_fixed_box_offsets_from_the_viewport_not_the_containing_block`, `fixed_right_and_bottom_measure_from_the_viewport_edges`, `position_fixed_is_out_of_flow_like_absolute` (out of flow like `absolute`, but offsets measure from the viewport); `swiftforge-page/tests/fixed.rs::a_fixed_box_does_not_move_when_the_page_scrolls`, `scrolling_with_a_fixed_box_matches_a_full_repaint`, `a_click_on_a_fixed_box_hits_it_after_scrolling`. The display list keeps its ops out of `translate_y` and `has_fixed_paint` disables the pixel copy |
| `top` / `left` | ✅ | `layout.rs::absolute_positioning_offsets`; a percentage `top` is a share of the containing block's **height** and `left` of its width (`percentage_offsets.rs::a_percentage_top_measures_the_containing_block_height`, `a_percentage_top_inside_a_positioned_box_measures_that_box`, `a_relative_top_percentage_moves_the_box_inside_its_parent`) |
| `right` / `bottom` | ✅ | `swiftforge-layout/tests/position.rs::right_and_bottom_place_an_absolute_box_from_the_far_edges`; `left`/`top` win when both sides are given (`left_and_top_win_when_both_offsets_are_given`). Offsets measure from the containing block's **padding box**; the box's own margin, border and padding come on top, so a negative margin pulls it back. A centred card built from `top/left: 50%` and `calc(… / -2)` margins lands where it should (`percentage_offsets.rs::a_half_offset_and_a_negative_half_margin_centre_a_card`) |
| `width`, `height`, `min-*`, `max-*` | ✅ | `layout.rs::width_fills_container`, `explicit_width_and_padding`; `min_max_width.rs::min_width_grows_an_authored_width`, `max_width_caps_an_authored_width`; `min_max_height.rs::max_height_caps_an_authored_height`; content-driven height: `position.rs::height_follows_the_content_of_a_block` |
| Units: px, em, `calc()`, `clamp()` | ✅ | `css.rs::length_units_resolve` (em), `cascade_extra.rs::calc_and_clamp` |
| Units: `rem`, `%` | ✅ | `matrix_gaps.rs::a_rem_length_uses_the_sixteen_pixel_root` (2rem on an `h1` is 32px, not the heading size), `a_percent_length_is_a_fraction_of_its_container` (50% of 400px is 200px) |
| `box-sizing` | ✅ | `box_sizing.rs` (content-box, border-box, flex, table, min-width, aspect-ratio) |
| `aspect-ratio` | ✅ | `aspect_ratio.rs` (and page test) |
| `object-fit` / `object-position` | ✅ | An image is fitted inside its content box from its own ratio: `contain` shrinks it to fit with empty bands, `cover` fills the box and clips the overflow, `none` keeps 1 source px per CSS px, `scale-down` is `none` unless the picture is larger (`swiftforge-page/tests/object_fit.rs::a_contain_image_keeps_its_ratio_inside_the_box`). The offset comes from the free space: `right center` shows the picture's right edge (`object_position_right_shows_the_right_edge_of_a_covered_image`). The fitted size is decided at paint, where the decoder's intrinsic size is known (`fitted_rect` in `swiftforge-page/src/interactive/images.rs`); it applies to `<img>` and inline `<svg>`, not yet to `<canvas>`, `<iframe>` or video |
| `overflow: hidden` | ✅ | `layout/tests/overflow_hidden.rs::overflow_hidden_is_recorded`, `overflow_clip_also_clips`; `page/tests/overflow_hidden.rs::a_hidden_box_cuts_the_overflow`; `page/tests/rounded_clip.rs::a_rounded_hidden_box_crops_the_corners` |
| `overflow: visible` | ✅ | The default (`overflow_visible_is_the_default` in `overflow_hidden.rs`) |
| `overflow: auto` / `scroll` | ✅ | A scroll container holds its authored height, reports its extent and scrolls its own content (`layout.md`: `tests/scroll_containers.rs`; `page/tests/scroll_containers.rs::a_short_box_scrolls_only_its_own_overflow`) |
| `scroll-snap-type`, `scroll-snap-align` | ⚠️ | A container whose `scroll-snap-type` names an axis stops its scroll offset on its direct children's points (`page/tests/scroll_snap.rs::a_mandatory_container_stops_on_the_nearest_slide`, `a_proximity_container_only_snaps_when_the_offset_is_close`, `a_container_without_a_snap_type_scrolls_exactly_as_before`). `x`/`y`/`both`, `mandatory`/`proximity`, `start`/`center`/`end`; a proximity container snaps within a third of its own size. Only scroll containers snap, not the document, and only direct children are points |
| `visibility` | ✅ | `style_flags.rs::visibility_hidden_hides_the_box_and_its_text`, `visibility_visible_is_the_default`. `hidden` suppresses the box and its whole subtree (`tree/builder.rs`, `tree/inline.rs`, honoured in `swiftforge-display/src/builder.rs`); a descendant cannot turn it back on |
| `opacity` | ⚠️ | The background fill carries the box `opacity` (`swiftforge-display/tests/box_opacity.rs::a_box_background_is_drawn_at_its_own_opacity`, `an_opaque_box_paints_its_background_at_full_opacity`), and `shadow_opacity.rs` multiplies a shadow's alpha by it. A text run has no opacity of its own, so text is not drawn translucent |

### Box decoration

| Property | Status | Notes |
|---|---|---|
| `color`, `background-color` | ✅ | `css.rs::class_selector_and_specificity`, `color_parse.rs::hex_and_rgb`/`hsl_oklch`, `cascade_extra.rs::color_mix_blends`; hex (3/4/6/8), `rgb()`/`rgba()`, `hsl()`/`hsla()`, named subset, `transparent`. The `html` background (or `body`'s when `html` has none) fills the whole canvas, not only its box: `swiftforge-page/tests/canvas_background.rs::a_body_background_paints_the_whole_canvas`, `the_root_background_wins_over_the_body` |
| `background` / `background-image`: `linear-gradient()` | ✅ | `layout.rs::gradient_background_builds_paint_layers` (one rule producing several paint layers) |
| `radial-gradient()` | ✅ | `layout.rs::multi_layer_radial_gradient_keeps_every_layer` |
| Repeating gradients | ✅ | `matrix_gaps.rs::a_repeating_gradient_repeats_after_its_last_stop` (two tiles agree at the same offset), `a_plain_gradient_ends_on_its_last_stop`. `Gradient::repeating` tiles the stop range along the line |
| `border`, `border-width`, `border-style`, `border-color` | ✅ | `layout.rs::border_shorthand_resolves_width_and_color`/`border_precedence.rs`, `page/tests/border_colors.rs`/`border_side_styles.rs`/`dashed_border.rs`; `solid`, `dashed`, `dotted`, per-side colour and style |
| `border-radius` | ✅ | Painted and clipped (`page/tests/rounded_background.rs`, `rounded_border.rs`, `rounded_clip.rs`); one to four values, an optional `/` for the vertical radii, `px`/`em`/`%`, and the four longhands. A percentage resolves against the box's own size and CSS's side-scaling rule shrinks the arcs when two on a side overrun it (`swiftforge-layout/src/geometry.rs`). Background and border paint per corner, circular or elliptical (`page/tests/border_radii.rs::a_mixed_radius_rounds_only_the_corners_it_names`, `an_elliptical_radius_rounds_both_axes`, `a_mixed_radius_border_rings_only_its_rounded_corner`). `rem` and `calc()` lengths are not read; a background gradient, a shadow and a dashed border still take the largest corner radius. An `overflow` clip follows the four corners and their ellipses, and so does the clip that an `object-fit` image gets (`page/tests/border_radii.rs::an_overflow_clip_cuts_the_same_ellipse_as_the_box`); the shell's text overlay still clips to the largest radius |
| `filter` | ⚠️ | `blur(<length>)` fades the edge of the box's own background colour, background gradient and border (`page/tests/filters.rs::a_blur_softens_the_edge_of_a_box`, `a_blur_softens_the_border_too`, `a_blur_softens_the_gradient_too`): each shape's edge is a linear ramp over the blur distance. `brightness()`, `grayscale()` and `opacity()` remap every colour the box itself paints — fill, gradient stops, border, outline, shadows and text (`brightness_scales_every_colour_the_box_paints`, `grayscale_mixes_the_hue_out_of_the_box`, `filter_opacity_fades_the_box_but_leaves_the_page_under_it`). The filter is applied per painted shape, never to a descendant's box, and an image inside it is not filtered. `contrast()`, `saturate()`, `hue-rotate()` and the rest are not read. `backdrop-filter` is a separate row below. An inset shadow is not blurred |
| `backdrop-filter` | ⚠️ | `blur(<length>)` softens the pixels already painted under the box, inside its border box and rounded corners (`page/tests/backdrop_filter.rs::a_backdrop_blur_softens_the_edge_under_the_box`, `the_blur_leaves_the_middle_of_a_flat_backdrop_alone`, `a_box_without_a_backdrop_filter_leaves_the_page_sharp`). It runs on the frame the box sits on, before the box paints, and its samples come from a margin around the box, so the softened edge reaches a little past it. Only `blur()` is read: `brightness()`/`grayscale()` on a backdrop are not |
| `box-shadow` | ✅ | `layout/tests/box_shadow.rs::offsets_blur_spread_and_color_are_parsed`, `inset_layers_are_flagged_not_dropped`; `page/tests/box_shadow.rs::the_offsets_move_the_shadow`, `an_inset_spread_paints_a_ring_inside_the_box`; outer and `inset`, multiple layers |
| `outline` (+ `outline-offset`, `outline-style/width/color`) | ✅ | `page/tests/outline.rs`; painted as a ring outside the border box |
| `clip-path` | ⚠️ | Only `inset(50%)` (the `.sr-only` pattern) is recognised (`builder.rs`, `inline.rs`); `style_flags.rs::clip_path_inset_fifty_percent_hides_the_box`. No general shapes |
| `z-index` | ✅ | `swiftforge-display/tests/stacking.rs::z_index_paints_a_positioned_box_above_a_later_sibling`, `a_negative_z_index_paints_before_the_normal_flow`, `an_element_never_escapes_its_parent_stacking_context`; new contexts from `opacity` (`opacity_creates_a_stacking_context`) and `transform` (`transform_creates_a_stacking_context`). Within a context: backgrounds/in-flow content in document order, then positioned boxes by ascending `z-index` (negative, auto/0, positive) |

### Text

| Property | Status | Notes |
|---|---|---|
| `font-family`, `font-size`, `font-style`, `font-weight` | ✅ | `font_properties.rs` (family, weight, italic), `real_text_metrics.rs`; metrics come from the platform shaper (CoreText on macOS, ADR 0011) |
| `line-height` | ✅ | `line_boxes.rs::a_multiplier_sets_the_pitch`/`a_multiplier_and_a_length_agree`, `line_height_inherits` |
| `text-align` | ✅ | `center` (`page/tests/text_metrics.rs`); `right`/`end` and the `left` default (`style_flags.rs::text_align_right_and_end_are_recorded_on_the_box`, `text_align_left_is_the_default`), including a value substituted through `var()`. A centred button puts its label in the middle even when `min-width` applied after the text was laid out (`a_centred_button_puts_its_label_in_the_middle`) |
| `text-decoration` | ✅ | `style_flags.rs::text_decoration_underline_is_recorded_on_the_box`, `text_decoration_none_does_not_underline`; `underline` becomes a box flag (`swiftforge-layout/src/tree/builder.rs`) and an underline op (`swiftforge-display/src/builder.rs`) |
| `letter-spacing`, `word-spacing` | ✅ | `swiftforge-layout/tests/text_properties.rs`; measured into run widths, wrapping and piece positions, carried through the display list to the host's text runs (`ls`/`ws`) and painted as CoreText tracking by the shell (`swiftforge-page/tests/device_scale.rs`) |
| `text-transform` (`uppercase`, `lowercase`, `capitalize`) | ✅ | `swiftforge-page/tests/text_transform.rs::uppercase_paints_upper_glyphs`, `lowercase_paints_lower_glyphs`, `capitalize_uppercases_the_first_letter_of_every_word`, `a_child_inherits_the_transform`. Applied to each text node before it is shaped (`swiftforge-layout/src/tree/text_transform.rs`), so widths, wrapping and the painted runs all use the new case; the DOM keeps the authored characters. `none`, and the values this engine cannot apply (`full-width`, `full-size-kana`), leave the text as authored |
| `white-space` (`normal`, `nowrap`, `pre`, `pre-wrap`, `pre-line`) | ✅ | `swiftforge-layout/tests/text_properties.rs`; newlines are hard breaks, `pre` keeps them and never wraps, `nowrap` never wraps. Interior spaces are not collapsed yet |
| `overflow-wrap: break-word` / `word-break: break-all` | ✅ | `swiftforge-layout/tests/text_properties.rs`; a word with no break opportunity is cut at the line edge. `overflow-wrap: anywhere` behaves like `break-word` |
| `text-overflow` | ✅ | `swiftforge-display/tests/text_overflow.rs::an_ellipsis_replaces_the_text_that_does_not_fit`, `text_overflow_clip_cuts_without_an_ellipsis`; `swiftforge-layout/tests/text_overflow.rs::an_ellipsized_run_stays_inside_its_clip`. `ellipsis` only on a single line with `overflow: hidden`: the kept run still indexes the source text, and the `…` is reserved inside the clip |
| `@font-face` loading, emoji fallback, bidi, `writing-mode`/`direction` | ⚠️ | A `data:` font loads and is used (see the at-rules table), and an `http(s)` source is fetched by a navigation before the first cascade (`page/tests/webfonts.rs::a_face_fetched_over_http_is_used_for_its_family`). Emoji fallback, bidi and `writing-mode`/`direction` are absent |

### Flexbox

| Property | Status | Notes |
|---|---|---|
| `flex-direction` | ✅ | `m5.rs::flex_row_places_children_side_by_side`, `flex_column_stacks_vertically`; `*-reverse` are accepted but painted in normal order |
| `flex-wrap` | ✅ | `flex_wrap.rs::items_wrap_onto_further_lines`, `align_items_stretch.rs::each_wrapped_line_stretches_on_its_own`, `page/tests/flex_wrap.rs` |
| `justify-content` | ✅ | `swiftforge-layout/tests/justify_content.rs::flex_start_is_the_default`, `flex_end_packs_the_items_at_the_end`, `center_centres_the_items`, `space_between_pushes_the_items_to_the_edges`, `space_around_gives_half_a_share_at_the_edges`, `space_evenly_gives_every_gap_the_same_size` (300 px container, two 50 px items, x positions asserted); `column_flex_end_packs_the_items_at_the_bottom`, `column_center_centres_the_items_vertically`, `column_space_between_pushes_the_items_to_the_edges`, `column_space_around_gives_half_a_share_at_the_edges`, `column_space_evenly_gives_every_gap_the_same_size`, `column_min_height_justifies_the_items_vertically` (the same, with the container sized by `min-height` instead of `height`) and `column_justification_never_moves_the_items_horizontally` (200 px tall column container, two 25 px items, y positions asserted) |
| `align-items`, `align-content`, `align-self` | ✅ | `align_items_stretch.rs`, `align_content.rs`, `align_self.rs` |
| `gap` | ✅ | `layout.rs::intrinsic_flex_width_includes_gaps`, `flex_wrap.rs::a_gap_between_lines_is_counted_once` |
| `row-gap` / `column-gap` longhands | ✅ | `flex_gap_longhands.rs::column_gap_spaces_the_items_of_a_row`, `row_gap_spaces_the_lines_of_a_wrapping_row`, `row_gap_is_the_main_gap_of_a_column`, `the_gap_shorthand_still_sets_both_on_a_row` (flex: one longhand is the main-axis gap, the other the cross-axis gap, each falling back to `gap`); `grid_gap.rs::column_gap_spaces_the_tracks_apart`, `row_gap_spaces_the_rows_apart`, `column_gap_alone_leaves_no_vertical_space`, `the_gap_shorthand_sets_both` (grid tracks; `column-gap` alone does not set the row gap) |
| `flex-grow`, `flex-shrink`, `flex-basis` | ✅ | `layout.rs::flex_grow_distributes_free_space`/`flex_basis_zero_item_grows_into_free_space`, `min_max_width.rs::flex_shrink_stops_at_min_width` |
| `order` | ✅ | `swiftforge-layout/tests/flex_order.rs`; flex items lay out, and therefore paint, in ascending `order` with ties in source order. Grid items ignore it |

### Grid and tables

| Property | Status | Notes |
|---|---|---|
| `display: grid` / `grid-template-columns` | ✅ | `layout.rs::grid_template_columns_fr` (`1fr 2fr` of 300 px → 100/200 px), and row-major auto-placement puts the items in the tracks (`layout.md`). `px`, `%`, `auto` and `repeat()` resolve through the same parser but no test names them |
| `grid-column` with `span` | ✅ | `grid_span.rs::a_spanning_item_covers_its_tracks_and_the_column_gaps_between_them`, `a_single_keyword_span_is_a_span_of_one`, `a_span_wider_than_the_grid_is_clamped_to_it`, `a_bare_line_number_is_not_a_span`, `a_spanning_item_that_does_not_fit_wraps_and_is_measured_across_its_tracks` (parsed into the item's span by `tree/grid.rs::parse_grid_span`, used for placement and width); the start line of a `grid-column: 1 / 3` range is not honoured |
| `grid-template-areas` + `grid-area`, explicit rows, `minmax()` | ✅ | `grid_areas.rs::a_named_area_places_its_item_in_the_named_cells`, `a_dot_in_the_template_is_an_empty_cell_that_auto_placement_skips`; `grid_rows.rs::an_explicit_row_height_sets_the_second_rows_y`, `a_row_gap_is_counted_between_declared_rows`; `grid_minmax.rs::minmax_takes_at_least_its_minimum_and_at_most_its_maximum`, `minmax_keeps_its_minimum_when_the_container_is_too_narrow`. `grid-template-areas` also sets the column count when `grid-template-columns` is absent. Limits: `grid-area` reads one area name (not four line numbers), and a `fr`/`%` row sizes to its content |
| `grid-template-columns: subgrid` | ⚠️ | `subgrid.rs::a_subgrid_reuses_the_parent_column_widths`, `a_subgrid_child_lines_up_with_the_parent_cell_above_it`, `a_subgrid_inherits_the_parent_column_gap`, `a_plain_grid_still_makes_its_own_tracks`. An item that asks for `subgrid` takes the parent's column tracks over the columns it spans (`grid-column` or its named area) and places its children on them. Limits: one level deep, a bare `span n` starts at the first column, and a slice that covers only some of the parent's `fr`/`auto` tracks can differ by a few px |
| `grid-auto-flow` | ❌ | Not parsed: placement is row-major only |
| `display: table` + `border-collapse`, `colspan`, `rowspan` | ✅ | `tables.rs::the_thicker_border_wins_the_shared_line`, `a_colspan_cell_covers_its_columns`, `a_rowspan_cell_covers_its_rows`, `rowspan_zero_runs_to_the_end_of_the_table`; table layout in `swiftforge-layout/src/tree/table.rs` |

### Animation and transforms

| Property | Status | Notes |
|---|---|---|
| `transform` | ✅ | `layout.rs::transform_translate_offsets`, `transform_scale_scales_box`; `translate()`/`translateX`/`translateY` accept a `%`, a share of the box's **own** border box resolved once it is sized (`a_percentage_translate_moves_a_box_by_its_own_size`), and an out-of-flow box carries its transform too (`an_absolute_box_carries_its_own_translate` — Speedometer 3.1's test frame is `left:50%; top:50%; translate(-50%,-50%)` and sat in the corner without it); `translate`/`scale` (2D), and `rotate`/`rotateZ` with `transform-origin` (`swiftforge-page/tests/transform_rotate.rs::a_quarter_turn_swings_the_box_around_its_centre`, `transform_origin_moves_the_pivot`, `a_rotated_text_run_carries_its_angle`). A turn is a paint-time transform: the box keeps its layout rect and its flow slot, and its whole subtree — fill, gradient, border, shadow, image and text — is rasterized turned about the origin (the raster turns the box's paint into its own tile, the host turns the text run with CoreText). No `skew`, `matrix`, 3D, `rotateX`/`rotateY`; a rotation nested inside another is not composed yet, the outer one applies. `transform-origin` takes keywords, `%`, `px` and `em` |
| `animation-name` / `animation-duration` + `@keyframes` | ✅ | `at_rules.rs::keyframes_interpolate_against_the_animation_clock`, `animation_timing_function_eases_each_segment`, `steps_quantize_the_fraction`; a CSS time (`1s`, `250ms`) converts to the engine's milliseconds (`matrix_gaps.rs::a_second_unit_animation_samples_at_its_midpoint`) |
| `transition` | ⚠️ | `transition` and its longhands: a property (or `all`), a duration, a timing function (`linear`/`ease`/`ease-in`/`ease-out`/`ease-in-out`) and a delay. A property whose computed value changes is interpolated from the old value to the new one (`swiftforge-css/tests/transitions.rs::a_transition_starts_from_the_previous_colour`, `a_colour_transition_reaches_its_endpoint`, `a_transition_with_no_duration_jumps_to_the_new_value`), and a page paints the intermediate colour until the duration ends (`swiftforge-page/tests/transitions.rs::a_transition_shows_an_intermediate_colour_then_its_target`). Limits: a comma list takes its first duration for every property, `all` watches a fixed set (colours, lengths, `opacity`), a value that is not a colour or a number jumps at half the duration, and a running transition costs a full cascade per frame — 1.4 ms for 400 boxes and 5.5 ms for 1600 in a release build, against 0.8 ms and 3.0 ms for a frame with nothing to change (`docs/performance/frame-stages.md`, 2026-12-11) |

### Variables and cascade

- Custom properties (`--x`) and `var(--x, fallback)` — ✅ (root/parent
  resolution, fallback and inheritance): `m5.rs::css_variable_basic`,
  `css_variable_fallback`, `css_variable_inherits`.
- Nested references (`--a: var(--b)`, `var()` inside `calc()`) — ✅
  `matrix_gaps.rs::a_nested_variable_resolves_through_its_reference`,
  `a_nested_variable_inside_calc_resolves_too`; `cascade.rs::substitute_vars`
  resolves them recursively.
- Specificity (id, class, type) then source order, and `!important` — ✅
  `css.rs::class_selector_and_specificity`/`id_beats_class`,
  `cascade_extra.rs::important_wins`.
- Inheritance is implemented for `color`, `font-size`, `font-family`,
  `font-weight`, `font-style`, `line-height`, `text-align` (`cascade.rs`
  `INHERITED`); tests assert `color` (`inheritance_of_color`), `line-height`
  (`line_height_inherits`) and `font-weight` (`an_inherited_bold_reaches_children`).
- `rem` is resolved against a fixed 16 px root size (`value.rs::to_px`), not the
  real root font-size.

### User agent defaults and margin collapsing

| Feature | Status | Notes |
|---|---|---|
| Default margins (`body`, `p`, headings, lists) | ✅ | `ua_defaults.rs::the_body_keeps_an_eight_pixel_margin`, `a_paragraph_gets_one_line_of_vertical_margin`, `a_heading_margin_scales_with_its_own_font_size`, `a_list_is_indented_by_its_marker_gutter`, `an_author_margin_replaces_the_user_agent_one`. `body` keeps 8 px on every side; `p`/`dl`/`pre`/`figure`/`blockquote` get 1em above and below; `ul`/`ol`/`menu` add 40 px of inline padding for the markers; `hr` is centred with 0.5em margins but gets no default border. The defaults are applied before the author rules and before inheritance, so any author `margin` or `margin-*` wins. `em` resolves against the element's own font size |
| Default heading sizes | ✅ | `ua_defaults.rs::a_heading_is_larger_than_body_text` (`h1` 2em, `h2` 1.5em). They must be applied before inheritance: an inherited `font-size` used to fill the property first, so every heading rendered at body size. The `em` basis is the fixed 16px root, so a heading inside a larger parent is not scaled by that parent |
| Margin collapsing | ✅ | `swiftforge-layout/tests/margin_collapsing.rs::adjacent_margins_collapse_to_the_larger`, `a_negative_margin_reduces_the_collapsed_gap`, `two_paragraphs_keep_one_line_between_them`; the gap is the largest positive margin plus the most negative one. Flex items never collapse (`margins_between_column_flex_items_do_not_collapse`). Only in-flow block siblings: a parent's own top/bottom margin does not yet collapse with its first/last child, and an empty block does not collapse through to the next sibling |

## Not supported

Blend modes, masks, bidi and writing modes. An `@font-face` with a `data:` source loads as
the page paints, and an `http(s)` source is fetched by a navigation before the
first cascade (`page/tests/webfonts.rs::a_face_fetched_over_http_is_used_for_its_family`).
`::selection` and `::placeholder` are styled but not painted, and a `::first-letter`
size or weight does nothing (see the selector table). A `@container` query
still needs the layout stage to report container sizes (see the at-rules table).

## Reproducing

```sh
cargo test -p swiftforge-css
cargo test -p swiftforge-layout
cargo test -p swiftforge-page
```

A WPT score is the outside check on this matrix:
`scripts/run-wpt.sh --subset css` loads every reftest of a WPT checkout through
the engine's normal navigation and frame paint, compares each test with its
reference, and writes a dated score with the gaps listed. It judges pictures, not
this table, so a row marked ✅ here can still fail there — and a row marked ⚠️ is
where the gaps come from.

The run on 2026-12-12 (checkout `e5c4503e`, a complete sparse checkout) counted
39 696 files, of which 18 930 declare a `rel="match"`/`rel="mismatch"` link:
**4 978 passed (26.3 %)**, 12 092 failed. 22 626 files were not judged — 20 766
declare no reftest link (the `testharness.js` half of the suite), 1 765 wait for
their own script (`reftest-wait`, which needs frame pumping) and 95 need a file
the checkout does not hold. Of the failures, 11 253 are a picture that differs
from its reference, 573 a test page that did not paint because its own script
threw, and 264 a picture that should have differed. A failure is a real
difference in pixels, not a harness guess: supply the checkout and re-run the
command to reproduce it. `docs/plans/wpt-css-100.md` is the ordered path from
that score to 100 %.

**The 40.0 % an earlier run of the same day published was not a score of the
engine's text.** The harness compared frames the software rasterizer produced,
and that rasterizer paints boxes, not glyphs; a text-heavy test could therefore
pass with two blank pictures. With the glyphs in the frame the same checkout
scores 26.3 %: 62 `control-chars` files are won and 124 files of
`css/css-text/white-space` lose a pass they never earned. The 40.0 % is kept
here only as the history of a wrong measurement.

The compared picture now carries the frame's **glyphs**. The engine's software
rasterizer paints boxes, gradients and images, not text: the shell draws the
text runs with CoreText. A harness has no shell, so `swiftforge-wpt` draws the
frame's own runs with `swiftforge_text::draw_runs` — the same font layout
measured, the same colour, `letter-spacing` as a CoreText kern
(`swiftforge-text/tests/draw.rs::a_run_puts_glyphs_in_the_frame`,
`the_run_colour_reaches_the_pixels`,
`a_letter_spaced_run_is_wider_than_a_plain_one`). A run's clip, its rotation and
`word-spacing` are not applied yet, and on a target with no text system a frame
that holds text is reported `unsupported`, never compared.
