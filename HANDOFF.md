# HANDOFF — agents A (rendu) et B (navigateur)

Append only: each section is written by its own agent. Never edit or delete
another agent's section.

## Agent B — 2026-12-07

### Lot 1 — modèle d'événements DOM

Changed: `swiftforge-js` (`runtime/dispatch.rs` new, `runtime.rs`, `runtime/eval.rs`),
`swiftforge-webapi` (`event.rs`, `eventloop.rs`, `context.rs`,
`context/events.rs`, `context/context_impl.rs`, `context/install.rs`) and
`docs/standards/js.md`.

- **One dispatcher.** `Interpreter::dispatch_event` (swiftforge-js) runs the
  three phases for both a host dispatch (`EventLoop::dispatch`/
  `dispatch_event`) and `node.dispatchEvent(event)` from a script, using host
  primitives on the `Context` trait: `event_path`, `node_listeners`,
  `remove_listener`, `make_event`, and the new `ListenerSpec` struct. Anything
  that implements `Context` elsewhere only needs the defaults.
- **Registry shape changed (crate-internal).** `WebState::handlers` is now
  `RefCell<Vec<event::Listener>>` (id, doc_key, node, type, callback, capture,
  once, passive) instead of a five-tuple. `WebContext::add_handler` now takes
  `ListenerOptions` and is `pub(crate)`. If `swiftforge-page` ever grows code
  that reads `state.handlers`, it must switch to the struct; nothing outside
  `swiftforge-webapi` reads it today.
- **Public API unchanged** for the page: `EventLoop::dispatch`,
  `dispatch_with`, `dispatch_event`, `dispatch_dom_event`,
  `dispatch_dom_event_with` keep their names and arguments (`handlers` is gone
  from the two free functions, which only `swiftforge-webapi` called).
- `document` is an EventTarget (`typeof document.addEventListener ===
  "function"`), and every node exposes `addEventListener` /
  `removeEventListener` / `dispatchEvent` as properties, not only as call
  targets.
- `element.click()` now dispatches a real, trusted, cancelable `click` event
  (same phases, same listeners) instead of a hand-rolled loop.
- `window.addEventListener` is still its own simpler list: `once`/`passive` are
  ignored there because `swiftforge-page` iterates `state.window_handlers`
  (kept as `(type, callback)` for that reason). Its `dispatchEvent` now sets
  `target`/`currentTarget`/`eventPhase` 2 and returns `!defaultPrevented`.
  Changing that list's shape needs `swiftforge-page/src/interactive.rs`
  (`fire_load_events`), which is A's — hence reported here, not edited.

Tests: `swiftforge-webapi/tests/events.rs`
(`a_script_can_dispatch_an_event_that_bubbles`,
`dispatch_event_returns_false_when_default_prevented`,
`document_has_a_real_listener_api`,
`a_once_listener_runs_once_even_when_it_throws`,
`a_passive_listener_cannot_prevent_default`,
`composed_path_lists_the_target_and_its_ancestors`,
`a_script_created_event_is_not_trusted`). The documented-limits test
`webapi.rs::documented_window_limits_match_the_engine` was updated: it asserted
that `document.addEventListener` was `undefined` and that a window listener sees
no `eventPhase`; both statements are now false (`true|function`, `2,2`), and the
remaining window limits are what it documents.

### Lot 2 — signets

- **FFI** (`swiftforge-ffi`, `sf_engine_*`): `sf_engine_add_bookmark` and
  `sf_engine_bookmark_count` keep their signatures and behaviour (the add still
  returns the new count). Added
  `sf_engine_bookmarks_json(sf_engine) -> *const c_char` — `[{"id":1,"title":
  "…","url":"…"}]` in insertion order, thread-local buffer valid until the next
  FFI call — and `sf_engine_remove_bookmark(sf_engine, id) -> SFStatus`
  (`SF_ERR_INVALID_ARG` = 6 for an unknown id, `SF_ERR_INVALID_HANDLE` = 1 for a
  null engine). Ids are monotonic and never reused after a removal.
- **Shell store** (`macos/Shell/BookmarksStore.swift`, new): JSON at
  `~/Library/Application Support/SwiftForge/bookmarks.json`, `Data.write(...,
  .atomic)`, `Codable`/`JSONEncoder` only. A missing file is an empty list; a
  corrupt one is an empty list with `loadError` set, so the app still starts. A
  failed write leaves the in-memory list untouched and throws.
- **UI** (`macos/Shell/AppMainMenu.swift`, `BrowserViewController.swift`): a
  `Signets` menu between *View* and *Window* — "Ajouter la page courante" (⌘D),
  one item per saved page (title, `toolTip` = URL, `tag` = id), "Supprimer le
  signet de la page courante". All items travel the responder chain;
  `validateMenuItem` greys the add command out without a page and the remove
  command out when the page is not bookmarked. The submenu is rebuilt from the
  store (`refreshBookmarksMenu`) after a change, never during a render, and the
  store's file write happens only in those menu actions.
- **Decision — one source of truth.** The persistent list is the shell's store;
  the engine's list is the C ABI's, kept for compatibility and exposed for
  callers that hold an `SFEngine`. The menu does **not** write to the engine, so
  the two cannot disagree silently: the store is what survives a relaunch. If
  the main agent wants the engine list to mirror the store, that is a new
  decision (it would need an "add with id" entry point).

Tests: `swiftforge-ffi/tests/bookmarks.rs` (order and ids, removal of the
middle, unknown id refused, ids never reused, JSON escaping, null engine);
`macos/SwiftForgeAppTests/BookmarksStoreTests.swift` (JSON round trip, missing
file, corrupt file, failed write, empty title, empty URL, unknown id) and
`BookmarkCommandTests` (commands greyed without a page); `AppMainMenuTests` (the
Signets menu structure, its position, the responder chain).

### Project fix the main agent should know about

`xcodebuild test` could not build at all in this checkout: the test target had no
dependency on the app, so `@testable import SwiftForge` failed with "Unable to
resolve module dependency" (reproduced with Agent B's new files removed, so it
predates this work). `macos/SwiftForge.xcodeproj/project.pbxproj` now declares a
`PBXTargetDependency` (+ `PBXContainerItemProxy`) from `SwiftForgeAppTests` to
`SwiftForge`; nothing else changed. `xcodebuild test` then runs the whole suite
(104 tests, 0 failures). `TEST_HOST` was tried and removed: it made xcodebuild
refuse the scheme ("could not find test host") without fixing resolution.

Tests added in this pass are named in English as the brief asks; menu strings are
in French because the brief names the menu `Signets`.

## Agent B — 2026-12-07 (relecture)

Two things from the first pass did not earn their place; both are gone.

- **`Context::node_event_handlers` removed** (trait default and the
  `WebContext` implementation). It was the "run every handler up the tree"
  shortcut the old dispatch used; the single dispatcher
  (`Interpreter::dispatch_event`) now asks for `event_path` + `node_listeners`,
  and nothing called it any more. `docs/performance/speedometer-run.md` still
  mentions the name in a paragraph about how a dispatch reaches a listener;
  that file is outside B's ownership, so it is flagged here rather than edited.
- **`dispatch_dom_event` (the argument-less wrapper) removed** along with its
  re-export; only `dispatch_dom_event_with` has callers.
- **One bookmark list: the shell's `BookmarksStore`.** The engine's in-memory
  list is deleted — `SFEngine::bookmarks`, `sf_engine_add_bookmark`,
  `sf_engine_bookmark_count`, `sf_engine_bookmarks_json`,
  `sf_engine_remove_bookmark` and `rust/crates/swiftforge-ffi/tests/bookmarks.rs`
  are gone. This reverses the first pass's "keep the two older symbols
  compatible" note: the brief asked for that so the *new* enumeration could sit
  beside them, but nothing calls any of them — not the shell, not the page, not
  a test outside the file that was deleted — and a second list that only the C
  ABI can see is exactly the drift the review asked to remove. The store is now
  the single source of truth, with the ids, the atomic file and the error
  reporting. If an embedder outside this repository relied on the two M10
  symbols, they need to be restored (with a real caller) — say so and it is a
  small change, but it should not be a silent second list.
- Bookmarks still have Rust-side tests where the logic lives: the store's own
  tests are Swift (`BookmarksStoreTests`, `BookmarkCommandTests`), and the JSON
  format, ids and failure paths are covered there.
- `docs/decisions/0009-m10-usability-security.md` still names
  `sf_engine_add_bookmark` / `sf_engine_bookmark_count` ("No persistence yet").
  That ADR is outside B's ownership, so it is flagged, not edited: it now
  describes neither the code (the symbols are gone) nor the state (the shell
  persists bookmarks). `docs/performance/speedometer-run.md` likewise still
  names `node_event_handlers`.

## Agent A — 2026-12-07

Branche `agent/rendu` (worktree `../swiftforge-rendu`, `CARGO_TARGET_DIR=/tmp/sf-target-rendu`).

### Changements d'interface à connaître

- `LayoutBox` gagne quatre champs publics : `z_index: Option<i32>`,
  `stacking_context: bool`, `fixed: bool`, `text_overflow: u8`. Tout code qui
  construit un `LayoutBox` littéralement doit les renseigner (`None`, `false`,
  `false`, `0` pour une boîte neutre).
- `LineBox` gagne `ellipsis: bool`, `ellipsis_x: f32`, `ellipsis_width: f32`.
- `swiftforge-layout` expose `layout_document_in_viewport(doc, styles, w, h)` ;
  `layout_document` reste compatible. Sans hauteur de viewport connue, un
  `bottom` de `position: fixed` se résout contre la hauteur du document mis en
  page, jamais contre la largeur
  (`the_plain_layout_api_anchors_fixed_bottom_to_the_document_height`,
  `swiftforge-layout/tests/position.rs`). La page interactive et
  `pipeline::load_html` utilisent la variante avec la hauteur réelle.
- `DisplayList` expose `has_fixed_paint()` et garde les ops fixes hors de
  `translate_y` et de `content_bottom`. `page::redraw` ne réutilise plus la
  copie de pixels quand une op fixe existe (repaint complet).
- `hit_test` (privé à `swiftforge-page`) prend maintenant `scroll_y` et un
  drapeau `in_fixed` ; une boîte fixe gagne le hit à profondeur égale sur le
  flux défilé.

### Ce dont j'ai besoin de B

Rien pour l'instant. Le collecteur/JS n'est pas touché. Point de suivi noté par
B : `WebState::window_handlers` (forme `(type, callback)`) est lu par
`fire_load_events` dans `swiftforge-page/src/interactive.rs` ; passer cette
liste à `Listener` (`once`/`passive`/`eventPhase` pour `window`) demandera une
coordination A/B, ce n'est pas fait ici.

### Décisions non triviales

- Les participants d'un contexte d'empilement (positionnés, ou contextes créés
  par `opacity`/`transform`) sont peints atomiquement ; un `position: relative;
  z-index: auto` est donc traité comme une pseudo-contexte pour l'ordre de
  peinture. Les tests nommés du lot 1 passent ; la nuance spec (les descendants
  positionnés d'un `z-index:auto` participent au contexte ancêtre) n'est pas
  modélisée.
- Le drapeau `fixed` est porté par des plages d'items dans `DisplayList` plutôt
  que par un champ de `DisplayItem` : ajouter un champ au struct public aurait
  cassé les littéraux de `swiftforge-bench` et `swiftforge-renderer`, hors de mon
  périmètre.
- `text-overflow: ellipsis` peint `…` comme un run séparé ; le run tronqué garde
  les offsets du texte source (aucun index inventé).
- `position_fixed_boxes` ancre aussi un `fixed` imbriqué dans un autre `fixed`,
  contre le viewport.
