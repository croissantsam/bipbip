//! Native stack accounting for the call guard.
//!
//! `MAX_DEPTH` alone is not a guarantee: an interpreter frame costs tens of
//! kilobytes in unoptimized builds, so 256 frames can exhaust a thread's native
//! stack before the counter trips (it did — see ADR 0010's phase-2 note). The
//! guard therefore also compares the current stack pointer against the real
//! bottom of the thread's stack, the way engines budget native stack.

/// Stack kept in reserve below the deepest call we allow, so that unwinding one
/// deep frame cannot itself overflow.
const STACK_MARGIN: usize = 1024 * 1024;

/// Budget used when the platform cannot report the thread's stack size.
const FALLBACK_BUDGET: usize = 3 * 1024 * 1024;

#[inline(always)]
fn stack_pointer() -> usize {
    let probe = 0u8;
    std::hint::black_box(&probe) as *const u8 as usize
}

/// Lowest stack address the interpreter may occupy before it must refuse a call.
pub(crate) fn floor() -> usize {
    let here = stack_pointer();
    match stack_limit() {
        Some(low) if low < here => low.saturating_add(STACK_MARGIN),
        // Unknown stack: allow a fixed budget below where we are now.
        _ => here.saturating_sub(FALLBACK_BUDGET),
    }
}

/// True once the current frame is below the budgeted floor.
#[inline(always)]
pub(crate) fn below_floor(floor: usize) -> bool {
    stack_pointer() < floor
}

/// Lowest address of the current thread's stack, when the platform says.
#[cfg(target_os = "macos")]
fn stack_limit() -> Option<usize> {
    extern "C" {
        fn pthread_self() -> *mut core::ffi::c_void;
        fn pthread_get_stackaddr_np(thread: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn pthread_get_stacksize_np(thread: *mut core::ffi::c_void) -> usize;
    }
    // SAFETY: both calls only read the current thread's stack description; no
    // pointer is dereferenced and the thread handle stays valid for the call.
    let (base, size) = unsafe {
        let thread = pthread_self();
        (
            pthread_get_stackaddr_np(thread) as usize,
            pthread_get_stacksize_np(thread),
        )
    };
    if base == 0 || size == 0 {
        return None;
    }
    // `base` is the high end: the stack grows down from it.
    base.checked_sub(size)
}

#[cfg(not(target_os = "macos"))]
fn stack_limit() -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_sits_below_the_current_frame() {
        let floor = floor();
        let here = stack_pointer();
        assert!(
            floor < here,
            "floor {floor:#x} should be below the current frame {here:#x}"
        );
        assert!(!below_floor(floor), "we are not below our own floor");
        assert!(
            below_floor(here.saturating_add(1)),
            "a floor above the current frame means we have passed it"
        );
    }

    #[test]
    fn floor_leaves_room_for_the_margin() {
        if let Some(low) = stack_limit() {
            assert!(
                floor() >= low,
                "floor must never sit below the real stack limit"
            );
        }
    }
}
