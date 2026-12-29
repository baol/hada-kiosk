//! Album art for the media card: download, decode and shrink it away from the UI,
//! which only receives a small RGBA image.

use crate::ha::http;
use std::path::{Path, PathBuf};

/// Artwork is shown at most this many pixels wide or high.
pub const MAX_SIDE: u32 = 384;
/// A picture card's image spans a tablet's width: shown at most this big.
pub const PICTURE_SIDE: u32 = 1024;

/// Decoded RGBA8 pixels, `width * height * 4` bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Artwork {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Artwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Artwork({}x{})", self.width, self.height)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ArtworkError {
    #[error("{0}")]
    Http(#[from] http::HttpError),
    #[error("HTTP {0}")]
    Status(u16),
    #[error("cannot decode image: {0}")]
    Decode(String),
}

/// Run slow work (decoding images, reading files) beside the network thread: that
/// one also carries taps and states, which would wait for it, for seconds on a slow
/// device. One at a time, to leave the other cores to the UI.
pub(crate) async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _turn = ONE.acquire().await;
    match tokio::task::spawn_blocking(work).await {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// Download and decode the image at `url`.
pub async fn fetch(url: &str) -> Result<Artwork, ArtworkError> {
    fetch_sized(url, MAX_SIDE).await
}

/// Download the image at `url` and shrink it to fit `max_side`.
pub async fn fetch_sized(url: &str, max_side: u32) -> Result<Artwork, ArtworkError> {
    let resp = http::get(url).await?;
    if resp.status != 200 {
        return Err(ArtworkError::Status(resp.status));
    }
    off_thread(move || decode_sized(&resp.bytes, max_side)).await
}

/// Like [`fetch_sized`], but keeps the downloaded file in `cache` (when given)
/// and reads it from there next time. The URL of an album cover names one
/// image for good, so cached files never expire; [`prune_cache`] bounds them.
pub async fn fetch_cached(
    url: &str,
    max_side: u32,
    cache: Option<&Path>,
) -> Result<Artwork, ArtworkError> {
    let file = cache.map(|c| cache_file(c, url));
    if let Some(f) = file.clone() {
        if let Some(a) = off_thread(move || read_cached(&f, max_side)).await {
            return Ok(a);
        }
    }
    let resp = http::get(url).await?;
    if resp.status != 200 {
        return Err(ArtworkError::Status(resp.status));
    }
    off_thread(move || {
        let art = decode_sized(&resp.bytes, max_side)?;
        if let Some(f) = &file {
            if let Err(e) = write_atomic(f, &resp.bytes) {
                tracing::warn!("cannot cache cover {}: {e}", f.display());
            }
        }
        Ok(art)
    })
    .await
}

/// The image in cache file `f`; a file that is not one is deleted.
fn read_cached(f: &Path, max_side: u32) -> Option<Artwork> {
    let bytes = std::fs::read(f).ok()?;
    match decode_sized(&bytes, max_side) {
        Ok(a) => {
            // Mark it as used, so pruning drops the covers not seen for longest.
            if let Ok(h) = std::fs::File::options().write(true).open(f) {
                let _ = h.set_modified(std::time::SystemTime::now());
            }
            Some(a)
        }
        Err(_) => {
            let _ = std::fs::remove_file(f);
            None
        }
    }
}

/// The cache file of `url`: a stable (FNV-1a) hash of it.
fn cache_file(cache: &Path, url: &str) -> PathBuf {
    let hash = url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    cache.join(format!("{hash:016x}.img"))
}

/// Write through a temporary file, so a crash never leaves half an image.
fn write_atomic(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, file)
}

/// Keep the `keep` most recently used files of a cover cache, delete the rest
/// (and leftover temporary files). Returns how many were deleted.
pub fn prune_cache(cache: &Path, keep: usize) -> usize {
    let Ok(dir) = std::fs::read_dir(cache) else {
        return 0;
    };
    let mut files = Vec::new();
    let mut deleted = 0;
    for e in dir.flatten() {
        let path = e.path();
        match path.extension().and_then(|x| x.to_str()) {
            Some("img") => {
                let used = e.metadata().and_then(|m| m.modified()).ok();
                files.push((used, path));
            }
            Some("tmp") => deleted += usize::from(std::fs::remove_file(&path).is_ok()),
            _ => {}
        }
    }
    if files.len() > keep {
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (_, path) in files.drain(keep..) {
            deleted += usize::from(std::fs::remove_file(&path).is_ok());
        }
    }
    deleted
}

/// Decode JPEG/PNG/WebP and shrink it to fit `MAX_SIDE`.
pub fn decode(bytes: &[u8]) -> Result<Artwork, ArtworkError> {
    decode_sized(bytes, MAX_SIDE)
}

/// Decode JPEG/PNG/WebP and shrink it to fit `max_side`.
pub fn decode_sized(bytes: &[u8], max_side: u32) -> Result<Artwork, ArtworkError> {
    let img = image::load_from_memory(bytes).map_err(|e| ArtworkError::Decode(e.to_string()))?;
    let img = if img.width() > max_side || img.height() > max_side {
        img.resize(max_side, max_side, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Ok(Artwork {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 128, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn decodes_and_shrinks() {
        let a = decode(&png(1000, 500)).unwrap();
        assert_eq!((a.width, a.height), (384, 192));
        assert_eq!(a.rgba.len(), 384 * 192 * 4);
        let small = decode(&png(100, 100)).unwrap();
        assert_eq!((small.width, small.height), (100, 100));
        assert_eq!(&small.rgba[..4], &[0, 0, 128, 255]);
        assert!(decode(b"not an image").is_err());
        let thumb = decode_sized(&png(300, 300), 160).unwrap();
        assert_eq!((thumb.width, thumb.height), (160, 160));
    }

    #[test]
    fn cover_cache() {
        let dir = std::env::temp_dir().join(format!("hada-covers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = cache_file(&dir, "https://example.com/a.jpg");
        assert_eq!(a, cache_file(&dir, "https://example.com/a.jpg"));
        assert_ne!(a, cache_file(&dir, "https://example.com/b.jpg"));
        write_atomic(&a, &png(300, 300)).unwrap();
        // A cached file is read without touching the network (the URL does not resolve).
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let thumb = rt
            .block_on(fetch_cached("https://example.com/a.jpg", 160, Some(&dir)))
            .unwrap();
        assert_eq!((thumb.width, thumb.height), (160, 160));
        for i in 0..5 {
            write_atomic(&cache_file(&dir, &i.to_string()), b"x").unwrap();
        }
        std::fs::write(dir.join("stale.tmp"), b"x").unwrap();
        assert_eq!(prune_cache(&dir, 4), 3);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn decoding_leaves_the_network_thread_free() {
        let dir = std::env::temp_dir().join(format!("hada-busy-{}", std::process::id()));
        let url = "https://example.com/large.jpg";
        write_atomic(&cache_file(&dir, url), &png(1500, 1500)).unwrap();
        let fetch = fetch_cached(url, 160, Some(&dir));
        tokio::pin!(fetch);
        // Polled first: decoding here would finish before anything else had a turn.
        tokio::select! {
            biased;
            _ = &mut fetch => panic!("the thread was busy decoding"),
            _ = tokio::task::yield_now() => {}
        }
        assert_eq!(fetch.await.unwrap().width, 160);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
