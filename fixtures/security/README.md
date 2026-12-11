# Adversarial frame fixtures (ADR 0057)

One directory per claim. Each holds the pages a test loads through the real
engine; the test is named in the table below. The list comes from ADR 0057,
"The security claim, and when it may be made".

| Fixture | What it must prove | Test today |
| --- | --- | --- |
| `frame-read-parent` | A cross-origin frame script cannot read `parent.document`, `parent.document.cookie` or `parent.localStorage`. | **Half wired.** The parent's read of the frame is refused: `swiftforge-page/tests/security_frames.rs::a_cross_origin_frame_hands_its_parent_no_document`. The other direction cannot pass yet — see "Known hole" below. |
| `frame-ask-for-its-own-document` | A parent renderer that asks the broker for a cross-origin frame document is refused. | **Not wired.** Needs ADR 0057 D1 (the broker rule). The test belongs in `swiftforge-net` over `FetcherBroker`, not in a page test. |
| `frame-same-site-different-origin` | Two subdomains of one site cannot read each other. | **Wired:** `swiftforge-page/tests/security_frames.rs::two_subdomains_of_one_site_cannot_read_each_other`. |
| `frame-crash` | Killing a child leaves the parent intact, usable and repainted. | **Not wired.** Needs a real renderer session and a child process to kill; it belongs in `swiftforge-renderer/tests/`. |
| `frame-budget` | 8 children cannot exceed the tab's budget. | **Not wired.** Needs ADR 0057 D8 (one budget per tab). |

A fixture that is not wired is not coverage. The rows above say so, and
`docs/standards/parity.md` and `docs/security/threat-model.md` keep their
conditional row until every one of the five passes.

## Known hole, pinned by `frame-read-parent/child.html`

The child's `parent` is its **own** window: `install_globals` defines `self`,
`top` and `parent` as the same object in every context
(`swiftforge-webapi/src/context/install.rs`). So a child script's `parent.document`
answers its own document instead of being refused. No test asserts a value for
that line today: `child.html` only records the outcome in `window.__probe`.
ADR 0057 D3 (a proxy document, not a stand-in) is the change that turns the
read into a refusal.

## Running through the real renderer

The two wired tests drive `InteractivePage`, which is the same crate the
renderer process runs, with `MockFetcher` for the two origins. ADR 0057 asks
each fixture to also run through `Renderer` and, where the claim reaches the
shell, through the C ABI. That second run needs D1 and D3 and is not in the
tree yet.
