# Documentation index

Read the page for the task, not the whole tree. `AGENTS.md` at the repository
root has the build commands, the crate map and the rules.

## Architecture

- `architecture/overview.md` — how the Rust engine, the C ABI and the Swift
  shell fit; threading; status codes. **Start here.**

## Engineering

The working rules. `AGENTS.md` is the short contract; these pages hold the
procedure.

- `engineering/rust-guidelines.md` — **single source** for the hard file and
  crate limits, the size targets and the crate-separation rules. Read it before
  creating, splitting or merging a crate.
- `engineering/testing.md` — the commands, the "run only what changed" steps,
  the safety rules and the hand-off report.
- `engineering/crate-map.md` — where code lives and which family each crate
  owns. Read it before you look for an owner.
- `engineering/workflow.md` — how to change something, parallel work,
  conventions and the definition of done.

## Standards (capability matrices)

Each row says what the engine does, how it is tested, and what is missing. Read
the one for the layer you touch, then keep it true.

- `standards/css.md` — selectors, cascade, box layout properties, borders,
  shadows, animation.
- `standards/layout.md` — block, inline, flex, grid, tables, positioning,
  scroll, damage tracking.
- `standards/js.md` — the JavaScript matrix **index**: language, built-ins,
  host objects, execution model, reproducing. One page per area under
  `standards/js/`.
- `standards/html.md` — tokenizer and tree builder.
- `standards/networking.md` — HTTP, cookies, cache, security posture.
- `standards/eventloop.md` — task and microtask ordering, budgets, preemption.
- `standards/gc.md` — reference counting plus the cycle collector, measurements
  and knobs.
- `standards/accessibility.md` — what exists and what is a documented gap.
- `standards/compat.md` — how real frameworks and Speedometer fare today.
- `standards/parity.md` — **start here to see the direction**: one row per
  feature area, what exists with its test and what is missing, and the
  `plans/chrome-parity.md` step that closes each gap. The target is full Chrome
  parity; no capability is excluded.

## Decisions (ADRs)

`docs/decisions/`, files `0001` to `0081`, numbered, oldest first. An accepted
ADR is history: to change a decision, add a new ADR and a "Superseded by" line.
`0010` (process isolation and origin model) is the longest; read its phase table
first.

## Security

- `security/threat-model.md` — what is enforced, what is open, and the reporting
  rule. Update it with any security-relevant change.

## Performance

- `performance/speedometer.md` — the measurement protocol and the anti-cheating
  policy.
- `performance/frame-stages.md` — dated runs of the frame-stage test: what a
  mutation frame costs in cascade (setup, match, apply, CSS), layout, display
  and raster. Log; append only.
- `performance/scroll-and-layers.md` — dated runs of the scroll-frame test:
  how many paint ops a scroll step repaints when the page carries a
  `position: fixed` or `position: sticky` layer, at 1x and 2x. Plan step 6b; no
  speed claim. Log; append only.
- `performance/speedometer-run.md` — dated run reports, one section per pass.
  That file is a log: the block under the title states the current state (14 of
  20 suites answer OK, 6 fail on an uncaught page error of their own,
  2026-12-10, fifth run); the later sections are history. The 17-of-20 count in
  the first 2026-12-10 section is known wrong and the block says why.

## Plans

- `plans/streaming-hydration.md` — React 19 / TanStack streaming hydration.
- `plans/google-com.md` — the Google.com target and its phase checklist.
- `plans/chrome-parity.md` — steps 1 to 15 toward full Chrome parity, with the
  test that proves each one. Step 1 (Canvas 2D) is done; 2 to 15 are open.
- `plans/test262-100.md` — the path from the measured 23.5 % to 100 % of a
  pinned test262 checkout: phases, proof tests and exit gates.
- `plans/wpt-css-100.md` — the same for the WPT CSS reftests: the measured
  **40.0 %** (7 571 of 18 930, 2026-12-12), the ordered clusters, the phases and
  what "100 %" means (the `testharness.js` half of the suite counts).
- `plans/agents/` — one brief per parallel agent: `README.md` (index, file
  ownership, waves) plus one file per stream, so several can work at once
  without touching the same file.

## History

- `handoff/README.md` — append-only work log: the newest day, plus the index of
  the archived days. French, one section per agent, never edited.

## Ground truth outside `docs/`

- `README.md` — requirements, build, run, environment variables.
- `AGENTS.md` — the working contract for agents.
- `instruction (3).md` — the original project brief and goals.

## Updating docs

- A behaviour change updates the matrix row in `docs/standards/` in the same
  change, with the test name that proves it.
- A structural decision gets a new ADR; numbers are never reused.
- A measurement records its date, command and hardware. No number without a run.
