//! The kernel heap: from the end of the kernel to 64 MiB, managed by the
//! same allocator crate as the PC kernel. Interrupt handlers never allocate.

use linked_list_allocator::LockedHeap;

#[global_allocator]
static HEAP: LockedHeap = LockedHeap::empty();

const HEAP_END: usize = 64 << 20;

extern "C" {
    static __end: u8;
}

pub fn init() {
    // SAFETY: the linker script puts `__end` after everything the kernel
    // uses; the memory up to 64 MiB is the OS's (the firmware leaves far
    // more), mapped and used by nothing else.
    unsafe {
        let start = (core::ptr::addr_of!(__end) as usize + 0xFFF) & !0xFFF;
        HEAP.lock().init(start as *mut u8, HEAP_END - start);
    }
}

/// (bytes in use, bytes in all)
pub fn usage() -> (usize, usize) {
    let heap = HEAP.lock();
    (heap.used(), heap.size())
}
