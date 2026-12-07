# 0041 — The shell queues what arrives during a load

Status: accepted (2026-12-06).

## Context

The engine is thread-confined and the shell obeys with a single serial thread:
every FFI call goes through `EngineThread` (`swiftforge.engine`, a 64 MB stack) via
`SFEngineThread.sync`/`async`, and `sync` **blocks the caller** on an
`NSCondition` until the job has run.

A load is one such job, and it is synchronous: `sf_page_load_url` and
`sf_page_load_file` return only once the document is fetched, parsed, laid out
and rendered. The FFI has no cancellation: nothing named `cancel` or `abort`
exists on a page, so a load in flight cannot be called off, shortened or
superseded — it runs to completion. On the Croissant home page that is roughly
0.6–2 s, and the window must stay interactive throughout.

That leaves the shell with only two ways to touch the engine while a load runs,
both unusable: `sync` would freeze the window for the whole load, and `async`
would land after it with no ordering relative to the shell's own state (tabs,
active index, address bar all live on the main thread).

Before this decision the shell simply refused: `guard !loading else { return }`
in the click handler, ⌘T/⌘W, ◀/▶/⟳ and address submission. A press made during a
load was silently dropped — including the address the user had just typed and
confirmed, which is the case that started this work.

## Decision

**The controller keeps three reserves and drains them when the load ends.** One
`request(_:)`/`run(_:)` pair per family makes the choice in one place, so no call
site decides on its own.

- **Navigation (`pendingNavigation`)**: `.address(url)`, `.reload`, `.back`,
  `.forward`. Only the destination matters, so the last one replaces the others.
- **Tab commands (`pendingTabCommands: [TabCommand]`)**: `.open`, `.close`. Each
  press is its own tab, so these stack.
- **Selection (`pendingSelection: Int?`)**: a click on the strip. The last click
  wins, and it is stored as an index — safe because a load is the only time a
  click is recorded and during a load no tab can be added or closed.
- **Pointer and wheel (`pendingPointer`, `pendingWheel`)**: the last pointer
  position and the summed wheel step, replayed after the navigation so they land
  on the page it leaves showing.

Drain order, in `runPendingRequests()`: the waiting click first (its index still
names the tab the user pointed at; the closings below shift indices), then
⌘T/⌘W in press order, then the last navigation. Opening a tab starts a load of
its own, which stops the drain — what is left waits for that load, which is how a
⌘T and an address given in the same load end up in the new tab. A retried
failure drains the same way, from the same two completion paths in `performLoad`.

**The address bar states one rule and follows it from one place.**
`addressShown` is the address waiting for a load if there is one, else the active
tab's URL; `refreshAddress()` writes it unless the field editor is attached
(nobody's typing is eaten by a load ending). Everything that updates the display
goes through `refreshAddress`; the only exception is a submitted address, which
`go(to:)` writes itself so the bar shows the normalised URL at once.
`controlTextDidEndEditing` writes `addressShown` directly, because AppKit still
has the field editor attached when editing ends — and it skips the write on
Return, since the delegate runs **before** the field's action (proven by
mutation; without the guard, Return was swallowed).

**A ⌘T does not look at the navigation reserve.** An earlier version let a last
⌘T consume a waiting address as the new tab's own URL (`newTabURL()`), saving one
home load. It was removed: it was the only place where one reserve read another,
and it bought a corner case (⌘T plus an address inside the same ~1 s load) at the
price of the most intricate tests. The cost is now explicit: the new tab loads
the home page, then the address, so its history is `[home, address]` and Back
returns to the home page instead of being inert —
`testANewTabWithAWaitingAddressKeepsTheHomeEntryBehindIt` pins exactly that.

## Consequences

- Nothing typed, pressed or turned during a load is lost; it lands when the load
  ends, in a fixed order. 21 of the 31 `TabsTests` (72 in the suite) drive a load
  in flight or a field being typed in; every reserve and every guard above is
  pinned by at least one of them, and each was proven by mutation rather than by
  asserting the test looks right.
- The shell still runs **one load at a time** (`loading: Bool`). That is what
  makes the reserves small: no queue per tab, no per-tab overlay, and the load
  that finishes always belongs to the tab still showing.
- The status line names what waits, in the order it will run, at the head of the
  line (`Waiting: ⌘T, address, scroll  ·  State: …`) because the label truncates
  at its end, and drops it once the file has drained — a press lands late rather
  than failing, and now says so. A hover is left out: a pointer crossing the page
  during a load would keep the line moving for no one.
- The tests observe all of this through `Waiting.until`, which now fails at the
  line that called it when its deadline passes: a state that never arrives is
  reported where it stalled, not by the assertion that happens to run next.
- A pointer position and a wheel step are replayed after the drain, on the page
  it leaves showing: the last pointer position wins (a position is a state) and
  the wheel deltas add up (a scroll is a displacement), the wheel first so the
  pointer is hit-tested against the content the scroll revealed.
- `contentClicked`, `renderCurrentPage` and `presentCurrentFrame` still return
  early while a load runs: a click on the page and the animation tick are
  dropped rather than queued. Only tab clicks, ⌘T/⌘W, the four navigation
  commands, the pointer and the wheel are kept.

## Alternatives

- **Disable the strip and the bar while loading.** Simplest, and what a browser
  without a queue does; rejected because losing a submitted address is precisely
  the bug this work exists to fix.
- **One `PendingAction?`, last wins for everything.** About half the code, but it
  loses “two ⌘T = two tabs”, the click-before-closings order, and any ordering
  between a click and a navigation.
- **Queue on the engine thread (`SFEngineThread.async`).** No reserve in the
  shell, but tab state lives on the main thread and jobs would run in an order
  the controller cannot see; the shell would lose its single point of truth.
- **Cancel and supersede, as real browsers do.** Would delete the whole layer.
  Not available: a page has no cancellation, so a second request cannot preempt
  the first.

## Limits

- A load can only be **deferred**, never interrupted. Deleting this machinery
  needs a cancellable load at the boundary (`sf_page_cancel_load`, or an engine
  thread per page) — not a refactor of the controller.
- The reserves are not persisted and not observable; they are a UI-side buffer,
  not a scheduler.
