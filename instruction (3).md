# SwiftForge — Build a Mac-Native Browser Engine from Scratch

## Mission

Build **SwiftForge**, an independent browser engine and macOS browser designed for Apple Silicon, with Speedometer 3.1 as a primary performance target.

The project must not embed, link, wrap, or depend on an existing full browser engine:

- No WebKit or WKWebView
- No Chromium, Blink, CEF, Electron, or Chrome
- No Gecko or Servo as an embedded engine
- No other complete browser engine

Use **Rust** for the engine, **Swift/AppKit** for the native macOS browser shell, and **Metal** for GPU rendering. Platform APIs and focused libraries may be used for OS services (TLS, networking, font shaping, GPU access, codecs) as long as they are not browser engines and their use is documented.

The project is ambitious and multi-year in scope. Prioritize a functioning, testable engine, correctness, instrumentation, and incremental delivery over premature benchmark optimization or feature claims.

---

## 1. Goals

### Primary goals
1. Create an independent browser engine that can progressively render and interact with real websites.
2. Optimize for Apple Silicon and macOS.
3. Build a JavaScript runtime and DOM integration capable of running modern web application workloads.
4. Develop CSS parsing, style resolution, layout, painting, and compositing incrementally.
5. Run Speedometer 3.1 transparently and reproducibly as compatibility improves.
6. Keep the engine independently testable, including headless mode.
7. Build a polished native Swift browser UI without placing engine logic in the UI layer.

### Non-goals for initial releases
- Full web standards compliance
- Windows/Linux support
- Browser extensions
- Multi-process site isolation at the first milestone
- Complete accessibility support at the first milestone (but design for it)
- Full WebRTC, DRM, or complex media support
- Achieving a Speedometer score before meaningful compatibility exists

### Performance philosophy
Do not optimize by faking benchmark results, skipping workload execution, returning synthetic data, intercepting benchmark scripts, or special-casing Speedometer. The benchmark must run as a real web application through the same engine code used for ordinary browsing.

---

## 2. Architecture

```text
SwiftForge macOS App (Swift / AppKit)
  ├── Window management
  ├── Tabs and navigation UI
  ├── Native menus, shortcuts, preferences
  ├── Downloads and user-facing controls
  └── Engine bridge
          │ C ABI / opaque handles
          ▼
SwiftForge Engine (Rust)
  ├── Browser core / Page / Frame
  ├── Resource loading and networking
  ├── HTML tokenizer and parser
  ├── DOM and mutation APIs
  ├── JavaScript runtime and Web APIs
  ├── CSS tokenizer, parser, cascade and styles
  ├── Layout and text measurement
  ├── Display list and damage tracking
  ├── Raster / compositor integration
  ├── Event loop and task queues
  └── Diagnostics, tracing and benchmark harness
          │
          ▼
Metal Rendering Backend (Metal; initially bridged from Swift if useful)
  ├── GPU resources
  ├── Render pipelines
  ├── Texture and image handling
  ├── Layer/compositing
  └── Presentation
```

### Layering rules
- The Swift UI must not implement DOM, CSS, layout, JavaScript, or page behavior.
- Rust must not depend on browser UI state.
- Define a stable, narrow C-compatible interface between Swift and Rust.
- Prefer opaque handles and serialized/typed event messages to exposing Rust internal structs.
- Keep renderer and engine testable without a GUI.
- Do not let the benchmark harness bypass normal page lifecycle or engine code.

---

## 3. Technology choices

### Rust engine
Use stable Rust initially. Evaluate nightly only for a justified, documented capability.

Candidate tools and libraries (evaluate; do not add dependencies indiscriminately):
- Cargo workspaces
- `bindgen` or manually maintained C headers for bridge generation where appropriate
- `cbindgen` for C API headers
- `tracing` and structured tracing
- `criterion` for microbenchmarks
- `proptest` for property-based tests
- `serde` for internal diagnostics/configuration, not DOM hot-path representation
- `url` for URL parsing
- `rustls` or OS networking/TLS APIs for secure transport
- `reqwest`/`hyper` only as a starting networking implementation, subject to architecture and performance evaluation
- `image` or focused image-decoding libraries, with security and licensing review
- Metal bindings or a Swift Metal bridge for graphics

### Swift application
- Swift
- AppKit for the desktop shell
- Swift concurrency only where it fits the threading model; do not use actor hops on latency-critical rendering paths without profiling
- Metal for native GPU integration
- CoreText for shaping and glyph metrics where appropriate

### Platform APIs are not browser engines
Use system facilities where sensible for:
- TLS and networking
- Font shaping
- GPU access
- Image decoding (evaluate)
- Accessibility integration (later)
- Audio/media (later)

Document every dependency, its role, licensing, and whether it is a standards implementation, platform service, or project code.

---

## 4. Repository structure

Start with a Cargo workspace and macOS app project:

```text
swiftforge/
├── Cargo.toml
├── rust/
│   ├── crates/
│   │   ├── swiftforge-core/
│   │   ├── swiftforge-platform/
│   │   ├── swiftforge-net/
│   │   ├── swiftforge-html/
│   │   ├── swiftforge-dom/
│   │   ├── swiftforge-js/
│   │   ├── swiftforge-css/
│   │   ├── swiftforge-style/
│   │   ├── swiftforge-layout/
│   │   ├── swiftforge-text/
│   │   ├── swiftforge-display/
│   │   ├── swiftforge-render/
│   │   ├── swiftforge-webapi/
│   │   ├── swiftforge-ffi/
│   │   ├── swiftforge-test-support/
│   │   └── swiftforge-bench/
│   └── tests/
├── macos/
│   ├── SwiftForgeApp/
│   ├── EngineBridge/
│   ├── UI/
│   ├── Browser/
│   ├── Settings/
│   └── Resources/
├── shaders/
├── docs/
│   ├── architecture/
│   ├── standards/
│   ├── performance/
│   └── decisions/
├── scripts/
├── fixtures/
└── README.md
```

Adjust the structure when experience warrants it; avoid creating crates that only wrap one trivial function.

---

## 5. Rust/Swift bridge

Create a narrow C ABI. Do not expose Rust types, references, trait objects, or complex ownership semantics directly to Swift.

The bridge should expose functions conceptually like:

```c
typedef struct SFEngine SFEngine;
typedef struct SFPage SFPage;

SFEngine* sf_engine_create(const SFEngineConfig* config);
void sf_engine_destroy(SFEngine* engine);

SFPage* sf_page_create(SFEngine* engine);
void sf_page_destroy(SFPage* page);

void sf_page_load_url(SFPage* page, const char* utf8_url);
void sf_page_go_back(SFPage* page);
void sf_page_go_forward(SFPage* page);
void sf_page_reload(SFPage* page);

void sf_page_set_viewport(SFPage* page, uint32_t width, uint32_t height,
                          float device_scale_factor);

void sf_engine_poll_events(SFEngine* engine);
```

This is illustrative only. Final APIs must include error handling, event delivery, cancellation, ownership rules, thread-affinity rules, and versioning.

### Bridge requirements
- Explicit ownership and destruction.
- Never pass borrowed memory across the bridge unless its lifetime is specified.
- Avoid high-frequency per-node FFI calls.
- Batch events and drawing data.
- Handle errors through explicit status values and error payloads.
- Document thread-safe and thread-confined functions.
- Add tests for lifetime, invalid handles, and repeated destruction.
- Avoid unnecessary serialization of large display lists.

---

## 6. Browser core and page lifecycle

Implement a page lifecycle with explicit states:

- Created
- Navigating
- Receiving response
- Parsing
- DOM ready (as compatibility permits)
- Styles/layout
- Load complete
- Interactive
- Suspended
- Closed

The lifecycle must be observable via tracing and must not be benchmark-specific.

Define:
- `Browser`
- `Page`
- `Frame` (initially a single frame; design for future nested frames)
- `Document`
- `Resource`
- `Navigation`
- `TaskScheduler`

Implement navigation cancellation, redirects, URL validation, error pages, and resource-loading policies.

---

## 7. Networking and security baseline

Implement resource loading incrementally.

### Early support
- HTTP and HTTPS
- Redirects
- Request and response headers
- Content types and encodings
- Cache-control basics
- Cookies (initially scoped and persistent as specified)
- Resource cancellation
- Basic resource prioritization
- URL parsing and normalization

### Security
- TLS validation; never silently ignore certificate errors
- Avoid unsafe URL schemes by default
- Do not execute local files or privileged schemes without explicit policy
- Resource limits for parsing, script, images and decompression
- Guard against unbounded recursion and memory use
- Do not trust downloaded HTML, JS, CSS, SVG or image data
- Isolate filesystem access and downloads behind explicit permission/policy
- Implement CSP and origin/security concepts as compatibility develops
- Do not claim production-secure browsing until a threat model and security audit exist

Initially, a single-process architecture is acceptable for a research browser, but document that it is not equivalent to Chrome/Safari isolation. Plan site/process isolation before treating it as a secure general-purpose browser.

---

## 8. HTML tokenizer and parser

Implement a tokenizer and tree builder incrementally, following HTML parsing behavior rather than relying on regular expressions.

### Milestone parser support
- Document, element and text nodes
- Comments
- Doctype
- Attributes
- Character references
- Basic error recovery
- Script/style handling and resource discovery
- Incremental parsing where feasible
- Fragment parsing

Build conformance fixtures for parser behavior. Differentially compare expected DOM structures against known browser behavior where appropriate, without embedding another browser engine in the product.

---

## 9. DOM data structures

Evaluate a compact arena-based DOM to reduce allocation overhead and improve locality.

An initial representation may use:
- Stable `NodeId` handles
- Arena or slab storage
- Parent/child/sibling links or indexed child ranges
- Interned names and strings where beneficial
- Separate attribute storage
- Explicit node kinds
- Mutation records
- Flags for style/layout/paint invalidation

Example concept (not prescriptive):

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct NodeId(u32);

pub enum NodeKind {
    Document,
    Element,
    Text,
    Comment,
}
```

### DOM APIs, staged
- `Node`, `Element`, `Document`, `Text`, `DocumentFragment`
- Parent, children, sibling relationships
- Append, insert, remove, replace
- Attributes
- `classList`
- `textContent`
- `innerHTML` (safe parser integration; no shortcut parsing)
- `querySelector` and `querySelectorAll`
- `getElementById`
- Events and event propagation
- Mutation observers (later)
- Shadow DOM (later, essential for broader modern framework support)

### Performance
- Avoid global scans for mutations.
- Use stable handles, not pointers invalidated by reallocation.
- Design mutation APIs to batch operations.
- Profile before introducing caches.
- Ensure caches have correctness-preserving invalidation.

---

## 10. JavaScript runtime

A self-built JavaScript runtime is a major project. Treat it as a standalone subsystem with conformance tests.

### Development progression
1. Lexer
2. Parser
3. AST
4. Evaluator for initial bring-up
5. Bytecode representation
6. Bytecode compiler
7. VM
8. Runtime object model
9. Prototypes and property descriptors
10. Closures and lexical environments
11. Exceptions
12. Modules
13. Promise and microtask semantics
14. Async/await
15. Built-ins
16. Garbage collector
17. Profiling and optimization tiers
18. Inline caches
19. Optional JIT only after the interpreter/VM is correct and measured

### Minimum language milestones
- Expressions and statements
- Functions and closures
- Classes
- Objects and arrays
- Strings
- Iterators
- Maps and Sets
- Promises
- Modules
- Modern syntax needed by target workloads
- Typed arrays and ArrayBuffer
- Symbols
- Proxy (later but required for many framework workloads)
- WeakMap/WeakSet

### VM performance design
Evaluate a register or stack VM using real profiling data. Keep bytecode compact, minimize allocation in execution hot paths, and profile call/property/array access patterns.

Potential future optimizations:
- Inline caches
- Shape/hidden-class representation
- Fast property access
- Specialized operations
- Tiered compilation
- Native code generation

### Garbage collection
Implement a safe, testable collector. Consider a tracing collector with a nursery/generational strategy only after basic correctness.

Specify:
- Roots
- Heap objects
- Allocation policy
- Collection triggers
- Write barriers if needed
- Finalization policy (avoid arbitrary finalizers initially)
- Stress mode for tests
- Heap metrics

Do not implement a JIT or custom GC merely for prestige. Correctness and measurable workload performance are the gate.

---

## 11. Web APIs and event loop

Build the event loop around clearly specified queues and scheduling rules.

### Queue concepts
- Task queue
- Microtask queue
- Timers
- Networking callbacks
- DOM events
- Rendering opportunities
- `requestAnimationFrame`
- Cancellation

The engine must preserve ordering and avoid deadlocks. The UI must not block on synchronous FFI work longer than necessary.

### Initial Web APIs
- `window`
- `document`
- `console`
- `Event`
- `EventTarget`
- `CustomEvent`
- `setTimeout` / `clearTimeout`
- `setInterval` / `clearInterval`
- `requestAnimationFrame` / cancellation
- Basic `fetch` and response objects
- URL and URLSearchParams
- JSON
- Basic storage only after security/partitioning decisions
- Forms and basic input event behavior

Use compatibility tests for ordering, not intuition.

---

## 12. CSS engine

Separate parsing, selector matching, cascade, computed values, invalidation and layout.

### CSS progression
1. Tokenizer
2. Parser
3. Stylesheet and rule model
4. Selector matching
5. Cascade and specificity
6. Inheritance
7. Computed styles
8. CSS units and value resolution
9. Style invalidation
10. Media queries
11. Pseudo-classes
12. Pseudo-elements
13. Custom properties
14. Flexbox
15. Grid
16. Positioning
17. Transforms
18. Animations/transitions

### Early CSS subset
- `display`
- Color
- Background
- Font properties
- Width and height
- Margin and padding
- Borders
- Box sizing
- Block/inline flow
- Overflow
- Basic position modes

Do not claim unsupported properties are supported. Maintain a compatibility matrix.

### Selector engine
Compile selectors to internal representations. Index candidates by ID, class and tag when beneficial. Avoid parsing selectors on every matching operation. Correctness of specificity, pseudo-classes and invalidation takes precedence over shortcuts.

---

## 13. Layout

Build a layout tree distinct from the DOM when that separation improves design and performance.

### Staged layout
1. Block flow
2. Inline flow
3. Text measurement and line breaking
4. Box sizing
5. Margins and padding
6. Basic positioning
7. Overflow
8. Flexbox
9. Intrinsic sizing
10. Grid
11. Sticky positioning
12. Complex writing modes and additional standards

### Layout architecture
- Layout node IDs
- Computed style references
- Geometry structures
- Explicit constraints
- Parent-to-child constraint propagation
- Cached measurements
- Dirty flags
- Layout invalidation roots

Implement correctness tests for sizing, wrapping, overflow, positioning and flex behavior. Add grid when the core layout system is stable.

---

## 14. Text

Text performance and correctness are essential.

Use CoreText initially for shaping and glyph metrics. Build an abstraction that separates text shaping from layout and rendering.

Consider:
- Font selection
- Glyph shaping
- Kerning
- Line breaking
- Text runs
- Baseline
- Bidirectional text
- Unicode
- Emoji
- Font fallback
- Selection and caret (later)

Do not assume one Unicode scalar equals one glyph or one visible character.

---

## 15. Display list, rasterization and Metal

The engine should generate a display list from layout and paint phases, then submit batched work to the renderer.

### Display list concepts
- Solid fills
- Borders
- Text runs
- Images
- Clips
- Transforms
- Opacity
- Stacking contexts
- Layers

### Rendering strategy
- Start with a software renderer for correctness and testability if needed.
- Implement a Metal backend for production performance.
- Use texture atlases or batching only when justified by profiling.
- Track damage/dirty regions.
- Avoid repainting unchanged content.
- Avoid GPU resource churn.
- Keep CPU/GPU synchronization minimal.
- Instrument frame submission and GPU timing.

### Swift/Rust integration
Evaluate whether Metal is called directly from Rust or through a Swift rendering bridge. Choose based on measured complexity and performance. Keep the display-list boundary stable.

---

## 16. Native macOS shell

The Swift application should provide a polished, minimal browser UI.

### Initial UI
- Window
- Address bar
- Back/forward
- Reload/stop
- Tabs
- Basic bookmarks
- Page loading indicator
- Error page
- Inspector/diagnostics toggle
- Keyboard shortcuts
- Preferences
- Downloads UI (later)

Use AppKit where native behavior is advantageous. SwiftUI can be used for isolated settings or UI components, but the shell should not depend on WebKit-backed views for page content.

### UI-engine contract
The shell consumes engine events:
- Navigation state
- Title changes
- Progress (if available)
- Page surface updates
- Context menu requests
- Download events
- Console messages
- Errors

The shell sends commands:
- Navigation
- Viewport changes
- Input events
- Focus
- Scroll
- Stop
- Reload

---

## 17. Input and interaction

Implement input behavior progressively:
- Pointer events
- Mouse
- Keyboard
- Focus
- Wheel/scroll
- Hit testing
- Text input
- Selection
- Caret
- Touch/pointer compatibility as applicable

Maintain a clear mapping between macOS input events and web event semantics. Test keyboard shortcuts, focus transitions, input forms and scrolling.

---

## 18. Performance strategy

### Principles
- Measure before optimizing.
- Use release builds for benchmark comparisons.
- Profile using Instruments and Rust profiling tools.
- Separate cold-start, warm-up and steady-state results.
- Never use benchmark-specific execution shortcuts.
- Report compatibility alongside score.
- Optimize the workloads the profiler identifies, not assumptions.

### Data-oriented design
Evaluate:
- Arena allocation
- Compact node representation
- String interning
- Typed IDs
- Contiguous arrays
- Reduced pointer chasing
- Cache-aware traversal
- Pooling for transient objects

Do not over-engineer these without evidence.

### Incremental computation
Use invalidation and recomputation boundaries for:
- DOM mutation
- Style
- Layout
- Paint
- Compositing

Maintain correctness tests for every invalidation optimization.

### Parallelism
Begin with a simple, deterministic threading model. Identify independent work and design future parallelism around it:
- Resource loading
- Image decoding
- Rasterization
- Independent parsing where appropriate

Do not parallelize JavaScript execution or layout indiscriminately. Measure synchronization overhead.

---

## 19. Speedometer 3.1 benchmark protocol

Use the official Speedometer 3.1 test suite and preserve its normal workload execution.

### Benchmark requirements
- Run the official benchmark in a controlled environment.
- Record exact benchmark version.
- Record macOS version, hardware, power mode, build configuration and engine revision.
- Use repeatable runs and report variance.
- Do not modify the benchmark suite for product performance claims.
- Do not special-case benchmark URLs or scripts.
- Do not suppress workload code or substitute results.
- Ensure the benchmark's UI and application logic execute.
- Maintain a compatibility report per workload.

### Benchmark stages
1. Benchmark harness can load and run.
2. Benchmark runs without crashes.
3. Results are functionally meaningful.
4. Individual workloads can be isolated for profiling.
5. Establish baseline.
6. Optimize identified bottlenecks.
7. Repeat measurements.
8. Compare against major browsers on the same hardware and conditions.
9. Publish raw results and methodology.

### Benchmark report
Include:
- Total score and units as reported by the benchmark
- Run count
- Median and dispersion
- Per-workload results when available
- Crashes or skipped workloads
- Compatibility limitations
- CPU/GPU utilization
- Memory
- Build commit
- Hardware and OS
- Comparison methodology

The score is not the only success metric. A high score with missing or incorrect workload execution is not a valid result.

---

## 20. Testing

Testing must be a continuous part of development.

### Unit tests
- HTML tokenizer/parser
- DOM mutations
- Selector matching
- CSS parsing
- Cascade
- Style invalidation
- Layout geometry
- JS parsing and execution
- GC
- Event loop
- URL and resource handling

### Integration tests
- Load local test pages
- DOM interaction
- JS-to-DOM interaction
- Event dispatch
- Timers and microtasks
- CSS and layout
- Navigation
- Resource loading
- Error cases

### Test fixtures
Maintain small, isolated pages that demonstrate one feature. Store expected output, DOM snapshots or geometry results as appropriate.

### Regression tests
Every discovered bug should produce a regression test.

### Fuzzing
Fuzz parsers and other boundaries:
- HTML
- CSS
- JS parser
- URL handling
- Image decoders where practical

Use memory and resource limits. Do not run untrusted fuzz inputs in privileged environments.

---

## 21. Diagnostics and observability

Build an internal diagnostics system early.

### Trace categories
- Navigation
- Network
- HTML parsing
- JS execution
- DOM mutation
- Style
- Layout
- Paint
- GPU
- Event loop
- Memory
- FFI

### Metrics
- Parse duration
- Script execution duration
- DOM node count
- Mutation count
- Style recalculation time
- Layout time
- Paint time
- Frame time
- GPU time
- Memory usage
- GC pause and collection count
- Resource cache metrics

### Developer tooling
Initially provide:
- Console logging
- Engine trace export
- DOM snapshot
- Layout tree snapshot
- Display list inspection
- Benchmark report export

A full developer tools UI can be deferred, but the underlying instrumentation should exist.

---

## 22. Milestones

Each milestone must have deliverables, tests and a definition of done.

### M0 — Build and bridge
- Workspace builds
- macOS app launches
- Rust engine can be created and destroyed through FFI
- Diagnostics are visible
- No browser engine dependencies

### M1 — Static document
- URL load for local fixture
- HTML parsing
- DOM tree
- Basic CSS
- Basic block layout
- Text rendering
- Resize support

### M2 — Interactive DOM
- JavaScript evaluator/VM milestone
- DOM bindings
- Events
- Input
- Mutation
- Timers
- Basic page interaction

### M3 — Real navigation
- HTTP/HTTPS
- Resource loading
- Stylesheets
- Images
- Scripts
- Redirects
- Basic cookies and cache

### M4 — Modern JavaScript
- ES modules
- Promises
- Async/await
- Modern syntax
- Built-ins required by target applications
- Conformance test expansion

### M5 — Modern CSS
- Cascade and specificity
- CSS variables
- Flexbox
- Media queries
- Positioning
- Pseudo-classes

### M6 — Framework compatibility
Evaluate compatibility separately for:
- React
- Preact
- Vue
- Svelte
- Lit
- jQuery
- Web Components
- Other workloads in Speedometer 3.1

Do not claim compatibility based on one demo. Maintain a matrix with tested versions, test pages and failures.

### M7 — Speedometer baseline
- Run official Speedometer 3.1
- Establish compatibility and performance baseline
- Export reproducible reports
- Profile the weakest workloads

### M8 — Performance optimization
- Improve VM hot paths
- Improve DOM
- Improve selector matching
- Improve style invalidation
- Improve layout
- Improve paint and compositor
- Re-run correctness and benchmark suite after every significant optimization

### M9 — Advanced runtime
- GC improvements
- Inline caches
- Profiling
- Optimization tiers
- Evaluate JIT feasibility and risk

### M10 — Browser usability and security
- Navigation polish
- History
- Bookmarks
- Downloads
- Accessibility foundations
- Threat model
- Security hardening
- Isolation strategy

---

## 23. Engineering rules for the coding agent

1. Do not attempt to implement the entire browser in a single change.
2. At the start of each task, inspect the current architecture, files and tests.
3. Follow the milestone sequence unless a documented dependency requires deviation.
4. Write tests before or alongside implementation.
5. Keep interfaces stable and narrow.
6. Avoid premature optimization; profile.
7. Do not use WebKit, WKWebView, Chromium, Blink, Gecko, CEF, Electron or another full engine.
8. Never bypass benchmark workloads or falsify scores.
9. Do not claim a web feature works without a test.
10. Document unsupported behavior and compatibility gaps.
11. Use safe Rust practices; justify unsafe blocks and document invariants.
12. Do not add dependencies without reviewing their purpose, license, security and impact.
13. Keep the app usable at every milestone where practical.
14. Do not implement a JIT until the VM, tests, profiling and workload baselines are mature.
15. Prioritize correctness, reproducibility, observability and actual performance.
16. When implementing a feature, include its tests, diagnostics and documentation.
17. Avoid giant monolithic files and unclear module boundaries.
18. Keep Swift UI and engine internals decoupled.
19. Explicitly document thread ownership.
20. Maintain an architecture decision record for major design decisions.

---

## 24. Definition of success

### Engineering success
- A standalone Rust browser engine
- Native macOS browser shell
- No embedded browser engine
- Real HTML, CSS, JavaScript and DOM execution
- Progressive compatibility with modern web applications
- Reproducible benchmark infrastructure
- Strong regression and conformance tests
- Instrumentation to identify bottlenecks

### Performance success
- Speedometer 3.1 executes normally
- Benchmark results are reproducible
- Compatibility gaps are documented
- Bottlenecks are identified using profiling
- Performance improves without correctness regressions
- Comparisons are performed under equivalent conditions

### Long-term ambition
Become a highly optimized, independent browser engine for Apple Silicon. Speedometer 3.1 is an important optimization target, not the definition of browser correctness.

---

## 25. First task

Start with **M0 — Build and bridge**.

Before writing extensive code:
1. Inspect the development environment and available toolchain.
2. Create the repository and Cargo workspace.
3. Create the macOS application shell.
4. Implement the Rust engine lifecycle.
5. Establish the C ABI bridge.
6. Add logging and error handling.
7. Add a minimal integration test.
8. Document build and run commands.
9. Confirm the application launches and the Rust engine can be created, queried and destroyed safely.

Do not proceed to HTML parsing until M0 is complete and verified.

**Build SwiftForge incrementally. Make every milestone runnable, testable and measurable.**
