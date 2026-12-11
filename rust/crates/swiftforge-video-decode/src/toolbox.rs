//! The platform decoder itself: a VideoToolbox decompression session.
//!
//! VideoToolbox is an OS service (AGENTS.md rule 1 allows one for a codec), and
//! this module is the whole of the engine's contact with it. Three ways in, one
//! way out: H.264 and HEVC are described by their parameter sets, VP9 and AV1 by
//! their configuration record inside the sample description atoms, and every
//! decoded picture leaves as RGBA ([`crate::colour`]).
//!
//! Two traps are load-bearing:
//!
//! - The callback-record entry point refuses every frame on macOS 26/27
//!   (`kVTParameterErr`), so decoding goes through the output handler. That
//!   handler is an Objective-C block; with no captured state it can be a global
//!   block, which needs no copy helper and no lifetime.
//! - The output handler runs on the calling thread only when the asynchronous
//!   decode flag is clear. It is cleared, so a decode is finished when the call
//!   returns and nothing of the engine's state crosses a thread.
#![allow(non_upper_case_globals, non_snake_case)]

use std::ffi::c_void;

use swiftforge_media_codec::mp4::{Codec, VideoTrack};

use crate::colour::Layout;

type CFAllocatorRef = *const c_void;
type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFDataRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFNumberRef = *const c_void;
type OSStatus = i32;
type CMBlockBufferRef = *mut c_void;
type CMSampleBufferRef = *mut c_void;
type CMFormatDescriptionRef = *mut c_void;
type CVImageBufferRef = *mut c_void;
type VTDecompressionSessionRef = *mut c_void;

/// `kCMBlockBufferAssureMemoryNowFlag`: allocate the block's memory up front,
/// because the decoder reads it before anything else would.
const ASSURE_MEMORY_NOW: u32 = 1;
/// `kCVPixelFormatType_32BGRA`.
const PIXEL_BGRA: u32 = 0x4247_5241;
/// `kCFNumberSInt32Type`.
const CF_NUMBER_S32: i32 = 3;
/// `kCFStringEncodingUTF8`.
const CF_UTF8: u32 = 0x0800_0100;
/// `kCMTimeFlags_Valid`.
const TIME_VALID: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

/// `kCMTimeInvalid`: no duration, no decode time, no epoch.
const INVALID_TIME: CMTime = CMTime {
    value: 0,
    timescale: 0,
    flags: 0,
    epoch: 0,
};

#[repr(C)]
#[derive(Clone, Copy)]
struct CMSampleTimingInfo {
    duration: CMTime,
    presentation: CMTime,
    decode: CMTime,
}

#[repr(C)]
struct DictionaryKeyCallbacks {
    version: isize,
    retain: *const c_void,
    release: *const c_void,
    copy_description: *const c_void,
    equal: *const c_void,
    hash: *const c_void,
}

#[repr(C)]
struct DictionaryValueCallbacks {
    version: isize,
    retain: *const c_void,
    release: *const c_void,
    copy_description: *const c_void,
    equal: *const c_void,
}

/// The Objective-C block a decode hands to the session: no captures, so it is a
/// global block and the runtime never copies it.
#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

#[repr(C)]
struct Block {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: *const c_void,
    descriptor: *const BlockDescriptor,
}

/// `BLOCK_IS_GLOBAL`.
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

static BLOCK_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<Block>(),
};

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataCreate(allocator: CFAllocatorRef, bytes: *const u8, len: isize) -> CFDataRef;
    fn CFStringCreateWithCString(
        allocator: CFAllocatorRef,
        text: *const u8,
        encoding: u32,
    ) -> CFStringRef;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFNumberCreate(allocator: CFAllocatorRef, kind: i32, value: *const c_void) -> CFNumberRef;
    fn CFRelease(value: CFTypeRef);
    static kCFTypeDictionaryKeyCallBacks: DictionaryKeyCallbacks;
    static kCFTypeDictionaryValueCallBacks: DictionaryValueCallbacks;
    static kCFAllocatorDefault: CFAllocatorRef;
    static _NSConcreteGlobalBlock: *const c_void;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMVideoFormatDescriptionCreate(
        allocator: CFAllocatorRef,
        codec: u32,
        width: i32,
        height: i32,
        extensions: CFDictionaryRef,
        out: *mut CMFormatDescriptionRef,
    ) -> OSStatus;
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(
        allocator: CFAllocatorRef,
        count: usize,
        pointers: *const *const u8,
        sizes: *const usize,
        nal_length_size: i32,
        out: *mut CMFormatDescriptionRef,
    ) -> OSStatus;
    fn CMVideoFormatDescriptionCreateFromHEVCParameterSets(
        allocator: CFAllocatorRef,
        count: usize,
        pointers: *const *const u8,
        sizes: *const usize,
        nal_length_size: i32,
        extensions: CFDictionaryRef,
        out: *mut CMFormatDescriptionRef,
    ) -> OSStatus;
    static kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms: CFStringRef;

    fn CMBlockBufferCreateWithMemoryBlock(
        allocator: CFAllocatorRef,
        memory: *mut c_void,
        block_length: usize,
        block_allocator: CFAllocatorRef,
        custom: *const c_void,
        offset: usize,
        data_length: usize,
        flags: u32,
        out: *mut CMBlockBufferRef,
    ) -> OSStatus;
    fn CMBlockBufferReplaceDataBytes(
        bytes: *const c_void,
        buffer: CMBlockBufferRef,
        offset: usize,
        len: usize,
    ) -> OSStatus;
    fn CMSampleBufferCreateReady(
        allocator: CFAllocatorRef,
        data: CMBlockBufferRef,
        format: CMFormatDescriptionRef,
        samples: isize,
        timing_count: isize,
        timings: *const CMSampleTimingInfo,
        size_count: isize,
        sizes: *const usize,
        out: *mut CMSampleBufferRef,
    ) -> OSStatus;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: CFStringRef;
    fn CVPixelBufferIsPlanar(buffer: CVImageBufferRef) -> bool;
    fn CVPixelBufferGetPlaneCount(buffer: CVImageBufferRef) -> usize;
    fn CVPixelBufferLockBaseAddress(buffer: CVImageBufferRef, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(buffer: CVImageBufferRef, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(buffer: CVImageBufferRef) -> *mut u8;
    fn CVPixelBufferGetBytesPerRow(buffer: CVImageBufferRef) -> usize;
    fn CVPixelBufferGetWidth(buffer: CVImageBufferRef) -> usize;
    fn CVPixelBufferGetHeight(buffer: CVImageBufferRef) -> usize;
    fn CVPixelBufferGetPixelFormatType(buffer: CVImageBufferRef) -> u32;
    fn CVPixelBufferGetBaseAddressOfPlane(buffer: CVImageBufferRef, plane: usize) -> *mut u8;
    fn CVPixelBufferGetBytesPerRowOfPlane(buffer: CVImageBufferRef, plane: usize) -> usize;
    fn CVPixelBufferGetHeightOfPlane(buffer: CVImageBufferRef, plane: usize) -> usize;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    fn VTRegisterSupplementalVideoDecoderIfAvailable(codec: u32);
    fn VTIsHardwareDecodeSupported(codec: u32) -> bool;
    fn VTDecompressionSessionCreate(
        allocator: CFAllocatorRef,
        format: CMFormatDescriptionRef,
        specification: CFDictionaryRef,
        attributes: CFDictionaryRef,
        output_callback: *const c_void,
        out: *mut VTDecompressionSessionRef,
    ) -> OSStatus;
    fn VTDecompressionSessionDecodeFrameWithOutputHandler(
        session: VTDecompressionSessionRef,
        sample: CMSampleBufferRef,
        flags: u32,
        info: *mut u32,
        handler: *const Block,
    ) -> OSStatus;
    fn VTDecompressionSessionWaitForAsynchronousFrames(
        session: VTDecompressionSessionRef,
    ) -> OSStatus;
    fn VTDecompressionSessionInvalidate(session: VTDecompressionSessionRef);
}

/// The four-character code VideoToolbox names a codec with.
fn fourcc(codec: Codec) -> u32 {
    match codec {
        Codec::H264 => 0x6176_6331, // 'avc1'
        Codec::Hevc => 0x6876_6331, // 'hvc1'
        Codec::Vp8 => 0x7670_3038,  // 'vp08'
        Codec::Vp9 => 0x7670_3039,  // 'vp09'
        Codec::Av1 => 0x6176_3031,  // 'av01'
    }
}

/// A dictionary of the standard CFType callbacks, built from its pairs.
///
/// SAFETY: every key and value in `pairs` must be a valid CFType that outlives
/// the call; the dictionary retains them, and the caller releases it.
unsafe fn dictionary(pairs: &[(CFTypeRef, CFTypeRef)]) -> CFDictionaryRef {
    let keys: Vec<CFTypeRef> = pairs.iter().map(|p| p.0).collect();
    let values: Vec<CFTypeRef> = pairs.iter().map(|p| p.1).collect();
    unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            pairs.len() as isize,
            &kCFTypeDictionaryKeyCallBacks as *const _ as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const _ as *const c_void,
        )
    }
}

/// Ask the OS to load its decoder for `codec`, then ask whether it takes it.
pub(super) fn supplemental_available(codec: Codec) -> bool {
    // SAFETY: both calls take a plain four-character code and touch no engine
    // state; the register call only lets the OS load a decoder plugin.
    unsafe {
        VTRegisterSupplementalVideoDecoderIfAvailable(fourcc(codec));
        VTIsHardwareDecodeSupported(fourcc(codec))
    }
}

/// A decompression session and the format description it was built from.
///
/// A session keeps its reference pictures, so [`Session::reset`] closes it and
/// the next decode opens a fresh one from the description it still holds.
pub(super) struct Session {
    session: VTDecompressionSessionRef,
    format: CMFormatDescriptionRef,
    codec: Codec,
}

impl Session {
    pub(super) fn new(track: &VideoTrack) -> Result<Session, String> {
        let format = format_description(track)?;
        let session = open_session(format, track.codec);
        match session {
            Ok(session) => Ok(Session {
                session,
                format,
                codec: track.codec,
            }),
            Err(why) => {
                // SAFETY: the description was created retained by us.
                unsafe { CFRelease(format as CFTypeRef) };
                Err(why)
            }
        }
    }

    /// Decode one access unit. The output handler runs before this returns.
    pub(super) fn decode(&mut self, sample: &[u8]) -> Result<(), String> {
        if self.session.is_null() {
            self.session = open_session(self.format, self.codec)?;
        }
        // SAFETY: the assure flag makes CoreMedia allocate `sample.len()` bytes,
        // and no external memory is referenced.
        let mut buffer: CMBlockBufferRef = std::ptr::null_mut();
        let status = unsafe {
            CMBlockBufferCreateWithMemoryBlock(
                std::ptr::null(),
                std::ptr::null_mut(),
                sample.len(),
                kCFAllocatorDefault,
                std::ptr::null(),
                0,
                sample.len(),
                ASSURE_MEMORY_NOW,
                &mut buffer,
            )
        };
        if status != 0 || buffer.is_null() {
            return Err(format!("the sample's memory block was refused (status {status})"));
        }
        // SAFETY: the block holds exactly `sample.len()` bytes and `sample`
        // outlives the copy.
        let status = unsafe {
            CMBlockBufferReplaceDataBytes(sample.as_ptr() as *const c_void, buffer, 0, sample.len())
        };
        if status != 0 {
            // SAFETY: created retained by us.
            unsafe { CFRelease(buffer as CFTypeRef) };
            return Err(format!("the sample's bytes did not fit its block (status {status})"));
        }
        let timing = CMSampleTimingInfo {
            duration: INVALID_TIME,
            presentation: CMTime {
                value: 0,
                timescale: 1,
                flags: TIME_VALID,
                epoch: 0,
            },
            decode: INVALID_TIME,
        };
        let sizes = [sample.len()];
        let mut sample_buffer: CMSampleBufferRef = std::ptr::null_mut();
        // SAFETY: one sample, one timing entry, one size entry; the sample
        // buffer retains the block buffer and the format description.
        let status = unsafe {
            CMSampleBufferCreateReady(
                std::ptr::null(),
                buffer,
                self.format,
                1,
                1,
                &timing,
                1,
                sizes.as_ptr(),
                &mut sample_buffer,
            )
        };
        // SAFETY: created retained by us; the sample buffer took its own.
        unsafe { CFRelease(buffer as CFTypeRef) };
        if status != 0 || sample_buffer.is_null() {
            return Err(format!("the sample buffer was refused (status {status})"));
        }
        let handler = global_block();
        let mut info: u32 = 0;
        // SAFETY: the session and sample buffer are valid for the call, the
        // handler is a global block the runtime does not copy, and the
        // asynchronous flag is clear so the handler runs before this returns.
        let status = unsafe {
            VTDecompressionSessionDecodeFrameWithOutputHandler(
                self.session,
                sample_buffer,
                0,
                &mut info,
                &handler,
            )
        };
        // SAFETY: created retained by us.
        unsafe { CFRelease(sample_buffer as CFTypeRef) };
        if status != 0 {
            return Err(format!("the platform decoder rejected a sample (status {status})"));
        }
        Ok(())
    }

    /// Forget the reference pictures: the next sample must be a key frame.
    pub(super) fn reset(&mut self) {
        close(&mut self.session);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        close(&mut self.session);
        // SAFETY: the description was created retained by us.
        unsafe { CFRelease(self.format as CFTypeRef) };
    }
}

/// Invalidate and release a session, leaving the pointer empty so the next
/// decode opens a fresh one.
fn close(session: &mut VTDecompressionSessionRef) {
    if session.is_null() {
        return;
    }
    // SAFETY: the session is ours, and nothing is in flight: a decode is
    // synchronous, so the handler has already returned.
    unsafe {
        VTDecompressionSessionWaitForAsynchronousFrames(*session);
        VTDecompressionSessionInvalidate(*session);
        CFRelease(*session as CFTypeRef);
    }
    *session = std::ptr::null_mut();
}

/// The block a decode hands to the session. It captures nothing, so it is a
/// global block: the runtime never copies it and no descriptor size matters.
fn global_block() -> Block {
    Block {
        // SAFETY: reading an immutable runtime symbol.
        isa: unsafe { _NSConcreteGlobalBlock },
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke: output_handler as *const c_void,
        descriptor: &BLOCK_DESCRIPTOR,
    }
}

/// Open a session over `format`, asking for straight BGRA pictures.
fn open_session(
    format: CMFormatDescriptionRef,
    codec: Codec,
) -> Result<VTDecompressionSessionRef, String> {
    let pixel = PIXEL_BGRA;
    // SAFETY: `pixel` outlives the call, and every CoreFoundation object is
    // released before returning.
    unsafe {
        let number = CFNumberCreate(
            std::ptr::null(),
            CF_NUMBER_S32,
            &pixel as *const u32 as *const c_void,
        );
        let key = kCVPixelBufferPixelFormatTypeKey;
        let attributes = dictionary(&[(key, number as CFTypeRef)]);
        let mut session: VTDecompressionSessionRef = std::ptr::null_mut();
        let status = VTDecompressionSessionCreate(
            std::ptr::null(),
            format,
            std::ptr::null(),
            attributes,
            std::ptr::null(),
            &mut session,
        );
        CFRelease(attributes as CFTypeRef);
        CFRelease(number as CFTypeRef);
        if status != 0 || session.is_null() {
            return Err(format!(
                "the platform decoder refused this {} stream (status {status})",
                codec.name()
            ));
        }
        Ok(session)
    }
}

/// The output handler: read the picture out of the decoder's own buffer and hand
/// it to the collector. It never panics, and it never keeps the buffer: the
/// decoder may reuse it as soon as this returns.
extern "C" fn output_handler(
    _block: *mut c_void,
    status: OSStatus,
    _info: u32,
    image: CVImageBufferRef,
    _presentation: CMTime,
    _duration: CMTime,
) {
    if status != 0 || image.is_null() {
        return;
    }
    if let Some(frame) = read_picture(image) {
        crate::deliver(frame);
    }
}

/// Read a decoded picture into RGBA, in whichever layout the decoder chose.
fn read_picture(image: CVImageBufferRef) -> Option<crate::Frame> {
    // SAFETY: `image` is a valid CVImageBuffer that outlives this call, and it is
    // unlocked on every path that locked it.
    unsafe {
        if CVPixelBufferLockBaseAddress(image, 1) != 0 {
            return None;
        }
        let frame = read_unlocked(image);
        CVPixelBufferUnlockBaseAddress(image, 1);
        frame
    }
}

/// The locked buffer's pixels, in the layout the decoder chose.
///
/// SAFETY: the caller holds the base address lock on `image`.
unsafe fn read_unlocked(image: CVImageBufferRef) -> Option<crate::Frame> {
    unsafe {
        if CVPixelBufferIsPlanar(image) && CVPixelBufferGetPlaneCount(image) == 2 {
            let luma = CVPixelBufferGetBaseAddressOfPlane(image, 0);
            let chroma = CVPixelBufferGetBaseAddressOfPlane(image, 1);
            if luma.is_null() || chroma.is_null() {
                return None;
            }
            let format = CVPixelBufferGetPixelFormatType(image);
            // '420f' is full range, '420v' video range. Anything else is a
            // colour this engine does not know how to read yet.
            let full_range = format == 0x3432_3066;
            if !full_range && format != 0x3432_3076 {
                return None;
            }
            let width = CVPixelBufferGetWidth(image);
            let height = CVPixelBufferGetHeight(image);
            let luma_stride = CVPixelBufferGetBytesPerRowOfPlane(image, 0);
            let chroma_stride = CVPixelBufferGetBytesPerRowOfPlane(image, 1);
            let chroma_height = CVPixelBufferGetHeightOfPlane(image, 1);
            let luma_len = luma_stride.checked_mul(height)?;
            let chroma_len = chroma_stride.checked_mul(chroma_height)?;
            let layout = Layout::Planar420 {
                width,
                height,
                luma_stride,
                luma: std::slice::from_raw_parts(luma, luma_len),
                chroma_stride,
                chroma: std::slice::from_raw_parts(chroma, chroma_len),
                full_range,
            };
            return Some(layout.to_rgba());
        }
        if CVPixelBufferGetPixelFormatType(image) != PIXEL_BGRA {
            return None;
        }
        let base = CVPixelBufferGetBaseAddress(image);
        if base.is_null() {
            return None;
        }
        let width = CVPixelBufferGetWidth(image);
        let height = CVPixelBufferGetHeight(image);
        let stride = CVPixelBufferGetBytesPerRow(image);
        let len = stride.checked_mul(height)?;
        let layout = Layout::Bgra {
            width,
            height,
            stride,
            data: std::slice::from_raw_parts(base, len),
        };
        Some(layout.to_rgba())
    }
}

/// The format description for a track: parameter sets for H.264 and HEVC, the
/// configuration record in the sample description atoms for VP9 and AV1.
fn format_description(track: &VideoTrack) -> Result<CMFormatDescriptionRef, String> {
    if track.codec == Codec::Vp9 || track.codec == Codec::Av1 {
        // SAFETY: the function builds and releases its own CoreFoundation
        // objects and copies the configuration record.
        return unsafe { supplemental_format(track) };
    }
    if track.parameter_sets.is_empty() {
        return Err(format!(
            "the {} stream carries no parameter sets",
            track.codec.name()
        ));
    }
    let pointers: Vec<*const u8> = track.parameter_sets.iter().map(|p| p.as_ptr()).collect();
    let sizes: Vec<usize> = track.parameter_sets.iter().map(|p| p.len()).collect();
    let mut format: CMFormatDescriptionRef = std::ptr::null_mut();
    // SAFETY: every pointer and size reads a parameter set that outlives the
    // call; CoreMedia copies them into the description.
    let status = unsafe {
        match track.codec {
            Codec::Hevc => CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                std::ptr::null(),
                pointers.len(),
                pointers.as_ptr(),
                sizes.as_ptr(),
                track.nal_length_size as i32,
                std::ptr::null(),
                &mut format,
            ),
            _ => CMVideoFormatDescriptionCreateFromH264ParameterSets(
                std::ptr::null(),
                pointers.len(),
                pointers.as_ptr(),
                sizes.as_ptr(),
                track.nal_length_size as i32,
                &mut format,
            ),
        }
    };
    if status != 0 || format.is_null() {
        return Err(format!(
            "the {} parameter sets were refused (status {status})",
            track.codec.name()
        ));
    }
    Ok(format)
}

/// The format description of a VP9 or AV1 stream, from its configuration record.
///
/// SAFETY: no pointer argument is kept; every object created here is released
/// before returning, and the format description retains what it needs.
unsafe fn supplemental_format(track: &VideoTrack) -> Result<CMFormatDescriptionRef, String> {
    if track.config.is_empty() {
        return Err(format!(
            "the {} stream carries no codec configuration record",
            track.codec.name()
        ));
    }
    unsafe {
        VTRegisterSupplementalVideoDecoderIfAvailable(fourcc(track.codec));
        let data = CFDataCreate(
            std::ptr::null(),
            track.config.as_ptr(),
            track.config.len() as isize,
        );
        let name: &[u8] = match track.codec {
            Codec::Av1 => b"av1C\0",
            _ => b"vpcC\0",
        };
        let atom = CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), CF_UTF8);
        let inner = dictionary(&[(atom as CFTypeRef, data as CFTypeRef)]);
        let atoms_key = kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms;
        let extensions = dictionary(&[(atoms_key, inner as CFTypeRef)]);
        let mut format: CMFormatDescriptionRef = std::ptr::null_mut();
        let status = CMVideoFormatDescriptionCreate(
            std::ptr::null(),
            fourcc(track.codec),
            track.width as i32,
            track.height as i32,
            extensions,
            &mut format,
        );
        CFRelease(extensions as CFTypeRef);
        CFRelease(inner as CFTypeRef);
        CFRelease(atom as CFTypeRef);
        CFRelease(data as CFTypeRef);
        if status != 0 || format.is_null() {
            return Err(format!(
                "the {} configuration record was refused (status {status})",
                track.codec.name()
            ));
        }
        Ok(format)
    }
}
