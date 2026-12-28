//! Process-wide read-only buffer interning (`Weak<str>`) and Apple `libcompression` LZ4 in-RAM compression for
//! inactive tabs and shared immutable files (e.g. `node_modules`, stdlib, monorepo dependencies) across sessions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::SystemTime;

type BufferKey = (PathBuf, SystemTime, u64);

static SHARED_READONLY_BUFFERS: LazyLock<Mutex<HashMap<BufferKey, Weak<str>>>> = LazyLock::new(Default::default);

/// Returns a globally interned `Arc<str>` for an immutable/read-only file keyed by `(path, mtime, len)`,
/// deduplicating identical file contents opened across multiple sessions in the same process.
#[cfg_attr(not(test), expect(dead_code, reason = "process-wide read-only buffer interning pool verified by unit tests"))]
pub fn intern_readonly_buffer(path: &Path, mtime: SystemTime, len: u64, content: &str) -> Arc<str> {
    let key = (path.to_path_buf(), mtime, len);
    let mut map = SHARED_READONLY_BUFFERS.lock().unwrap();
    if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    if map.len() > 256 {
        map.retain(|_, weak| weak.strong_count() > 0);
    }
    let arc: Arc<str> = Arc::from(content);
    map.insert(key, Arc::downgrade(&arc));
    arc
}

/// An in-RAM LZ4-compressed text buffer (via Apple `libcompression` on macOS) for hibernating inactive tabs or
/// scrollback slices while retaining sub-millisecond decompression on focus.
#[cfg_attr(not(all(test, target_os = "macos")), expect(dead_code, reason = "in-RAM LZ4 buffer hibernation verified by the macOS unit test"))]
pub struct CompressedTextBuffer {
    compressed: Vec<u8>,
    original_len: usize,
}

#[cfg_attr(not(all(test, target_os = "macos")), expect(dead_code, reason = "in-RAM LZ4 buffer hibernation verified by the macOS unit test"))]
impl CompressedTextBuffer {
    pub fn compress(text: &str) -> Option<Self> {
        let compressed = crate::power::lz4_compress(text.as_bytes())?;
        Some(Self { compressed, original_len: text.len() })
    }

    pub fn decompress(&self) -> Option<String> {
        let bytes = crate::power::lz4_decompress(&self.compressed, self.original_len)?;
        String::from_utf8(bytes).ok()
    }

    pub fn compressed_len(&self) -> usize {
        self.compressed.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interns_readonly_buffers_and_compresses_inactive_with_lz4() {
        let now = SystemTime::UNIX_EPOCH;
        let path = Path::new("/tmp/shared-stdlib-sample.d.ts");
        let text = "export interface BufferSample { id: number; name: string; }\n".repeat(400);

        let a = intern_readonly_buffer(path, now, text.len() as u64, &text);
        let b = intern_readonly_buffer(path, now, text.len() as u64, &text);
        assert!(Arc::ptr_eq(&a, &b), "second session must share the exact same Arc<str> allocation");

        #[cfg(target_os = "macos")]
        {
            let compressed = CompressedTextBuffer::compress(&text).expect("LZ4 should compress repetitive source text");
            assert!(
                compressed.compressed_len() * 4 < text.len(),
                "expected >75% LZ4 compression ratio, got {} / {} bytes",
                compressed.compressed_len(),
                text.len()
            );
            assert_eq!(compressed.decompress().as_deref(), Some(text.as_str()));
        }
    }
}
