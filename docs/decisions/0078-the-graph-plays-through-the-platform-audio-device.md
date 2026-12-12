# 0078 — The graph plays through the platform audio device

Status: accepted (2026-12-12). Implemented: the `Sink` contract, the macOS
AudioQueue device in a crate of its own, the graph's hand-off of each rendered
quantum, the host's `set_audio_output`, and the test that proves the device takes
the mix.

## Context

Web Audio rendered its oscillator → gain → analyser graph and stopped at the
analysers (ADR 0051): there was no output device, and the matrix said so. A page
that plays music, a game or an audio clip heard nothing, so the graph was real
only where a test measured it.

Two facts decide the shape. First, a renderer process is sandboxed and opens no
device (ADR 0010), so the process that owns the page must hand over a sink rather
than let the page reach the hardware. Second, the graph is a single-threaded
`Rc`/`RefCell` structure: the audio hardware's callback thread cannot pull from
it, so the page must push rendered blocks to the device.

Rule 1 allows a platform library for an OS service when it is documented. Audio
output is such a service, and the alternative — a bundled mixer and a device
abstraction for every OS — is neither needed nor wanted.

## Decision

**The rendered mix leaves the graph through a `Sink` the host installs; on macOS
the sink is an AudioToolbox `AudioQueue`.**

- New crate `swiftforge-audio-out` owns the device. It defines the `Sink`
  contract (`write`, `played_frames`, `played_samples`, `sample_rate`, `peak`)
  and, behind `cfg(target_os = "macos")`, an `AudioQueue` output at the rate it
  is opened with. The queue holds four 1024-frame buffers, drains a ring the
  page fills, and plays silence when the ring is empty. On another target, or a
  machine with no device, `open` answers an error; there is no silent stub.
- `swiftforge-webaudio` re-exports `Sink`, adds `Host::audio_output` (default
  `None`), and hands the destination's block to it after each render quantum.
  Nothing else in the graph learns about a device.
- The host owns the wiring. `WebContext::set_audio_output` installs or removes
  the sink; `WebState` answers `Host::audio_output` from it, and the graph asks
  on every quantum, so a sink installed after the context was created still
  plays. A page running in the browser process plays; a brokered renderer page
  has no device until the browser process supplies one, and the matrix says so.
- **The frame pump renders the graph.** Every live `AudioContext` is registered
  (weakly, on the page's thread), and `swiftforge_webaudio::pump` renders each one
  to the page's clock. `InteractivePage` calls it at every frame boundary, after
  the frame clock advances. A page that plays sound therefore produces samples
  while its script never reads `AudioContext.currentTime`.
- **A playing page keeps its frames.** `frame_due` answers true while a context
  has a device and a source that has not stopped, so the host does not skip the
  frames the pump needs. Reading `currentTime` no longer drives rendering; it
  answers the clock.

## Traps

- **The callback thread is not the page thread.** The device holds the ring in
  an `Arc<Mutex<…>>`; the page's `Rc` graph never crosses that boundary. The
  callback runs on the queue's own thread and the page only pushes.
- **A starved queue must not stall.** A buffer the ring cannot fill is padded
  with silence, so a slow frame is an underrun, not a stopped device.
- **Counters are part of the test.** `played_frames` alone would pass on the
  silence the queue consumes before any mix arrives. `played_samples` counts
  only samples that came from the ring, and the test asserts both that and a
  non-zero peak.
- **Mono only.** The graph mixes one channel, so the queue opens mono; a stereo
  device is the next slice, not a resampled lie.
- **The device is dropped, not leaked.** `Drop` marks the shared state stopped,
  stops and disposes the queue and only then frees the callback's `Arc`.

## Consequences

- Real output, proven end to end: `swiftforge-host-tests/tests/webaudio.rs::a_rendered_graph_reaches_the_output_device`
  opens the machine's device, renders a quiet 440 Hz tone through a gain into
  the destination, and checks that more than a tenth of a second of the mix was
  consumed and that its peak was not silence. `swiftforge-page/tests/webaudio.rs::a_playing_page_renders_its_audio_without_reading_the_clock`
  proves the frame pump is the driver: its script never reads `currentTime`, and
  a plain frame delivers the oscillator's samples to a recording sink. The other
  Web Audio tests keep their host with no device, so they measure the graph and
  not the speaker.
- The test plays a short, quiet tone on the machine that runs it. It is a real
  device test; a machine with no output device fails it, as it should.
- The renderer's page still has no device by itself. That is ADR 0010's boundary,
  not a regression: the browser process installs the sink when it chooses to.
- No speed is claimed. The crate adds a memcpy per quantum and a mutex on the
  audio thread; nothing was benchmarked.

## Alternatives

- **Write the mix to a file and call it output.** Rejected by rule 2.
- **Let the audio callback pull from the graph.** Rejected: the graph is not
  thread-safe and making it so would tax every node and every page for a service
  only a playing page needs.
- **AVAudioEngine through Objective-C.** Rejected for this slice: AudioQueue is
  a C API with no object lifetime to bridge, and the engine needs neither
  effects nor format conversion yet.
- **A bundled cross-platform audio library.** Rejected: another dependency and
  another licence for a call the OS already answers.
