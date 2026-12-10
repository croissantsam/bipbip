# Stream 04 — graphics, media and image formats (plan step 10)

Mission: paint what Chrome paints beyond a software 2D canvas — WebGL, canvas
text, video and audio, and the image formats sites send.

Own: `rust/crates/swiftforge-render/**`,
`swiftforge-webapi/src/dom/canvas.rs`, new `swiftforge-webapi/src/dom/webgl*`
and `swiftforge-webapi/src/media*`, new
`swiftforge-page/tests/{webgl,canvas_text,media}.rs`,
`swiftforge-render/tests/image_formats.rs`, `swiftforge-webapi/tests/webaudio.rs`.

Do not touch: `swiftforge-css`, `swiftforge-layout`, `swiftforge-js`,
`swiftforge-net` (stream 05), the shell, the FFI.

## Work, in this order

1. **Canvas text.** `fillText`/`strokeText` paint the shaped run; `measureText`
   answers a real width. Use the page's own shaper (`swiftforge-text`), not a
   second one.
   Test: `swiftforge-page/tests/canvas_text.rs::fill_text_paints_the_shaped_run_inside_the_box`.
2. **Canvas gradients and patterns, `toDataURL`.** Today `toDataURL` returns
   `"data:,"`. Make it encode the real surface.
   Test: `to_data_url_returns_the_pixels_the_canvas_drew` (same file).
3. **WebGL.** `getContext("webgl")` answers a context, and a cleared canvas
   reaches the page pixels. Reads must respect the origin policy before
   `readPixels` exists.
   Test: `swiftforge-page/tests/webgl.rs::a_cleared_webgl_canvas_reaches_the_page_pixels`.
4. **Image formats.** WebP first, then AVIF. The `image` crate currently has
   `png`, `jpeg`, `gif` only.
   Tests: `swiftforge-render/tests/image_formats.rs::a_webp_image_decodes_to_its_pixels`,
   `an_avif_image_decodes_to_its_pixels`.
5. **Media.** `<video>`/`<audio>` element, decode, paint the frame inside the
   box, `play`/`pause` against the frame clock.
   Tests: `swiftforge-page/tests/media.rs::a_video_paints_a_decoded_frame_inside_its_box`,
   `swiftforge-webapi/tests/media.rs::play_advances_current_time_and_pause_stops_it`.
6. **Web Audio** last: an oscillator reaches an analyser at its frequency.
   Test: `swiftforge-webapi/tests/webaudio.rs::an_oscillator_reaches_an_analyser_at_its_frequency`.

## Traps

- Platform codecs are allowed as OS services (`AGENTS.md` rule 1) and must be
  documented in the same change: which library, which licence, why.
- GPU work goes **beside** the software rasterizer, never in place of it. The
  software path stays the reference for `swiftforge-oracle`.
- A canvas side above 4096 px is clamped today; keep that limit or raise it with
  a test that shows memory stays bounded.

## Commands

```sh
cargo test -p swiftforge-render
cargo test -p swiftforge-webapi
cargo test -p swiftforge-page
```

## Done when

- Each test reaches pixels or a decoded frame, not a struct field.
- The richer canvas surface is written into `compat.md`'s canvas row by the lead
  (send the exact text).
- New dependencies are one line each, licence noted.
