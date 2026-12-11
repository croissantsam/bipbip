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
| WebGL 1 mipmaps: `texImage2D` at a level above zero, `generateMipmap`, the four `*_MIPMAP_*` min filters, and the level one pixel's footprint picks | `swiftforge-webapi/tests/webgl_raster.rs::a_mipmap_chain_averages_the_texels_so_a_minified_texture_is_smooth`, `a_level_above_zero_is_stored_and_sampled`, `a_level_the_chain_does_not_give_it_refuses_and_a_full_chain_is_accepted` |
| WebGL 1 stencil: `STENCIL_TEST`, `stencilFunc`, `stencilOp`, `stencilMask`, `clearStencil`, `clear(STENCIL_BUFFER_BIT)` | `webgl_raster.rs::a_stencil_mask_keeps_a_later_draw_inside_the_shape`, `the_stencil_operations_that_reject_and_invert_do_what_they_name` |
| WebGL 1 anti-aliasing: an edge keeps the covered fraction of the pixel, the `antialias` option turns it off, `getContextAttributes` reports it, and one draw call's coverage composites once so a shared edge does not blend twice | `webgl_raster.rs::the_edge_is_antialiased_by_default_and_stepped_when_the_page_says_so`, `antialias_false_paints_a_hard_edge` |
| WebGL 2: GLSL ES 3.00 (`#version 300 es`, `in`/`out`, `texture()`, an `out` colour the shader declares), vertex array objects, `drawArraysInstanced`/`drawElementsInstanced`, `vertexAttribDivisor`, framebuffer objects with `texStorage2D` and the colour copied back into the texture on unbind, and uniform blocks of `vec4` members read from a buffer | `swiftforge-webapi/tests/webgl2.rs::a_webgl2_context_reports_two_and_a_canvas_refuses_the_other_kind`, `a_version_300_shader_with_in_out_and_texture_paints`, `a_version_300_shader_that_writes_gl_fragcolor_is_refused`, `a_vertex_array_object_keeps_its_attribute_state`, `draw_arrays_instanced_paints_one_copy_per_instance`, `a_webgl1_context_does_not_expose_the_webgl2_api`, `draw_elements_instanced_paints_one_copy_per_instance`, `a_draw_into_a_framebuffer_lands_in_its_texture`, `a_framebuffer_without_an_attachment_is_incomplete_and_takes_no_draw`, `tex_storage_fixes_every_level_and_refuses_a_later_upload`, `a_uniform_block_member_comes_from_its_buffer`, `a_uniform_block_with_a_matrix_is_refused_with_a_reason` |
| SVG filters and masks, through the same decoder the page's inline `<svg>` uses | `swiftforge-render/tests/svg_filters.rs::a_gaussian_filter_blurs_the_edge_instead_of_leaving_it_stepped`, `a_mask_keeps_the_pixels_inside_it_and_hides_the_rest`, `a_document_with_a_filter_and_a_mask_paints_both` |
| `createPattern` from a canvas, an `<img>` or an `ImageData` | `swiftforge-webapi/tests/canvas_context.rs::a_pattern_repeats_its_source_across_the_fill`, `a_no_repeat_pattern_paints_only_its_own_tile`, `a_pattern_reads_another_canvas_as_its_source`; the tile pixels live in `CanvasRegistry`, not in the JS object, proven by `pattern::tests::a_large_tile_lives_in_rust_and_the_object_carries_only_an_id` and `canvas_context.rs::a_large_pattern_source_keeps_its_pixels_out_of_the_js_object` |

The AVIF crates are pinned (`avif-decode =1.0.1`, `aom-decode =0.2.13`) to keep
Rust 1.80, and `cmake` is a documented build requirement.

## Work, in this order

1. **`<video>`/`<audio>` — decided and half built (2026-12-11).** The decision is
   ADR 0061: the platform codec, never a bundled decoder. What is done: MP4
   demuxing (`swiftforge-media-codec/src/mp4.rs`), H.264/HEVC/VP9/AV1 decode
   through VideoToolbox (`swiftforge-video-decode`), the element's metadata,
   transport and picture (`swiftforge-media`), and the paint path inside the
   box (`swiftforge-page/src/interactive/media.rs`). Tests:
   `swiftforge-page/tests/media.rs::a_video_paints_a_decoded_frame_inside_its_box`,
   `swiftforge-webapi/tests/media.rs::the_playhead_decodes_to_the_picture_on_screen`,
   `swiftforge-video-decode/tests/decode.rs` (one per codec). What is left: the
   MP4/WebM audio track (AAC/Opus) and an output device in the shell, the
   engine's own VP8/VP9 picture in WebM, and EME. MSE now has a first slice
   (one whole file per `MediaSource`, ADR 0069); fragmented segments are next.
   WebCodecs has its first slice too: `VideoDecoder`, `EncodedVideoChunk` and
   `VideoFrame` over the same decoder (ADR 0070); an encoder and an audio
   decoder are next. `captureStream()` has its first slice (a live track read as
   `VideoFrame`s, ADR 0073); a frame queue, `srcObject` and a stream consumer are
   next.
2. **WebGPU — slice 1 done (2026-12-11).** ADR 0065 fixed the shape: a crate of its
   own (`swiftforge-webgpu`) that owns the object model, WGSL and the validation,
   painting through the same rasterizer, with `swiftforge-webapi` binding
   `navigator.gpu` above it. The first slice is clear and triangles: the two
   Promises, `configure`, `createShaderModule`, `createRenderPipeline`,
   `createBuffer`/`queue.writeBuffer`, a render pass with `setPipeline`,
   `setVertexBuffer` and `draw`, then `queue.submit`. Size, honestly: 2,500–3,500
   lines over several sessions. What is done: `navigator.gpu`, the two
   Promises, `getContext("webgpu")`, one WGSL `@vertex`/`@fragment` pair, a
   render pipeline, one vertex buffer, a render pass that paints at
   `queue.submit`, indexed draws, several draws per pass, a depth test and
   `samples: 4`, instancing with `@builtin(instance_index)`, and
   `pushErrorScope`/`popErrorScope` (`swiftforge-webapi/tests/webgpu.rs`).
   Textures work too: one varying struct carries a `vec2f`, a bind group
   binds an `rgba8unorm` texture and a nearest sampler, and
   `textureSample` reads it. Compute works too: a `@compute` pipeline writes
   a storage buffer and `dispatchWorkgroups` runs it at `submit`. What is left:
   the `onuncapturederror` event, and compute bodies with expressions.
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
