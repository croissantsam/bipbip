# Media fixtures

Test inputs, not build output. Each is one second of a solid red 64x64 picture
at 10 fps, one key frame (`-g 10`) and nine predicted samples:

```sh
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libx264 -profile:v baseline -g 10 -movflags +faststart red-h264.mp4
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libx265 -x265-params log-level=error:keyint=10:min-keyint=10 \
       -tag:v hvc1 red-hevc.mp4
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libvpx-vp9 -g 10 red-vp9.mp4
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libsvtav1 -cpu-used 8 -g 10 red-av1.mp4

# WebM and Matroska, the same one second.
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libvpx -g 10 red-vp8.webm
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libvpx-vp9 -g 10 red-vp9.webm
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libsvtav1 -cpu-used 8 -g 10 red-av1.webm
ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
       -c:v libx264 -profile:v baseline -g 10 -f matroska red-h264.mkv
```

A decoded frame of any of them is red everywhere (`fe 00 00` through ffmpeg's own
decoder), so a test can assert one colour instead of a checksum. Read by:

- `swiftforge-media-codec/tests/mp4.rs` — the MP4 demuxer.
- `swiftforge-media-codec/tests/webm.rs` — the WebM/Matroska demuxer (VP8,
  VP9, AV1 in WebM, H.264 in Matroska).
- `swiftforge-video-decode/tests/decode.rs` — the decoder, one test per codec
  (macOS only: it is the platform decoder).
- `swiftforge-webapi/tests/media.rs` — the `<video>` element.
- `swiftforge-page/tests/media.rs` — the picture inside the element's box.
