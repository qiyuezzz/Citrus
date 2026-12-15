//! 将封面缓存为桌面媒体组件可读取的本地文件，并限制缓存文件数量。

use adw::prelude::*;
use gtk::gio;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn normalize_art_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else {
        trimmed.to_owned()
    };
    if normalized.starts_with("http://")
        || normalized.starts_with("https://")
        || normalized.starts_with("file://")
    {
        Some(normalized)
    } else {
        None
    }
}

pub fn cached_art_uri(url: &str) -> Option<String> {
    let dir = art_cache_dir()?;
    let path = art_cache_path(&dir, url);
    path.is_file()
        .then(|| gio::File::for_path(&path).uri().to_string())
}

pub fn cache_art_bytes(url: &str, bytes: &[u8]) -> Option<String> {
    let dir = art_cache_dir()?;
    write_cover(&dir, url, bytes, 24)
}

fn cover_dir(player: bool) -> Option<PathBuf> {
    let dir = art_cache_dir()?;
    Some(if player {
        dir
    } else {
        dir.with_file_name("thumbnails")
    })
}

pub fn cached_bytes(url: &str, player: bool) -> Option<Vec<u8>> {
    let path = art_cache_path(&cover_dir(player)?, url);
    read_cover(&path)
}

fn cache_key(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.starts_with(crate::local::EMBEDDED_ART_PREFIX) {
        Some(trimmed.to_owned())
    } else {
        normalize_art_url(trimmed)
    }
}

fn read_cover(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > 8 * 1024 * 1024 || meta.modified().ok()?.elapsed().ok()?.as_secs() > 7 * 86400 {
        return None;
    }
    fs::read(path).ok()
}

pub fn cache_thumbnail(url: &str, bytes: &[u8]) {
    if let Some(dir) = cover_dir(false)
        && write_cover_file(&dir, url, bytes).is_some()
    {
        maybe_prune_thumbnails(&dir, 256);
    }
}

#[cfg(test)]
pub(super) fn cache_art_bytes_in_dir(dir: &Path, url: &str, bytes: &[u8]) -> Option<String> {
    write_cover(dir, url, bytes, 24)
}

fn write_cover(dir: &Path, url: &str, bytes: &[u8], limit: usize) -> Option<String> {
    let uri = write_cover_file(dir, url, bytes)?;
    prune_art_cache(dir, limit);
    Some(uri)
}

fn write_cover_file(dir: &Path, url: &str, bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let normalized = cache_key(url)?;
    fs::create_dir_all(dir).ok()?;
    let target = art_cache_path(dir, &normalized);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // 先写同目录临时文件，再重命名，避免桌面组件读到尚未写完的封面。
    let tmp = dir.join(format!(".cover-{:016x}-{nonce}.tmp", fnv1a64(&normalized)));
    fs::write(&tmp, bytes).ok()?;
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    Some(gio::File::for_path(&target).uri().to_string())
}

fn maybe_prune_thumbnails(dir: &Path, limit: usize) {
    static THUMB_WRITES: AtomicUsize = AtomicUsize::new(0);
    static THUMB_PRUNING: AtomicBool = AtomicBool::new(false);
    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            THUMB_PRUNING.store(false, Ordering::Release);
        }
    }
    if !THUMB_WRITES
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(32)
    {
        return;
    }
    if THUMB_PRUNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let _guard = ResetGuard;
    prune_art_cache(dir, limit);
}

fn art_cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("echoplayer").join("mpris"))
}

fn art_cache_path(dir: &Path, url: &str) -> PathBuf {
    let normalized = cache_key(url).unwrap_or_else(|| url.to_owned());
    dir.join(format!("cover-{:016x}.img", fnv1a64(&normalized)))
}

fn fnv1a64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn prune_art_cache(dir: &Path, max_files: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            if !(name.starts_with("cover-") && name.ends_with(".img")) {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .unwrap_or(UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove_count = files.len() - max_files;
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

#[test]
fn disk_cache_replaces_stale_data_and_bounds_file_count() {
    let dir = std::env::temp_dir().join(format!(
        "echoplayer-art-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let url = "https://example.org/image";
    write_cover(&dir, url, b"first", 2).unwrap();
    let path = art_cache_path(&dir, url);
    assert_eq!(read_cover(&path).unwrap(), b"first");
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH)
        .unwrap();
    assert!(read_cover(&path).is_none());
    write_cover(&dir, url, b"second", 2).unwrap();
    assert_eq!(read_cover(&path).unwrap(), b"second");
    for i in 0..3 {
        write_cover(&dir, &format!("{url}/{i}"), b"image", 2).unwrap();
    }
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    fs::remove_dir_all(dir).unwrap();
}
