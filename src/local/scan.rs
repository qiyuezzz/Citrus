//! 递归扫描配置目录中的本地音频文件，提取标签并复用未变更文件的缓存。

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use lofty::{
    config::ParseOptions,
    file::{AudioFile, TaggedFileExt},
    probe::Probe,
    tag::{Accessor, ItemKey},
};

use super::LocalTrack;

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "ogg", "oga", "opus", "m4a", "m4b", "aac", "wav", "aiff", "aif", "ape", "wv",
    "wma", "alac", "mpc",
];

const COVER_STEMS: &[&str] = &["cover", "folder", "front", "album", "albumart", "thumb"];
const COVER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

pub fn scan_folders(folders: &[String], cached: &HashMap<PathBuf, LocalTrack>) -> Vec<LocalTrack> {
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    let mut seen_files: HashSet<PathBuf> = HashSet::new();
    let mut folder_covers: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut tracks = Vec::new();

    for folder in folders {
        let root = PathBuf::from(folder);
        if root.is_dir() {
            walk_dir(
                &root,
                cached,
                &mut visited_dirs,
                &mut seen_files,
                &mut folder_covers,
                &mut tracks,
            );
        }
    }
    tracks
}

fn walk_dir(
    dir: &Path,
    cached: &HashMap<PathBuf, LocalTrack>,
    visited_dirs: &mut HashSet<PathBuf>,
    seen_files: &mut HashSet<PathBuf>,
    folder_covers: &mut HashMap<PathBuf, Option<PathBuf>>,
    tracks: &mut Vec<LocalTrack>,
) {
    let Ok(canonical_dir) = fs::canonicalize(dir) else {
        return;
    };
    if !visited_dirs.insert(canonical_dir.clone()) {
        return;
    }

    let Ok(entries) = fs::read_dir(&canonical_dir) else {
        return;
    };

    let mut subdirs = Vec::new();
    let mut audio_files = Vec::new();
    let mut dir_cover: Option<PathBuf> = None;
    let mut cover_priority = usize::MAX;

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name.to_str().is_some_and(|s| s.starts_with('.')) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let is_dir = if file_type.is_symlink() {
            fs::metadata(&path).is_ok_and(|m| m.is_dir())
        } else {
            file_type.is_dir()
        };
        if is_dir {
            subdirs.push(path);
            continue;
        }
        let is_file = if file_type.is_symlink() {
            fs::metadata(&path).is_ok_and(|m| m.is_file())
        } else {
            file_type.is_file()
        };
        if !is_file {
            continue;
        }
        if let Some(priority) = cover_match_priority(&path)
            && priority < cover_priority
        {
            cover_priority = priority;
            dir_cover = Some(path.clone());
        }
        if is_supported_audio(&path) {
            audio_files.push(path);
        }
    }

    let resolved_cover = folder_covers
        .entry(canonical_dir.clone())
        .or_insert(dir_cover)
        .clone();

    for path in audio_files {
        let Ok(canonical_file) = fs::canonicalize(&path) else {
            continue;
        };
        if !seen_files.insert(canonical_file.clone()) {
            continue;
        }
        if let Some(track) = read_or_reuse_track(
            &canonical_file,
            &canonical_dir,
            resolved_cover.clone(),
            cached,
        ) {
            tracks.push(track);
        }
    }

    for subdir in subdirs {
        walk_dir(
            &subdir,
            cached,
            visited_dirs,
            seen_files,
            folder_covers,
            tracks,
        );
    }
}

fn read_or_reuse_track(
    path: &Path,
    dir_path: &Path,
    folder_cover: Option<PathBuf>,
    cached: &HashMap<PathBuf, LocalTrack>,
) -> Option<LocalTrack> {
    let meta = fs::metadata(path).ok()?;
    let size = meta.len();
    let (mtime_secs, mtime_nanos) = modified_stamp(&meta);

    if let Some(hit) = cached.get(path)
        && hit.size == size
        && hit.mtime_secs == mtime_secs
        && hit.mtime_nanos == mtime_nanos
    {
        let mut reused = hit.clone();
        reused.dir_path = dir_path.to_path_buf();
        reused.folder_cover = folder_cover;
        return Some(reused);
    }

    Some(read_track_metadata(
        path,
        dir_path,
        size,
        mtime_secs,
        mtime_nanos,
        folder_cover,
    ))
}

fn read_track_metadata(
    path: &Path,
    dir_path: &Path,
    size: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    folder_cover: Option<PathBuf>,
) -> LocalTrack {
    let (fallback_title, fallback_artist) = fallback_from_filename(path);

    let parsed = Probe::open(path).ok().and_then(|probe| {
        let options = ParseOptions::new().read_properties(true);
        probe.options(options).read().ok()
    });

    if let Some(tagged) = parsed {
        let seconds = tagged.properties().duration().as_secs();
        let has_embedded_cover = tagged.tags().iter().any(|tag| !tag.pictures().is_empty());
        let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

        let mut artist = String::new();
        let mut title = String::new();
        let mut album = String::new();
        let mut track_number = None;
        let mut disc_number = None;

        if let Some(tag) = tag {
            let artists: Vec<String> = tag
                .get_strings(&ItemKey::TrackArtist)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect();
            if !artists.is_empty() {
                artist = artists.join(" / ");
            } else if let Some(single) = tag.artist() {
                artist = single.trim().to_owned();
            }

            if let Some(raw_title) = tag.title() {
                title = raw_title.trim().to_owned();
            }
            if let Some(raw_album) = tag.album() {
                album = raw_album.trim().to_owned();
            }
            track_number = tag.track();
            disc_number = tag.disk();
        }

        if title.is_empty() {
            title = fallback_title;
            if artist.is_empty()
                && let Some(parsed_artist) = fallback_artist
            {
                artist = parsed_artist;
            }
        }

        return LocalTrack {
            path: path.to_path_buf(),
            dir_path: dir_path.to_path_buf(),
            size,
            mtime_secs,
            mtime_nanos,
            title,
            artist,
            album,
            seconds,
            track_number,
            disc_number,
            has_embedded_cover,
            folder_cover,
        };
    }

    LocalTrack {
        path: path.to_path_buf(),
        dir_path: dir_path.to_path_buf(),
        size,
        mtime_secs,
        mtime_nanos,
        title: fallback_title,
        artist: fallback_artist.unwrap_or_default(),
        album: String::new(),
        seconds: 0,
        track_number: None,
        disc_number: None,
        has_embedded_cover: false,
        folder_cover,
    }
}

fn fallback_from_filename(path: &Path) -> (String, Option<String>) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名音频");
    if let Some((artist, title)) = stem.split_once(" - ") {
        let artist = artist.trim();
        let title = title.trim();
        if !artist.is_empty() && !title.is_empty() {
            return (title.to_owned(), Some(artist.to_owned()));
        }
    }
    (stem.to_owned(), None)
}

fn modified_stamp(meta: &fs::Metadata) -> (u64, u32) {
    let Ok(modified) = meta.modified() else {
        return (0, 0);
    };
    let Ok(elapsed) = modified.duration_since(UNIX_EPOCH) else {
        return (0, 0);
    };
    (elapsed.as_secs(), elapsed.subsec_nanos())
}

fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn cover_match_priority(path: &Path) -> Option<usize> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !COVER_EXTENSIONS.contains(&ext.as_str()) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?.to_ascii_lowercase();
    COVER_STEMS.iter().position(|candidate| *candidate == stem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_filename_fallbacks_and_supported_extensions() {
        assert_eq!(
            fallback_from_filename(Path::new("/music/周杰伦 - 晴天.flac")),
            ("晴天".to_owned(), Some("周杰伦".to_owned()))
        );
        assert_eq!(
            fallback_from_filename(Path::new("/music/instrumental.mp3")),
            ("instrumental".to_owned(), None)
        );
        assert!(is_supported_audio(Path::new("song.FLAC")));
        assert!(!is_supported_audio(Path::new("notes.txt")));
        assert_eq!(cover_match_priority(Path::new("Cover.JPG")), Some(0));
        assert_eq!(cover_match_priority(Path::new("folder.png")), Some(1));
        assert_eq!(cover_match_priority(Path::new("other.jpg")), None);
    }

    #[test]
    fn scans_recursively_deduplicates_and_reuses_cache() {
        let base = std::env::temp_dir().join(format!(
            "echoplayer-scan-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sub = base.join("Album");
        fs::create_dir_all(&sub).unwrap();
        let cover = sub.join("cover.jpg");
        fs::write(&cover, b"img").unwrap();
        let audio = sub.join("Artist - Track.mp3");
        fs::write(&audio, b"not-a-real-mp3").unwrap();
        fs::write(sub.join(".hidden.mp3"), b"ignored").unwrap();

        let folders = vec![
            base.to_string_lossy().into_owned(),
            sub.to_string_lossy().into_owned(),
        ];
        let scanned = scan_folders(&folders, &HashMap::new());
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].title, "Track");
        assert_eq!(scanned[0].artist, "Artist");
        assert_eq!(
            scanned[0].folder_cover,
            Some(fs::canonicalize(&cover).unwrap())
        );

        let mut cached_track = scanned[0].clone();
        cached_track.title = "Cached Title".to_owned();
        let mut cache_map = HashMap::new();
        cache_map.insert(cached_track.path.clone(), cached_track);
        let reused = scan_folders(&folders, &cache_map);
        assert_eq!(reused.len(), 1);
        assert_eq!(reused[0].title, "Cached Title");

        let _ = fs::remove_dir_all(&base);
    }
}
