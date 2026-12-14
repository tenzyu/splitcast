//! Allocation requests for standalone benchmark binaries, separate from timing runs.
#[cfg(count_alloc)]
use std::alloc::{GlobalAlloc, Layout, System};
#[cfg(count_alloc)]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[cfg(count_alloc)]
static CALLS: AtomicU64 = AtomicU64::new(0);
#[cfg(count_alloc)]
static BYTES: AtomicU64 = AtomicU64::new(0);
#[cfg(count_alloc)]
struct Meter;

// SAFETY: the counters use allocation-free, non-panicking atomic operations.
// All layouts, pointers and results pass through unchanged to System.
#[cfg(count_alloc)]
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size() as u64, Relaxed);
        // SAFETY: forward the caller's valid allocation layout.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: System owns the allocation and receives its original layout.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(n as u64, Relaxed);
        // SAFETY: preserve the caller's allocation, layout and valid new size.
        unsafe { System.realloc(p, l, n) }
    }
}

#[cfg(count_alloc)]
#[global_allocator]
static ALLOC: Meter = Meter;

pub fn counters() -> (u64, u64) {
    #[cfg(count_alloc)]
    {
        (CALLS.load(Relaxed), BYTES.load(Relaxed))
    }
    #[cfg(not(count_alloc))]
    {
        (0, 0)
    }
}
