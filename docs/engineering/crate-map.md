# Repository map

Where code lives, and which family each crate owns. `AGENTS.md` rule 7 says a
crate holds one family; the row for a crate names it in one line.

| Path | What lives there |
| --- | --- |
| `swiftforge-js` | Tree-walking interpreter, value model, builtins, modules, the collector's edge list and root set, profiler and the bytecode tier. No front end (that is `swiftforge-js-syntax`) and no WebAssembly (that is `swiftforge-wasm`, installed by the host, ADR 0047). The pure formatting behind the built-ins (Intl, Date arithmetic, zones, codecs) is `swiftforge-js-intl` (ADR 0072) and the collector is `swiftforge-js-gc` (ADR 0074). Start at `rust/crates/swiftforge-js/src/runtime.rs`. |
| `swiftforge-js-syntax` | The JavaScript front end: lexer, AST and recursive-descent parser. Reads source, answers a `Program`, holds no value and no host; `swiftforge-js` depends on it (ADR 0053). |
| `swiftforge-js-regex` | The JavaScript RegExp engine: pattern compile, backtracking match, captures and lookaround. A leaf with no dependency; `swiftforge-js` depends on it (ADR 0053). |
| `swiftforge-js-bigint` | Arbitrary-precision integers: limbs, addition, Knuth division, powers, two's-complement bit operations, `asIntN`/`asUintN` and radix text. A leaf with no dependency; `swiftforge-js` owns the `Value` variant and the operator rules and depends on it (ADR 0067). |
| `swiftforge-js-intl` | The pure formatting behind the JavaScript built-ins: the civil calendar, the IANA zone table, percent and base64 codecs, collation, and number and date formatting. A leaf with no dependency; `swiftforge-js` owns the `Value` plumbing and depends on it (ADR 0072). Its modules are private and its surface is one list at the crate root. |
| `swiftforge-js-gc` | The cycle collector: the registry, the bounded trial-deletion pass, the prune, the knobs and the allocation accounting, behind a `GcNode`/`GcCell` contract that names no `Value` and no interpreter. A leaf with no dependency; `swiftforge-js` implements the contract and keeps the root set (ADR 0074). |
| `swiftforge-js-text` | UTF-16 text semantics and radix text: `length` in code units, the unit at an index, slices by units and the ASCII cache, plus `Number.prototype.toString(radix)`. A leaf with no dependency; `swiftforge-js` keeps the `Value` half of its string helpers and depends on it (ADR 0075). |
| `swiftforge-wasm` | WebAssembly decoder, instantiator and interpreter. A host module of the engine, not a second runtime: `swiftforge-wasm/src/lib.rs` installs the global into an `Interpreter`. |
| `swiftforge-webapi` | The page host: it turns the names a page uses into calls on the crates below, and owns no web API of its own. The `window` and `document` globals, the DOM bindings, events, timers, the event loop, frames and forms. Start at `rust/crates/swiftforge-webapi/src/context.rs` and `rust/crates/swiftforge-webapi/src/dom/`. It still carries five families that the row does not name — the worker, the service worker, the WebSocket object, the WebGPU binding and the observers — They put it over the crate cap; ADR 0075 moved its binding tests out, ADR 0071 is the ordered queue that moves the families out, and its move 5 (the device APIs) is done. |
| `swiftforge-host-tests` | The page host's binding tests: each file installs one family through `WebContext` and reads back what a page sees. A test that needs the host cannot live in the crate of the family it covers, so it lives here; the crate has no code of its own (ADR 0075). |
| `swiftforge-editing` | The edit model of a text control and a `contenteditable` host: a control's own UTF-16 selection, a host's anchor/focus carets, an IME composition, and the `beforeinput` → mutation → `input` order. It reads a document and nothing else, so it depends on `swiftforge-dom` alone, and the host and the page name the crate directly (ADR 0071). |
| `swiftforge-device` | The device APIs a page asks the browser for: `navigator.permissions` with its prompts and the answers an origin remembers, `Notification`, `navigator.geolocation`, `navigator.clipboard`, the Fullscreen API, the document's side of picture-in-picture, and the `display-capture` prompt `getDisplayMedia` raises (ADR 0080). Nothing here reaches a device: each request is a prompt the host answers or a record the host reads. It takes the origin, the permission state, the element in fullscreen, the timer queue, the clock, the node wrapper and the event dispatch from the host through its own `Host` trait (ADR 0071); `swiftforge-webapi` implements it in `src/device_host.rs`. |
| `swiftforge-webgpu` | WebGPU: the object model a page's code names (a `Device` that numbers buffers, pipelines, textures, views, encoders, passes and command buffers), the WGSL subset with the info log that says why a shader is outside it, and the paint into a drawing buffer through the canvas rasterizer. A page reaches it through `navigator.gpu` and `getContext("webgpu")`, which the binding in `swiftforge-webapi/src/webgpu.rs` installs. |
| `swiftforge-canvas` | HTML canvas 2D and WebGL 1: the surface registry, the JS context objects, paths, text, gradients and the software triangle fill. `rust/crates/swiftforge-canvas/src/lib.rs` holds the surface and the `NodeAccess` contract. |
| `swiftforge-indexeddb` | The `indexedDB` binding: factory, databases, object stores, indexes, cursors and requests. It takes the origin and a later task from the host through its own `Host` trait (ADR 0048); `swiftforge-webapi` implements it in `src/indexed_db_host.rs`. |
| `swiftforge-opfs` | `navigator.storage` and the origin private file system: directory/file handles, writables, `estimate`. Takes the origin through its own `Host` trait (ADR 0052). |
| `swiftforge-cache-storage` | `window.caches` and `Cache`: `open`, `put`, `match`, `keys`, `delete`, and the response objects. Takes the origin, the document URL and a resolved URL through its own `Host` trait (ADR 0052). |
| `swiftforge-webaudio` | Web Audio: `AudioContext`, the oscillator → gain → analyser graph, `AudioBuffer`, `AudioParam`. Takes the document clock and the output device through its own `Host` trait (ADR 0051, ADR 0078); each rendered quantum's destination mix is handed to the sink, and the page's frame pump calls `pump()` to render every live context. |
| `swiftforge-audio-out` | Audio output: the `Sink` contract and the macOS AudioQueue device (an OS service under rule 1, ADR 0078). It takes mono `f32` frames at the rate it opened with, answers counters, and returns an error on a build or machine without the service. `swiftforge-webaudio` depends on it; the browser process opens the sink. |
| `swiftforge-web-animations` | Web Animations: the keyframes, the timing (`duration`, `delay`, `iterations`, `fill`, `easing`), the play state and the playhead behind `element.animate()` and `getAnimations()`, sampled once per frame into the cascade (ADR 0081). It names no document, no interpreter and no host: `swiftforge-webapi` reads the page's objects into its model, and `swiftforge-page` hands its values to `swiftforge-css` before the cascade. |
| `swiftforge-media` | `<video>` and `<audio>`: element state, transport, `MEDIA_ERR_*`, `canPlayType`, the picture at the playhead (`frame_at`), the page's picture-in-picture request state with its events, and the bytes a `MediaSource` holds (its `media_source` module reads one whole appended file, ADR 0069). Takes the clock, a later task, a fetch and an event dispatch through its own `Host` trait (ADR 0051); decodes an MP4's video track through `swiftforge-video-decode`. A page's read of the picture (`captureStream`, `drawImage`, a frame callback) marks the element, and the host that paints it lends the frame to the element, so a confined renderer answers what is on screen (ADR 0077). |
| `swiftforge-selection` | `Range` and `Selection`: boundary points, the text between them, one selection per document. Takes the documents, the node wrappers and the selection cache through its own `Host` trait (ADR 0051). |
| `swiftforge-eme` | Encrypted Media Extensions: the ClearKey key system (`requestMediaKeySystemAccess`, `MediaKeys`, `MediaKeySession`), its init-data and license readers, and the AES-128-CTR sample decryptor. Only `org.w3.clearkey`, and a `<video>` does not consume the keys yet (ADR 0079). `swiftforge-webapi` installs it on `navigator`. |
| `swiftforge-media-codec` | The containers: PCM `WAVE` and MJPEG `AVI`, decoded whole in Rust, and the ISO base media (`.mp4`) and WebM/Matroska (EBML) demuxers that name a video track, its samples and its codec configuration record. A leaf crate, shared by `swiftforge-webaudio`, `swiftforge-media` and `swiftforge-video-decode`. |
| `swiftforge-capture` | `captureStream()`: the `MediaStream` and `MediaStreamTrack` objects a `<video>` hands out, and a `MediaStreamTrackProcessor` whose reader answers the element's picture as a WebCodecs `VideoFrame`, and `stop()` releases the track, its stream entry and its listeners (ADR 0073). The stream `getDisplayMedia` answers is built here too, from the host's screen source (ADR 0080). It takes the pictures through a closure the host supplies, so it names no document, clock or decoder; the element plays a stream through `srcObject` with a closure over `first_track_frame`, so `swiftforge-media` does not depend on this crate. |
| `swiftforge-webcodecs` | WebCodecs: `VideoDecoder`, `EncodedVideoChunk` and `VideoFrame` as page objects over the platform decoder (ADR 0070). It owns the codec-string and configuration-record reading a `VideoDecoderConfig` needs, and keeps the decoded pictures a page holds until `close()`. It takes nothing from the host: no clock, no fetch, no event dispatch. |
| `swiftforge-video-decode` | Video decoding through the platform decoder: H.264, HEVC, VP9 and AV1 via macOS VideoToolbox (an OS service, ADR 0061), answering straight RGBA frames. Takes a `VideoTrack` from `swiftforge-media-codec`; VP8 has no VideoToolbox decoder and is refused by name, and on a target without the decoder the crate refuses by name. |
| `swiftforge-dom` | Arena DOM, node handles, attributes. |
| `swiftforge-html` | Tokenizer and tree builder. |
| `swiftforge-css` | Tokenizer/parser, selectors, cascade, media, keyframes. |
| `swiftforge-layout` | Block/inline/flex/grid/table layout, text wrapping. Start at `rust/crates/swiftforge-layout/src/tree.rs`. |
| `swiftforge-text` | Shaping/measurement abstraction; platform metrics via ADR 0011. It also draws a frame's text runs into an RGBA frame for a caller that has no shell (`draw_runs`, CoreText and CoreGraphics): the WPT reftest harness needs the glyphs the shell would draw, because the engine's own rasterizer paints boxes only. |
| `swiftforge-display` | Display list (paint order, stacking, clips). |
| `swiftforge-render` | Software RGBA rasterizer, image cache. |
| `swiftforge-gpu` | A Metal backend for the display list: a feasibility probe behind an off-by-default `metal` feature. It draws a solid `FillRect` and refuses every other op, it is not wired into the shell, it is not faster, and it is not WebGPU. `rust/crates/swiftforge-gpu/src/lib.rs` holds the `Backend` seam the software renderer already satisfies. |
| `swiftforge-page` | End-to-end pipeline, interaction, scrolling, navigation. `rust/crates/swiftforge-page/src/interactive.rs` is the main loop; its methods live in `src/interactive/` (policy, scripts, events, frames, paint, images, svg). |
| `swiftforge-a11y` | The accessibility tree: roles, names, values, states, live regions and frames, built from a document and its layout. Takes the document, its size and the CSP inline-style flag through its own `PageSource` trait, which `swiftforge-page` implements and re-exports; its tests run from `swiftforge-page/tests/a11y.rs` (ADR 0044, update 2026-12-11). |
| `swiftforge-product` | Browser product features built on the page API, not on the pipeline: `zoom`, `find` (find in page), `print` (PDF), `reader`, `devtools` (DOM snapshot). Depends on `swiftforge-page`; nothing in the pipeline may depend on it (ADR 0044). |
| `swiftforge-net` | `Fetcher` trait, `MockFetcher`, `UreqFetcher`, the request broker and scheduler, cookies, disk cache and revalidation, HSTS, CSP, charset/encoding, and the transports: HTTP/1.1, HTTP/2 (feature `http2`), HTTP/3 over QUIC (feature `http3`) and WebSocket over `ws`/`wss` (feature `websocket`, on by default). |
| `swiftforge-origin` | Origin/site identity and normalization, and the state keyed by it, because every one of its rules is an origin rule: Cache Storage and the origin private file system, partitioned by `Origin::key` (`storage`), one service worker registration per origin and its scope (`service_worker`), and COOP/COEP (`isolation`). It hands out no global; the binding layer decides what the page sees (ADR 0010). |
| `swiftforge-core` | Browser/Page lifecycle. |
| `swiftforge-ffi` | C ABI (`sf_*`), C header, status codes. |
| `swiftforge-ipc` | Browser ↔ renderer protocol, framing, transports. |
| `swiftforge-browser` | Renderer session: spawn, frames, crash detection, limits. |
| `swiftforge-renderer` | The renderer process binary. |
| `swiftforge-worker-host` | A service worker's realm in a process of its own: the host protocol and the binary (ADR 0058, D2). |
| `swiftforge-oracle` | Differential raster oracle (tiny-skia). |
| `swiftforge-bench` | Microbenchmarks, Speedometer harness, real-site probes. |
| `swiftforge-wpt` | The Web Platform Tests reftest harness: which files of a checkout are reftests, the `rel="match"`/`rel="mismatch"` links they declare, a `Fetcher` that serves the checkout to the engine, and the pixel comparison with the tolerance a test declares in its own `<meta name="fuzzy">`. It adds nothing to a page: both documents go through `swiftforge-page`'s navigation and frame paint. `scripts/run-wpt.sh` starts one `wpt_reftest` process per file and writes the dated score. Start at `rust/crates/swiftforge-wpt/src/run.rs`. |
| `swiftforge-test-support` | Shared capability probes. |
| `macos/Shell` | SwiftUI chrome over an AppKit page surface (ADR 0060): windows, tabs, menus, bookmarks store, engine bridge. |
| `macos/SwiftForgeAppTests` | Swift unit tests. |
| `scripts/` | Build, run, fetch fixtures, release smoke. |
| `fixtures/` | Static HTML/CSS/JS inputs for tests. |
| `docs/` | Architecture, ADRs, standards matrices, security, plans, performance. See `docs/README.md`. |

**A conformance harness is its own crate.** `swiftforge-wpt` was added on
2026-12-12 for the CSS reftest score: a harness is not the page pipeline, and
`swiftforge-page` is over the crate cap, so the harness names the pipeline from
outside it and adds no lines to it. Its 12 tests run against fixture reftests in
`fixtures/wpt/reftest/`, so a broken verdict path fails a test rather than
affecting a score.

**The ADR 0047 debt is paid.** Web Audio, media elements and selection left
`swiftforge-webapi` the way canvas, IndexedDB, OPFS and Cache Storage did: the
family declares the few facts it needs as a trait, the bindings implement it,
and the dependency edge points one way (ADR 0051). Keep it that way. A new web
API family gets its own crate from the start; if it needs something from the
host state, it declares that as a trait method instead of taking the object.

**The test files are inside the one-file limit again.** On 2026-12-11 the three
that were over it were split by responsibility, with every test name kept:
`swiftforge-js/tests/js.rs` became `tests/{language,object_model,regexp,builtins,documented_limits,proxy_and_reflect,classes_and_errors,strings_and_encoding}.rs`,
and `swiftforge-renderer/tests/{process,ffi_remote}.rs` became
`tests/process_*.rs` and `tests/ffi_remote_*.rs` with a `*_support/mod.rs` each.
The shared JS test host lives in `swiftforge-js/tests/support/mod.rs`.

**Known debt, named here rather than hidden.** `swiftforge-js` is still over
the crate cap after the front-end, formatting, collector and text moves:
ADR 0053 records the residual and the moves that pay it, and ADR 0072,
ADR 0074 and ADR 0075 moved three more families out, so no other crate takes on
lines to work around it.
`swiftforge-webapi` was over the crate cap as well: its row above names the one
family it keeps and the six it still holds. It is inside the cap again since
ADR 0075 moved its binding tests to `swiftforge-host-tests`, and ADR 0071
records the queue that moves the families out. The limits themselves are written
only in `docs/engineering/rust-guidelines.md`.

Tests live in each crate's `tests/` directory as integration tests; unit tests
sit next to the code with `#[cfg(test)]`.
