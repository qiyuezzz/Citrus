//! 读取本地音频的内嵌封面以及同目录封面文件。

use std::{
    fs,
    path::{Path, PathBuf},
};

use gtk::gio;
use gtk::prelude::FileExt;
use lofty::{config::ParseOptions, file::TaggedFileExt, picture::PictureType, probe::Probe};

pub const EMBEDDED_ART_PREFIX: &str = "local-embedded:";
const MAX_LOCAL_COVER_BYTES: usize = 8 * 1024 * 1024;

pub fn embedded_art_key(path: &Path, mtime_secs: u64, mtime_nanos: u32) -> String {
    format!(
        "{EMBEDDED_ART_PREFIX}{mtime_secs}:{mtime_nanos}:{}",
        path.to_string_lossy()
    )
}

pub fn parse_embedded_art_path(key: &str) -> Option<PathBuf> {
    let rest = key.strip_prefix(EMBEDDED_ART_PREFIX)?;
    let (_, after_secs) = rest.split_once(':')?;
    let (_, path) = after_secs.split_once(':')?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

pub fn extract_embedded_cover(key: &str) -> Option<Vec<u8>> {
    let path = parse_embedded_art_path(key)?;
    let options = ParseOptions::new().read_properties(false);
    let tagged = Probe::open(&path).ok()?.options(options).read().ok()?;
    let mut fallback: Option<&[u8]> = None;
    for tag in tagged.tags() {
        for pic in tag.pictures() {
            if pic.data().is_empty() || pic.data().len() > MAX_LOCAL_COVER_BYTES {
                continue;
            }
            if pic.pic_type() == PictureType::CoverFront {
                return Some(pic.data().to_vec());
            }
            if fallback.is_none() {
                fallback = Some(pic.data());
            }
        }
    }
    fallback.map(|data| data.to_vec())
}

pub fn read_file_uri_cover(uri: &str) -> Option<Vec<u8>> {
    let path = gio::File::for_uri(uri).path()?;
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_LOCAL_COVER_BYTES as u64 {
        return None;
    }
    fs::read(&path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_art_key_roundtrips_path_with_colons() {
        let path = PathBuf::from("/music/01:02/track:name.flac");
        let key = embedded_art_key(&path, 1700000000, 12345);
        assert!(key.starts_with(EMBEDDED_ART_PREFIX));
        assert_eq!(parse_embedded_art_path(&key), Some(path));
        assert_eq!(parse_embedded_art_path("https://example.com/a.jpg"), None);
    }
}
