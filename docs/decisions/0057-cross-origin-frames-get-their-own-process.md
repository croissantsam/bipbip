# 0057 — Cross-origin frames get their own process, and the browser decides

Status: proposed (2026-12-11).

The phase-4 frame paragraph of ADR 0010 is **superseded by 0057**: ADR 0010 keeps
its goal (a cross-site frame from another renderer), but the mechanism below
replaces the opt-in one it describes. ADR 0010 is not edited.

## Context

The claim "cross-origin iframes are not isolated" is out of date. The mechanism
exists and works: a page with frame isolation on paints nothing inside a
cross-site `<iframe>`, reports the box through `Message::FrameBoxes`
(`swiftforge-ipc/src/message.rs`), the browser starts a child `Session` for that
box (`swiftforge-browser/src/frames.rs`), composites the child's pixels and
glyph runs over the parent's (`swiftforge-browser/src/lib.rs`), and routes
clicks, the wheel and keys into the child's own renderer
(`swiftforge-browser/src/input.rs`). The shell turns it on with
`sf_page_set_frame_isolation` (`swiftforge-ffi/src/remote.rs:91`,
`macos/Shell/EngineBridge.swift:422`), and the ABI test
`c_abi_isolates_cross_site_frames` proves a cross-site frame paints from a child
process that the same page without the call does not create.

What is wrong is narrower, and worse than a missing feature: **isolation is a
request the untrusted process is asked to honour.**

1. **The decision lives in the renderer.**
   `InteractivePage::set_isolate_cross_site_frames`
   (`swiftforge-page/src/interactive/frames.rs:99`) decides from a `Site`
   comparison (`:151`–`:170`), and `Session::load` only forwards
   `SetFrameIsolation` because a frame loader is installed
   (`swiftforge-browser/src/load.rs:66`). A renderer that keeps the flag off
   fetches the cross-site frame document itself and paints it. Nothing on the
   privileged side checks that a cross-site frame was isolated. The broker would
   serve that document: the only place it looks at the asking document's origin
   is `may_use_cookies` (`swiftforge-net/src/broker.rs:217`), and that governs
   cookies, not frame documents.
2. **The unit is the site, not the origin.** `a.example` and `b.example` are two
   origins and share one address space, so a bug in one is a bug in the other,
   and the same-origin policy carries the whole load.
3. **One frame, two truths.** Script `contentDocument`/`contentWindow`
   (`swiftforge-webapi/src/context/frames.rs`) build a same-process placeholder
   `Document` for every frame, including one whose pixels come from a child
   process. `reaches()` (`:27`–`:45`) fails **open**: when the parent URL or the
   frame URL does not parse, the frame is readable. The placeholder has no
   layout, so a page that reads it gets a different document from the one on
   screen.
4. **No budget, no placeholder, no quiet.**
   `swiftforge-browser/src/limits.rs` bounds one process: 1 GiB resident, 300 s
   CPU. A tab may composite 8 children (`MAX_FRAME_CHILDREN`), each started from
   the parent's `RendererCommand`, so one tab can ask for 8 GiB and 2 400 s. A
   dead child paints nothing, and `pump_children` pushes a console line on
   **every** pump while it stays dead.
5. **The composite is full-frame.** `recomposite` blits every child box on any
   child change, and the child's own damage rects (`FrameShared { damage }`) are
   dropped.

So the isolation that exists is real but conditional: it holds while the
renderer cooperates and the embedder asked. A compromised renderer keeps the
frame's bytes either way.

## Decision

### D1 — The browser decides, and the broker refuses the bytes

The privileged side is the only side that may decide what a parent gets. A
document the renderer asks for is a frame document by construction:
`RemotePage::load_url` fetches a tab's document itself, and every `Document`
request that arrives as `RequestResource` comes from a parent that wants to
render an `<iframe>`. `FetcherBroker::fetch_resource_with_policy` therefore
refuses a `Document` request whose origin is not the same origin as the asking
document (`ctx.origin`, already set per document), with
`ResourceFailed { reason: "cross-origin frame documents are not served to a
parent" }`. The parent cannot obtain the bytes even when it asks, whether
isolation is on or off.

`SetFrameIsolation` changes meaning: it states that the embedder can host child
sessions (it has a frame loader), not which frames are allowed. A renderer that
ignores it still cannot render a cross-site frame, because the broker refuses
the document.

**Tests.** `a_parent_that_asks_for_a_cross_origin_frame_document_is_refused`
(`swiftforge-net`), `a_cross_site_frame_is_isolated_without_the_embedder_saying_so`
(`swiftforge-browser`), `the_frame_document_never_enters_the_parent_process`
(`swiftforge-renderer`, through the real renderer: the parent asks, is refused,
and its box stays blank).

**Gate.** `cargo test -p swiftforge-net -p swiftforge-browser -p swiftforge-renderer
--no-fail-fast`; `c_abi_isolates_cross_site_frames` still green; the same fixture
with the `sf_page_set_frame_isolation` call **removed** still isolates.

### D2 — Site for a tab, origin for a frame

A tab keeps joining the process of its site (ADR 0010 D2: session affinity,
same-site cookies, and one process per site is the budget unit). A **frame
child** is keyed by origin and joins the parent's process only when it is
same-origin with the document that embeds it; two frames of one origin share one
child.

The thing an `<iframe>` must not reach is another origin's DOM, not another
site's. Two subdomains are two origins; putting them in one address space gives
the OS nothing to enforce.

**Tests.** `a_frame_of_another_origin_on_the_same_site_gets_its_own_process`
(through the C ABI: `sf_page_child_frames` answers 2 for `a.example` and
`b.example`), `two_frames_of_one_origin_share_one_child_process`,
`a_same_origin_frame_stays_in_its_parent` (no child process is created).

**Gate.** The three tests plus one fixture page with four frames of two origins,
on the out-of-process backend; the frame-stage numbers of that fixture do not
rise.

### D3 — One truth per frame: a cross-origin frame has a proxy, not a document

For a frame that is not same-origin with its embedder, the parent's script
model stops inventing a document:

- `contentDocument` answers `null`.
- `contentWindow` answers a `WindowProxy` that allows `postMessage`, the write
  side of `location` (`assign`, `replace`, `href =`), `length`, `closed`, and
  `top`/`parent`/`self` as further proxies; every other read is `undefined`, as a
  browser gives (`swiftforge-webapi/src/context/frames.rs`, split into
  `frames/proxy.rs`).
- `reaches()` fails **closed**: an unparseable URL is a refusal. The current
  "mirror/path documents carry no origin, so keep them readable" exception goes.

A same-origin frame keeps the nested `InteractivePage` model: same process, no
proxy, no change.

**Tests.** `a_cross_origin_content_document_is_null`,
`a_cross_origin_window_proxy_allows_post_message_and_refuses_a_document_read`,
`an_unparseable_frame_url_is_not_readable`,
`a_same_origin_frame_still_exposes_its_document`.

**Gate.** `cargo test -p swiftforge-webapi -p swiftforge-page --no-fail-fast`;
the Croissant probe (`swiftforge-bench/tests/croissant_render.rs`) renders the
same four pages.

### D4 — What a parent may do to a child

Allowed, each a message that already exists: **size** it (a new box size is a new
child viewport and a relayout), **move** it (a new offset, no restart), **scroll**
it (`Session::scroll_child_at`), **focus** it (the last click decides where the
keyboard goes), and **send it a task** (`postMessage`).

Forbidden, and enforced by the protocol's shape rather than by a check: read or
write its DOM, read its `document`/`localStorage`/`document.cookie`, read its
history, and navigate it synchronously. `QueryKind` gains no variant that names
a parent target and answers a child's document; a child's own navigation arrives
as `NavigationRequested` from the child, which the browser resolves.

**Tests.** `a_parent_never_reads_a_childs_dom` (a review test: every
`QueryKind` variant is asserted to be answerable by one document; the test fails
when one is added that is not),
`a_child_navigation_request_comes_from_the_child`.

**Gate.** The direction test in `swiftforge-ipc` plus the review test above.

### D5 — Composite the damage, and clip the parent's text

`recomposite` keeps a per-child damage list, translated into the parent's frame,
and blits only those rectangles; a parent scroll stays a row shift
(`shift_rows`). A parent glyph run whose box intersects a child's box is clipped
at composite time, so a positioned run cannot draw over a child's pixels.

**Tests.** `a_child_repaint_copies_only_its_damage_rects` (a pixel probe outside
the damage rect is unchanged, and a counter proves the copy covered the rect),
`a_parents_text_run_does_not_paint_over_a_child_frame`.

**Gate.** `docs/performance/frame-stages.md` gets a dated run of a fixture with
one child frame; the composite step does not grow.

### D6 — The ABI never blocks on a child

A `sf_*` call waits on the tab's own renderer only. A child is pumped inside the
parent's wait (`Session::pump_children`, `Duration::ZERO`), and every call that
must reach a child is bounded at 250 ms (`scroll_child_at`, `settle_frames`). A
child that misses the bound is a blank box, not a stalled tab. A synchronous DOM
call into a child stays forbidden (D4); `postMessage` is a task.

**Tests.** `a_slow_child_does_not_hold_a_click` (a child that sleeps 2 s: the
click returns in under 300 ms), `a_child_that_never_paints_leaves_a_blank_box_and_returns_in_250_ms`,
`a_key_into_a_child_is_bounded`.

**Gate.** The measured times in the test output; no `SF_ERR_*` change, so the C
header does not move.

### D7 — A crashed child paints a placeholder, restarts twice, logs once

The browser has no rasteriser and must not gain one, so the placeholder is a
solid fill: the box is filled with a defined neutral colour, the reason travels
once to the tab's console, and `sf_page_child_frames` reports the child as
crashed. The browser restarts a crashed child at most twice per document per
box; after that the box stays filled. One console line per death, not one per
pump.

**Tests.** `a_crashed_frame_paints_a_placeholder_colour`,
`a_crashed_frame_restarts_at_most_twice`, `a_crashed_frame_logs_one_line`
(`libc::kill` on the child pid, then pump).

**Gate.** `cargo test -p swiftforge-browser -p swiftforge-renderer --no-fail-fast`.

### D8 — One budget per tab, not per process

`RendererLimits` becomes the budget of a **tab and its children** together:
resident memory and CPU are summed over the tab's child processes, and the
number of children counts processes, not frames. Crossing the budget takes the
crash path, in report order (children first, then the tab's own renderer), and
the reason names the budget. The per-process caps stay as the inner bound.

**Tests.** `a_tabs_children_share_one_memory_budget`,
`crossing_the_tab_budget_kills_the_children_before_the_tab`.

**Gate.** `swiftforge-browser/src/limits.rs` tests plus a fixture that opens 8
children of one origin; the tab survives and the children do not.

### D9 — One sandbox profile, and the probe runs on a child

A child is started from the same `RendererCommand` as its parent, so it carries
the same seatbelt profile (`swiftforge-renderer/src/sandbox.rs`); hosting a third
party earns no extra allowance. The probe suite runs against a **child**
renderer, not only against a tab.

**Tests.** `a_child_renderer_cannot_open_a_socket`,
`a_child_renderer_cannot_write_a_file`.

**Gate.** `swiftforge-renderer/tests/sandbox.rs` extended; non-macOS still fails
closed (the renderer exits).

## The security claim, and when it may be made

In the style of ADR 0010's acceptance criteria, the frame part of the isolation
claim is made only when `fixtures/security/` (which does not exist yet) holds all
of these, and each runs through the real renderer and, where the claim reaches
the shell, through the C ABI:

| Fixture | What it proves |
| --- | --- |
| `frame-read-parent` | a cross-origin frame script cannot read `parent.document`, `parent.document.cookie` or `parent.localStorage` |
| `frame-ask-for-its-own-document` | a parent renderer that asks the broker for a cross-origin frame document is refused (D1) |
| `frame-same-site-different-origin` | two subdomains of one site cannot read each other (D2, D3) |
| `frame-crash` | killing a child leaves the parent intact, usable and repainted (D7) |
| `frame-budget` | 8 children cannot exceed the tab's budget (D8) |

Until they pass, `docs/security/threat-model.md` keeps its current row —
cross-site frames are isolated **only when the embedder installs a frame
loader** — and `docs/standards/parity.md` 3.10 keeps the same limit. Neither page
moves on this ADR alone.

## Alternatives

- **Leave it opt-in and document it.** No move, but an isolation the untrusted
  side can switch off is a policy, not a boundary: a compromised renderer keeps
  the frame's bytes, and the threat model would state a guarantee it does not
  have.
- **Origin-per-tab.** The strictest assignment, and it breaks what the tab rule
  is for: session affinity and same-site cookies need one process per site, and a
  tab's own origin is the tab.
- **Keep the placeholder document and widen `reaches()`.** Cheaper, but one
  frame would keep two documents: the placeholder has no layout, so a script
  reads a document the page never paints. D3 removes the model instead of
  teaching a second one to lie less.
- **One process per frame, no sharing.** A page with eight frames of one origin
  gets eight processes and eight budgets. The join is the tab rule applied to a
  frame (D2), and it costs nothing to enforce.
- **A GPU/compositor process for the boxes.** Out of scope while rasterisation
  is software (ADR 0010 D2); the browser already composites, and D5 makes that
  cheap enough.

## Consequences

- **Good.** The guarantee moves from a message to a broker rule, so it holds
  whatever the renderer does. One document model per frame. A broken frame stops
  spamming the console and stops being invisible. A tab has one budget, so
  embedding eight frames is no longer a way around it.
- **Cost.** A cross-site frame that cannot be isolated — the depth cap (3), the
  child cap (8), a child that fails to start — is now **blank** rather than drawn
  in the parent, with one console line. That is the fail-closed direction, and it
  is a visible behaviour change for a page that previously degraded gracefully.
- **Cost.** D2 raises the process count on pages that embed several subdomains.
  The caps bound it; a page still cannot exceed 8 children.
- **No new crate.** The family is the renderer session and the renderer process,
  both already named in the repository map (rule 7). The work lands inside
  `swiftforge-net`, `swiftforge-browser`, `swiftforge-page`, `swiftforge-webapi`
  and `swiftforge-renderer`.
- **No wire change for D1, D4, D6.** The protocol already carries the box, the
  target and the child's own messages; `SetFrameIsolation` keeps its name and
  changes its meaning, so `swiftforge_ffi.h` does not move.

## Files and line counts (measured 2026-12-11)

| File | Lines | Change |
| --- | --- | --- |
| `swiftforge-net/src/broker.rs` | 374 | D1: the frame-document rule (about 40 lines) |
| `swiftforge-browser/src/lib.rs` | 962 | D5: `blit`/`recomposite` move to a new `composite.rs` (about 120 lines); `lib.rs` loses about 110 and stays under 1000 |
| `swiftforge-browser/src/frames.rs` | 184 | D7: restart count and one-line console; the placeholder fill moves to `composite.rs` |
| `swiftforge-browser/src/limits.rs` | 116 | D8: the tab budget (about 80 lines) |
| `swiftforge-browser/src/pump.rs` | 437 | D8: sum the children's usage at the sample point |
| `swiftforge-page/src/interactive/frames.rs` | 372 | D2: report every cross-origin box; the `Site` comparison leaves the page |
| `swiftforge-webapi/src/context/frames.rs` | 772 | D3: the proxy moves to `frames/proxy.rs` (about 150 lines); this file drops to about 640 and stays under 1000 |
| `swiftforge-ffi/src/remote.rs` | 545 | D1: `set_frame_isolation` documents that the browser decides; no signature change |
| `swiftforge-ipc/src/message.rs` | 706 | D4/D7: `FrameBox` carries the crash flag; no new verb |
| `swiftforge-renderer/src/sandbox.rs` | 247 | D9: the probe covers a child |
| `swiftforge-renderer/src/renderer/frame.rs` | 233 | D2: the box list stops being conditional on the flag |

No file grows past 1000 lines, and no crate passes 20 000 (`swiftforge-net`
7 503, `swiftforge-browser` 2 570, `swiftforge-renderer` 6 648 today).
