//! 本地乐库扫描、缓存、分组、排序与搜索。

mod artwork;
mod lyrics;
mod scan;

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use gtk::gio;
use gtk::prelude::FileExt;
use serde_json::json;

use crate::{
    catalog::{Card, LocalTab, Page, Track},
    settings::LocalSort,
};

pub use artwork::{EMBEDDED_ART_PREFIX, extract_embedded_cover, read_file_uri_cover};
pub use lyrics::load_lyrics;

const CACHE_VERSION: u64 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTrack {
    pub path: PathBuf,
    pub dir_path: PathBuf,
    pub size: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: u64,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub has_embedded_cover: bool,
    pub folder_cover: Option<PathBuf>,
}

impl LocalTrack {
    pub fn cover_key(&self) -> String {
        if self.has_embedded_cover {
            artwork::embedded_art_key(&self.path, self.mtime_secs, self.mtime_nanos)
        } else if let Some(cover) = &self.folder_cover {
            gio::File::for_path(cover).uri().to_string()
        } else {
            String::new()
        }
    }

    pub fn to_track(&self) -> Track {
        let cover = self.cover_key();
        let artist = if self.artist.trim().is_empty() {
            "未知歌手".to_owned()
        } else {
            self.artist.clone()
        };
        Track {
            mid: format!("local_{:016x}", fnv1a64(&self.path.to_string_lossy())),
            id: None,
            song_type: 0,
            title: self.title.clone(),
            artist,
            album: self.album.clone(),
            seconds: self.seconds,
            thumbnail: cover.clone(),
            cover,
            local_path: Some(self.path.clone()),
        }
    }

    fn matches_terms(&self, terms: &[String]) -> bool {
        if terms.is_empty() {
            return true;
        }
        let title = self.title.to_lowercase();
        let artist = self.artist.to_lowercase();
        let album = self.album.to_lowercase();
        let filename = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        terms.iter().all(|term| {
            title.contains(term)
                || artist.contains(term)
                || album.contains(term)
                || filename.contains(term)
        })
    }
}

#[derive(Clone)]
pub enum LocalPageSnapshot {
    Tracks {
        tracks: Vec<LocalTrack>,
        album_order: bool,
    },
    Cards {
        tab: LocalTab,
        cards: Vec<Card>,
    },
}

#[derive(Default)]
struct LibraryState {
    loaded_folders: Option<Vec<String>>,
    tracks: Vec<LocalTrack>,
}

#[derive(Clone, Default)]
pub struct LocalLibrary(Arc<Mutex<LibraryState>>);

impl LocalLibrary {
    pub fn ensure_loaded(&self, folders: &[String], force_rescan: bool) -> Vec<LocalTrack> {
        if !force_rescan {
            let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if guard.loaded_folders.as_deref() == Some(folders) {
                return guard.tracks.clone();
            }
        }

        let cached = cache_path()
            .map(|p| load_cache_file(&p))
            .unwrap_or_default();
        let tracks = scan::scan_folders(folders, &cached);
        if let Some(path) = cache_path() {
            save_cache_file(&path, &tracks);
        }

        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.loaded_folders = Some(folders.to_vec());
        guard.tracks = tracks.clone();
        tracks
    }

    pub fn cached_track_count(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .len()
    }

    pub fn snapshot_tracks(&self) -> Vec<LocalTrack> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .clone()
    }
}

pub fn sort_tracks(tracks: &mut [LocalTrack], sort: LocalSort, album_order: bool) {
    tracks.sort_by(|a, b| match sort {
        LocalSort::Title if album_order => (
            a.disc_number.unwrap_or(u32::MAX),
            a.track_number.unwrap_or(u32::MAX),
            a.title.to_lowercase(),
            &a.path,
        )
            .cmp(&(
                b.disc_number.unwrap_or(u32::MAX),
                b.track_number.unwrap_or(u32::MAX),
                b.title.to_lowercase(),
                &b.path,
            )),
        LocalSort::Title => {
            (a.title.to_lowercase(), &a.path).cmp(&(b.title.to_lowercase(), &b.path))
        }
        LocalSort::Artist => (
            a.artist.trim().is_empty(),
            a.artist.to_lowercase(),
            a.title.to_lowercase(),
            &a.path,
        )
            .cmp(&(
                b.artist.trim().is_empty(),
                b.artist.to_lowercase(),
                b.title.to_lowercase(),
                &b.path,
            )),
        LocalSort::Album => (
            a.album.trim().is_empty(),
            a.album.to_lowercase(),
            a.disc_number.unwrap_or(u32::MAX),
            a.track_number.unwrap_or(u32::MAX),
            a.title.to_lowercase(),
            &a.path,
        )
            .cmp(&(
                b.album.trim().is_empty(),
                b.album.to_lowercase(),
                b.disc_number.unwrap_or(u32::MAX),
                b.track_number.unwrap_or(u32::MAX),
                b.title.to_lowercase(),
                &b.path,
            )),
        LocalSort::ModifiedDesc => (b.mtime_secs, b.mtime_nanos, a.title.to_lowercase(), &a.path)
            .cmp(&(a.mtime_secs, a.mtime_nanos, b.title.to_lowercase(), &b.path)),
    });
}

pub fn filter_local_tracks(tracks: &[LocalTrack], query: &str) -> Vec<LocalTrack> {
    let terms = split_query_terms(query);
    tracks
        .iter()
        .filter(|t| t.matches_terms(&terms))
        .cloned()
        .collect()
}

pub fn filter_cards(cards: &[Card], query: &str) -> Vec<Card> {
    let terms = split_query_terms(query);
    if terms.is_empty() {
        return cards.to_vec();
    }
    cards
        .iter()
        .filter(|card| {
            let title = card.title.to_lowercase();
            let subtitle = card.subtitle.to_lowercase();
            terms
                .iter()
                .all(|term| title.contains(term) || subtitle.contains(term))
        })
        .cloned()
        .collect()
}

pub fn group_cards(tracks: &[LocalTrack], tab: LocalTab) -> Vec<Card> {
    match tab {
        LocalTab::Tracks => Vec::new(),
        LocalTab::Albums => group_albums(tracks),
        LocalTab::Artists => group_artists(tracks),
        LocalTab::Folders => group_folders(tracks),
    }
}

fn group_albums(tracks: &[LocalTrack]) -> Vec<Card> {
    struct AlbumAcc {
        count: usize,
        artists: BTreeSet<String>,
        cover: String,
    }

    let mut groups: HashMap<String, AlbumAcc> = HashMap::new();
    for track in tracks {
        let key = track.album.trim().to_owned();
        let entry = groups.entry(key).or_insert_with(|| AlbumAcc {
            count: 0,
            artists: BTreeSet::new(),
            cover: String::new(),
        });
        entry.count += 1;
        let artist = track.artist.trim();
        if !artist.is_empty() {
            entry.artists.insert(artist.to_owned());
        }
        if entry.cover.is_empty() {
            let cover = track.cover_key();
            if !cover.is_empty() {
                entry.cover = cover;
            }
        }
    }

    let mut items: Vec<(String, AlbumAcc)> = groups.into_iter().collect();
    items.sort_by_key(|(a, _)| (a.is_empty(), a.to_lowercase()));

    items
        .into_iter()
        .map(|(key, acc)| {
            let title = if key.is_empty() {
                "未知专辑".to_owned()
            } else {
                key.clone()
            };
            let subtitle = if acc.artists.len() == 1 {
                format!(
                    "{} · {} 首",
                    acc.artists.iter().next().expect("single artist"),
                    acc.count
                )
            } else if acc.artists.len() > 1 {
                format!("多位歌手 · {} 首", acc.count)
            } else {
                format!("{} 首", acc.count)
            };
            Card {
                title: title.clone(),
                subtitle,
                icon: "media-optical-symbolic",
                cover: acc.cover,
                target: Page::LocalGroup {
                    tab: LocalTab::Albums,
                    key,
                    title,
                },
            }
        })
        .collect()
}

fn group_artists(tracks: &[LocalTrack]) -> Vec<Card> {
    struct ArtistAcc {
        count: usize,
        cover: String,
    }

    let mut groups: HashMap<String, ArtistAcc> = HashMap::new();
    for track in tracks {
        let artists = split_artists(&track.artist);
        let keys: Vec<String> = if artists.is_empty() {
            vec![String::new()]
        } else {
            artists
        };
        let cover = track.cover_key();
        for key in keys {
            let entry = groups.entry(key).or_insert_with(|| ArtistAcc {
                count: 0,
                cover: String::new(),
            });
            entry.count += 1;
            if entry.cover.is_empty() && !cover.is_empty() {
                entry.cover = cover.clone();
            }
        }
    }

    let mut items: Vec<(String, ArtistAcc)> = groups.into_iter().collect();
    items.sort_by_key(|(a, _)| (a.is_empty(), a.to_lowercase()));

    items
        .into_iter()
        .map(|(key, acc)| {
            let title = if key.is_empty() {
                "未知歌手".to_owned()
            } else {
                key.clone()
            };
            Card {
                title: title.clone(),
                subtitle: format!("{} 首歌曲", acc.count),
                icon: "avatar-default-symbolic",
                cover: acc.cover,
                target: Page::LocalGroup {
                    tab: LocalTab::Artists,
                    key,
                    title,
                },
            }
        })
        .collect()
}

fn group_folders(tracks: &[LocalTrack]) -> Vec<Card> {
    struct FolderAcc {
        dir_path: PathBuf,
        count: usize,
        cover: String,
    }

    let mut groups: HashMap<String, FolderAcc> = HashMap::new();
    for track in tracks {
        let key = track.dir_path.to_string_lossy().into_owned();
        let entry = groups.entry(key).or_insert_with(|| FolderAcc {
            dir_path: track.dir_path.clone(),
            count: 0,
            cover: String::new(),
        });
        entry.count += 1;
        if entry.cover.is_empty() {
            let cover = track.cover_key();
            if !cover.is_empty() {
                entry.cover = cover;
            }
        }
    }

    let mut items: Vec<(String, FolderAcc)> = groups.into_iter().collect();
    items.sort_by(|(a, acc_a), (b, acc_b)| {
        let name_a = folder_display_name(&acc_a.dir_path).to_lowercase();
        let name_b = folder_display_name(&acc_b.dir_path).to_lowercase();
        (name_a, a).cmp(&(name_b, b))
    });

    items
        .into_iter()
        .map(|(key, acc)| {
            let title = folder_display_name(&acc.dir_path);
            let subtitle = format!("{} 首 · {}", acc.count, shorten_home_path(&acc.dir_path));
            Card {
                title: title.clone(),
                subtitle,
                icon: "folder-music-symbolic",
                cover: acc.cover,
                target: Page::LocalGroup {
                    tab: LocalTab::Folders,
                    key,
                    title,
                },
            }
        })
        .collect()
}

pub fn group_tracks(
    tracks: &[LocalTrack],
    tab: LocalTab,
    key: &str,
    sort: LocalSort,
) -> Vec<LocalTrack> {
    let mut matched: Vec<LocalTrack> = tracks
        .iter()
        .filter(|track| match tab {
            LocalTab::Tracks => true,
            LocalTab::Albums => track.album.trim() == key,
            LocalTab::Artists => {
                let artists = split_artists(&track.artist);
                if key.is_empty() {
                    artists.is_empty()
                } else {
                    artists.iter().any(|a| a == key)
                }
            }
            LocalTab::Folders => track.dir_path.to_string_lossy() == key,
        })
        .cloned()
        .collect();
    sort_tracks(&mut matched, sort, tab == LocalTab::Albums);
    matched
}

pub fn shorten_home_path(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        let home_path = Path::new(&home);
        if let Ok(rest) = path.strip_prefix(home_path) {
            if rest.as_os_str().is_empty() {
                return "~".to_owned();
            }
            return format!("~/{}", rest.to_string_lossy());
        }
    }
    path.to_string_lossy().into_owned()
}

fn folder_display_name(dir_path: &Path) -> String {
    dir_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| shorten_home_path(dir_path))
}

fn split_artists(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    for part in raw.split(" / ").map(str::trim).filter(|s| !s.is_empty()) {
        if !result.iter().any(|existing| existing == part) {
            result.push(part.to_owned());
        }
    }
    result
}

fn split_query_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|s| !s.is_empty())
        .collect()
}

pub(crate) fn fnv1a64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("echoplayer").join("local-library.json"))
}

fn load_cache_file(path: &Path) -> HashMap<PathBuf, LocalTrack> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return HashMap::new();
    };
    if value["version"].as_u64() != Some(CACHE_VERSION) {
        return HashMap::new();
    }
    let Some(items) = value["tracks"].as_array() else {
        return HashMap::new();
    };
    let mut map = HashMap::with_capacity(items.len());
    for item in items {
        let Some(path_str) = item["path"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let track_path = PathBuf::from(path_str);
        let dir_path = item["dir_path"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                track_path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_default()
            });
        let Some(size) = item["size"].as_u64() else {
            continue;
        };
        let Some(mtime_secs) = item["mtime_secs"].as_u64() else {
            continue;
        };
        let Some(mtime_nanos) = item["mtime_nanos"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
        else {
            continue;
        };
        let title = item["title"].as_str().unwrap_or("").to_owned();
        if title.is_empty() {
            continue;
        }
        let artist = item["artist"].as_str().unwrap_or("").to_owned();
        let album = item["album"].as_str().unwrap_or("").to_owned();
        let seconds = item["seconds"].as_u64().unwrap_or(0);
        let track_number = item["track_number"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok());
        let disc_number = item["disc_number"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok());
        let has_embedded_cover = item["has_embedded_cover"].as_bool().unwrap_or(false);
        let folder_cover = item["folder_cover"].as_str().map(PathBuf::from);
        map.insert(
            track_path.clone(),
            LocalTrack {
                path: track_path,
                dir_path,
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
            },
        );
    }
    map
}

fn save_cache_file(path: &Path, tracks: &[LocalTrack]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let items: Vec<serde_json::Value> = tracks
        .iter()
        .map(|t| {
            json!({
                "path": t.path.to_string_lossy(),
                "dir_path": t.dir_path.to_string_lossy(),
                "size": t.size,
                "mtime_secs": t.mtime_secs,
                "mtime_nanos": t.mtime_nanos,
                "title": t.title,
                "artist": t.artist,
                "album": t.album,
                "seconds": t.seconds,
                "track_number": t.track_number,
                "disc_number": t.disc_number,
                "has_embedded_cover": t.has_embedded_cover,
                "folder_cover": t.folder_cover.as_ref().map(|p| p.to_string_lossy().into_owned()),
            })
        })
        .collect();
    let payload = json!({
        "version": CACHE_VERSION,
        "tracks": items,
    });
    let Ok(serialized) = serde_json::to_string(&payload) else {
        return;
    };
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = parent.join(format!(".local-library-{nonce}.tmp"));
    if fs::write(&tmp, serialized).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(
        name: &str,
        title: &str,
        artist: &str,
        album: &str,
        track_no: Option<u32>,
        mtime: u64,
    ) -> LocalTrack {
        let path = PathBuf::from(format!("/music/{album}/{name}.flac"));
        LocalTrack {
            dir_path: path.parent().unwrap().to_path_buf(),
            path,
            size: 1024,
            mtime_secs: mtime,
            mtime_nanos: 0,
            title: title.to_owned(),
            artist: artist.to_owned(),
            album: album.to_owned(),
            seconds: 200,
            track_number: track_no,
            disc_number: Some(1),
            has_embedded_cover: false,
            folder_cover: None,
        }
    }

    #[test]
    fn groups_albums_artists_and_folders() {
        let tracks = vec![
            sample_track("02", "Beta", "Alice / Bob", "First", Some(2), 10),
            sample_track("01", "Alpha", "Alice", "First", Some(1), 20),
            sample_track("03", "Gamma", "", "", None, 30),
        ];

        let albums = group_cards(&tracks, LocalTab::Albums);
        assert_eq!(albums.len(), 2);
        assert_eq!(albums[0].title, "First");
        assert_eq!(albums[0].subtitle, "多位歌手 · 2 首");
        assert_eq!(albums[1].title, "未知专辑");

        let artists = group_cards(&tracks, LocalTab::Artists);
        assert_eq!(artists.len(), 3);
        assert_eq!(artists[0].title, "Alice");
        assert_eq!(artists[0].subtitle, "2 首歌曲");
        assert_eq!(artists[1].title, "Bob");
        assert_eq!(artists[1].subtitle, "1 首歌曲");
        assert_eq!(artists[2].title, "未知歌手");

        let first_album = group_tracks(&tracks, LocalTab::Albums, "First", LocalSort::Title);
        assert_eq!(
            first_album
                .iter()
                .map(|t| t.title.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Beta"]
        );

        let folders = group_cards(&tracks, LocalTab::Folders);
        assert_eq!(folders.len(), 2);
    }

    #[test]
    fn searches_and_sorts_tracks_and_roundtrips_cache() {
        let mut tracks = vec![
            sample_track("a", "Zebra", "Bob", "Album B", Some(1), 100),
            sample_track("b", "Apple", "Alice", "Album A", Some(2), 300),
            sample_track("c", "Apricot", "Alice", "", Some(1), 200),
        ];

        sort_tracks(&mut tracks, LocalSort::ModifiedDesc, false);
        assert_eq!(tracks[0].title, "Apple");
        sort_tracks(&mut tracks, LocalSort::Artist, false);
        assert_eq!(tracks[0].artist, "Alice");
        assert_eq!(tracks[0].title, "Apple");
        sort_tracks(&mut tracks, LocalSort::Album, false);
        assert_eq!(tracks[0].album, "Album A");
        assert_eq!(tracks[2].album, "");

        let mut hits = filter_local_tracks(&tracks, "alice ap");
        sort_tracks(&mut hits, LocalSort::Title, false);
        let mapped: Vec<Track> = hits.iter().map(LocalTrack::to_track).collect();
        assert_eq!(
            mapped.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            ["Apple", "Apricot"]
        );
        assert!(mapped.iter().all(|t| t.is_local()));

        let dir = std::env::temp_dir().join(format!(
            "echoplayer-local-cache-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let file = dir.join("local-library.json");
        save_cache_file(&file, &tracks);
        let loaded = load_cache_file(&file);
        assert_eq!(loaded.len(), 3);
        for t in &tracks {
            assert_eq!(loaded.get(&t.path), Some(t));
        }
        let _ = fs::remove_dir_all(dir);
    }
}
