//! Kernel-evictable cache backed by XNU Mach VM purgable memory (`mach_vm_allocate` with `VM_FLAGS_PURGABLE`
//! and `mach_vm_purgable_control`). Under memory pressure on 16 GB macOS hosts, XNU can evaporate volatile pages
//! at zero CPU/swap cost; when unpressured, pinned reads hit RAM at zero latency.

#[cfg(target_os = "macos")]
#[cfg_attr(not(test), expect(dead_code, reason = "kernel-evictable Mach VM cache verified by unit tests"))]
mod imp {
    use std::ffi::c_int;
    use std::io;

    const VM_FLAGS_ANYWHERE: c_int = 0x0001;
    const VM_FLAGS_PURGABLE: c_int = 0x0002;
    const VM_PURGABLE_SET_STATE: c_int = 0;
    const VM_PURGABLE_NONVOLATILE: c_int = 0;
    const VM_PURGABLE_VOLATILE: c_int = 1;
    const VM_PURGABLE_EMPTY: c_int = 2;
    const VM_PURGABLE_STATE_MASK: c_int = 3;

    unsafe extern "C" {
        static mach_task_self_: u32;
        fn mach_vm_allocate(target: u32, address: *mut u64, size: u64, flags: c_int) -> c_int;
        fn mach_vm_deallocate(target: u32, address: u64, size: u64) -> c_int;
        fn mach_vm_purgable_control(target: u32, address: u64, control: c_int, state: *mut c_int) -> c_int;
    }

    fn align_to_page(size: usize) -> usize {
        let page = exthost::shm::native_page_size();
        (size.max(1) + page - 1) & !(page - 1)
    }

    /// A Mach VM purgable memory region aligned to the native Apple Silicon 16 KiB page size.
    pub struct PurgableBuffer {
        addr: u64,
        alloc_size: usize,
        len: usize,
        volatile: bool,
    }

    impl PurgableBuffer {
        /// Allocates a purgable Mach VM region and copies `data` into it (initially pinned / non-volatile).
        pub fn from_bytes(data: &[u8]) -> io::Result<Self> {
            let alloc_size = align_to_page(data.len());
            let mut addr: u64 = 0;
            // SAFETY: `mach_task_self_` is the current task port; `addr` is a writable local out-param.
            let kr = unsafe {
                mach_vm_allocate(mach_task_self_, &mut addr, alloc_size as u64, VM_FLAGS_ANYWHERE | VM_FLAGS_PURGABLE)
            };
            if kr != 0 {
                return Err(io::Error::other(format!("mach_vm_allocate failed: kern_return {kr}")));
            }
            if !data.is_empty() {
                // SAFETY: `addr` points to a freshly allocated writable region of `alloc_size >= data.len()` bytes.
                unsafe {
                    std::ptr::copy_nonoverlapping(data.as_ptr(), addr as *mut u8, data.len());
                }
            }
            Ok(Self { addr, alloc_size, len: data.len(), volatile: false })
        }

        /// Marks the underlying pages `VM_PURGABLE_VOLATILE` so XNU may reclaim them instantly without swapping.
        pub fn mark_volatile(&mut self) {
            if self.volatile {
                return;
            }
            let mut state = VM_PURGABLE_VOLATILE;
            // SAFETY: `self.addr` is a live purgable Mach VM allocation owned by `self`.
            let kr = unsafe { mach_vm_purgable_control(mach_task_self_, self.addr, VM_PURGABLE_SET_STATE, &mut state) };
            if kr == 0 {
                self.volatile = true;
            }
        }

        /// Pins the pages back to `VM_PURGABLE_NONVOLATILE` and returns the slice if XNU has not purged them.
        /// Returns `None` if the kernel evaporated the pages under memory pressure.
        pub fn try_pin(&mut self) -> Option<&[u8]> {
            if self.volatile {
                let mut state = VM_PURGABLE_NONVOLATILE;
                // SAFETY: `self.addr` is a live purgable Mach VM allocation owned by `self`.
                let kr = unsafe { mach_vm_purgable_control(mach_task_self_, self.addr, VM_PURGABLE_SET_STATE, &mut state) };
                if kr != 0 || (state & VM_PURGABLE_STATE_MASK) == VM_PURGABLE_EMPTY {
                    return None;
                }
                self.volatile = false;
            }
            // SAFETY: region is pinned non-volatile and valid for `self.len <= self.alloc_size` bytes.
            Some(unsafe { std::slice::from_raw_parts(self.addr as *const u8, self.len) })
        }
    }

    impl Drop for PurgableBuffer {
        fn drop(&mut self) {
            // SAFETY: `self.addr` and `self.alloc_size` are the exact allocation returned by `mach_vm_allocate`.
            unsafe {
                mach_vm_deallocate(mach_task_self_, self.addr, self.alloc_size as u64);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn purgable_allocation_roundtrips_and_toggles_volatile() {
            let payload: Vec<u8> = (0..32_768).map(|i| (i % 251) as u8).collect();
            let mut buf = PurgableBuffer::from_bytes(&payload).expect("allocate purgable buffer");
            assert_eq!(buf.try_pin(), Some(payload.as_slice()));
            buf.mark_volatile();
            // Under normal pressure pages remain intact; if XNU did purge them, try_pin safely returns None.
            if let Some(pinned) = buf.try_pin() {
                assert_eq!(pinned, payload.as_slice());
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[expect(unused_imports, reason = "kernel-evictable Mach VM cache verified by unit tests")]
pub use imp::PurgableBuffer;
