//! 递归扫描配置目录中的本地音频文件，提取标签并复用未变更文件的缓存。

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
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

pub fn affects_library(path: &Path) -> bool {
    is_supported_audio(path) || cover_match_priority(path).is_some()
}

#[cfg(test)]
pub(super) fn scan_folders(
    folders: &[String],
    cached: &HashMap<PathBuf, LocalTrack>,
) -> Vec<LocalTrack> {
    scan_with_dirs(folders, cached).0
}

pub(super) fn scan_with_dirs(
    folders: &[String],
    cached: &HashMap<PathBuf, LocalTrack>,
) -> (Vec<LocalTrack>, HashSet<PathBuf>) {
    let mut walker = Walker {
        cached,
        visited_dirs: HashSet::new(),
        seen_files: HashSet::new(),
        tracks: Vec::new(),
        pending: Vec::new(),
    };
    for folder in folders {
        walker.walk(Path::new(folder), true);
        if !Path::new(folder).exists() {
            walker.visited_dirs.insert(PathBuf::from(folder));
        }
    }
    walker.finish()
}

// 普通文件变化只重读受影响的目录。目录结构变化或受影响目录含跨目录符号链接时重新核对全树。
pub(super) fn refresh_dirs(
    previous: &super::Index,
    changed: &HashSet<PathBuf>,
) -> Option<Vec<LocalTrack>> {
    if !changed.is_subset(&previous.directories)
        || previous.tracks.iter().any(|t| {
            t.path.parent() != Some(&t.dir_path)
                && (changed.contains(&t.dir_path)
                    || t.path.parent().is_some_and(|p| changed.contains(p)))
        })
    {
        return None;
    }
    let (changed_tracks, tracks): (Vec<_>, Vec<_>) = previous
        .tracks
        .iter()
        .cloned()
        .partition(|t| changed.contains(&t.dir_path));
    let cached = changed_tracks
        .into_iter()
        .map(|t| (t.path.clone(), t))
        .collect();
    let mut walker = Walker {
        cached: &cached,
        visited_dirs: HashSet::new(),
        seen_files: tracks.iter().map(|t| t.path.clone()).collect(),
        tracks,
        pending: Vec::new(),
    };
    for dir in changed {
        walker.walk(dir, false);
    }
    Some(walker.finish().0)
}

struct PendingParse {
    path: PathBuf,
    dir_path: PathBuf,
    size: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    folder_cover: Option<PathBuf>,
    folder_stamp: (u64, u32, u64),
}

struct Walker<'a> {
    cached: &'a HashMap<PathBuf, LocalTrack>,
    visited_dirs: HashSet<PathBuf>,
    seen_files: HashSet<PathBuf>,
    tracks: Vec<LocalTrack>,
    pending: Vec<PendingParse>,
}

impl Walker<'_> {
    fn finish(mut self) -> (Vec<LocalTrack>, HashSet<PathBuf>) {
        if self.pending.len() <= 1 {
            for item in self.pending {
                let mut track = read_track_metadata(
                    &item.path,
                    &item.dir_path,
                    item.size,
                    item.mtime_secs,
                    item.mtime_nanos,
                    item.folder_cover,
                );
                track.folder_stamp = item.folder_stamp;
                self.tracks.push(track);
            }
            return (self.tracks, self.visited_dirs);
        }
        let pending = &self.pending;
        let next = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism()
            .map_or(2, |n| n.get())
            .clamp(1, 8)
            .min(pending.len());
        let parsed_batches = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                let next_ref = &next;
                handles.push(scope.spawn(move || {
                    let mut out = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = pending.get(idx) else {
                            break;
                        };
                        let mut track = read_track_metadata(
                            &item.path,
                            &item.dir_path,
                            item.size,
                            item.mtime_secs,
                            item.mtime_nanos,
                            item.folder_cover.clone(),
                        );
                        track.folder_stamp = item.folder_stamp;
                        out.push(track);
                    }
                    out
                }));
            }
            handles
                .into_iter()
                // 将异常交给外层 spawn_blocking，避免用残缺的扫描结果覆盖缓存。
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|err| std::panic::resume_unwind(err))
                })
                .collect::<Vec<_>>()
        });
        for batch in parsed_batches {
            self.tracks.extend(batch);
        }
        (self.tracks, self.visited_dirs)
    }

    fn walk(&mut self, dir: &Path, recursive: bool) {
        let Ok(canonical_dir) = fs::canonicalize(dir) else {
            return;
        };
        if !self.visited_dirs.insert(canonical_dir.clone()) {
            return;
        }

        let Ok(entries) = fs::read_dir(&canonical_dir) else {
            return;
        };

        let mut subdirs = Vec::new();
        let mut audio_files: Vec<(PathBuf, fs::Metadata, bool)> = Vec::new();
        let mut dir_cover: Option<PathBuf> = None;
        let mut cover_priority = usize::MAX;

        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = canonical_dir.join(&name);
            let is_symlink = file_type.is_symlink();
            let (is_dir, is_file, symlink_meta) = if is_symlink {
                let Ok(meta) = fs::metadata(&path) else {
                    continue;
                };
                (meta.is_dir(), meta.is_file(), Some(meta))
            } else {
                (file_type.is_dir(), file_type.is_file(), None)
            };
            if is_dir {
                if recursive {
                    subdirs.push(path);
                }
                continue;
            }
            if !is_file {
                continue;
            }
            if let Some(priority) = cover_match_priority(&path)
                && (priority < cover_priority
                    || (priority == cover_priority
                        && dir_cover.as_ref().is_none_or(|prev| path < *prev)))
            {
                cover_priority = priority;
                dir_cover = Some(path.clone());
            }
            if is_supported_audio(&path) {
                let meta = match symlink_meta {
                    Some(meta) => meta,
                    None => match entry.metadata() {
                        Ok(meta) => meta,
                        Err(_) => continue,
                    },
                };
                audio_files.push((path, meta, is_symlink));
            }
        }

        // 即使音频命中缓存，目录图片也可能单独替换。每个目录只读一次元数据。
        let stamp = dir_cover
            .as_ref()
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| {
                let (s, n) = modified_stamp(&m);
                (s, n, m.len())
            })
            .unwrap_or_default();
        for (path, meta, is_symlink) in audio_files {
            let canonical_file = if is_symlink {
                match fs::canonicalize(&path) {
                    Ok(c) => c,
                    Err(_) => continue,
                }
            } else {
                path
            };
            if !self.seen_files.insert(canonical_file.clone()) {
                continue;
            }
            let size = meta.len();
            let (mtime_secs, mtime_nanos) = modified_stamp(&meta);
            if let Some(hit) = self.cached.get(&canonical_file)
                && hit.size == size
                && hit.mtime_secs == mtime_secs
                && hit.mtime_nanos == mtime_nanos
            {
                let mut reused = hit.clone();
                reused.dir_path = canonical_dir.clone();
                reused.folder_cover = dir_cover.clone();
                reused.folder_stamp = stamp;
                self.tracks.push(reused);
            } else {
                self.pending.push(PendingParse {
                    path: canonical_file,
                    dir_path: canonical_dir.clone(),
                    size,
                    mtime_secs,
                    mtime_nanos,
                    folder_cover: dir_cover.clone(),
                    folder_stamp: stamp,
                });
            }
        }

        for subdir in subdirs {
            self.walk(&subdir, true);
        }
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
        let mut album_artist = String::new();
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
            album_artist = tag
                .get_strings(&ItemKey::AlbumArtist)
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .collect::<Vec<_>>()
                .join(" / ");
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
            album_artist,
            seconds,
            track_number,
            disc_number,
            has_embedded_cover,
            folder_cover,
            folder_stamp: Default::default(),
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
        album_artist: String::new(),
        seconds: 0,
        track_number: None,
        disc_number: None,
        has_embedded_cover: false,
        folder_cover,
        folder_stamp: Default::default(),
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

pub(super) fn is_supported_audio(path: &Path) -> bool {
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

// 导入的歌单可能引用扫描目录之外的单个音频文件。
pub(super) fn external_track(path: &Path) -> Option<LocalTrack> {
    if !path.is_absolute() || !is_supported_audio(path) || !path.is_file() {
        return None;
    }
    read_or_reuse_track(path, path.parent()?, None, &HashMap::new())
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
            "citrus-scan-test-{}",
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
        fs::write(&cover, b"updated-cover").unwrap();
        let reused = scan_folders(&folders, &cache_map);
        assert_eq!(reused.len(), 1);
        assert_ne!(reused[0].cover_key(), scanned[0].cover_key());
        assert_eq!(reused[0].to_track().cover, scanned[0].to_track().cover);
        assert!(!reused[0].to_track().cover.contains('#'));
        assert_eq!(reused[0].title, "Cached Title");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parallel_scan_and_incremental_refresh_tolerate_unrelated_symlinks() {
        let base = crate::local::tests::TestDir::new();
        let dir_a = base.0.join("A");
        let dir_b = base.0.join("B");
        let external = base.0.join("external");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        fs::create_dir_all(&external).unwrap();

        for i in 0..4 {
            fs::write(dir_a.join(format!("Artist - Track {i}.mp3")), b"x").unwrap();
        }
        let target = external.join("linked.mp3");
        fs::write(&target, b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, dir_b.join("linked.mp3")).unwrap();
        #[cfg(not(unix))]
        fs::write(dir_b.join("linked.mp3"), b"x").unwrap();

        let (tracks, dirs) = scan_with_dirs(
            &[
                dir_a.to_string_lossy().into_owned(),
                dir_b.to_string_lossy().into_owned(),
            ],
            &HashMap::new(),
        );
        assert_eq!(tracks.len(), 5);
        let mut index = super::super::Index::new(tracks);
        index.directories = std::sync::Arc::new(dirs);

        let canon_a = fs::canonicalize(&dir_a).unwrap();
        fs::write(canon_a.join("Artist - Track 4.mp3"), b"x").unwrap();
        let refreshed = refresh_dirs(&index, &HashSet::from([canon_a]));
        assert!(refreshed.is_some());
        assert_eq!(refreshed.unwrap().len(), 6);
    }
}
