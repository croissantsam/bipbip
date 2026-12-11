# Chrome parity status — what exists and what is missing, one row per area

**The target is full parity with Chrome.** Nothing is excluded. Every row pairs
what works with what does not, in the same line, and names the plan step that
closes the gap (`docs/plans/chrome-parity.md`, steps 1 to 15).

This page is an index, not a second source of truth. The layer matrices stay
authoritative for detail (`css.md`, `layout.md`, `js.md`, `html.md`,
`networking.md`, `eventloop.md`, `gc.md`, `accessibility.md`, `compat.md`).

How to read the columns:

- **Have** — a capability with the test that proves it, through the normal
  engine path. A row with no test is not a "have".
- **Missing** — what the same area still cannot do. Written, not hidden.
- **Step** — the step of `chrome-parity.md` that closes the gap. No step says
  "not needed": an absent Chrome capability always gets a step.

When a test lands, move the item from **Missing** to **Have** in the same change
and cite the test (`AGENTS.md` rule 3).

**Last checked against the code: 2026-12-11.** That check moved these items
from Missing to Have: WebGL 1 (a subset), IndexedDB, multi-column layout,
`@container`/`@scope`/`@property`/`prefers-contrast`/`forced-colors`/`:target`,
a disk cache with revalidation, partitioned cookies, HSTS, `zstd`, HTTP/3 (an
off-by-default feature), the WebSocket transport and its page binding, a dedicated
worker, `windows-1252` decoding, the
SSE transport, downloads,
`SharedArrayBuffer`/`Atomics` and WebAssembly. One item moved the other way:
`<video>`/`<audio>` exists but has **no test**, so it is not a Have. HSTS now
applies on the load path too: the transport keeps the store, so the document,
its subresources, `fetch`, a stream and a download all upgrade a pinned host
before the request leaves. The shell also routes a wheel event into a scroll
container now.

**Step 3 began the same day**: `object-fit` and `object-position` now fit an image
inside its content box instead of stretching it, with two named page tests
(`swiftforge-page/tests/object_fit.rs`). The other step-3 items (per-corner radii,
`filter`/`backdrop-filter`, webfonts, transitions, `float`) are still open;
margin collapsing, which the step also named, was already implemented and tested
before it (`swiftforge-layout/tests/margin_collapsing.rs`).

**Step 2 (editing) landed the same day**: a text control has its own selection
and a `contenteditable` host takes typing at a caret; the engine paints the
caret, the selected range and a Tab focus ring. The rows in 3.5 and 3.11 cite
the five named tests plus two paint tests. Still absent there: a range selection
inside the host, IME, a cancellable `beforeinput`, and `execCommand` beyond
`insertText`.

## 1. Where we are, in numbers (estimate, not a measurement)

| Axis | Estimate | Basis |
|---|---|---|
| Shows a real page (simple site) | ~75 % | HTML + CSS + JS + layout + paint + fetch work, and multi-column text, IndexedDB and a WebGL 1 subset now render |
| Runs a modern framework app | ~50 % | Croissant (React 19) renders; 14 of 20 Speedometer suites answer OK and 6 fail on page errors their own code raises (2026-12-10, fifth run), and the editor and chart suites stay red |
| Chrome's **feature** surface | ~20 % | API families now exist that did not on the last check (IndexedDB, WebGL 1, WebAssembly, `SharedArrayBuffer`, disk cache, HSTS, charsets, SSE), but whole families are still absent: a shared or module worker, WebRTC, WebGL 2/WebGPU, a service worker that intercepts. Text editing has a caret and a text-control selection, not a range inside a `contenteditable` |
| Chrome's **product** surface (extensions, tools, sync) | ~8 % | print to PDF across pages, find bar, history and downloads sheets, page zoom and reader mode exist; no extensions, no console/network/debugger panels, no sync, no PDF viewer, no tab groups, no session restore |
| Chrome's speed | no comparison | one suite scores 4.79 units; no full score is claimed |

Approximations for direction only. `AGENTS.md` rule 2 forbids a number that a
run did not produce.

## 2. Checklist — every Chrome area has a row here

| Chrome area | Section |
|---|---|
| HTML/XHTML parsing, DOM | 3.1, 3.5 |
| CSS, cascade, layout, animation | 3.2 |
| Text, fonts, i18n | 3.3 |
| JavaScript engine, WebAssembly | 3.4 |
| 2D canvas, WebGL, WebGPU, SVG, images | 3.6 |
| Video, audio, codecs, DRM, WebAudio | 3.6 |
| HTTP, cache, cookies, DNS, transport | 3.7 |
| Storage, workers, service worker, background | 3.8 |
| WebRTC, camera, geolocation, notifications, device APIs | 3.9 |
| Same-origin policy, permissions, CSP, privacy | 3.10 |
| Accessibility, editing, IME | 3.11 |
| Extensions, dev tools, sync, PDF, print, translate, autofill | 3.12 |

## 3. Area by area

### 3.1 Document parsing

| Have (test) | Missing | Step |
|---|---|---|
| Elements, nesting, attributes, text, comments, void elements, implied `html`/`head`/`body`, rawtext, SVG self-closing, `<template>` content (`a_self_closing_tag_closes_only_foreign_content`) | Foster parenting, adoption agency, full namespace rules, streaming/incremental parse, complete character references, `application/xhtml+xml`, fragment parsing | 8 |

### 3.2 CSS

| Have (test) | Missing | Step |
|---|---|---|
| Selectors: type/class/id, `*`, `>`, `+`, `~`, all five attribute operators, `:not()`, `:is()`, `:where()`, `:has()`, `:nth-child`, `:focus`, `:hover` (`selectors_full.rs::has_checks_descendants_and_children`), `:target` (`pseudo_elements.rs::a_target_rule_matches_only_the_element_the_url_names`), `:scope` (`a_scope_rule_matches_the_element_the_caller_named`); `::marker`, `::placeholder`, `::first-line`, `::first-letter` and `::selection` reach the cascade, one test each in `pseudo_elements.rs` | `:visited`, view transitions, and the painting of the five pseudo-elements: the cascade stores their styles under `__first-line:`/`__marker:`/… and no layout or paint code reads those keys | 8 |
| At-rules: `@media` (width, height, orientation, colour scheme, reduced motion, `prefers-contrast` and `forced-colors` — `pseudo_elements.rs::a_prefers_contrast_query_follows_the_host_preference`, `a_forced_colors_query_follows_the_host_flag`), `@keyframes`, `@supports`, `@layer`, CSS nesting, `@container` (`at_rules.rs::a_container_query_matches_by_the_containers_own_width`), `@scope` (`a_scoped_rule_reaches_only_the_descendants_of_its_root`), `@property` (`a_registered_property_does_not_inherit_and_falls_back_to_its_initial_value`) | `@page`, `@starting-style` (read and deliberately ignored: `a_starting_style_block_is_read_and_leaves_the_resting_style_alone`), and web fonts: `@font-face` is parsed and falls back to the next family (`a_font_face_that_never_loads_falls_back_to_the_next_family`) but no font file is fetched | 3, 8 |
| Boxes: block, inline, `inline-block`, flex, grid, table, all `position` values, `z-index`, `overflow: hidden` (`position.rs::a_fixed_box_offsets_from_the_viewport_not_the_containing_block`); `overflow: auto`/`scroll` makes a real scroll container that scrolls its own clipped content while the page does not move, with the offset clamped and a click landing on what is on screen (`scroll_containers.rs::a_short_box_scrolls_only_its_own_overflow`, `the_offset_stops_at_the_boxs_own_extent`, `a_click_after_a_scroll_lands_on_what_is_on_screen`), and the shell routes a wheel event into it (`a_wheel_over_a_container_scrolls_only_the_container`, `a_wheel_at_the_end_of_a_container_scrolls_the_page`, `a_point_outside_the_container_scrolls_nothing`; `macos/Shell/BrowserViewController+Input.swift::scroll`); multi-column text (`swiftforge-layout/tests/multicol.rs::a_paragraph_becomes_two_columns_of_near_equal_height`, `a_column_width_chooses_the_count_the_box_has_room_for`, `swiftforge-page/tests/multicol.rs::a_long_paragraph_splits_into_two_balanced_columns`); logical properties in a horizontal writing mode (`logical_properties.rs::inline_size_becomes_width_in_a_horizontal_writing_mode`, `margin_inline_start_becomes_the_left_margin`, `a_vertical_writing_mode_puts_inline_size_on_the_height`) | `float`, scroll snap, overscroll, grid template areas/rows/`minmax()`/subgrid, bidi and vertical lines (both need the text shaper), `inset-block` in a vertical mode, anchor positioning; a script's `scrollTop` write on a container is not proven by a test | 3, 8 |
| Paint: gradients, borders, `box-shadow`, `outline`, `transform` translate/scale/rotate (2D; `rotateX`/`rotateY` paint nothing), `z-index` stacking (`stacking.rs::z_index_paints_a_positioned_box_above_a_later_sibling`) | `transition`, `filter`, `backdrop-filter`, blend modes, masks, `clip-path` beyond the `.sr-only` `inset(50%)` case, `text-shadow`, 3D transforms, scroll-driven animation, `content-visibility` | 3, 8 |
| Image fitting: `object-fit` (`fill`, `contain`, `cover`, `none`, `scale-down`) and `object-position` (keywords, percentages, px/em) on `<img>` and inline `<svg>` (`swiftforge-page/tests/object_fit.rs::a_contain_image_keeps_its_ratio_inside_the_box`, `object_position_right_shows_the_right_edge_of_a_covered_image`) | The same fitting on `<canvas>`, `<iframe>`, `<video>` and `<picture>`; intrinsic-size sizing from the decoded picture (`width` with no `height` keeps the ratio) | 3 |
| Flexbox: row/column, wrap, grow/shrink/basis, every `justify-content` and `align-*` value, gap longhands, `order` (`justify_content.rs::space_evenly_gives_every_gap_the_same_size`) | `*-reverse` paints in normal order; no baseline alignment; no vertical-alignment model | 8 |
| Grid and tables: explicit `fr` columns, `span`, gap longhands, auto-placement; tables with `colspan`/`rowspan`, `border-collapse` (`tables.rs::a_colspan_cell_covers_its_columns`) | Template areas, explicit rows, `minmax()`, `grid-column` start line, subgrid | 8 |

### 3.3 Text and fonts

| Have (test) | Missing | Step |
|---|---|---|
| Platform text metrics (CoreText), `font-family`/`size`/`weight`/`style`, `line-height`, `text-align`, underline, letter/word spacing, `white-space`, `overflow-wrap`, `text-overflow: ellipsis` (`text_overflow.rs::an_ellipsis_replaces_the_text_that_does_not_fit`); a fallback glyph measures at its real advance (`swiftforge-text/tests/coretext_metrics.rs::a_fallback_glyph_is_measured_at_its_real_advance`); a web font from a `data:` URL is registered and is the face its family measures and paints with (`swiftforge-text/tests/webfonts.rs::a_registered_face_is_used_for_its_family`, `swiftforge-page/tests/webfonts.rs::a_face_from_a_data_url_is_used_for_its_family`) | A web font fetched over `http(s)` (only a `data:` source loads); a per-glyph font choice (the shaper picks one family for a run, so emoji and symbol fallback are not chosen per glyph); `font-variant`/`small-caps`/OpenType features (canvas accepts `small-caps` and ignores it); `text-indent`; hyphenation; `rem` fixed at 16 px (`swiftforge-css/tests/matrix_gaps.rs::a_rem_length_uses_the_sixteen_pixel_root`); and `text-transform`: it is named in the cascade's inherited-property list (`swiftforge-css/src/cascade.rs`) but no layout code applies it, so the text keeps its authored case | 3, 14 |
| Latin text flow with real shaping; `Intl.DateTimeFormat` formats in a named IANA zone with `en`/`fr`/`ja` field order and names (`swiftforge-js/tests/intl.rs::a_tokyo_date_formats_in_its_zone_and_its_own_language`, `the_zone_daylight_rule_moves_the_hour`) | Bidi, vertical text layout (`writing-mode` only maps logical boxes to physical ones), complex-script shaping; `Intl` beyond the `en`/`fr`/`ja` tables the engine carries (no CLDR build), and the zone table is not the tz database: it applies today's rules to every year, and `Date`'s own local time stays UTC | 14 |

### 3.4 JavaScript engine

| Have (test) | Missing | Step |
|---|---|---|
| Classes with `extends`/`super`, closures, hoisting, destructuring, generators, `with`, direct and indirect `eval`, modules and `import()`, optional chaining; a bytecode tier for the pure computational subset, all-or-nothing per program, with the tree walker as oracle (`tests/bytecode.rs::the_bytecode_vm_agrees_with_the_tree_walker_on_the_corpus`, `an_error_in_bytecode_carries_the_same_position_as_in_the_tree_walker`), and **`run` takes the VM for any program the compiler accepts** (`run_takes_the_vm_for_a_program_in_the_subset`, `a_call_pushes_a_frame_and_recursion_stays_in_the_loop`) | Modules stay on the tree walker; an explicit **traced** frame (a call pushes an explicit slot base today, but that frame is not a root set); a second JIT tier with deoptimisation; `test262` at **23.5 %** (12 701/53 998, 2026-12-11, checkout `a0d14da6`; `raw` files counted apart, `js.md` has the split) | 6a, 9 |
| `Map`/`Set`, `WeakMap`/`WeakSet`, `Symbol`, `Proxy` (7 traps), `Reflect` (8 methods), typed arrays, `ArrayBuffer`, `DataView`, `RegExp` with groups and lookaround (`js.rs::proxy_traps_get_set_has_delete_ownkeys_apply_construct`); `Intl.Collator`/`NumberFormat`/`DateTimeFormat` over a documented subset (`intl.rs::resolved_options_report_the_zone_that_was_asked_for`, `an_unknown_zone_is_rejected_instead_of_formatted_as_utc`) | `BigInt` (and `BigInt64Array`), `WeakRef`, `FinalizationRegistry`, real weak semantics, `import` maps | 9, 14 |
| Reference counting plus a bounded cycle collector, 0.8–1.0 ms per pass at 1 M live containers (`gc.rs::the_five_cycle_shapes_are_reclaimed`); `SharedArrayBuffer` and `Atomics` inside a cross-origin isolated document (`shared_memory.rs::two_workers_increment_one_shared_counter`, `a_store_through_one_view_is_visible_through_another`, `an_atomics_operation_reports_the_value_it_replaced`); WebAssembly through `swiftforge-wasm` (`swiftforge-wasm/tests/wasm.rs::an_exported_add_returns_the_sum_of_its_two_arguments`, `memory_grown_by_the_module_is_visible_to_its_js_import`) | Tracing/generational/incremental GC and write barriers; `Atomics.wait`/`notify` (they need a blocked worker); wasm tables and `call_indirect`, reference types, SIMD, threads, exceptions, `compileStreaming` | 9, 10 |

### 3.5 DOM and Web APIs

| Have (test) | Missing | Step |
|---|---|---|
| `querySelector`, `getElementById`, `matches`, `closest`, `innerHTML`, `classList`, `setAttribute`, `getBoundingClientRect` on an element, events with bubbling, Shadow DOM, custom elements, `MutationObserver`, `Range`/`Selection` (`selection.rs::a_range_measures_the_text_between_its_points`); `contenteditable` (inherited, with `isContentEditable` and a caret that a click places and a key moves — `contenteditable.rs::typing_into_a_contenteditable_inserts_a_character_at_the_caret`, `contenteditable_is_inherited_and_a_false_child_stops_it`); a text control's own `selectionStart`/`selectionEnd`/`selectionDirection`/`setSelectionRange` (`text_control_selection.rs::set_selection_range_selects_the_given_characters`); `beforeinput` → mutation → `input` and `execCommand("insertText")` (`input_events.rs::an_edit_fires_beforeinput_then_input`, `contenteditable.rs::exec_insert_text_inserts_at_the_caret`) | A range selection inside a `contenteditable` and its sync with `getSelection()`; IME/composition; a `beforeinput` a handler can cancel; `execCommand` beyond `insertText` (no `bold`/`italic`/`insertParagraph`); `getBoundingClientRect`/`getClientRects` on a `Range` (stated as out of scope in `swiftforge-selection/src/lib.rs`), `<dialog>`, popover, `HTMLDialogElement` modal | 2, 8 |
| `fetch`, Web Storage with quota, `requestAnimationFrame`, timers, `URL`/`URLSearchParams`, `structuredClone`, `crypto.randomUUID`, `navigator` (`userAgent`, `onLine`, `sendBeacon`), `IntersectionObserver` and `ResizeObserver`, `navigator.permissions.query`, `navigator.clipboard` read/write behind a host prompt (`swiftforge-page/tests/permissions.rs::a_prompt_the_user_denies_reaches_the_page_as_an_error`, `swiftforge-webapi/tests/clipboard.rs::text_written_by_the_page_reads_back_from_the_host_clipboard`), and a prompt that reaches a renderer page, queued when it arrives before the shell registers a handler (`swiftforge-renderer/tests/ffi_remote.rs::a_prompt_from_a_renderer_page_reaches_the_shell_and_its_denial_returns`) | `IntersectionObserver` only for the viewport root, px `rootMargin` and the main document; no Web Animations API (`getAnimations` is absent); `navigator.share`, `navigator.credentials` and the device sensors are absent | 11, 12 |

### 3.6 Graphics, media and image formats

| Have (test) | Missing | Step |
|---|---|---|
| Canvas 2D with real pixels: rects, paths, arcs, clip, transforms, `drawImage`, `ImageData` (`canvas.rs::a_filled_rect_reaches_the_page_pixels`); text — `fillText`/`strokeText` paint the shaped run and `measureText` answers a real width (`canvas_text.rs::fill_text_paints_the_shaped_run_inside_the_box`, `measure_text_answers_the_shaped_width`); linear and radial gradients from their stops (`canvas_context.rs::a_linear_gradient_paints_its_start_colour_and_its_end_colour`, `a_stop_added_after_the_assignment_is_part_of_the_fill`); `toDataURL` answers a real PNG (`canvas_text.rs::to_data_url_returns_the_pixels_the_canvas_drew`); `createPattern` tiles a canvas, an `<img>` or an `ImageData`, with `repeat` and `no-repeat` exact (`canvas_context.rs::a_pattern_repeats_its_source_across_the_fill`, `a_no_repeat_pattern_paints_only_its_own_tile`, `a_pattern_reads_another_canvas_as_its_source`, `a_large_pattern_source_keeps_its_pixels_out_of_the_js_object`) | Glyph outlines (one block per advance), a radial gradient's inner radius, `repeat-x`/`repeat-y` tiling in both directions, and no `OffscreenCanvas`, `Path2D` or `ImageBitmap` | 1 done, rest open |
| **WebGL 1** from `getContext("webgl")`, run by the engine's own software rasterizer: a shader compiles and links, an attribute buffer decides where a vertex lands, a uniform or a literal decides its colour, `readPixels` reads the drawing buffer back, and the pixels reach the page (`swiftforge-webapi/tests/webgl.rs::a_shader_program_compiles_and_links`, `a_coloured_triangle_reaches_the_drawing_buffer`, `a_literal_fragment_colour_paints`, `a_vertex_shader_decides_where_its_vertex_lands`, `a_shader_outside_the_subset_fails_instead_of_painting_nothing`, `a_declared_attribute_without_a_buffer_is_an_error_and_paints_nothing`, `the_clear_colour_and_the_state_a_page_asks_for_come_back`; `swiftforge-page/tests/webgl.rs::a_webgl_triangle_reaches_the_page_pixels`, `a_webgl_clear_reaches_the_page_pixels`); a varying is interpolated across the triangle, an RGBA texture uploads and samples through `texture2D` with nearest or linear filtering, and the depth buffer tests and writes `z` (`swiftforge-webapi/tests/webgl_shading.rs::a_varying_is_interpolated_between_the_vertices`, `a_texture_reaches_the_fragment_shader`, `a_texture_source_is_read_from_an_image_data`, `a_nearer_triangle_wins_the_depth_test`, `clearing_the_depth_buffer_lets_the_far_triangle_paint_again`) | **WebGL 2** (`getContext("webgl2")` answers `null`) and **WebGPU**; no mipmaps (`texImage2D` at level 0 only), no stencil, no multi-sample anti-aliasing, no `getExtension`, and `drawElements` only with `UNSIGNED_SHORT`. A shader outside the subset fails `compileShader` with an info log instead of painting nothing | 10 |
| `swiftforge-gpu`, a Metal backend for the display list: a feasibility probe only, behind an off-by-default `metal` feature | It draws solid `FillRect` and refuses every other op, it is not wired into the shell, and it is not faster. It is **not** WebGPU (`swiftforge-gpu/src/lib.rs`) | 10 |
| Inline SVG painting, `viewBox`, `<img>` and `<svg>` as images | SVG filters, masks, markers, `SMIL` animation, `<use>` across documents, `<foreignObject>` rendering (the name tables exist in `swiftforge-page/src/interactive/svg.rs` for serialization; no paint path reads them) | 10 |
| PNG, JPEG, GIF, WebP, AVIF and SVG decode with a 64 MiB cache (`image_formats.rs::a_webp_image_decodes_to_its_pixels`, `an_avif_image_decodes_to_its_pixels`) | ICO, BMP, JPEG XL, `<picture>`/`srcset` selection, animated images (AVIF and WebP are stills here) | 10 |
| — | **`<video>`/`<audio>` with no test at all**: the element and its transport exist in `swiftforge-media` (a `play()` starts the virtual clock, `timeupdate` every 250 ms, `ended`, `MEDIA_ERR_*`), and `swiftforge-media-codec` decodes PCM `WAVE` and MJPEG `AVI`. Painting a frame is absent, and neither crate has a single `#[test]`, so rule 3 keeps this out of Have. Also absent: H.264, VP9, AV1, AAC and Opus, Media Source Extensions, Encrypted Media Extensions (DRM), picture-in-picture, `captureStream`, WebCodecs, Web Speech, Web MIDI | 10 |
| Web Audio's oscillator → gain → analyser graph, rendered at 44.1 kHz from the host's virtual clock, with a real spectrum out of an `AnalyserNode` (`webaudio.rs::an_oscillator_reaches_an_analyser_at_its_frequency`, `a_gain_at_zero_silences_the_analyser`); `decodeAudioData` decodes PCM `WAVE` and an `AudioBufferSourceNode` plays it through the same graph (`swiftforge-webaudio/src/bind.rs`, **code only, no test**) | No output device, so samples stop at the analysers; a mono mix; no scheduled automation ramps (`setValueAtTime` applies now and the ramp methods are missing); no `MediaElementSource`, panner or convolver | 10, 12 |

### 3.7 Network

| Have (test) | Missing | Step |
|---|---|---|
| HTTP/1.1, all common methods, redirects 301–308 with method rules, one 30 s deadline per chain, gzip, brotli and `zstd` (`ureq_responses.rs::a_307_and_a_302_after_a_put_keep_the_method_and_the_body`, `zstd.rs::a_zstd_body_is_decoded`, `a_body_that_claims_zstd_but_is_not_is_an_error`), range requests, TLS validation always on and a session that resumes (`tls_resumption.rs::a_second_connection_to_the_same_authority_resumes_the_tls_session`); HTTP/2 with ALPN `h2` offered first, one hop per request, the choice remembered per authority (`http2.rs::an_https_request_negotiates_http_2_by_alpn`); HTTP/3 over QUIC behind the **off-by-default** `http3` feature (`http3.rs::a_request_over_http_3_is_answered_on_quic`, `a_request_that_asks_for_http_3_goes_over_quic`; one request per connection, whole body, no pooling) | Server push, `h2` for a streaming body (streaming stays HTTP/1.1), ECH, HTTP/3 pooling and 0-RTT; OCSP/CRL, certificate transparency, client certificates, proxy, DoH | 4, 13 |
| Relative URLs, a failure report, and images that load **four at a time** through `ResourceScheduler` on the in-process path, with one navigation group cancelled when the page is replaced (`swiftforge-page/tests/subresources.rs::four_images_are_in_flight_at_once`, `a_navigation_cancels_the_pending_loads`, `a_group_cancelled_before_the_images_load_issues_no_request`). Stylesheets, scripts, the module graph and a script `fetch` still load one at a time, in document order, on both paths | **Parallel loads on the brokered path**: a Release build sends one blocking request at a time, and a slow one holds the browser's pump until it answers (ADR 0056, proposed). Priority hints, `preconnect`, `preload` beyond `rel=modulepreload`, cancelling a document fetch already inside the transport, speculative parse | 4, 13 |
| A disk cache per origin with `ETag`/`Last-Modified` revalidation and oldest-first eviction (`swiftforge-net/tests/disk_cache.rs::a_disk_entry_answers_a_request_after_a_restart`, `a_cached_entry_is_never_served_to_another_origin`, `the_cache_drops_the_oldest_entries_to_stay_under_its_limit`; `cache_revalidation.rs::a_304_answers_with_the_stored_body`; `swiftforge-page/tests/disk_cache.rs::a_second_navigation_reads_the_image_from_the_disk_cache`, `a_304_answers_the_second_navigation_with_the_stored_body`); cookies with all attributes, 4096-byte/count caps and partitioning (`cookies.rs::a_cookie_over_the_size_cap_is_rejected`, `swiftforge-net/tests/broker.rs::partitioned_cookies_are_scoped_to_the_top_level_site`); an HSTS store with its upgrade rules (`hsts.rs::a_plain_http_url_is_upgraded_after_the_header`, `a_subdomain_is_upgraded_too`, `a_pin_expires_and_max_age_zero_forgets_it`) applied by the transport itself, so the document, its subresources, `fetch`, a stream and a download upgrade a pinned host before the request leaves (`hsts_load_path.rs::a_plain_http_url_is_upgraded_on_the_load_path_after_the_header`; the store lives in the transport and its clones share it, so a pin holds for that load's redirects and subresources, while the shell builds a transport per load, so a new navigation starts empty); `windows-1252`/`iso-8859-1` decoding (`charset.rs::a_windows_1252_document_decodes_to_accented_text`, `a_document_labelled_iso_8859_1_reads_its_high_bytes`); a download that streams to a path with progress, and an SSE transport (`download.rs::a_download_writes_its_bytes_and_reports_progress`, `sse.rs::an_event_stream_delivers_three_events_in_order`) | HSTS that survives a navigation or a restart (the store is in memory and the shell builds one transport per load); full same-origin policy for the cache beyond per-origin keys; Private Network Access; multipart uploads; file pickers; a `WebSocket` binding (`swiftforge-net` has the RFC 6455 transport; no page object opens one); `WebTransport`; Background Fetch; an `EventSource` binding in `swiftforge-webapi` (the transport exists, the JS object does not) | 4, 13 |

### 3.8 Storage, workers and background work

| Have (test) | Missing | Step |
|---|---|---|
| `localStorage`/`sessionStorage` with a 5 MiB per-origin quota (`storage_quota.rs::a_write_past_the_quota_throws_and_changes_nothing`); **IndexedDB** (`swiftforge-indexeddb`, installed as the global): transactions, versions and `onupgradeneeded`, keys in order, cursors, indexes (`swiftforge-webapi/tests/indexed_db.rs::a_value_written_in_a_transaction_reads_back_in_a_later_transaction`, `a_value_survives_into_a_later_document_of_the_same_origin`, `another_origin_never_sees_the_store`, `upgrading_a_version_runs_onupgradeneeded_once_and_keeps_the_old_keys`, `records_come_back_in_key_order_and_a_cursor_walks_them`, `an_index_answers_by_its_own_key_path`); Cache Storage (`cache_storage.rs::a_put_entry_is_read_back_by_its_request`, `a_put_entry_is_never_served_to_another_origin`, `cache_storage_lists_matches_and_deletes_its_entries`); OPFS through `navigator.storage.getDirectory` (`opfs.rs::a_written_file_is_read_back_in_a_later_document`, `another_origin_never_sees_the_file`, `a_path_that_climbs_out_of_the_tree_is_refused`). Every store is behind the same per-origin budget, which a host sets with `SF_STORAGE_QUOTA_BYTES` (`swiftforge-origin/src/storage.rs::origin_limit_from_environment`); COOP/COEP make a document cross-origin isolated, and only then does it get `SharedArrayBuffer` (`swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`, `one_header_alone_is_not_isolation`) | File System Access (no picker exists), persistent-storage permission (`navigator.storage.persist`/`persisted`), a storage eviction policy, and a `clear_origin` the shell offers (the engine call exists in `swiftforge-origin/src/storage.rs`, with no host surface and no test) | 5, 11 |
| Service worker registration: one per origin, scope checked at a path boundary, `ready` and `controller` following the scope (`service_worker.rs::a_registration_is_read_back_for_its_origin`, `ready_settles_with_the_activated_registration`, `a_scope_outside_the_script_directory_is_refused`, `a_cross_origin_script_is_refused`, `an_activated_worker_controls_only_its_own_scope`). **The registry belongs to the browser process** (`swiftforge_origin::ServiceWorkerStore`, one store per browser, handed to each tab with `swiftforge_browser::Session::set_service_worker_store`), so a registration made by one tab controls a document another tab loads later, across two renderer processes: `swiftforge-webapi/tests/service_worker.rs::a_registration_made_in_one_tab_controls_a_later_document`, `swiftforge-renderer/tests/service_worker_tabs.rs::a_registration_made_in_one_tab_controls_a_later_document`. **The broker's half of D6 is in place**: a request inside an activated scope is offered to the worker that controls it before the network, and a request outside every scope never reaches a worker (`swiftforge-renderer/tests/service_worker_fetch.rs::a_controlled_request_is_answered_by_its_worker`, `a_request_outside_the_scope_reaches_the_network`). A worker that does not answer loses the request at 5 s: the network takes it, a console line names the URL, and the browser never waits on the worker (`a_worker_that_never_answers_gives_the_request_back_to_the_network`, `the_browser_does_not_wait_for_a_worker_that_never_answers`) | A worker script that is fetched and run, so no `fetch` interception (`respondWith`), no `postMessage`, no push, no Background Sync. A page with no host is refused | 11 |
| **Dedicated `Worker`**: `new Worker`, `postMessage` both ways, `onmessage`/`addEventListener`, `terminate`, a structured clone between the two realms and a same-origin script check (`swiftforge-webapi/tests/worker.rs::a_worker_posts_a_message_back_to_the_page`, `the_worker_runs_in_a_scope_of_its_own`, `a_worker_that_throws_reaches_the_page_as_an_error`, `a_worker_script_from_another_origin_is_refused`, `a_looping_worker_does_not_block_the_page`, `a_slow_worker_script_does_not_block_the_constructor`, `a_worker_can_import_another_script`, `a_timer_inside_a_worker_fires`, `a_worker_fetches_a_url`, `a_worker_fetch_follows_the_same_cors_policy_as_the_page`, `a_worker_fetch_obeys_the_page_connect_src`, `a_module_worker_imports_another_module`, `a_message_handler_that_throws_does_not_stop_the_worker`, `a_shared_buffer_is_shared_between_the_page_and_its_worker`) | A service worker (`respondWith`), a shared or nested worker, Worklets, a typed array over a shared buffer as a message, a worker's `fetch` with `AbortController`, streaming or the document's CSP beyond `connect-src`, and a host process per worker. A worker's `fetch` applies the page's own CORS, mixed-content and `connect-src` decisions. The realm runs on its own thread and fetches its script there; a module worker resolves its `import` over the worker's own transport, and an isolated document shares one `SharedArrayBuffer` with its worker (the message carries the allocation, not a copy) | 11 |

### 3.9 Device, real-time and system APIs

| Have (test) | Missing | Step |
|---|---|---|
| `navigator` basics, timers, `performance.now` (wall clock); a permission prompt the host answers (`sf_page_set_permission_handler`, `sf_page_resolve_permission`), one prompt per origin, the answer at the page's next task, a denial as that API's own error (`swiftforge-page/tests/permissions.rs::a_prompt_the_user_denies_reaches_the_page_as_an_error`) | WebRTC (peer connection, data channel, `getUserMedia`, `getDisplayMedia`), screen capture, WebTransport | 12 |
| Geolocation (`getCurrentPosition`, `watchPosition`) with the fix taken from the host, `new Notification` delivered once to the shell, `navigator.clipboard` read/write, `navigator.permissions.query` — each behind the prompt (`swiftforge-webapi/tests/geolocation.rs::a_granted_position_request_reports_the_host_position`, `notifications.rs::a_granted_notification_reaches_the_shell_once`) | Camera and microphone (`getUserMedia`), a continuous position source (`watchPosition` reports one fix and then stays quiet), the OS notification authorization at launch, `navigator.vibrate`, battery, network information | 7a, 12 |
| — | WebUSB, Web Serial, WebHID, Web Bluetooth, NFC, Ambient light/motion sensors, screen wake lock, WebAuthn/Credential Management, Payment Request, file pickers | 12 |
| Fullscreen: `element.requestFullscreen()`, `document.exitFullscreen()`, `document.fullscreenElement`, `fullscreenchange`, and `Escape` leaves it before a focused control sees the key (`swiftforge-page/tests/fullscreen.rs::an_element_enters_fullscreen_and_leaves_it_on_escape`, `a_script_can_leave_fullscreen_and_a_second_request_fires_one_change`) | The shell does not act on the state yet: it neither hides its chrome nor resizes the window, so the page's own state and event change and the screen does not. Also absent: pointer lock, drag and drop, `beforeunload` prompts, `window.print` (printing lives in `swiftforge-product`, not on the page) | 12 |

### 3.10 Security, privacy and policy

| Have (test) | Missing | Step |
|---|---|---|
| One renderer process per site, macOS seatbelt sandbox, crash page with reload, node/memory/CPU caps (`swiftforge-renderer/tests/sandbox.rs`) | Confinement on Linux and Windows (the non-macOS sandbox fails closed and says there is none yet) | 7a |
| Mixed-content block, CORS with preflight, CSP `script-src`/`img-src`/`style-src`/`connect-src`/`frame-*`, referrer policy, storage quotas, COOP/COEP isolation deciding `SharedArrayBuffer` (`swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`), HSTS at the store level and on every request the transport sends (`swiftforge-net/tests/hsts.rs`, `hsts_load_path.rs::a_plain_http_url_is_upgraded_on_the_load_path_after_the_header`) | Full same-origin policy, a per-frame `Permissions-Policy` (a prompt answers for the page's own origin only), CSP nonces/hashes/`'strict-dynamic'` (`swiftforge-page/src/csp.rs` says they are ignored), Trusted Types, CORP, Subresource Integrity (the attribute is reflected and never checked), Private Network Access, fuzzing, Safe Browsing lists | 7a, 12, 13, 15 |
| — | Third-party cookie policy, tracking protection, fingerprint resistance, private/incognito mode, per-site data clearing in the shell | 15 |

### 3.11 Accessibility, editing and input

| Have (test) | Missing | Step |
|---|---|---|
| Stable node handles, layout geometry, keyboard text entry into a focused control, `:focus`/`:focus-visible`/`:focus-within`; Tab/Shift-Tab walk the document's focusable elements in order and the engine paints a focus ring, unless the box already paints an authored `outline` (`focus_order.rs::tab_moves_focus_to_the_next_focusable_element`, `the_engine_ring_does_not_double_an_authored_outline`); a caret and a selected range paint where the document puts them (`caret.rs::the_caret_is_painted_where_the_document_says`, `a_selection_band_is_painted_between_its_end_points`); an accessibility tree with role, name, value, states and frame from layout, live regions announced, a hidden box not exposed, serialized as JSON with `exactFrame`, and each role mapped to its `NSAccessibility` tag by the shell (`swiftforge-page/tests/a11y.rs::a_button_exposes_its_role_its_name_and_its_frame`, `a_live_region_announces_its_change`, `the_tree_serializes_the_roles_the_names_and_the_frames`; `macos/SwiftForgeAppTests/AccessibilityTreeTests.swift::testAButtonNodeKeepsItsRoleAndName`) | `NSAccessibility`/VoiceOver driven by a test (the view exposes the tree as `AXWebArea` children, but nothing reads it back), full ARIA (no `aria-describedby`, `aria-owns`, `aria-activedescendant`), caret browsing, and `aria-checked`/`aria-expanded`/`pressed`/`selected`: `states_for` computes them, no test asserts them | 7b, 14 |
| Text control typing and form submission, `contenteditable` typing at a caret, caret and selection painting (tests above) | IME/composition, spellcheck, autocorrect, drag-and-drop of text, autofill, Enter as a paragraph inside `contenteditable`, a range selection inside it | 2, 14 |

### 3.12 Browser product and tooling

| Have | Missing | Step |
|---|---|---|
| Tabs, address bar, bookmarks, back/forward; page zoom (`swiftforge-product/tests/zoom.rs::a_zoomed_page_lays_out_at_the_new_viewport_width`), a dev-tools DOM snapshot in tree order (`swiftforge-product/tests/devtools.rs::the_dom_snapshot_lists_nodes_in_tree_order`), reader mode (`swiftforge-product/tests/reader_mode.rs::reader_mode_keeps_the_article_text_and_drops_the_menu`), find in page with the rectangle of every match in reading order and `next`/`previous` that wrap (`swiftforge-product/tests/find_in_page.rs::find_highlights_every_match_and_wraps`, `a_hidden_element_is_not_found`), print to PDF — one page or as many as the content needs, each run at the size the page gave it (`swiftforge-product/tests/print.rs::a_printed_page_becomes_a_pdf_with_its_heading_text`, `a_tall_page_prints_on_as_many_pages_as_its_content_needs`, `a_printed_run_keeps_the_size_the_page_gave_it`), a history store that lists a page once with its visit count and last visit (`macos/SwiftForgeAppTests/HistoryStoreTests.swift::testAHistoryListsAPageOnceWithItsLastVisit`), a find bar over the page (⌘F, ⌘G, ⇧⌘G) that draws the active match and scrolls it into view (`FindBarTests.swift::testTheHighlightIsFlippedIntoTheSurfaceAndFollowsTheScroll`, `testAMatchBelowTheViewportIsScrolledIntoView`), a download that saves a URL to a file with progress (`DownloadTests.swift::testTheBodyIsSavedToTheFileAndProgressIsReported`), history in a sheet (newest first, searchable by title and address) and downloads in a sheet (bytes received, failures shown as failures) (`HistoryViewTests.swift`, `DownloadsViewTests.swift`) | The rest of dev tools (console, network, debugger, performance, memory, application), print's own font family (Helvetica only) and characters outside Latin-1 (they print `?`), and a download that holds the engine while it runs; password manager, autofill; tab groups, session restore, omnibox suggestions, themes, Cast | 15 |
| — | Extensions (`chrome.*`/WebExtensions), profiles, sync, integrated PDF viewer (the `pdf` crate is print output only), translate, DevTools Protocol automation | 15 |

## 4. Proof that the direction holds

| Gate | Command | Today |
|---|---|---|
| Framework probes | `cargo test -p swiftforge-test-support --test compat` | listed capabilities pass; gaps in `compat.md` |
| Speedometer 3.1 | `cargo test -p swiftforge-bench --test speedometer_full` | 14 of 20 answer OK, 6 fail on their own page errors (2026-12-10, fifth run on `217c3fb`, 179.08 s); every line prints `tests=N/N`, or `N/?` for an unreadable declaration; no full score |
| Real application | `cargo test -p swiftforge-bench --test croissant_render` | Croissant renders 4 pages |
| JS conformance | `./scripts/run-test262.sh` | **23.5 %** (12 701/53 998, 2026-12-11, checkout `a0d14da6`), gaps listed |
| Web conformance | WPT subset (DOM, CSS, network) | not wired |
| JavaScript performance | dated run in `speedometer-run.md` | only the one-suite run exists |
| Stability | 20 real sites, documented | not run |
| Release fail-closed | `./scripts/smoke-release.sh` | passes |

A step is finished only when its row moved to **Have** with a named test and the
matching gate shows it. A skipped suite passes nothing.
