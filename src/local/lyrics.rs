//! 读取本地音频的同名 `.lrc` 歌词文件或内嵌歌词标签。

use std::{
    fs,
    path::{Path, PathBuf},
};

use lofty::{config::ParseOptions, file::TaggedFileExt, probe::Probe, tag::ItemKey};

use crate::lyrics::TrackLyrics;

const MAX_LOCAL_LYRIC_BYTES: u64 = 1024 * 1024;

pub fn load_lyrics(audio_path: &Path) -> Option<TrackLyrics> {
    if let Some(lrc_path) = find_sidecar_lrc(audio_path)
        && let Ok(meta) = fs::metadata(&lrc_path)
        && meta.is_file()
        && meta.len() <= MAX_LOCAL_LYRIC_BYTES
        && let Ok(bytes) = fs::read(&lrc_path)
        && let Some(text) = TrackLyrics::decode_local_bytes(&bytes)
        && let Some(parsed) = TrackLyrics::from_local_text(&text)
    {
        return Some(parsed);
    }

    extract_embedded_lyrics(audio_path)
}

fn find_sidecar_lrc(audio_path: &Path) -> Option<PathBuf> {
    let exact = audio_path.with_extension("lrc");
    if exact.is_file() {
        return Some(exact);
    }
    let stem = audio_path.file_stem()?.to_str()?;
    let parent = audio_path.parent()?;
    let entries = fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lrc"))
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(stem))
            && path.is_file()
        {
            return Some(path);
        }
    }
    None
}

fn extract_embedded_lyrics(audio_path: &Path) -> Option<TrackLyrics> {
    let options = ParseOptions::new()
        .read_properties(false)
        .read_cover_art(false);
    let tagged = Probe::open(audio_path).ok()?.options(options).read().ok()?;
    let mut tags: Vec<&lofty::tag::Tag> = Vec::new();
    if let Some(primary) = tagged.primary_tag() {
        tags.push(primary);
    }
    for tag in tagged.tags() {
        if !tags.iter().any(|existing| std::ptr::eq(*existing, tag)) {
            tags.push(tag);
        }
    }

    let unsynced_upper = ItemKey::Unknown("UNSYNCEDLYRICS".to_owned());
    let lyrics_upper = ItemKey::Unknown("LYRICS".to_owned());
    for tag in tags {
        for key in [&ItemKey::Lyrics, &unsynced_upper, &lyrics_upper] {
            for raw in tag.get_strings(key) {
                if let Some(parsed) = TrackLyrics::from_local_text(raw) {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn loads_sidecar_lrc_case_insensitively() {
        let dir = std::env::temp_dir().join(format!(
            "echoplayer-lrc-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let audio = dir.join("MySong.flac");
        fs::write(&audio, b"dummy").unwrap();
        let lrc = dir.join("mysong.LRC");
        fs::write(&lrc, "[00:01.00]Hello\n[00:01.00]你好\n").unwrap();

        let parsed = load_lyrics(&audio).expect("loaded sidecar lrc");
        assert!(parsed.timed);
        assert!(parsed.has_translation);
        assert_eq!(parsed.lines[0].text, "Hello");
        assert_eq!(parsed.lines[0].translation.as_deref(), Some("你好"));

        let _ = fs::remove_dir_all(&dir);
    }
}
