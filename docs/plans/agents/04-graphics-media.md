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
| WebGL 1 varyings, interpolated across the triangle | `swiftforge-webapi/tests/webgl_shading.rs::a_varying_is_interpolated_between_the_vertices` |
| WebGL 1 RGBA textures: `texImage2D` from a typed array or a source, nearest and linear filtering, repeat and clamp | `webgl_shading.rs::a_texture_reaches_the_fragment_shader`, `a_texture_source_is_read_from_an_image_data` |
| WebGL 1 depth: `DEPTH_TEST`, `depthFunc`, `depthMask`, `clear(DEPTH_BUFFER_BIT)` | `webgl_shading.rs::a_nearer_triangle_wins_the_depth_test`, `clearing_the_depth_buffer_lets_the_far_triangle_paint_again` |
| `createPattern` from a canvas, an `<img>` or an `ImageData` | `swiftforge-webapi/tests/canvas_context.rs::a_pattern_repeats_its_source_across_the_fill`, `a_no_repeat_pattern_paints_only_its_own_tile`, `a_pattern_reads_another_canvas_as_its_source`; the tile pixels live in `CanvasRegistry`, not in the JS object, proven by `pattern::tests::a_large_tile_lives_in_rust_and_the_object_carries_only_an_id` and `canvas_context.rs::a_large_pattern_source_keeps_its_pixels_out_of_the_js_object` |

The AVIF crates are pinned (`avif-decode =1.0.1`, `aom-decode =0.2.13`) to keep
Rust 1.80, and `cmake` is a documented build requirement.

## Work, in this order

1. **`<video>`/`<audio>`.** Blocked on one decision: a platform codec
   (VideoToolbox, an OS service under rule 1) or a bundled decoder. Nothing was
   written, because the choice must be documented in the same change.
   Tests when it is made: `swiftforge-page/tests/media.rs::a_video_paints_a_decoded_frame_inside_its_box`,
   `swiftforge-webapi/tests/media.rs::play_advances_current_time_and_pause_stops_it`.
2. **WebGL 2.** `getContext("webgl2")` answers `null` today. A WebGL 2 context
   needs GLSL ES 3.00 (`#version 300 es`, `in`/`out`, `texture()`), vertex array
   objects and instanced draws on the same software rasterizer; do not return a
   context that cannot run a WebGL 2 shader, because that trades an honest
   `null` for a false one.
3. **A radial gradient's inner radius**, glyph outlines (text paints one block
   per advance), `repeat-x`/`repeat-y` tiling in one direction only, and
   `OffscreenCanvas`, `Path2D` and `ImageBitmap`.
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
