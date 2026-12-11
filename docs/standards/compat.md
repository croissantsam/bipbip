# M6 — Framework compatibility matrix

These are **engine-capability probes**, not the frameworks themselves. No
framework or browser engine is embedded in SwiftForge. Each capability is a real
workload executed through the same engine used for browsing
(`swiftforge-test-support/tests/compat.rs`). A capability "passes" only if the
script runs without error and yields a truthy result.

Beyond the probes, two real applications run unmodified through the engine:

- **Croissant** (React 19 + TanStack Start): home/contact/explore/stack render
  real content (see `STREAMING_HYDRATION_STATUS.md`,
  `swiftforge-bench/tests/croissant_render.rs`).
- **Speedometer 3.1**: the real `BenchmarkRunner` executes (run of 2026-12-10,
  fourth run on `a09a073`, `cargo test -p swiftforge-bench --test speedometer_full`,
  177.18 s). **14 of the 20 non-disabled suites answer OK and 6 fail**, each
  with its own page error as the reason: `React-Redux`, `Editor-CodeMirror`,
  `Editor-TipTap`, `Charts-observable-plot`, `React-Stockcharts-SVG` and
  `Perf-Dashboard`. The editor suites never build an editor and their click
  listeners throw, so a suite now counts as OK only when the runner finished, no
  uncaught console error was recorded and no fewer steps were recorded than the
  suite declares (`swiftforge-bench/src/reporting.rs::suite_verdict`); every result line
  prints `tests=N/N`, or `tests=N/?` when the declaration could not be read. No
  full score is claimed: the official score needs 20 of 20
  (`docs/performance/speedometer-run.md`, 2026-12-10 fourth run).

## Capability matrix (tested against the current engine)

| Capability | Used by | Status |
|---|---|---|
| createElement + appendChild | all | ✅ |
| textContent get/set | all | ✅ |
| setAttribute / getAttribute | all | ✅ |
| classList add/remove/contains | all | ✅ |
| Object property assign (spread pattern) | React/Vue | ✅ |
| Array build via loop + push/join | all | ✅ |
| Closures for state | all | ✅ |
| addEventListener registration + bubbling | all | ✅ |
| Function-as-component (returns node) | React/Preact | ✅ |
| Promise.then render | Vue/React effects | ✅ |
| async/await over timers/rAF | frameworks, harness | ⚠️ pumps the event loop until settlement |
| JSON.stringify state | all | ✅ |
| Template literals | Lit/Svelte | ✅ |
| `typeof` operator | all | ✅ |
| String.prototype.indexOf | all | ✅ |
| `querySelector` / `querySelectorAll` (type, class, id, attributes, descendant, child, sibling) | all | ✅ |
| `getElementById`, `matches`, `closest` | all | ✅ |
| `innerHTML` / `outerHTML` | all | ✅ |
| Shadow DOM (`attachShadow`, `shadowRoot`, template content) | Web Components / Lit | ✅ |
| Custom Elements (`customElements.define`, upgrade, `connectedCallback`) | Web Components / Lit | ✅ |
| `requestAnimationFrame` + cancellation | animation loops | ✅ |
| Frame pacing (display link) | smooth animation, no wasted frames | ✅ | One `CVDisplayLink` per window (`macos/Shell/FrameClock.swift`); the page answers `sf_page_frame_due(page, now_ms)` with an animation, a queued `requestAnimationFrame`, or a timer due since the last tick, and a tick that arrives during a frame is dropped, not queued (`swiftforge-page/tests/frame_due.rs::a_page_with_no_animation_and_no_timer_reports_no_frame_due`, `a_hidden_page_is_not_due_until_its_timers_fire`, `macos/SwiftForgeAppTests/FrameClockTests.swift::testASecondTickIsDroppedWhileAFrameRuns`; ADR 0055 D1). A link that fails to start is not silent: the status line shows "Frame clock stopped: …" with the `CVReturn` code (`FrameClockTests.swift::testAFailedDisplayLinkIsReportedAndDoesNotClaimToRun`). A hidden page is told once through `sf_page_set_visible` and keeps its timers, at one pass a second. A thread held by a long script loses the ticks it missed, not the frames: one frame runs when it comes free, its animation-frame callbacks run once, and the timer clock moves at most 250 ms (`swiftforge-page/tests/frame_due.rs::a_long_script_then_three_ticks_run_one_frame`, `the_animation_clock_never_advances_more_than_250_ms_in_one_frame`). The `SF_SMOKE` report names `clock`, `ticks` and `frames`: on an animated page it showed 59 ticks and 57 frames in one second, and 60 ticks and 0 frames on an idle page (2026-12-11). The inter-tick interval is measured at 60 Hz and 120 Hz: worst p95 is 1.22 periods and no beat swallowed a tick (`swiftforge-bench/tests/frame_pacing.rs`, dated run in `docs/performance/frame-pacing.md`). **Gap:** no pacing histogram recorded yet, and a renderer-process page keeps the pre-D1 pace |
| ES modules + dynamic `import()` | modern bundles | ✅ |
| `Reflect` (`get`, `set`, `has`, `ownKeys`, `deleteProperty`, `apply`, `construct`, `defineProperty`) | Vue 3 / TanStack Query internals | ✅ real, each method over the engine's own member access (see `js.md`) |
| `Proxy` (`get`, `set`, `has`, `deleteProperty`, `ownKeys`, `apply`, `construct`) | Vue 3 reactivity, TanStack Query | ✅ real traps, with a trap-less operation forwarded to the target (see `js.md`) |
| `Symbol`, `WeakMap`, `WeakSet` | React, misc | ✅ Symbols real; `WeakMap`/`WeakSet` store real entries with identity keys (held strongly — no observable GC; see `js.md`) |
| `fetch` + `Headers`/`Response` | apps, RPC | ✅ |
| `WebSocket` (`new WebSocket`, `send`, `onmessage`, `close`) | chat, live dashboards, collaborative apps | ✅ a page opens a socket, sends text and reads the answer in its own `message` handler (`swiftforge-webapi/tests/websocket.rs::a_sent_message_comes_back_through_the_socket`); a URL that is not `ws:`/`wss:` is a `SyntaxError` (`a_url_that_is_not_a_socket_throws_a_syntax_error`). The handshake sends the document's `Origin`, `connect-src` and mixed content are checked before the connect, and a thread of the socket's own dials, handshakes and queues messages for the page's pump, so the constructor returns at once (`a_blocked_handshake_does_not_block_the_page`: a server that stays silent for 500 ms does not hold the page). Limits: text only (no `Blob`/`ArrayBuffer` send, a binary message arrives as a string), a `send()` before the handshake is queued, and there is no auto-reconnect or proxy |
| `Worker` (dedicated: `new Worker`, `postMessage`, `onmessage`, `terminate`) | work outside the page's scope, parsers, encoders | ⚠️ a real second realm: its own `Interpreter`, globals and `postMessage`, a structured clone between the realms, a same-origin script check, and an `error` event when the script throws (`swiftforge-webapi/tests/worker.rs::a_worker_posts_a_message_back_to_the_page`, `the_worker_runs_in_a_scope_of_its_own`, `a_worker_that_throws_reaches_the_page_as_an_error`, `a_worker_script_from_another_origin_is_refused`). The realm runs on its own thread, so a worker that loops does not block the page (`a_looping_worker_does_not_block_the_page`), and the script is fetched on that thread, so a slow server does not hold the constructor (`a_slow_worker_script_does_not_block_the_constructor`). `importScripts` runs an imported script in the same realm (`a_worker_can_import_another_script`), and `setTimeout`/`setInterval` fire on the worker's own clock (`a_timer_inside_a_worker_fires`). Limits: the worker script and its imports use the engine's own transport, not the page's injected fetcher; no module or shared worker, no Worklets, no `SharedArrayBuffer` transfer, no `fetch` inside a worker, no process of its own (a fault in native code takes the page with it), at most 32 workers per document |
| `navigator.serviceWorker` (registration, scope, `controller`) | offline-first apps, background sync | ⚠️ the registry lives in the browser process (`swiftforge_origin::ServiceWorkerStore`), one store per browser, and a page reaches it through the host its process installs (`swiftforge_webapi::service_worker::ServiceWorkerHost`); a registration made in one tab controls a document another tab loads later (`swiftforge-webapi/tests/service_worker.rs::a_registration_made_in_one_tab_controls_a_later_document`, and end to end across two renderer processes `swiftforge-renderer/tests/service_worker_tabs.rs::a_registration_made_in_one_tab_controls_a_later_document`). The broker offers a controlled request to its worker before the network and falls back to the network when no worker answers (`swiftforge-renderer/tests/service_worker_fetch.rs::a_controlled_request_is_answered_by_its_worker`, `a_request_outside_the_scope_reaches_the_network`). Limits: a page with no host is refused; no worker script is fetched or run, so no `respondWith`, no `postMessage`, no push and no Background Sync |
| Fullscreen (`requestFullscreen`, `exitFullscreen`, `fullscreenElement`, `Escape`) | video players, slide decks, games | ⚠️ the engine records the element, fires `fullscreenchange` once per transition and lets `Escape` leave it before a focused control sees the key (`swiftforge-page/tests/fullscreen.rs::an_element_enters_fullscreen_and_leaves_it_on_escape`, `a_script_can_leave_fullscreen_and_a_second_request_fires_one_change`). The shell does not act on the state yet, so the window is not resized and the chrome stays; `:fullscreen` in CSS is not matched |
| `localStorage` / `sessionStorage` (quota) | apps | ✅ |
| WebP and AVIF image decode | photo sites, modern image formats | ✅ straight RGBA8 from the `image` crate for WebP and from `avif-decode` for an AVIF still (`swiftforge-render/tests/image_formats.rs::a_webp_image_decodes_to_its_pixels`, `an_avif_image_decodes_to_its_pixels`). Limits: stills only, so no animated AVIF or WebP, and no `<picture>`/`srcset` selection |
| HTTP/2 for a page request | modern servers | ✅ the handshake offers `h2` then `http/1.1`, a server that picks `h2` is answered by the `h2` client, and the choice is remembered per authority (`swiftforge-net/tests/http2.rs::an_https_request_negotiates_http_2_by_alpn`). Limits: no server push, one connection is kept per authority and a later `GET`/`HEAD`/`OPTIONS` reuses it (`swiftforge-net/tests/http2.rs::two_requests_to_one_authority_share_a_connection`), and a streaming body (`open`, SSE, downloads) stays on HTTP/1.1 |
| `navigator.serviceWorker` register / `ready` / `controller` | PWAs, offline apps | ⚠️ the registration, its scope (a path boundary, refused as a `TypeError` outside the script's directory, a `SecurityError` across origins) and its state are real and per origin, and `controller` follows the scope (`swiftforge-webapi/tests/service_worker.rs::a_registration_is_read_back_for_its_origin`, `ready_settles_with_the_activated_registration`, `a_scope_outside_the_script_directory_is_refused`, `a_cross_origin_script_is_refused`, `an_activated_worker_controls_only_its_own_scope`). No worker script is fetched or run, so nothing can `respondWith` a fetch and `postMessage` is absent: a registration is not offline support |
| Cache Storage (`caches.open`, `put`, `match`, `delete`, `keys`) | PWAs | ✅ entries are per origin and behind the storage quota (`swiftforge-webapi/tests/cache_storage.rs::a_put_entry_is_read_back_by_its_request`, `a_put_entry_is_never_served_to_another_origin`, `cache_storage_lists_matches_and_deletes_its_entries`, `a_write_past_the_quota_is_refused_and_changes_nothing`, `an_opaque_origin_gets_no_cache_storage`) |
| Origin Private File System (`navigator.storage.getDirectory`, `getFileHandle`, `createWritable`) | editors, file-backed apps | ✅ a file written in one document reads back in a later one, per origin, behind the quota (`swiftforge-webapi/tests/opfs.rs::a_written_file_is_read_back_in_a_later_document`, `another_origin_never_sees_the_file`, `a_path_that_climbs_out_of_the_tree_is_refused`, `a_write_past_the_quota_is_refused_and_changes_nothing`, `an_opaque_origin_gets_no_files`) |
| Web Audio (`AudioContext`, oscillator, gain, `AnalyserNode`) | audio visualisers, music apps | ⚠️ the graph renders at 44.1 kHz from the host's virtual clock, so an analyser answers the spectrum of what its inputs produced (`swiftforge-webapi/tests/webaudio.rs::an_oscillator_reaches_an_analyser_at_its_frequency`, `a_gain_at_zero_silences_the_analyser`). No output device (a renderer cannot open one, ADR 0010), a mono mix, no scheduled automation ramps, and no `AudioBufferSourceNode`, `decodeAudioData` or media-element source |
| MutationObserver | frameworks | ✅ |
| `navigator.permissions.query`, and a prompt the host answers (`sf_page_set_permission_handler` / `sf_page_resolve_permission`) | every device API | ✅ one prompt per origin, the answer arrives at the page's next task, a denial is that API's own error (`swiftforge-page/tests/permissions.rs::a_prompt_the_user_denies_reaches_the_page_as_an_error`, `a_deferred_answer_reaches_the_page_at_the_next_frame`, `the_origin_answer_is_remembered_so_the_page_is_asked_once`) |
| `navigator.geolocation.getCurrentPosition` / `watchPosition` | maps, delivery apps | ✅ real path; the fix is the host's to supply, and the shell sends none yet, so a granted request answers `POSITION_UNAVAILABLE` rather than a made-up position (`swiftforge-webapi/tests/geolocation.rs::a_granted_position_request_reports_the_host_position`, `a_denied_position_request_reports_permission_denied_and_no_fix`). `watchPosition` reports one fix and then stays quiet |
| `new Notification` | mail, chat | ✅ delivered to the shell once, after the prompt (`swiftforge-webapi/tests/notifications.rs::a_granted_notification_reaches_the_shell_once`). For an in-process page; a renderer page's granted notification is not forwarded yet |
| A permission prompt for a real (out-of-process) page | every device API | ✅ the renderer asks over `NeedPermission` with a request id, the browser queues a prompt raised before the shell registers a handler, and `sf_page_resolve_permission` sends the answer back — a denial reaches the page's own error callback (`swiftforge-renderer/tests/ffi_remote.rs::a_prompt_from_a_renderer_page_reaches_the_shell_and_its_denial_returns`) |
| COOP/COEP cross-origin isolation | shared memory in a PWA | ✅ `Cross-Origin-Opener-Policy: same-origin` plus `Cross-Origin-Embedder-Policy: require-corp` make `crossOriginIsolated` true, and only then does the page get `SharedArrayBuffer` (`swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`); one header alone is not isolation (`one_header_alone_is_not_isolation`) |
| `navigator.clipboard.readText` / `writeText` | copy buttons | ✅ behind the same prompt; the text is the host clipboard's (`swiftforge-webapi/tests/clipboard.rs::text_written_by_the_page_reads_back_from_the_host_clipboard`) |
| Accessibility tree: role, name, value, states, live-region politeness, frame | screen readers, VoiceOver | ✅ built from the live document and its layout geometry; a `display: none` box is not exposed, an inline box folded into a paragraph reports its ancestor's frame with `exact_frame == false` (`swiftforge-page/tests/a11y.rs::a_button_exposes_its_role_its_name_and_its_frame`, `a_live_region_announces_its_change`); `AccessibilityTree::to_json` serializes the same nodes (`a11y.rs::the_tree_serializes_the_roles_the_names_and_the_frames`) and the shell maps each role to its `NSAccessibility` tag (`macos/SwiftForgeAppTests/AccessibilityTreeTests.swift::testAButtonNodeKeepsItsRoleAndName`); `sf_page_accessibility_json` hands the tree to the shell, which exposes it as `NSAccessibilityElement` children under an `AXWebArea` (`macos/Shell/PageSurfaceView.swift`). Gap: no test drives VoiceOver itself and Tab focus order is absent; the exposed frames follow the scroll (`macos/SwiftForgeAppTests/AccessibilityTreeTests.swift::testTheFrameFollowsTheScrollOffset`) |
| Page zoom | shell | ✅ re-lays out at the effective viewport width and clamps at 5x (`swiftforge-product/tests/zoom.rs::a_zoomed_page_lays_out_at_the_new_viewport_width`) |
| Reader mode | shell | ✅ article text kept, menu dropped, no view for a page with no article (`swiftforge-product/tests/reader_mode.rs::reader_mode_keeps_the_article_text_and_drops_the_menu`) |
| `Range` / `Selection` (`createRange`, `getSelection`) | text extraction, copy handlers | ✅ real boundary points over the DOM, text between them in document order (`swiftforge-webapi/tests/selection.rs`; the family itself is `swiftforge-selection`, ADR 0051; see `js.md`). No rects, no editing |
| Caret in a text control, `contenteditable` | editors | ⚠️ a click places a caret in a text control or a `contenteditable` host, a key inserts and deletes at it, and the caret and a selected range paint (`swiftforge-webapi/tests/contenteditable.rs::typing_into_a_contenteditable_inserts_a_character_at_the_caret`, `swiftforge-page/tests/caret.rs::the_caret_is_painted_where_the_document_says`). Limits: no IME/composition, no range selection inside the host, no paragraph on Enter, and `execCommand` serves `insertText` only |
| `Canvas` 2D (`getContext("2d")`, `fillRect`/`strokeRect`/`clearRect`, paths with `moveTo`/`lineTo`/`quadraticCurveTo`/`bezierCurveTo`/`arc`/`ellipse`/`rect`/`closePath`, `fill`/`stroke`/`clip`, `save`/`restore`, translate/scale/rotate, `drawImage`, `getImageData`/`putImageData`/`createImageData`) | charts, drawing, games | ✅ real pixels, drawn by the element's own context and painted inside its box (`swiftforge-page/tests/canvas.rs::a_filled_rect_reaches_the_page_pixels`, `draw_image_copies_the_source_pixels`, `swiftforge-webapi/tests/canvas_context.rs::get_context_2d_returns_a_context_and_an_unknown_type_returns_null`, `a_drawn_rect_reads_back_through_get_image_data`, `a_stroked_rect_paints_its_outline_and_not_its_inside`, `clear_rect_erases_what_was_drawn`, `a_filled_path_covers_its_polygon`, `a_stroked_path_paints_its_segments`, `a_closed_path_strokes_its_outline`, `arc_and_ellipse_draw_curves`, `save_and_restore_put_the_style_back`, `translate_scale_and_rotate_move_the_drawing`, `clip_keeps_the_next_fill_inside_the_path`, `put_image_data_replaces_the_pixels_and_create_image_data_is_blank`, `draw_image_three_arguments_use_the_source_size`, `draw_image_nine_arguments_crop_the_source`). `fillText`/`strokeText` paint the shaped run and `measureText` answers a real width (`swiftforge-page/tests/canvas_text.rs::fill_text_paints_the_shaped_run_inside_the_box`, `measure_text_answers_the_shaped_width`); a linear or radial gradient paints from its stops, and a stop added after `fillStyle` was assigned still applies (`swiftforge-webapi/tests/canvas_context.rs::a_linear_gradient_paints_its_start_colour_and_its_end_colour`, `a_radial_gradient_is_bright_at_its_centre_and_dark_past_its_radius`, `a_stop_added_after_the_assignment_is_part_of_the_fill`); `toDataURL` answers a real PNG (`canvas_text.rs::to_data_url_returns_the_pixels_the_canvas_drew`). `createPattern` tiles a canvas, an `<img>` or an `ImageData` across a fill and a stroke, with `repeat` and `no-repeat` exact (`canvas_context.rs::a_pattern_repeats_its_source_across_the_fill`, `a_no_repeat_pattern_paints_only_its_own_tile`, `a_pattern_reads_another_canvas_as_its_source`, `a_large_pattern_source_keeps_its_pixels_out_of_the_js_object`). Limits: no glyph outlines (one block per advance, as page text), a radial gradient's inner radius is ignored, `repeat-x`/`repeat-y` tile in both directions, no `OffscreenCanvas`, `Path2D` or `ImageBitmap`, `lineCap`/`lineJoin`/dashes are accepted but not painted, and a side above 4096 px is clamped |
| WebGL | 3D, GPU charts | ⚠️ `getContext("webgl")` answers a real WebGL 1 context drawn by the engine's own software rasterizer: shaders compile and link, an attribute buffer decides where a vertex lands, a uniform or a literal decides its colour, and `readPixels` reads it back (`swiftforge-webapi/tests/webgl.rs::a_shader_program_compiles_and_links`, `a_coloured_triangle_reaches_the_drawing_buffer`, `a_vertex_shader_decides_where_its_vertex_lands`, `a_shader_outside_the_subset_fails_instead_of_painting_nothing`, `a_declared_attribute_without_a_buffer_is_an_error_and_paints_nothing`); the pixels reach the page (`swiftforge-page/tests/webgl.rs::a_webgl_triangle_reaches_the_page_pixels`, `a_webgl_clear_reaches_the_page_pixels`). Varyings are interpolated across the triangle, an RGBA texture uploads from a typed array or a source and samples through `texture2D` with nearest or linear filtering, and a real depth buffer answers the eight comparisons with `DEPTH_TEST`, `depthFunc`, `depthMask` and `clear(DEPTH_BUFFER_BIT)` (`swiftforge-webapi/tests/webgl_shading.rs::a_varying_is_interpolated_between_the_vertices`, `a_texture_reaches_the_fragment_shader`, `a_texture_source_is_read_from_an_image_data`, `a_nearer_triangle_wins_the_depth_test`, `clearing_the_depth_buffer_lets_the_far_triangle_paint_again`). Limits: no mipmaps, no stencil, no multi-sample anti-aliasing, no `getExtension`, `drawElements` only with `UNSIGNED_SHORT`, and a shader outside the subset fails `compileShader` with an info log. WebGL 2 answers `null` (`swiftforge-webapi/tests/canvas_context.rs`); WebGPU is absent (`swiftforge-gpu` is a Metal probe for the display list, not WebGPU) |
| `IntersectionObserver` / `ResizeObserver` | lazy-load, responsive | ✅ real geometry from the frame the host painted (`WebContext::set_layout_snapshot`, published by `InteractivePage` after each render and scroll), entries only on change, unchanged frames skipped (39–45 ns per idle flush, 42 ns on the last run; measure: `swiftforge-bench/tests/google.rs`). Limits: viewport root, px `rootMargin`, main document only (see `js.md`) |

## Documented gaps (required by some frameworks, not yet implemented)

| Gap | Blocks |
|---|---|
| A range selection inside `contenteditable`, IME/composition, Enter as a paragraph, `execCommand('bold'/'italic'/'insertParagraph')` | editors (CodeMirror, TipTap) beyond plain typing |
| WebGL 2 and WebGPU (WebGL 1 works, without mipmaps, stencil or anti-aliasing) | 3D libraries, GPU-driven chart engines |
| `Intl` beyond the `en`/`fr`/`ja` tables the engine carries, and a real tz database (the zone table applies today's rules to every year; `Date`'s own local time stays UTC) | localized dates/numbers, some UI libraries |
| Tracing/generational GC (only a cycle collector exists) | long-running pages, tab stability |
| VoiceOver: the tree reaches the shell through `sf_page_accessibility_json` and its frames follow the scroll, but nothing drives VoiceOver in a test and Tab focus order is absent | any screen-reader use |
| WebRTC, `getUserMedia`, camera and microphone | video calls, camera and mic apps, video sites |
| No continuous position source (`watchPosition` stops after one fix) and no OS notification authorization at launch | turn-by-turn, live location, real banners |
| A granted notification on a renderer page is not forwarded to the shell (the renderer's host leaves `deliver_notification` at its default) | notifications from a real (out-of-process) page |
| A service worker cannot intercept a request: no worker script is fetched or run, so there is no `respondWith` | offline-first apps, push notifications, background sync |
| Web Audio reaches its analysers but no output device, and it cannot decode a buffer | any app that plays a sound |
| CSS transitions | animated UI (`z-index`/stacking works; see `css.md`) |
| `object-fit`, `filter`, `backdrop-filter` | image/video layouts, modern design systems |

## Per-framework notes

- **React 19 / TanStack Start**: the real Croissant app renders; the remaining
  known issue is the client-side `/` → `/en` redirect re-render using stale
  matches (`STREAMING_HYDRATION_STATUS.md`).
- **Preact / React-Redux**: bundles still hit parser/DOM gaps (documented by the
  Speedometer runner per suite).
- **Vue**: Options API patterns work; Composition API reactivity has real
  `Proxy` traps now (no `Proxy.revocable`, no `defineProperty`/prototype traps).
- **Svelte / Lit**: template + DOM building works; custom elements and shadow
  DOM are implemented, so Lit suites are no longer blocked on the DOM layer.
- **jQuery**: bundles load against a minimal stub; a full selector engine and
  the jQuery API surface are not provided.
- **Web Components**: TodoMVC-WebComponents completes (7.2 s on the 2026-12-10
  run); its items live in shadow roots and the lookup that used to answer empty
  now finds them.

## Reproducing

```sh
cargo test -p swiftforge-test-support --test compat -- --nocapture
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture   # needs /tmp/speedo
```

The probe test prints `[PASS]/[FAIL]` per capability and fails if any regress.
The Speedometer tests skip with a notice when the official mirror is absent.
Compatibility claims are limited to what these tests verify; gaps are explicit.
