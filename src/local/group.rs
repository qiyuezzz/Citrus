//! 专辑、歌手和文件夹的分组标识及卡片。
use super::LocalTrack;
use crate::catalog::{Card, LocalTab, Page};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};

pub(super) fn group_cards(tracks: &[LocalTrack], tab: LocalTab) -> Vec<Card> {
    match tab {
        LocalTab::Tracks | LocalTab::Favorites | LocalTab::Playlists => Vec::new(),
        LocalTab::Albums => group_albums(tracks),
        LocalTab::Artists => group_artists(tracks),
        LocalTab::Folders => group_folders(tracks),
    }
}

// 名称、来源类型和来源值分别编码，避免名称包含分隔符时发生冲突。
pub(super) fn album_key(track: &LocalTrack) -> String {
    let title = track.album.trim();
    let artist = track.album_artist.trim();
    if !artist.is_empty() {
        return format!("{}:{title}:artist:{artist}", title.len());
    }
    // 无专辑艺术家时按目录区分，合并同一目录下的合辑以及 CD1、Disc 2 等分盘。
    let mut dir = track.dir_path.as_path();
    if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if ["cd", "disc", "disk"].iter().any(|prefix| {
            lower
                .strip_prefix(prefix)
                .is_some_and(|n| n.trim().parse::<u32>().is_ok())
        }) {
            dir = dir.parent().unwrap_or(dir);
        }
    }
    format!("{}:{title}:dir:{}", title.len(), dir.display())
}

fn group_albums(tracks: &[LocalTrack]) -> Vec<Card> {
    struct AlbumAcc {
        title: String,
        album_artist: String,
        count: usize,
        artists: BTreeSet<String>,
        cover: String,
    }

    let mut groups: HashMap<String, AlbumAcc> = HashMap::new();
    for track in tracks {
        let key = album_key(track);
        let entry = groups.entry(key).or_insert_with(|| AlbumAcc {
            title: track.album.trim().to_owned(),
            album_artist: track.album_artist.trim().to_owned(),
            count: 0,
            artists: BTreeSet::new(),
            cover: String::new(),
        });
        entry.count += 1;
        let artist = track.artist.trim();
        if !artist.is_empty() && !entry.artists.contains(artist) {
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
    items.sort_by_cached_key(|(key, a)| (a.title.is_empty(), a.title.to_lowercase(), key.clone()));

    items
        .into_iter()
        .map(|(key, acc)| {
            let title = if acc.title.is_empty() {
                "未知专辑".to_owned()
            } else {
                acc.title
            };
            let subtitle = if !acc.album_artist.is_empty() {
                format!("{} · {} 首", acc.album_artist, acc.count)
            } else if acc.artists.len() == 1 {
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
                search_terms: acc
                    .artists
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase(),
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
        let mut cover: Option<String> = None;
        for key in keys {
            let entry = groups.entry(key).or_insert_with(|| ArtistAcc {
                count: 0,
                cover: String::new(),
            });
            entry.count += 1;
            if entry.cover.is_empty() {
                let c = cover.get_or_insert_with(|| track.cover_key());
                if !c.is_empty() {
                    entry.cover = c.clone();
                }
            }
        }
    }

    let mut items: Vec<(String, ArtistAcc)> = groups.into_iter().collect();
    items.sort_by_cached_key(|(a, _)| (a.is_empty(), a.to_lowercase()));

    items
        .into_iter()
        .map(|(key, acc)| {
            let title = if key.is_empty() {
                "未知歌手".to_owned()
            } else {
                key.clone()
            };
            Card {
                search_terms: String::new(),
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

    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let mut items: Vec<(String, FolderAcc)> = groups.into_iter().collect();
    items.sort_by_cached_key(|(key, acc)| {
        (
            folder_display_name_with(&acc.dir_path, home.as_deref()).to_lowercase(),
            key.clone(),
        )
    });

    items
        .into_iter()
        .map(|(key, acc)| {
            let title = folder_display_name_with(&acc.dir_path, home.as_deref());
            let subtitle = format!(
                "{} 首 · {}",
                acc.count,
                shorten_home_path_with(&acc.dir_path, home.as_deref())
            );
            Card {
                search_terms: String::new(),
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

pub fn shorten_home_path(path: &Path) -> String {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    shorten_home_path_with(path, home.as_deref())
}

fn shorten_home_path_with(path: &Path, home: Option<&Path>) -> String {
    if let Some(home_path) = home
        && let Ok(rest) = path.strip_prefix(home_path)
    {
        if rest.as_os_str().is_empty() {
            return "~".to_owned();
        }
        return format!("~/{}", rest.to_string_lossy());
    }
    path.to_string_lossy().into_owned()
}

fn folder_display_name_with(dir_path: &Path, home: Option<&Path>) -> String {
    dir_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| shorten_home_path_with(dir_path, home))
}

pub(super) fn split_artists(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    for part in raw.split(" / ").map(str::trim).filter(|s| !s.is_empty()) {
        if !result.iter().any(|existing| existing == part) {
            result.push(part.to_owned());
        }
    }
    result
}
