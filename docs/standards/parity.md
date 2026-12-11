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

## 1. Where we are, in numbers (estimate, not a measurement)

| Axis | Estimate | Basis |
|---|---|---|
| Shows a real page (simple site) | ~70 % | HTML + CSS + JS + layout + paint + fetch work |
| Runs a modern framework app | ~50 % | Croissant (React 19) renders; 14 of 20 Speedometer suites answer OK and 6 fail on page errors their own code raises (2026-12-10, fourth run), and the chart suites are far slower than Chrome |
| Chrome's **feature** surface | ~15 % | whole API families in sections 3.7–3.13 are absent |
| Chrome's **product** surface (extensions, tools, sync) | ~5 % | a dev-tools DOM snapshot, page zoom and reader mode exist; no extensions, no console/network/debugger panels, no history or downloads view, no sync, no PDF viewer, no print |
| Chrome's speed | no comparison | one suite scores 4.79 units; no full score is claimed |

Approximations for direction only. `AGENTS.md` rule 2 forbids a number that a
run did not produce.

## 2. Checklist — every Chrome area has a row here

| Chrome area | Section |
|---|---|
| HTML/XHTML parsing, DOM | 3.1, 3.6 |
| CSS, cascade, layout, animation | 3.2, 3.3 |
| Text, fonts, i18n | 3.4, 3.14 |
| JavaScript engine, WebAssembly | 3.5, 3.9 |
| 2D canvas, WebGL, WebGPU, SVG, images | 3.7 |
| Video, audio, codecs, DRM, WebAudio | 3.7 |
| HTTP, cache, cookies, DNS, transport | 3.8 |
| Storage, workers, service worker, background | 3.10 |
| WebRTC, camera, geolocation, notifications, device APIs | 3.11 |
| Same-origin policy, permissions, CSP, privacy | 3.12 |
| Accessibility, editing, IME | 3.13 |
| Extensions, dev tools, sync, PDF, print, translate, autofill | 3.14 |

## 3. Area by area

### 3.1 Document parsing

| Have (test) | Missing | Step |
|---|---|---|
| Elements, nesting, attributes, text, comments, void elements, implied `html`/`head`/`body`, rawtext, SVG self-closing, `<template>` content (`a_self_closing_tag_closes_only_foreign_content`) | Foster parenting, adoption agency, full namespace rules, streaming/incremental parse, complete character references, `application/xhtml+xml`, fragment parsing | 8 |

### 3.2 CSS

| Have (test) | Missing | Step |
|---|---|---|
| Selectors: type/class/id, `*`, `>`, `+`, `~`, all five attribute operators, `:not()`, `:is()`, `:where()`, `:has()`, `:nth-child`, `:focus`, `:hover` (`selectors_full.rs::has_checks_descendants_and_children`) | `:visited`, `:scope`, `:target` not driven by the URL, `::first-line`, `::first-letter`, `::selection`, `::marker`, `::placeholder`, view transitions | 8 |
| At-rules: `@media` (width, height, orientation, colour scheme, reduced motion), `@keyframes`, `@supports`, `@layer`, CSS nesting (`at_rules.rs::supports_applies_a_condition_the_engine_meets`) | `@font-face`, `@container`, `@scope`, `@property`, `@starting-style`, `@page`, `prefers-contrast`, `forced-colors` | 3, 8 |
| Boxes: block, inline, `inline-block`, flex, grid, table, all `position` values, `z-index`, `overflow: hidden` (`position.rs::a_fixed_box_offsets_from_the_viewport_not_the_containing_block`); `overflow: auto`/`scroll` makes a real scroll container that scrolls its own clipped content while the page does not move, with the offset clamped and a click landing on what is on screen (`scroll_containers.rs::a_short_box_scrolls_only_its_own_overflow`, `the_offset_stops_at_the_boxs_own_extent`, `a_click_after_a_scroll_lands_on_what_is_on_screen`); logical properties in a horizontal writing mode (`logical_properties.rs::inline_size_becomes_width_in_a_horizontal_writing_mode`, `margin_inline_start_becomes_the_left_margin`, `a_vertical_writing_mode_puts_inline_size_on_the_height`) | `float`, scroll snap, overscroll, multi-column, grid template areas/rows/`minmax()`/subgrid, bidi and vertical lines (both need the text shaper), `inset-block` in a vertical mode, anchor positioning; the shell does not route wheel or `scrollTop` into a container yet | 3, 8 |
| Paint: gradients, borders, `box-shadow`, `outline`, `transform` translate/scale/rotate, `z-index` stacking (`stacking.rs::z_index_paints_a_positioned_box_above_a_later_sibling`) | `transition`, `filter`, `backdrop-filter`, blend modes, masks, `clip-path` shapes, `text-shadow`, 3D transforms, scroll-driven animation, `content-visibility` | 3, 8 |
| Flexbox: row/column, wrap, grow/shrink/basis, every `justify-content` and `align-*` value, gap longhands, `order` (`justify_content.rs::space_evenly_gives_every_gap_the_same_size`) | `*-reverse` paints in normal order; no baseline alignment; no vertical-alignment model | 8 |
| Grid and tables: explicit `fr` columns, `span`, gap longhands, auto-placement; tables with `colspan`/`rowspan`, `border-collapse` (`tables.rs::a_colspan_cell_covers_its_columns`) | Template areas, explicit rows, `minmax()`, `grid-column` start line, subgrid | 8 |

### 3.3 Text and fonts

| Have (test) | Missing | Step |
|---|---|---|
| Platform text metrics (CoreText), `font-family`/`size`/`weight`/`style`, `line-height`, `text-align`, underline, letter/word spacing, `white-space`, `overflow-wrap`, `text-overflow: ellipsis` (`text_overflow.rs::an_ellipsis_replaces_the_text_that_does_not_fit`) | `@font-face` web fonts, emoji fallback, `font-variant`/`small-caps`/OpenType features, `text-indent`, hyphenation, correct `rem` against the real root size, and `text-transform`: it is named in the cascade's inherited-property list (`swiftforge-css/src/cascade.rs`) but no layout code applies it, so the text keeps its authored case | 3, 14 |
| Latin text flow with real shaping | Bidi, `writing-mode`, vertical text, complex-script shaping, `Intl` beyond `en`/`fr`, IANA time zones | 14 |

### 3.4 JavaScript engine

| Have (test) | Missing | Step |
|---|---|---|
| Classes with `extends`/`super`, closures, hoisting, destructuring, generators, `with`, direct and indirect `eval`, modules and `import()`, optional chaining; a bytecode tier for the pure computational subset, all-or-nothing per program, with the tree walker as oracle (`tests/bytecode.rs::the_bytecode_vm_agrees_with_the_tree_walker_on_the_corpus`, `an_error_in_bytecode_carries_the_same_position_as_in_the_tree_walker`) | Bytecode as `run`'s own path (the subset excludes every call and member access), an explicit traced frame (today a flat slot vector), then a second JIT tier with deoptimisation; no `test262` run | 6a, 9 |
| `Map`/`Set`, `WeakMap`/`WeakSet`, `Symbol`, `Proxy` (7 traps), `Reflect` (8 methods), typed arrays, `ArrayBuffer`, `DataView`, `RegExp` with groups and lookaround (`js.rs::proxy_traps_get_set_has_delete_ownkeys_apply_construct`) | `BigInt`, `WeakRef`, `FinalizationRegistry`, real weak semantics, `import` maps, `Intl` CLDR data and time zones | 9, 14 |
| Reference counting plus a bounded cycle collector, 0.8–1.0 ms per pass at 1 M live containers (`gc.rs::the_five_cycle_shapes_are_reclaimed`) | Tracing/generational/incremental GC, write barriers, `SharedArrayBuffer`/`Atomics`, `WebAssembly` | 9, 10 |

### 3.5 DOM and Web APIs

| Have (test) | Missing | Step |
|---|---|---|
| `querySelector`, `getElementById`, `matches`, `closest`, `innerHTML`, `classList`, `setAttribute`, `getBoundingClientRect` on an element, events with bubbling, Shadow DOM, custom elements, `MutationObserver`, `Range`/`Selection` (`selection.rs::a_range_measures_the_text_between_its_points`) | `contenteditable`, `selectionStart`, caret, `beforeinput`/`input`, `execCommand`, `getBoundingClientRect`/`getClientRects` on a `Range`, `<dialog>`, popover, `HTMLDialogElement` modal | 2, 8 |
| `fetch`, Web Storage with quota, `requestAnimationFrame`, timers, `URL`/`URLSearchParams`, `structuredClone`, `crypto.randomUUID`, `navigator` (`userAgent`, `onLine`, `sendBeacon`), `IntersectionObserver` and `ResizeObserver`, `navigator.permissions.query`, `navigator.clipboard` read/write behind a host prompt (`swiftforge-page/tests/permissions.rs::a_prompt_the_user_denies_reaches_the_page_as_an_error`, `swiftforge-webapi/tests/clipboard.rs::text_written_by_the_page_reads_back_from_the_host_clipboard`) | `IntersectionObserver` only for the viewport root, px `rootMargin` and the main document; no Web Animations API (`getAnimations` is absent); `navigator.share`, `navigator.credentials`, `navigator.vibrate` and the device sensors are absent; the prompt path now reaches a renderer page too, and a prompt raised before the shell registers a handler is queued rather than dropped (`swiftforge-renderer/tests/ffi_remote.rs::a_prompt_from_a_renderer_page_reaches_the_shell_and_its_denial_returns`) | 11, 12 |

### 3.6 Graphics, media and image formats

| Have (test) | Missing | Step |
|---|---|---|
| Canvas 2D with real pixels: rects, paths, arcs, clip, transforms, `drawImage`, `ImageData`; `getContext("webgl")` answers `null` as a browser does (`canvas.rs::a_filled_rect_reaches_the_page_pixels`); text — `fillText`/`strokeText` paint the shaped run and `measureText` answers a real width (`canvas_text.rs::fill_text_paints_the_shaped_run_inside_the_box`, `measure_text_answers_the_shaped_width`); linear and radial gradients from their stops (`canvas_context.rs::a_linear_gradient_paints_its_start_colour_and_its_end_colour`, `a_stop_added_after_the_assignment_is_part_of_the_fill`); `toDataURL` answers a real PNG (`canvas_text.rs::to_data_url_returns_the_pixels_the_canvas_drew`) | Glyph outlines (one block per advance), `createPattern`, a radial gradient's inner radius, and no `OffscreenCanvas`, `Path2D` or `ImageBitmap` | 1 done, rest open |
| Inline SVG painting, `viewBox`, `<img>` and `<svg>` as images | SVG filters, masks, markers, `SMIL` animation, `<use>` across documents, `<foreignObject>` rendering | 10 |
| PNG, JPEG, GIF, WebP, AVIF and SVG decode with a 64 MiB cache (`image_formats.rs::a_webp_image_decodes_to_its_pixels`, `an_avif_image_decodes_to_its_pixels`) | ICO, BMP, JPEG XL, `<picture>`/`srcset` selection, animated images (AVIF and WebP are stills here) | 10 |
| — | **WebGL, WebGL2, WebGPU**; 3D libraries, GPU charts, maps, games | 10 |
| — | **`<video>`/`<audio>`**, media codecs (H.264, VP9, AV1, AAC, Opus), Media Source Extensions, Encrypted Media Extensions (DRM), picture-in-picture, `captureStream` | 10 |
| Web Audio's oscillator → gain → analyser graph, rendered at 44.1 kHz from the host's virtual clock, with a real spectrum out of an `AnalyserNode` (`webaudio.rs::an_oscillator_reaches_an_analyser_at_its_frequency`, `a_gain_at_zero_silences_the_analyser`) | No output device and no decoded audio: no `AudioBufferSourceNode`, `decodeAudioData`, media-element source, panner or convolver, no scheduled automation ramps, mono mix; **WebCodecs**, Web Speech (recognition and synthesis), Web MIDI | 10, 12 |

### 3.7 Network

| Have (test) | Missing | Step |
|---|---|---|
| HTTP/1.1, all common methods, redirects 301–308 with method rules, one 30 s deadline per chain, gzip and brotli, range requests, TLS validation always on (`ureq_responses.rs::a_307_and_a_302_after_a_put_keep_the_method_and_the_body`); HTTP/2 with ALPN `h2` offered first, one hop per request, the choice remembered per authority (`http2.rs::an_https_request_negotiates_http_2_by_alpn`) | **HTTP/3 (QUIC)**, server push, `h2` for a streaming body, `zstd`, TLS session resumption, ECH | 4, 13 |
| Relative URLs, a failure report, and images that load **four at a time** through `ResourceScheduler` on the in-process path, with one navigation group cancelled when the page is replaced (`swiftforge-page/tests/subresources.rs::four_images_are_in_flight_at_once`, `a_navigation_cancels_the_pending_loads`, `a_group_cancelled_before_the_images_load_issues_no_request`). Stylesheets, scripts, the module graph and a script `fetch` still load one at a time, in document order, on both paths | **Parallel loads on the brokered path**: a Release build sends one blocking request at a time, and a slow one holds the browser's pump until it answers (ADR 0056, proposed). Also priority hints, `preload`/`preconnect`, cancelling a document fetch already inside the transport, speculative parse | 4, 13 |
| `Cache-Control: max-age` in memory; cookies with all attributes and 4096-byte/count caps (`cookies.rs::a_cookie_over_the_size_cap_is_rejected`) | Disk cache with `ETag`/`Last-Modified` revalidation, partitioned cookies (CHIPS), HSTS, OCSP/CRL, certificate transparency, client certificates, proxy, DoH | 4, 13 |
| UTF-8 decode | `windows-1252`, `iso-8859-1`, other charsets | 4 |
| — | Downloads, multipart uploads, file pickers, SSE, WebSocket, WebTransport, Background Fetch | 11, 12, 13 |

### 3.8 Storage, workers and background work

| Have (test) | Missing | Step |
|---|---|---|
| `localStorage`/`sessionStorage` with a 5 MiB per-origin quota (`storage_quota.rs::a_write_past_the_quota_throws_and_changes_nothing`); Cache Storage (`cache_storage.rs::a_put_entry_is_read_back_by_its_request`, `a_put_entry_is_never_served_to_another_origin`, `cache_storage_lists_matches_and_deletes_its_entries`); OPFS through `navigator.storage.getDirectory` (`opfs.rs::a_written_file_is_read_back_in_a_later_document`, `another_origin_never_sees_the_file`, `a_path_that_climbs_out_of_the_tree_is_refused`). Every store is behind the same per-origin budget, which a host sets with `SF_STORAGE_QUOTA_BYTES` (`swiftforge-origin/src/storage.rs::origin_limit_from_environment`); COOP/COEP make a document cross-origin isolated, and only then does it get `SharedArrayBuffer` (`swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`, `one_header_alone_is_not_isolation`) | `IndexedDB`, File System Access, persistent-storage permission, storage eviction policy | 5, 11 |
| Service worker registration: one per origin, scope checked at a path boundary, `ready` and `controller` following the scope (`service_worker.rs::a_registration_is_read_back_for_its_origin`, `ready_settles_with_the_activated_registration`, `a_scope_outside_the_script_directory_is_refused`, `a_cross_origin_script_is_refused`, `an_activated_worker_controls_only_its_own_scope`) | A worker script that is fetched and run, so no `fetch` interception (`respondWith`), no `postMessage`, no push, no Background Sync | 11 |
| — | **Web Workers** (dedicated, shared, module), Worklets, shared memory with COOP/COEP | 11 |

### 3.9 Device, real-time and system APIs

| Have (test) | Missing | Step |
|---|---|---|
| `navigator` basics, timers, `performance.now` (wall clock); a permission prompt the host answers (`sf_page_set_permission_handler`, `sf_page_resolve_permission`), one prompt per origin, the answer at the page's next task, a denial as that API's own error (`swiftforge-page/tests/permissions.rs::a_prompt_the_user_denies_reaches_the_page_as_an_error`) | WebRTC (peer connection, data channel, `getUserMedia`, `getDisplayMedia`), screen capture, WebTransport | 12 |
| Geolocation (`getCurrentPosition`, `watchPosition`) with the fix taken from the host, `new Notification` delivered once to the shell, `navigator.clipboard` read/write, `navigator.permissions.query` — each behind the prompt (`swiftforge-webapi/tests/geolocation.rs::a_granted_position_request_reports_the_host_position`, `notifications.rs::a_granted_notification_reaches_the_shell_once`) | Camera and microphone (`getUserMedia`), a continuous position source (`watchPosition` reports one fix), the OS notification authorization at launch, `navigator.vibrate`, battery, network information | 7a, 12 |
| — | WebUSB, Web Serial, WebHID, Web Bluetooth, NFC, Ambient light/motion sensors, screen wake lock, WebAuthn/Credential Management, Payment Request, file pickers | 12 |
| — | Fullscreen (the plan's test is not written: leaving it on Escape needs the key path in `swiftforge-page/src/interactive.rs`), pointer lock, drag and drop, `beforeunload` prompts, `window.print` | 12 |

### 3.10 Security, privacy and policy

| Have (test) | Missing | Step |
|---|---|---|
| One renderer process per site, macOS seatbelt sandbox, crash page with reload, node/memory/CPU caps (`swiftforge-renderer/tests/sandbox.rs`) | Confinement on Linux and Windows | 7a |
| Mixed-content block, CORS with preflight, CSP `script-src`/`img-src`/`style-src`/`connect-src`/`frame-*`, referrer policy, storage quotas, COOP/COEP isolation deciding `SharedArrayBuffer` (`swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`) | Full same-origin policy, a per-frame `Permissions-Policy` (a prompt answers for the page's own origin only), CSP nonces/hashes/`'strict-dynamic'`, Trusted Types, CORP, Subresource Integrity, HSTS, Private Network Access, fuzzing, Safe Browsing lists | 7a, 12, 13, 15 |
| — | Third-party cookie policy, tracking protection, fingerprint resistance, private/incognito mode, per-site data clearing | 15 |

### 3.11 Accessibility, editing and input

| Have (test) | Missing | Step |
|---|---|---|
| Stable node handles, layout geometry, keyboard text entry into a focused control, `:focus`/`:focus-visible`/`:focus-within`; an accessibility tree with role, name, value, states and frame from layout, live regions announced, a hidden box not exposed, serialized as JSON with `exactFrame`, and each role mapped to its `NSAccessibility` tag by the shell (`swiftforge-page/tests/a11y.rs::a_button_exposes_its_role_its_name_and_its_frame`, `a_live_region_announces_its_change`, `the_tree_serializes_the_roles_the_names_and_the_frames`; `macos/SwiftForgeAppTests/AccessibilityTreeTests.swift::testAButtonNodeKeepsItsRoleAndName`) | `NSAccessibility`/VoiceOver driven by a test (the view exposes the tree as `AXWebArea` children, but nothing reads it back), Tab focus order and focus ring, full ARIA (no `aria-describedby`, `aria-owns`, `aria-activedescendant`), caret browsing, `aria-checked`/`aria-expanded` and the other states asserted by a test | 7b, 14 |
| Text control typing and form submission | `contenteditable`, caret and selection painting, IME/composition, spellcheck, autocorrect, drag-and-drop of text, autofill | 2, 14 |

### 3.12 Browser product and tooling

| Have | Missing | Step |
|---|---|---|
| Tabs, address bar, bookmarks, back/forward; page zoom (`swiftforge-product/tests/zoom.rs::a_zoomed_page_lays_out_at_the_new_viewport_width`), a dev-tools DOM snapshot in tree order (`swiftforge-product/tests/devtools.rs::the_dom_snapshot_lists_nodes_in_tree_order`), reader mode (`swiftforge-product/tests/reader_mode.rs::reader_mode_keeps_the_article_text_and_drops_the_menu`), find in page with the rectangle of every match in reading order and `next`/`previous` that wrap (`swiftforge-product/tests/find_in_page.rs::find_highlights_every_match_and_wraps`, `a_hidden_element_is_not_found`), print to a one-page PDF with the page's text (`swiftforge-product/tests/print.rs::a_printed_page_becomes_a_pdf_with_its_heading_text`), a history store that lists a page once with its visit count and last visit (`macos/SwiftForgeAppTests/HistoryStoreTests.swift::testAHistoryListsAPageOnceWithItsLastVisit`), a find bar over the page (⌘F, ⌘G, ⇧⌘G) that draws the active match and scrolls it into view (`macos/SwiftForgeAppTests/FindBarTests.swift::testTheHighlightIsFlippedIntoTheSurfaceAndFollowsTheScroll`, `testAMatchBelowTheViewportIsScrolledIntoView`), a download that saves a URL to a file with progress (`DownloadTests.swift::testTheBodyIsSavedToTheFileAndProgressIsReported`), history in a sheet (newest first, searchable by title and address) and downloads in a sheet (bytes received, failures shown as failures) (`HistoryViewTests.swift`, `DownloadsViewTests.swift`), and print of a document taller than the screen box across as many pages as it needs, each run at the size the page gave it (`swiftforge-product/tests/print.rs::a_tall_page_prints_on_as_many_pages_as_its_content_needs`, `a_printed_run_keeps_the_size_the_page_gave_it`) | The rest of dev tools (console, network, debugger, performance, memory, application), print's own font family (Helvetica only) and characters outside Latin-1 (they print `?`), and a download that holds the engine while it runs; password manager, autofill; the shell is split into `BrowserViewController` + `+Chrome` + `+Input`, so a new view attaches to the window controller | 7c, 15 |
| — | Extensions (`chrome.*`/WebExtensions), profiles, sync, integrated PDF viewer, printing, translate, tab groups, session restore, omnibox suggestions, themes, Cast, DevTools Protocol automation | 15 |

## 4. Proof that the direction holds

| Gate | Command | Today |
|---|---|---|
| Framework probes | `cargo test -p swiftforge-test-support --test compat` | listed capabilities pass; gaps in `compat.md` |
| Speedometer 3.1 | `cargo test -p swiftforge-bench --test speedometer_full` | 14 of 20 answer OK, 6 fail on their own page errors (2026-12-10, fifth run on `217c3fb`, 179.08 s); every line prints `tests=N/N`, or `N/?` for an unreadable declaration; no full score |
| Real application | `cargo test -p swiftforge-bench --test croissant_render` | Croissant renders 4 pages |
| JS conformance | `test262` | not wired |
| Web conformance | WPT subset (DOM, CSS, network) | not wired |
| JavaScript performance | dated run in `speedometer-run.md` | only the one-suite run exists |
| Stability | 20 real sites, documented | not run |
| Release fail-closed | `./scripts/smoke-release.sh` | passes |

A step is finished only when its row moved to **Have** with a named test and the
matching gate shows it. A skipped suite passes nothing.
