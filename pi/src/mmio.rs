//! Device registers of the BCM2837 (Raspberry Pi 3), at 0x3F00_0000.

pub const BASE: usize = 0x3F00_0000;

pub fn read(offset: usize) -> u32 {
    // SAFETY: `offset` is a register of the SoC; the MMU is off, so the
    // address is the physical one.
    unsafe { core::ptr::read_volatile((BASE + offset) as *const u32) }
}

pub fn write(offset: usize, value: u32) {
    // SAFETY: as in `read`.
    unsafe { core::ptr::write_volatile((BASE + offset) as *mut u32, value) }
}

/// A value shared by the whole kernel. There is one core and no interrupt
/// yet, so nothing can be in two places at once.
pub struct Global<T>(core::cell::UnsafeCell<T>);

// SAFETY: one core, interrupts masked (see boot.s): no concurrent access.
unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    pub const fn new(value: T) -> Self {
        Self(core::cell::UnsafeCell::new(value))
    }

    #[allow(clippy::mut_from_ref)]
    pub fn get(&self) -> &mut T {
        // SAFETY: see the `Sync` note; callers do not keep the reference
        // across a call that fetches it again.
        unsafe { &mut *self.0.get() }
    }
}
