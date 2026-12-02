# M10 — Security threat model & hardening

Status: research browser, **not** a secure general-purpose browser. This document
records the current posture and the plan; it is not a security audit.

## Architecture & isolation

- Single-process: the Rust engine, JS runtime, and renderer share one address
  space. There is **no site isolation** and no sandbox. A malicious page can
  exercise any engine bug in-process.
- Plan (future): multi-process site isolation (renderer per site), a sandboxed
  renderer with no filesystem/network except via a brokered IPC channel, and a
  privileged browser process. Until then, treat the browser as untrusted-input
  research software.
- The design for that plan — process roles, IPC, origin/SOP/CORS/CSP policy,
  cookies/storage/permissions, sandbox, phases and the target profile — is
  [ADR 0010](../decisions/0010-process-isolation-and-origin-model.md)
  (status: proposed). Nothing in it is implemented yet; this file remains the
  description of the *current* posture.

## Trust boundaries

- All downloaded HTML/CSS/JS/SVG/images are **untrusted**. Parsers must bound
  memory and recursion.
- The JS runtime is not a security boundary; it shares memory with the engine.

## Current hardening (implemented)

- **Input size cap**: HTML input is truncated to 16 MiB before parsing
  (`InteractivePage::new`) to bound parse/memory cost.
- **DOM node cap**: `InteractivePage::set_max_nodes` (default 100k) bounds DOM
  growth for resource exhaustion resistance.
- **Call-depth guard**: the JS interpreter caps recursion (MAX_DEPTH 2000) and
  loops/microtasks have iteration guards to prevent runaway execution.
- **TLS validation always on**: the ureq fetcher never ignores certificate
  errors; unsupported schemes are rejected; only http/https/file are handled.
- **No privileged schemes**: local files load only via explicit file:// with a
  path; no `javascript:`/`data:` execution of privileged content.
- **No JIT**: removes a large class of memory-safety attack surface (for now).

## Known gaps / risks

- No process isolation, no sandbox, no CSP enforcement, no origin model
  (design: ADR 0010; phase 1 has not started).
- Reference-counted JS memory (no GC) — long-running pages can grow unbounded
  within the node cap; cycles leak.
- Parsers are subsets; fuzzing is not yet wired (planned: HTML/CSS/JS/URL).
- No certificate pinning, HSTS, or mixed-content blocking yet.

## Fuzzing (planned)

Add `cargo-fuzz` targets for the HTML tokenizer/parser, CSS parser, JS parser,
and URL handling, with memory/resource limits, run in unprivileged environments.

## Reporting

Do not claim production security. Any security-relevant change must update this
file and add a regression test where feasible.