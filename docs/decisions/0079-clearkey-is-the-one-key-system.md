# 0079 — ClearKey is the one key system

Status: accepted (2026-12-12). Implemented: the EME objects for
`org.w3.clearkey`, ClearKey init data and license reading, AES-128-CTR sample
decryption, and the test that a session's key decrypts a sample. Not implemented:
any other key system, and a `<video>` that reads encrypted samples.

## Context

ADR 0061 recorded EME/DRM as absent, and the matrix said so. A page that checks
for `navigator.requestMediaKeySystemAccess` or waits for an `encrypted` event
found nothing, so a DRM-gated player could not start at all.

The full EME surface ends at a Content Decryption Module: Widevine, PlayReady
and FairPlay are licensed, platform-specific binaries with their own update
path, and embedding one is not a decision this engine can take casually.
ClearKey is different: the spec defines it, its license is JSON, its key is
AES-128, and it needs no platform service or certificate chain. It is also the
key system the W3C's own tests use, so it exercises the engine's EME plumbing
without a vendor.

## Decision

**The engine implements the ClearKey key system only, in a crate of its own, and
the sample decryptor reads the keys a session installed.**

- New crate `swiftforge-eme` owns the page objects:
  `navigator.requestMediaKeySystemAccess`, `MediaKeySystemAccess`,
  `MediaKeys` and `MediaKeySession`, with `generateRequest`, `update`, `close`,
  `remove`, `keyStatuses` and the `message`/`keystatuseschange` events. The only
  accepted key system is `org.w3.clearkey`; any other name is a
  `NotSupportedError`, not an empty success.
- `generateRequest('keyids', …)` reads the key ids the init data names
  (`{"kids":[…]}`), or the 16 raw bytes of a `cenc` key id, and fires the
  license request. `update` reads the ClearKey license
  (`{"keys":[{"kty":"oct","kid":"…","k":"…"}]}`), installs its keys and reports
  them as `usable`.
- Both documents use unpadded base64url, so `swiftforge-eme/src/clearkey.rs`
  owns that decoder as well as a small JSON reader. A document it cannot read
  yields no key; it never guesses one.
- `swiftforge-eme/src/aes.rs` is AES-128 in counter mode. The engine bundles no
  cipher crate: the algorithm is small, the test is the NIST vector, and a new
  dependency is a licence and update surface that is not worth it here.
- The keys a session installs live on the page's thread, and
  `swiftforge_eme::decrypt_sample(kid, iv, data)` is the engine's sample path:
  it answers the plaintext only when that key id is usable. A media path calls
  it with the sample's own IV.

## Limits, stated rather than hidden

- **A `<video>` does not read encrypted samples yet.** It neither raises
  `encrypted` nor decrypts a sample. The session path and the decryptor are
  real, and the test joins them; the media element's CENC sample path (the
  `encv` sample entry, the per-sample IV and the `pssh` init data) is the next
  slice. Until then no element consumes these keys.
- No Widevine, PlayReady or FairPlay, no persistent session, no server
  certificate, no `remove()` of a key, and no `HTMLMediaElement.setMediaKeys`
  binding.
- `encrypted` events, and the `cenc` init data from a real `pssh` box, belong to
  the media element slice above.

## Consequences

- The page's own path is proven:
  `swiftforge-host-tests/tests/media.rs::a_clearkey_session_decrypts_a_sample`
  asks for ClearKey, creates a session, raises the license request, installs the
  license, reads the key as `usable`, and then the engine decrypts an AES-CTR
  ciphertext with that key id to the NIST plaintext. A session that stored the
  key and a decryptor that never saw it cannot both pass.
- The cipher is proven against NIST SP 800-38A F.5.1 in the crate's own unit
  test, and the license and init-data readers have unit tests of their own.
- A machine or a build on any target can run ClearKey: it needs no OS service.
- Nothing is benchmarked.

## Alternatives

- **A platform CDM behind the same objects.** Rejected for now: it is a licensed
  binary per OS, and the page-facing part would be the same work this ADR does.
- **A bundled open CDM.** Rejected: a large C/C++ dependency, another build
  system, and a licence the project would have to carry.
- **A stub that resolves `requestMediaKeySystemAccess` and never decrypts.**
  Rejected by rule 2, and the reason the media limit is written down instead.
