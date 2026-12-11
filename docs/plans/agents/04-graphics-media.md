# Stream 04 — graphics, media and image formats (plan step 10)

Mission: paint what Chrome paints beyond a software 2D canvas — WebGL, canvas
text, video and audio, and the image formats sites send.

Own: `rust/crates/swiftforge-render/**`,
`swiftforge-webapi/src/dom/{canvas,canvas_state,canvas_text,canvas_gradient}.rs`,
new `swiftforge-webapi/src/dom/webgl*` and `src/media*`,
`swiftforge-page/tests/{webgl,canvas_text,media}.rs`,
`swiftforge-render/tests/image_formats.rs`, `swiftforge-webapi/tests/{webaudio,canvas_context}.rs`.

Do not touch: `swiftforge-css`, `swiftforge-layout`, `swiftforge-js`,
`swiftforge-net`, the shell, the FFI.

## Status on 2026-12-10 — done

| Item | Test |
|---|---|
| WebP decode | `swiftforge-render/tests/image_formats.rs::a_webp_image_decodes_to_its_pixels` |
| AVIF still decode | `image_formats.rs::an_avif_image_decodes_to_its_pixels` |
| Canvas text: `fillText`/`strokeText` paint the shaped run, `measureText` a real width | `swiftforge-page/tests/canvas_text.rs::fill_text_paints_the_shaped_run_inside_the_box`, `measure_text_answers_the_shaped_width` |
| Linear and radial gradients; a stop added after `fillStyle` was assigned still applies | `swiftforge-webapi/tests/canvas_context.rs::a_linear_gradient_paints_its_start_colour_and_its_end_colour`, `a_radial_gradient_is_bright_at_its_centre_and_dark_past_its_radius`, `a_stop_added_after_the_assignment_is_part_of_the_fill`, `a_gradient_with_no_stop_paints_nothing`, `an_out_of_range_stop_offset_is_refused` |
| `toDataURL` answers a real PNG | `canvas_text.rs::to_data_url_returns_the_pixels_the_canvas_drew` |
| Web Audio: oscillator → gain → analyser | `swiftforge-webapi/tests/webaudio.rs::an_oscillator_reaches_an_analyser_at_its_frequency`, `a_gain_at_zero_silences_the_analyser` |
| `createPattern` (`repeat`, `repeat-x`, `repeat-y`, `no-repeat`) from a canvas, `<img>` or `ImageData` source | `swiftforge-webapi/tests/canvas_context.rs::a_repeated_pattern_tiles_its_source_across_the_fill`, `a_repeat_x_pattern_tiles_across_but_not_down`, `a_no_repeat_pattern_paints_the_tile_once`; `swiftforge-page/tests/canvas.rs::a_pattern_fill_reaches_the_page_pixels` |
| A concentric radial gradient's inner radius | `canvas_context.rs::a_radial_gradient_with_an_inner_radius_is_hollow_at_its_centre` |

The AVIF crates are pinned (`avif-decode =1.0.1`, `aom-decode =0.2.13`) to keep
Rust 1.80, and `cmake` is a documented build requirement.

## Work, in this order

1. **`<video>`/`<audio>`.** Blocked on one decision: a platform codec
   (VideoToolbox, an OS service under rule 1) or a bundled decoder. Nothing was
   written, because the choice must be documented in the same change.
   Tests when it is made: `swiftforge-page/tests/media.rs::a_video_paints_a_decoded_frame_inside_its_box`,
   `swiftforge-webapi/tests/media.rs::play_advances_current_time_and_pause_stops_it`.
2. **WebGL.** `getContext("webgl")` answers `null` today, as a browser without
   WebGL does.
   Test: `swiftforge-page/tests/webgl.rs::a_cleared_webgl_canvas_reaches_the_page_pixels`.
3. **Glyph outlines** (text paints one block per advance), a pattern's own
   transform, and an eccentric radial gradient's inner radius.
4. **WebCodecs** last: it needs the same codec decision as item 1.

## Traps

- Platform codecs are allowed as OS services and must be documented with their
  licence.
- GPU work goes **beside** the software rasterizer, never in place of it.
- A canvas side above 4096 px is clamped; keep it or raise it with a memory test.
- The AVIF pins are load-bearing: raising them raises the workspace MSRV in the
  same change.

## Commands

```sh
cargo test -p swiftforge-render
cargo test -p swiftforge-webapi --test canvas_context --test webaudio
cargo test -p swiftforge-page --test canvas_text
```

## Done when

- Each test reaches pixels or a decoded frame, not a struct field.
- The lead gets the exact canvas / media row text for `compat.md` and
  `parity.md`.
