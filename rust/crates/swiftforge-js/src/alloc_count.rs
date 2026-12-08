//! Allocation-call counter for the probe (`--features count-alloc`).
//!
//! A pass-through [`GlobalAlloc`] over [`System`] that counts every `alloc`,
//! `alloc_zeroed` and `realloc` call and then forwards to the default allocator.
//! It is the only way to price what a collection pass allocates without guessing
//! from the source: the collector reports the counter's delta in its
//! `SF_GC_PASS_LOG` line. Off by default, and exclusive with `mimalloc` (a binary
//! has one global allocator), so it exists for measurement and nothing else.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

static CALLS: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Counting;

// SAFETY: every method forwards to `System`, the default allocator; the counter
// is the only addition, and it is a relaxed atomic that cannot fail.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Allocation calls on this thread and every other since the process started.
pub(crate) fn calls() -> u64 {
    CALLS.load(Ordering::Relaxed)
}
