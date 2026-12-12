# 0082 — The recorder writes the sound it has

Status: accepted (2026-12-12). Implemented: `Blob` in `swiftforge-webapi`, and
`MediaRecorder` recording a stream's audio track as one `audio/wav` blob.

## Context

ADR 0073 recorded the limit: a page can read and play a captured stream, and
cannot record it. `MediaRecorder` was named as the missing piece, and it was
said to need an encoder.

An encoder is needed for video, and the engine has none: nothing in the tree
compresses a picture. The platform has VideoToolbox, but reaching it means a new
query, a shell side and a picture hand-off in the other direction — a piece of
work that is not this one.

The sound is different. The audio track of a captured stream already carries the
element's samples as PCM, the format a WAV file holds without compressing
anything. A recorder can write them out today, and the page can keep the result
in a `Blob`, which the engine did not have either.

## Decision

**Record what the engine already holds, and refuse by name what it cannot do.**

- `swiftforge-capture` keeps the audio source of a track and answers
  `recording_audio(stream_id)`: the sample rate and the mono samples.
- `MediaRecorder` records those samples as one `audio/wav` file — mono, 16-bit,
  at the stream's own rate — and hands it to `dataavailable` as a `Blob`.
- `Blob` is a host object of `swiftforge-webapi`: `size`, `type`, `text()`,
  `arrayBuffer()` and `slice()`. It lives in memory, and a part list over 64 MiB
  is refused instead of taking the process down.
- A `video/*` type, or any type that is not `audio/wav`, is refused when the
  recorder is built, with an `Error` whose message starts with
  `NotSupportedError`. The engine never hands over an empty file and calls it a
  recording.
- `start(timeslice)` records the whole take: the samples are read at `stop()`,
  so no chunk arrives on a timer. `requestData()` hands over what the stream
  holds at that moment.

## Consequences

A page can record a `<video>`'s sound and keep the bytes, and it can read them
back (`text()`, `arrayBuffer()`) or cut them (`slice()`). That is a real take,
made of the samples the stream carried.

The video take is still missing, and so is every encoder. A page that asks for
one gets a named refusal. `RTCPeerConnection` is not started either: it needs
SDP, ICE, and a DTLS/SRTP stack, which is a family of its own.

`Blob` is now a piece other families can use — `fetch` bodies, `WebSocket` sends,
`File` later — and it is the shape a `MediaRecorder` was waiting for.

## Tests

- `swiftforge-host-tests/tests/blob.rs::a_blob_keeps_its_parts_and_reads_them_back`
- `swiftforge-host-tests/tests/blob.rs::a_part_that_is_not_bytes_is_a_type_error`
- `swiftforge-host-tests/tests/recorder.rs::a_media_recorder_writes_the_streams_sound_as_one_wav_blob`
- `swiftforge-host-tests/tests/recorder.rs::recording_video_is_refused_by_name`
