//! Zero-copy POSIX shared-memory SPSC ring buffer (`shm_open` + `mmap`) for heavy Rust <-> Extension Host
//! payloads (large document sync, semantic tokens, completion batches), with Darwin `MADV_FREE_REUSABLE` page
//! reclamation on reset.

use std::ffi::{CString, c_char, c_int, c_void};
use std::io;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

const HEADER_SIZE: usize = 64;

#[cfg(target_os = "macos")]
const O_RDWR: c_int = 0x0002;
#[cfg(target_os = "macos")]
const O_CREAT: c_int = 0x0200;
#[cfg(target_os = "macos")]
const O_EXCL: c_int = 0x0800;
#[cfg(target_os = "macos")]
const MADV_FREE_REUSABLE: c_int = 7;

#[cfg(target_os = "linux")]
const O_RDWR: c_int = 2;
#[cfg(target_os = "linux")]
const O_CREAT: c_int = 0o100;
#[cfg(target_os = "linux")]
const O_EXCL: c_int = 0o200;

const PROT_READ: c_int = 0x1;
const PROT_WRITE: c_int = 0x2;
const MAP_SHARED: c_int = 0x1;
const MAP_FAILED: *mut c_void = !0usize as *mut c_void;

#[cfg(target_os = "macos")]
const _SC_PAGESIZE: c_int = 29;
#[cfg(target_os = "linux")]
const _SC_PAGESIZE: c_int = 30;

unsafe extern "C" {
    fn shm_open(name: *const c_char, oflag: c_int, ...) -> c_int;
    fn shm_unlink(name: *const c_char) -> c_int;
    fn ftruncate(fd: c_int, length: i64) -> c_int;
    fn close(fd: c_int) -> c_int;
    fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, offset: i64) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn sysconf(name: c_int) -> isize;
    #[cfg(target_os = "macos")]
    fn madvise(addr: *mut c_void, len: usize, advice: c_int) -> c_int;
}

/// Returns the host's native VM page size (16,384 bytes on Apple Silicon macOS) so `mmap`/`madvise`
/// allocations never suffer internal fragmentation from a hardcoded 4 KiB assumption.
pub fn native_page_size() -> usize {
    // SAFETY: `sysconf(_SC_PAGESIZE)` reads a constant kernel page size; no pointers pass.
    let size = unsafe { sysconf(_SC_PAGESIZE) };
    if size > 0 { size as usize } else { 16 * 1024 }
}

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

#[repr(C, align(64))]
struct RingHeader {
    write_pos: AtomicU64,
    read_pos: AtomicU64,
    capacity: u64,
}

/// A POSIX shared-memory ring buffer mapped into virtual memory. The creator unlinks the name on drop.
pub struct ShmRingBuffer {
    name: CString,
    ptr: NonNull<u8>,
    total_len: usize,
    capacity: usize,
    owner: bool,
}

impl ShmRingBuffer {
    /// Creates a new shared-memory ring buffer of `capacity` data bytes (plus a 64-byte atomic header).
    pub fn create(name: &str, capacity: usize) -> io::Result<Self> {
        if capacity == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "capacity must be > 0"));
        }
        let c_name = CString::new(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in shm name"))?;
        let page = native_page_size();
        let data_offset = page.max(HEADER_SIZE);
        let aligned_capacity = align_up(capacity, page);
        let total_len = data_offset.checked_add(aligned_capacity).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "capacity overflow"))?;
        // SAFETY: `c_name` is a valid NUL-terminated POSIX shm name; O_CREAT | O_EXCL | O_RDWR with 0o600 creates a private segment.
        let fd = unsafe {
            let _ = shm_unlink(c_name.as_ptr());
            shm_open(c_name.as_ptr(), O_CREAT | O_EXCL | O_RDWR, 0o600u32)
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` is a valid open shm file descriptor; ftruncate sizes the backing object before mmap.
        let truncated = unsafe { ftruncate(fd, total_len as i64) };
        if truncated != 0 {
            let err = io::Error::last_os_error();
            // SAFETY: closing `fd` and unlinking the freshly created shm object on error.
            unsafe {
                close(fd);
                shm_unlink(c_name.as_ptr());
            }
            return Err(err);
        }
        let mapped = map_fd(fd, total_len);
        // SAFETY: `fd` is no longer needed after `mmap` succeeds or fails.
        unsafe { close(fd) };
        let ptr = match mapped {
            Ok(ptr) => ptr,
            Err(err) => {
                // SAFETY: unlink the shm segment we created if mmap failed.
                unsafe { shm_unlink(c_name.as_ptr()) };
                return Err(err);
            }
        };
        let ring = Self { name: c_name, ptr, total_len, capacity: aligned_capacity, owner: true };
        ring.header().write_pos.store(0, Ordering::Release);
        ring.header().read_pos.store(0, Ordering::Release);
        // SAFETY: we are the exclusive creator before any peer maps this segment; header lies within the mapped region.
        unsafe {
            let header = ring.ptr.as_ptr().cast::<RingHeader>();
            (*header).capacity = aligned_capacity as u64;
        }
        Ok(ring)
    }

    /// Opens an existing shared-memory ring buffer created by a peer process.
    pub fn open(name: &str, capacity: usize) -> io::Result<Self> {
        let c_name = CString::new(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in shm name"))?;
        let page = native_page_size();
        let data_offset = page.max(HEADER_SIZE);
        let aligned_capacity = align_up(capacity, page);
        let total_len = data_offset.checked_add(aligned_capacity).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "capacity overflow"))?;
        // SAFETY: `c_name` is a valid NUL-terminated POSIX shm name.
        let fd = unsafe { shm_open(c_name.as_ptr(), O_RDWR, 0o600u32) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mapped = map_fd(fd, total_len);
        // SAFETY: `fd` is closed once mapped.
        unsafe { close(fd) };
        let ptr = mapped?;
        Ok(Self { name: c_name, ptr, total_len, capacity: aligned_capacity, owner: false })
    }

    fn header(&self) -> &RingHeader {
        // SAFETY: `self.ptr` is page-aligned (from mmap) and at least `HEADER_SIZE` bytes long.
        unsafe { &*self.ptr.as_ptr().cast::<RingHeader>() }
    }

    fn data_ptr(&self) -> *mut u8 {
        let data_offset = native_page_size().max(HEADER_SIZE);
        // SAFETY: `data_offset <= self.total_len`, so offset stays page-aligned within the mapping.
        unsafe { self.ptr.as_ptr().add(data_offset) }
    }

    /// Writes a length-prefixed payload into the ring buffer without heap allocation. Returns `false` if full.
    pub fn try_write(&self, payload: &[u8]) -> bool {
        let needed = 4 + payload.len();
        if needed > self.capacity {
            return false;
        }
        let write = self.header().write_pos.load(Ordering::Relaxed);
        let read = self.header().read_pos.load(Ordering::Acquire);
        let used = write.wrapping_sub(read) as usize;
        if self.capacity - used < needed {
            return false;
        }
        let len_bytes = (payload.len() as u32).to_le_bytes();
        self.write_bytes(write as usize % self.capacity, &len_bytes);
        self.write_bytes((write as usize + 4) % self.capacity, payload);
        self.header().write_pos.store(write.wrapping_add(needed as u64), Ordering::Release);
        true
    }

    /// Reads the next length-prefixed payload from the ring buffer, or `None` if empty.
    pub fn try_read(&self) -> Option<Vec<u8>> {
        let read = self.header().read_pos.load(Ordering::Relaxed);
        let write = self.header().write_pos.load(Ordering::Acquire);
        let avail = write.wrapping_sub(read) as usize;
        if avail < 4 {
            return None;
        }
        let mut len_bytes = [0u8; 4];
        self.read_bytes(read as usize % self.capacity, &mut len_bytes);
        let len = u32::from_le_bytes(len_bytes) as usize;
        if avail < 4 + len {
            return None;
        }
        let mut out = vec![0u8; len];
        self.read_bytes((read as usize + 4) % self.capacity, &mut out);
        self.header().read_pos.store(read.wrapping_add((4 + len) as u64), Ordering::Release);
        Some(out)
    }

    /// Advises the Darwin kernel that idle data pages in the ring buffer can be reclaimed via `MADV_FREE_REUSABLE`.
    #[cfg(target_os = "macos")]
    pub fn advise_reusable_if_empty(&self) {
        let read = self.header().read_pos.load(Ordering::Acquire);
        let write = self.header().write_pos.load(Ordering::Acquire);
        if read == write {
            // SAFETY: `[self.ptr, self.ptr + self.total_len)` is a valid mmap region owned by `self`.
            unsafe {
                madvise(self.data_ptr().cast(), self.capacity, MADV_FREE_REUSABLE);
            }
        }
    }

    fn write_bytes(&self, offset: usize, src: &[u8]) {
        let first = (self.capacity - offset).min(src.len());
        // SAFETY: `offset + first <= self.capacity` and `src.len() - first <= self.capacity`, both inside the data mapping.
        unsafe {
            std::ptr::copy_nonoverlapping(src.as_ptr(), self.data_ptr().add(offset), first);
            if first < src.len() {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(first), self.data_ptr(), src.len() - first);
            }
        }
    }

    fn read_bytes(&self, offset: usize, dst: &mut [u8]) {
        let first = (self.capacity - offset).min(dst.len());
        // SAFETY: `offset + first <= self.capacity` and `dst.len() - first <= self.capacity`, both inside the data mapping.
        unsafe {
            std::ptr::copy_nonoverlapping(self.data_ptr().add(offset), dst.as_mut_ptr(), first);
            if first < dst.len() {
                std::ptr::copy_nonoverlapping(self.data_ptr(), dst.as_mut_ptr().add(first), dst.len() - first);
            }
        }
    }
}

fn map_fd(fd: c_int, len: usize) -> io::Result<NonNull<u8>> {
    // SAFETY: `fd` is an open shm descriptor sized to `len` bytes; MAP_SHARED maps it read/write.
    let ptr = unsafe { mmap(std::ptr::null_mut(), len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) };
    if ptr == MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    NonNull::new(ptr.cast()).ok_or_else(|| io::Error::other("mmap returned null"))
}

impl Drop for ShmRingBuffer {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` and `self.total_len` are the exact mapping returned by `mmap`.
        unsafe {
            munmap(self.ptr.as_ptr().cast(), self.total_len);
            if self.owner {
                shm_unlink(self.name.as_ptr());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shm_ring_buffer_roundtrips_large_payload_and_wraps() {
        let name = format!("/rscode_shm_test_{}", std::process::id());
        let writer = ShmRingBuffer::create(&name, 512 * 1024).expect("create shm");
        let reader = ShmRingBuffer::open(&name, 512 * 1024).expect("open shm");

        let payload: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
        assert!(writer.try_write(&payload));
        assert_eq!(reader.try_read().as_deref(), Some(payload.as_slice()));
        assert_eq!(reader.try_read(), None);

        // Second write wraps around the 512 KiB boundary.
        assert!(writer.try_write(&payload));
        assert_eq!(reader.try_read().as_deref(), Some(payload.as_slice()));
        #[cfg(target_os = "macos")]
        writer.advise_reusable_if_empty();
    }
}
