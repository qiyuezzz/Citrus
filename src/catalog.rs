//! 定义页面、卡片和曲目模型。通过 `load` 将页面请求分派给对应的数据源。

mod discovery;
mod library;
mod recommendations;
mod search;

use std::path::PathBuf;

use crate::api::{Api, Result};
use qqmusic_api::{Credential, Song};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalTab {
    Tracks,
    Albums,
    Artists,
    Folders,
    Favorites,
    Playlists,
}

impl LocalTab {
    pub const ALL: [Self; 6] = [
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Folders,
        Self::Favorites,
        Self::Playlists,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tracks => "全部歌曲",
            Self::Albums => "专辑",
            Self::Artists => "歌手",
            Self::Folders => "文件夹",
            Self::Favorites => "本地收藏",
            Self::Playlists => "本地歌单",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Folders => "folders",
            Self::Favorites => "favorites",
            Self::Playlists => "playlists",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "tracks" => Some(Self::Tracks),
            "albums" => Some(Self::Albums),
            "artists" => Some(Self::Artists),
            "folders" => Some(Self::Folders),
            "favorites" => Some(Self::Favorites),
            "playlists" => Some(Self::Playlists),
            _ => None,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Tracks => "audio-x-generic-symbolic",
            Self::Albums => "media-optical-symbolic",
            Self::Artists => "avatar-default-symbolic",
            Self::Folders => "folder-music-symbolic",
            Self::Favorites => "starred-symbolic",
            Self::Playlists => "view-list-symbolic",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Search {
        keyword: String,
        playlists: bool,
    },
    NewSongs,
    Categories,
    Category(String, String),
    Charts,
    Chart(String, String, String),
    Singers {
        area: i64,
        sex: i64,
        index: i64,
    },
    Singer {
        mid: String,
        name: String,
    },
    Liked,
    Local {
        tab: LocalTab,
    },
    LocalGroup {
        tab: LocalTab,
        key: String,
        title: String,
    },
    Daily,
    PersonalFm,
    Guess,
    Playlist {
        id: String,
        name: String,
        dir_id: Option<u64>,
    },
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Track {
    pub mid: String,
    pub id: Option<i64>,
    pub song_type: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: u64,
    pub thumbnail: String,
    pub cover: String,
    pub local_path: Option<PathBuf>,
}

impl Track {
    pub fn is_local(&self) -> bool {
        self.local_path.is_some()
    }
}

#[derive(Clone)]
pub struct Card {
    pub search_terms: String,
    pub title: String,
    pub subtitle: String,
    pub icon: &'static str,
    pub cover: String,
    pub target: Page,
}

#[derive(Default)]
pub struct Content {
    pub tracks: Vec<Track>,
    pub cards: Vec<Card>,
    /// 下一次请求原样传回的游标，可能是页码或记录偏移量。None 表示停止翻页。
    pub next: Option<u64>,
    pub partial: bool,
}

pub const MUSIC_HALL_LABELS: [&str; 4] = ["排行", "歌手", "分类歌单", "新歌"];

pub const SINGER_AREAS: &[(i64, &str)] = &[
    (-100, "全部地区"),
    (200, "内地"),
    (2, "港台"),
    (5, "欧美"),
    (4, "日本"),
    (3, "韩国"),
];

pub const SINGER_SEXES: &[(i64, &str)] = &[(-100, "全部性别"), (0, "男"), (1, "女"), (2, "组合")];

pub const SINGER_INDEXES: &[(i64, &str)] = &[
    (-100, "热门"),
    (1, "A"),
    (2, "B"),
    (3, "C"),
    (4, "D"),
    (5, "E"),
    (6, "F"),
    (7, "G"),
    (8, "H"),
    (9, "I"),
    (10, "J"),
    (11, "K"),
    (12, "L"),
    (13, "M"),
    (14, "N"),
    (15, "O"),
    (16, "P"),
    (17, "Q"),
    (18, "R"),
    (19, "S"),
    (20, "T"),
    (21, "U"),
    (22, "V"),
    (23, "W"),
    (24, "X"),
    (25, "Y"),
    (26, "Z"),
    (27, "#"),
];

pub fn music_hall_page(index: usize) -> Option<Page> {
    match index {
        0 => Some(Page::Charts),
        1 => Some(Page::Singers {
            area: -100,
            sex: -100,
            index: -100,
        }),
        2 => Some(Page::Categories),
        3 => Some(Page::NewSongs),
        _ => None,
    }
}

pub fn music_hall_icon(index: usize) -> &'static str {
    match index {
        0 => "view-list-ordered-symbolic",
        1 => "avatar-default-symbolic",
        2 => "view-grid-symbolic",
        3 => "audio-x-generic-symbolic",
        _ => "view-grid-symbolic",
    }
}

impl Page {
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local { .. } | Self::LocalGroup { .. })
    }

    pub fn is_music_hall(&self) -> bool {
        matches!(
            self,
            Self::Charts | Self::Singers { .. } | Self::Categories | Self::NewSongs
        )
    }

    pub fn music_hall_tab_index(&self) -> Option<usize> {
        match self {
            Self::Charts => Some(0),
            Self::Singers { .. } => Some(1),
            Self::Categories => Some(2),
            Self::NewSongs => Some(3),
            _ => None,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Charts | Self::Singers { .. } | Self::Categories | Self::NewSongs => "乐馆",
            Self::Search { .. } => "搜索结果",
            Self::Liked => "收藏列表",
            Self::Local { .. } => "本地音乐",
            Self::Daily => "每日 30 首",
            Self::PersonalFm => "私人 FM",
            Self::Guess => "猜你喜欢",
            Self::Category(_, name)
            | Self::Chart(_, name, _)
            | Self::Singer { name, .. }
            | Self::Playlist { name, .. }
            | Self::LocalGroup { title: name, .. } => name,
        }
    }

    pub fn needs_account(&self) -> bool {
        matches!(
            self,
            Self::Liked
                | Self::Daily
                | Self::PersonalFm
                | Self::Guess
                | Self::Playlist {
                    dir_id: Some(_),
                    ..
                }
        )
    }

    pub fn is_continuous_feed(&self) -> bool {
        matches!(self, Self::Guess | Self::PersonalFm)
    }

    pub fn intro(&self) -> &str {
        match self {
            Self::Liked => "在 QQ 音乐点过红心的歌曲。",
            Self::Search { keyword, .. } => keyword,
            _ => "",
        }
    }
}

impl Card {
    fn playlist(id: String, title: String, subtitle: String, cover: String) -> Self {
        let title = non_empty(title, "未命名歌单");
        Self {
            search_terms: String::new(),
            target: Page::Playlist {
                id,
                name: title.clone(),
                dir_id: None,
            },
            title,
            subtitle,
            cover,
            icon: "folder-music-symbolic",
        }
    }
}

/// 按页面加载一批内容。首次加载传入 0，后续使用上次返回的 `Content::next`。
pub async fn load(
    api: &Api,
    page: &Page,
    cursor: u64,
    credential: Option<&Credential>,
) -> Result<Content> {
    if page.is_local() {
        return Ok(Content::default());
    }

    let client = api.client_for(credential)?;

    match page {
        Page::Search {
            keyword,
            playlists: false,
        } => search::songs(api, &client, cursor, keyword).await,
        Page::Search {
            keyword,
            playlists: true,
        } => search::playlists(&client, cursor, keyword).await,
        Page::Local { .. } | Page::LocalGroup { .. } => Ok(Content::default()),
        Page::NewSongs => recommendations::new_songs(api, &client).await,
        Page::Categories => discovery::categories(&client).await,
        Page::Category(area_key, _) => discovery::category(&client, area_key).await,
        Page::Charts => discovery::charts(&client).await,
        Page::Chart(id, _, period) => discovery::chart(api, &client, cursor, id, period).await,
        Page::Singers { area, sex, index } => {
            discovery::singers(&client, cursor, *area, *sex, *index).await
        }
        Page::Singer { mid, .. } => discovery::singer_songs(api, &client, cursor, mid).await,
        Page::Liked => library::liked(api, &client, cursor, credential).await,
        Page::Daily => recommendations::daily(api, &client, credential).await,
        Page::Guess => recommendations::guess(api, &client, cursor, credential).await,
        Page::PersonalFm => recommendations::personal_fm(api, &client, cursor, credential).await,
        Page::Playlist { id, dir_id, .. } => {
            library::playlist(api, &client, cursor, credential, id, *dir_id).await
        }
    }
}

pub async fn load_all_liked(
    api: &Api,
    credential: Option<&Credential>,
    progress: tokio::sync::watch::Sender<usize>,
) -> Result<Content> {
    let client = api.client_for(credential)?;
    library::liked_all(api, &client, credential, progress).await
}

pub fn sort_liked_tracks(tracks: &mut [Track], sort: crate::settings::LikedSort) {
    use crate::settings::LikedSort;
    match sort {
        LikedSort::Default => {}
        LikedSort::Oldest => tracks.reverse(),
        LikedSort::Title => tracks.sort_by(|a, b| {
            (a.title.to_lowercase(), a.artist.to_lowercase(), &a.mid).cmp(&(
                b.title.to_lowercase(),
                b.artist.to_lowercase(),
                &b.mid,
            ))
        }),
        LikedSort::Artist => tracks.sort_by(|a, b| {
            (
                a.artist.trim().is_empty(),
                a.artist.to_lowercase(),
                a.title.to_lowercase(),
                &a.mid,
            )
                .cmp(&(
                    b.artist.trim().is_empty(),
                    b.artist.to_lowercase(),
                    b.title.to_lowercase(),
                    &b.mid,
                ))
        }),
        LikedSort::Album => tracks.sort_by(|a, b| {
            (
                a.album.trim().is_empty(),
                a.album.to_lowercase(),
                a.title.to_lowercase(),
                &a.mid,
            )
                .cmp(&(
                    b.album.trim().is_empty(),
                    b.album.to_lowercase(),
                    b.title.to_lowercase(),
                    &b.mid,
                ))
        }),
    }
}

fn valid_songs(mut songs: Vec<Song>) -> Vec<Song> {
    songs.retain(|song| valid_mid(&song.mid));
    songs
}

fn convert_songs(api: &Api, songs: Vec<Song>) -> Vec<Track> {
    api.remember(&songs);
    songs
        .into_iter()
        .map(|song| {
            let cover = song.cover_url(300);
            let thumbnail = song.cover_url(150);
            let artist = song
                .singer
                .iter()
                .map(|s| {
                    if s.name.is_empty() {
                        s.title.as_str()
                    } else {
                        s.name.as_str()
                    }
                })
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" / ");
            let title = if song.title.is_empty() {
                non_empty(song.name, "未命名歌曲")
            } else {
                song.title
            };
            let album = if song.album.name.is_empty() {
                song.album.title
            } else {
                song.album.name
            };
            Track {
                mid: song.mid,
                id: (song.id > 0).then_some(song.id),
                song_type: song.r#type.max(0),
                title,
                artist,
                album,
                seconds: song.interval.max(0) as u64,
                cover,
                thumbnail,
                local_path: None,
            }
        })
        .collect()
}

pub(crate) fn valid_mid(mid: &str) -> bool {
    !mid.is_empty() && mid.len() <= 64 && mid.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn non_empty(value: String, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.into()
    } else {
        value
    }
}

pub fn time(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_card_uses_the_same_fallback_for_navigation() {
        let card = Card::playlist("42".into(), String::new(), String::new(), String::new());
        assert_eq!(card.title, "未命名歌单");
        assert_eq!(
            card.target,
            Page::Playlist {
                id: "42".into(),
                name: card.title,
                dir_id: None,
            }
        );
    }

    #[test]
    fn filters_invalid_song_ids_without_reordering_tracks() {
        let songs = ["A9", "", "bad-id", &"x".repeat(65), "B2"]
            .into_iter()
            .map(|mid| Song {
                mid: mid.into(),
                ..Default::default()
            })
            .collect();
        let mids: Vec<_> = valid_songs(songs)
            .into_iter()
            .map(|song| song.mid)
            .collect();
        assert_eq!(mids, ["A9", "B2"]);
    }

    #[test]
    fn music_hall_tabs_roundtrip() {
        for idx in 0..MUSIC_HALL_LABELS.len() {
            let page = music_hall_page(idx).expect("valid tab index");
            assert!(page.is_music_hall());
            assert_eq!(page.music_hall_tab_index(), Some(idx));
            assert_eq!(page.title(), "乐馆");
            assert!(!music_hall_icon(idx).is_empty());
        }
        assert!(music_hall_page(MUSIC_HALL_LABELS.len()).is_none());
        assert_eq!(music_hall_icon(99), "view-grid-symbolic");
    }

    #[test]
    fn local_tabs_key_roundtrip_and_icons() {
        for tab in LocalTab::ALL {
            assert_eq!(LocalTab::from_key(tab.key()), Some(tab));
            assert!(!tab.icon().is_empty());
        }
        assert_eq!(LocalTab::from_key("unknown"), None);
    }

    #[test]
    fn sorts_liked_tracks_deterministically_for_all_modes() {
        use crate::settings::LikedSort;

        let make = |mid: &str, title: &str, artist: &str, album: &str| Track {
            mid: mid.into(),
            id: None,
            song_type: 0,
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            seconds: 180,
            thumbnail: String::new(),
            cover: String::new(),
            local_path: None,
        };

        let base = vec![
            make("m1", "zeta", "Bob", ""),
            make("m2", "Alpha", "", "Beta"),
            make("m3", "beta", "alice", "alpha"),
        ];

        let mut default_sorted = base.clone();
        sort_liked_tracks(&mut default_sorted, LikedSort::Default);
        let default_mids: Vec<_> = default_sorted.iter().map(|t| t.mid.as_str()).collect();
        assert_eq!(default_mids, ["m1", "m2", "m3"]);

        let mut oldest = base.clone();
        sort_liked_tracks(&mut oldest, LikedSort::Oldest);
        let oldest_mids: Vec<_> = oldest.iter().map(|t| t.mid.as_str()).collect();
        assert_eq!(oldest_mids, ["m3", "m2", "m1"]);

        let mut by_title = base.clone();
        sort_liked_tracks(&mut by_title, LikedSort::Title);
        let title_mids: Vec<_> = by_title.iter().map(|t| t.mid.as_str()).collect();
        assert_eq!(title_mids, ["m2", "m3", "m1"]);

        let mut by_artist = base.clone();
        sort_liked_tracks(&mut by_artist, LikedSort::Artist);
        let artist_mids: Vec<_> = by_artist.iter().map(|t| t.mid.as_str()).collect();
        assert_eq!(artist_mids, ["m3", "m1", "m2"]);

        let mut by_album = base;
        sort_liked_tracks(&mut by_album, LikedSort::Album);
        let album_mids: Vec<_> = by_album.iter().map(|t| t.mid.as_str()).collect();
        assert_eq!(album_mids, ["m3", "m2", "m1"]);
    }
}
