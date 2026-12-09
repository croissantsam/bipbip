# ADR 0009 — M10 browser usability & security

Status: Accepted
Date: 2026-11-28

## Context

M9 completed the runtime. M10 covers browser usability (history, bookmarks,
downloads, a11y foundations) and security (threat model, hardening, isolation
strategy) for a research browser that is explicitly not yet production-secure.

## Decision

- **Session history**: per-page back/forward with a history list + position.
  `commit_history` truncates forward entries on a new navigation. FFI exposes
  `sf_page_go_back/forward`, `sf_page_can_go_back/forward`, `sf_page_history_len`.
  History navigation reloads without corrupting the forward list (save/restore).
- **Bookmarks**: a simple in-memory `(title,url)` store on the engine with
  `sf_engine_add_bookmark` / `sf_engine_bookmark_count`. No persistence yet.
  > Update (2026-12-07): the engine-side bookmark symbols were removed. The
  > shell's `BookmarksStore` (`macos/Shell/BookmarksStore.swift`) is now the
  > single source of truth and persists the list as JSON in
  > `~/Library/Application Support/SwiftForge/bookmarks.json`.
- **Shell UI**: back/forward buttons wired and enabled/disabled from history
  state; status bar shows M10.
- **Security hardening**:
  - HTML input capped at 16 MiB before parse.
  - DOM node cap (`set_max_nodes`, default 100k).
  - JS call-depth guard lowered to 128 (native stack safety) + loop/microtask
    iteration guards.
  - TLS always validated; only http/https/file schemes; no privileged schemes.
  - No JIT (reduced memory-safety surface).
- **Threat model** (`docs/security/threat-model.md`): single-process, no site
  isolation/sandbox, untrusted-input handling, planned multi-process isolation
  and fuzzing.
  > Superseded by ADR 0010: the engine now runs out of process, one sandboxed
  > renderer per site, with brokered networking and resource limits. "Single
  > process" describes M10 only.
- **Accessibility foundations** (`docs/standards/accessibility.md`): stable
  NodeIds, node kinds, layout geometry, and events enable a future a11y tree;
  no a11y tree / focus / ARIA yet (documented gaps).
- **Downloads**: deferred (UI + brokered IO), documented as a gap.

## Consequences

- The browser is more usable (history/bookmarks) and more robust against resource
  exhaustion, but remains a single-process research browser — not secure for
  untrusted browsing.
- 116 workspace tests pass; app builds and launches.

## Verification

- `cargo test --workspace` -> 116 tests (ffi history, page security).
- `xcodebuild` succeeds; app launches with back/forward wired.