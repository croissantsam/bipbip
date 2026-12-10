# 0051 — Web Audio, media elements and selection leave the host crate

Status: accepted (2026-12-10).

## Context

ADR 0047 made a crate own one family, and ADR 0048 found the recipe that pays
the debt it named: the family declares the few facts it needs as a trait, the
bindings implement that trait for the host state, and the dependency edge points
one way. Canvas, WebAssembly, IndexedDB, OPFS and Cache Storage left that way.

Three families were still in `swiftforge-webapi` because each read `WebState`
directly: Web Audio (`src/media.rs`, `graph.rs`, `nodes.rs`, `bind.rs`,
`dsp.rs`), media elements (`src/media/element.rs`, with `avi.rs` and `wav.rs`)
and selection (`src/selection.rs`). ADR 0047 recorded them as debt, and the map
row could not name what the crate was.

None of the three needed the whole object. Each one needed a handful of facts
that a page owns:

- **Web Audio** reads the document's virtual clock, because a graph renders the
  samples its `currentTime` reports.
- **Media elements** read the clock, schedule a task, fetch a source and
  dispatch an event.
- **Selection** reads the documents and the node wrappers, and keeps one
  `Selection` object per document.

## Decision

**Three families move out, each over its own `Host` trait; the two containers
they both decode move into a fourth, leaf crate.**

| Crate | Lines | What it owns | Its `Host` |
| --- | --- | --- | --- |
| `swiftforge-webaudio` | 1 249 | `AudioContext`, the oscillator → gain → analyser graph, `AudioBuffer`, `AudioParam`, the FFT | `now_ms` |
| `swiftforge-media` | 852 | `<video>`/`<audio>` state, transport, `MEDIA_ERR_*`, the frame bytes a video shows | `now_ms`, `schedule_task`, `fetch`, `dispatch_event` |
| `swiftforge-selection` | 687 | `Range`, `Selection`, the text between two boundary points | `document`, `wrap_node`, `node_of`, `selection`, `set_selection` |
| `swiftforge-media-codec` | 294 | PCM `WAVE` and MJPEG `AVI` decoding | none |

`swiftforge-media-codec` exists because two families decode the same two
containers: `decodeAudioData` reads WAVE, and a media element reads WAVE or AVI.
Giving the decoders to either family would have pointed an edge from one family
to the other for a format, which is not a family. A leaf crate with no
dependency of its own keeps the two edges parallel.

The traits are the whole boundary:

```rust
// swiftforge-webaudio
pub trait Host {
    fn now_ms(&self) -> f64;
}

// swiftforge-media
pub trait Host {
    fn now_ms(&self) -> f64;
    fn schedule_task(&self, delay_ms: f64, callback: Value);
    fn fetch(&self, src: &str) -> Result<Vec<u8>, String>;
    fn dispatch_event(&self, interp: &mut Interpreter, document: &SharedDom, node: NodeId, kind: &str);
}

// swiftforge-selection
pub trait Host {
    fn document(&self, doc_key: usize) -> SharedDom;
    fn wrap_node(&self, doc_key: usize, node: NodeId) -> Value;
    fn node_of(&self, value: &Value) -> Option<(usize, NodeId)>;
    fn selection(&self, doc_key: usize) -> Option<Value>;
    fn set_selection(&self, doc_key: usize, value: Value);
}
```

`swiftforge-webapi` implements them in `src/audio_host.rs` (14 lines),
`src/media_host.rs` (59) and `src/selection_host.rs` (43). The URL resolution,
the fetcher, the timer queue, the event dispatch and the wrapper layout
(`__nodeId`/`__docKey`) stay in the host crate, so no family knows them.

**The wrapper layout stays with its owner.** A selection point goes out through
`Host::wrap_node` and comes in through `Host::node_of`, so
`range.startContainer === el` still holds: a range returns the same wrapper the
DOM bindings hand a page, not a second one.

**What stayed in `WebState`, and why.** The per-document `Selection` map stays
in the host state, because it is keyed by document and dies with the page: the
family asks for it through `selection`/`set_selection` rather than owning a
cache that outlives a load. Media keeps the thread-local host registration it
already had (`register`), now typed `Rc<dyn Host>` instead of `Rc<WebState>`;
the DOM bindings reach a media property without holding the state, so the
registration is how they do it.

## Consequences

- `swiftforge-webapi` goes from 14 403 to 11 628 source lines (measured after
  the move; 2 693 of the difference is the moved code, the rest is other work
  that landed in the same tree). Its map row now names one thing: the page host
  layer.
- No family reads `WebState`. A change to the audio graph, the transport or the
  range text cannot reach the page host layer, and the compiler checks it.
- The tests did not move and did not change:
  `swiftforge-webapi/tests/webaudio.rs` (2 tests) and
  `swiftforge-webapi/tests/selection.rs` (4 tests) drive the families through
  `WebContext::install_globals`, which is the normal engine path. Both pass
  unchanged.
- The web API is still installed by the host that owns a page: the audio
  constructor from `install_globals`, the media host through `register`, and
  `getSelection`/`createRange` from the same installers as before.
- Behaviour is unchanged by construction: every moved function kept its body,
  and the four things the media element used to reach directly (clock, timer,
  fetcher, dispatch) now arrive as trait calls that do the same thing.
- A new size: the largest file in the three new crates is `element.rs` at 770
  lines, so AGENTS.md rule 6 holds without a split.

## Alternatives

- **One crate for the three families.** ADR 0047 already rejected a catch-all:
  a row that names three things tells a reader nothing, and the next Web API
  would land in the same crate.
- **`swiftforge-media` holding the decoders too, with `swiftforge-webaudio`
  depending on it for WAVE.** One fewer crate, but the audio graph would then
  depend on the media element, which is backwards and would grow the moment the
  element needs something the graph does not.
- **Give selection the whole `DOMHandle`.** `DOMHandle` is a host-crate type;
  a family that takes it depends on `swiftforge-webapi` while
  `swiftforge-webapi` installs it, which Cargo refuses as a cycle. The five
  methods are the split of it the family uses.
- **Keep the three in place and record the debt again.** Rule 7 then names a
  debt that never gets paid, which is what ADR 0047 was written to stop.
