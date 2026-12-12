//! The macOS `AudioQueue` output: one mono float queue with a ring buffer.
//!
//! `AudioQueueNewOutput` owns the callback thread. Four buffers of 1024 frames
//! are enqueued before the queue starts; each time a buffer finishes, the
//! callback refills it from the ring (or with silence) and hands it back. The
//! raw queue pointer is the only unsafe part, and it is confined to this file.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, MutexGuard};

use super::Sink;

type OSStatus = i32;
type AudioQueueRef = *mut c_void;
type AudioQueueBufferRef = *mut AudioQueueBuffer;

/// Linear PCM, 32-bit float, packed, native endian.
const FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
const FLAG_IS_FLOAT: u32 = 1 << 0;
const FLAG_IS_PACKED: u32 = 1 << 3;

const BUFFERS: usize = 4;
const FRAMES: usize = 1024;

#[repr(C)]
struct AudioStreamBasicDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AudioQueueBuffer {
    audio_data_bytes_capacity: u32,
    audio_data: *mut c_void,
    audio_data_byte_size: u32,
    user_data: *mut c_void,
    packet_description_capacity: u32,
    packet_descriptions: *mut c_void,
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueNewOutput(
        format: *const AudioStreamBasicDescription,
        callback: extern "C" fn(*mut c_void, AudioQueueRef, AudioQueueBufferRef),
        user_data: *mut c_void,
        run_loop: *mut c_void,
        run_loop_mode: *mut c_void,
        flags: u32,
        out: *mut AudioQueueRef,
    ) -> OSStatus;
    fn AudioQueueAllocateBuffer(
        queue: AudioQueueRef,
        byte_size: u32,
        out: *mut AudioQueueBufferRef,
    ) -> OSStatus;
    fn AudioQueueEnqueueBuffer(
        queue: AudioQueueRef,
        buffer: AudioQueueBufferRef,
        packet_count: u32,
        descriptions: *mut c_void,
    ) -> OSStatus;
    fn AudioQueueStart(queue: AudioQueueRef, time: *const c_void) -> OSStatus;
    fn AudioQueueStop(queue: AudioQueueRef, immediate: u8) -> OSStatus;
    fn AudioQueueDispose(queue: AudioQueueRef, immediate: u8) -> OSStatus;
}

/// What the device thread and the page share.
struct Shared {
    ring: VecDeque<f32>,
    /// Frames that came from the ring: the mix the page rendered.
    played_samples: u64,
    peak: f32,
    sample_rate: u32,
    stopped: bool,
}

impl Shared {
    fn lock(shared: &Arc<Mutex<Shared>>) -> MutexGuard<'_, Shared> {
        shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// One open output queue. Dropping it stops the device and frees the queue.
pub struct Device {
    queue: AudioQueueRef,
    shared: Arc<Mutex<Shared>>,
    /// The `Arc` the queue holds a raw pointer to. It must outlive the queue.
    user_data: *mut Arc<Mutex<Shared>>,
}

impl Device {
    pub(super) fn open(sample_rate: u32) -> Result<Device, String> {
        if sample_rate == 0 {
            return Err("an audio device cannot open at 0 Hz".to_string());
        }
        let shared = Arc::new(Mutex::new(Shared {
            ring: VecDeque::new(),
            played_samples: 0,
            peak: 0.0,
            sample_rate,
            stopped: false,
        }));
        let user_data = Box::into_raw(Box::new(shared.clone()));

        let format = AudioStreamBasicDescription {
            sample_rate: f64::from(sample_rate),
            format_id: FORMAT_LINEAR_PCM,
            format_flags: FLAG_IS_FLOAT | FLAG_IS_PACKED,
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels_per_frame: 1,
            bits_per_channel: 32,
            reserved: 0,
        };
        let mut queue: AudioQueueRef = std::ptr::null_mut();
        // SAFETY: `format` and `user_data` outlive the call; the callback gets
        // the `Arc` pointer back on the queue's own thread and only reads it.
        let status = unsafe {
            AudioQueueNewOutput(
                &format,
                render,
                user_data as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                &mut queue,
            )
        };
        if status != 0 || queue.is_null() {
            // SAFETY: `user_data` was just boxed above and the queue never saw it.
            drop(unsafe { Box::from_raw(user_data) });
            return Err(format!("the audio service refused an output queue ({status})"));
        }

        let mut device = Device {
            queue,
            shared,
            user_data,
        };
        device.fill_and_enqueue()?;
        // SAFETY: `queue` was just created by `AudioQueueNewOutput`.
        let started = unsafe { AudioQueueStart(queue, std::ptr::null()) };
        if started != 0 {
            return Err(format!("the audio device did not start ({started})"));
        }
        Ok(device)
    }

    /// Give the queue its first buffers: silence, so the device starts clean
    /// and the callback keeps the loop fed.
    fn fill_and_enqueue(&mut self) -> Result<(), String> {
        for _ in 0..BUFFERS {
            let mut buffer: AudioQueueBufferRef = std::ptr::null_mut();
            // SAFETY: the queue is valid and the buffer is written on success.
            let status =
                unsafe { AudioQueueAllocateBuffer(self.queue, (FRAMES * 4) as u32, &mut buffer) };
            if status != 0 || buffer.is_null() {
                return Err(format!("the audio service refused a buffer ({status})"));
            }
            // SAFETY: a buffer just allocated has room for `FRAMES` f32 samples.
            unsafe {
                let data = (*buffer).audio_data as *mut f32;
                for i in 0..FRAMES {
                    data.add(i).write(0.0);
                }
                (*buffer).audio_data_byte_size = (FRAMES * 4) as u32;
                AudioQueueEnqueueBuffer(self.queue, buffer, 0, std::ptr::null_mut());
            }
        }
        Ok(())
    }
}

impl Sink for Device {
    fn write(&self, samples: &[f32]) {
        let mut shared = Shared::lock(&self.shared);
        if shared.stopped {
            return;
        }
        for sample in samples {
            shared.peak = shared.peak.max(sample.abs());
            shared.ring.push_back(*sample);
        }
    }

    fn played_samples(&self) -> u64 {
        Shared::lock(&self.shared).played_samples
    }

    fn sample_rate(&self) -> u32 {
        Shared::lock(&self.shared).sample_rate
    }

    fn peak(&self) -> f32 {
        Shared::lock(&self.shared).peak
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        {
            let mut shared = Shared::lock(&self.shared);
            shared.stopped = true;
            shared.ring.clear();
        }
        // SAFETY: the queue and the callback's `Arc` are still owned here.
        // `immediate = 1` stops the callback before it can run again.
        unsafe {
            AudioQueueStop(self.queue, 1);
            AudioQueueDispose(self.queue, 1);
            drop(Box::from_raw(self.user_data));
        }
        self.queue = std::ptr::null_mut();
    }
}

/// Refill a finished buffer from the mix, then hand it back to the queue.
extern "C" fn render(user_data: *mut c_void, queue: AudioQueueRef, buffer: AudioQueueBufferRef) {
    if user_data.is_null() || buffer.is_null() {
        return;
    }
    // SAFETY: `user_data` is the `Arc` `Device` boxed before the queue was
    // created, and the queue is disposed before that box is freed.
    let shared = unsafe { &*(user_data as *const Arc<Mutex<Shared>>) };
    let mut state = Shared::lock(shared);
    if state.stopped {
        return;
    }
    // SAFETY: a queue buffer has room for at least the frame count it was
    // allocated with; the callback is the only writer of this buffer.
    let (capacity, data) = unsafe {
        (
            (*buffer).audio_data_bytes_capacity as usize / 4,
            (*buffer).audio_data as *mut f32,
        )
    };
    let frames = FRAMES.min(capacity);
    for i in 0..frames {
        let sample = match state.ring.pop_front() {
            Some(sample) => {
                state.played_samples += 1;
                sample
            }
            None => 0.0,
        };
        // SAFETY: `i` is inside the buffer's capacity.
        unsafe { data.add(i).write(sample) };
    }
    // SAFETY: the buffer pointer is the one the queue handed over.
    unsafe {
        (*buffer).audio_data_byte_size = (frames * 4) as u32;
    }
    drop(state);
    // SAFETY: the queue is running until `Drop` stops it.
    unsafe { AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null_mut()) };
}
