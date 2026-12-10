//! The process-wide decoded-image cache: bounded by bytes and by entries,
//! FIFO, because reads go through `Deref` and the store cannot see them.

/// Decoded RGBA pixels held by the process-wide image cache before it starts
/// evicting: 64 MiB, about eight 1080p images' worth of raw pixels.
pub const IMAGE_CACHE_BUDGET: usize = 64 * 1024 * 1024;

/// Entries the process-wide image cache keeps before it starts evicting, so
/// many tiny images cannot grow the map without bound.
pub const IMAGE_CACHE_ENTRIES: usize = 512;

/// The process-wide decoded-image cache, keyed by source URL or by the markup
/// hash of an inline SVG.
///
/// Decoding is expensive and every paint needs the pixels, so entries are kept
/// for the whole process, but only up to [`IMAGE_CACHE_BUDGET`] decoded bytes
/// and [`IMAGE_CACHE_ENTRIES`] entries. Past either bound the oldest insertion
/// is dropped first (FIFO). FIFO rather than LRU because reads go through
/// `Deref`, so the store cannot see them: an image left on screen but never
/// re-inserted may be evicted and decoded again on the next paint.
#[derive(Default)]
pub struct ImageStore {
    entries: std::collections::HashMap<String, (u32, u32, Vec<u8>)>,
    /// Insertion order, oldest first; a replacement moves to the back.
    order: std::collections::VecDeque<String>,
    bytes: usize,
}

impl ImageStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert decoded pixels under `src`, evicting the oldest entries until the
    /// store is within both bounds again. The entry just inserted always stays.
    pub fn insert_decoded(&mut self, src: String, value: (u32, u32, Vec<u8>)) {
        self.bytes += value.2.len();
        if let Some((_, _, old)) = self.entries.insert(src.clone(), value) {
            self.bytes -= old.len();
            self.order.retain(|k| *k != src);
        }
        self.order.push_back(src);
        while self.order.len() > 1
            && (self.bytes > IMAGE_CACHE_BUDGET || self.entries.len() > IMAGE_CACHE_ENTRIES)
        {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some((_, _, px)) = self.entries.remove(&oldest) {
                self.bytes -= px.len();
            }
        }
    }

    /// Total decoded bytes currently held.
    pub fn decoded_bytes(&self) -> usize {
        self.bytes
    }
}

impl std::ops::Deref for ImageStore {
    type Target = std::collections::HashMap<String, (u32, u32, Vec<u8>)>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

/// Process-wide image cache.
pub static IMAGE_CACHE: std::sync::OnceLock<std::sync::Mutex<ImageStore>> = std::sync::OnceLock::new();

/// Get or create the image cache.
pub fn image_cache() -> &'static std::sync::Mutex<ImageStore> {
    IMAGE_CACHE.get_or_init(|| std::sync::Mutex::new(ImageStore::new()))
}

/// Decode image bytes and store them in the cache under `src`.
pub fn cache_image(src: &str, bytes: &[u8]) -> bool {
    let decoded = crate::image::decode_image(bytes).or_else(|| crate::image::decode_svg(bytes));
    if let Some((w, h, px)) = decoded {
        if let Ok(mut cache) = image_cache().lock() {
            cache.insert_decoded(src.to_string(), (w, h, px));
        }
        true
    } else {
        false
    }
}
