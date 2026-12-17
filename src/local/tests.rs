use super::{
    Index, LocalPageSnapshot, LocalTrack,
    group::{album_key, group_cards},
};
use crate::{
    catalog::{LocalTab, Page, Track},
    settings::LocalSort,
};
use std::{path::PathBuf, sync::Arc};

fn tracks_page(tracks: &[LocalTrack], page: Page) -> LocalPageSnapshot {
    LocalPageSnapshot::new(Arc::new(Index::new(tracks.to_vec())), &page)
}

fn group_tracks(
    tracks: &[LocalTrack],
    tab: LocalTab,
    key: &str,
    sort: LocalSort,
) -> Vec<LocalTrack> {
    let page = tracks_page(
        tracks,
        Page::LocalGroup {
            tab,
            key: key.into(),
            title: String::new(),
        },
    );
    page.query("", sort)
        .into_iter()
        .map(|i| page.track(i).clone())
        .collect()
}

fn sort_tracks(tracks: &mut Vec<LocalTrack>, sort: LocalSort) {
    *tracks = group_tracks(tracks, LocalTab::Tracks, "", sort);
}

fn filter_local_tracks(tracks: &[LocalTrack], query: &str) -> Vec<LocalTrack> {
    let page = tracks_page(
        tracks,
        Page::Local {
            tab: LocalTab::Tracks,
        },
    );
    page.query(query, LocalSort::Title)
        .into_iter()
        .map(|i| page.track(i).clone())
        .collect()
}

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
        album_artist: String::new(),
        seconds: 200,
        track_number: track_no,
        disc_number: Some(1),
        has_embedded_cover: false,
        folder_cover: None,
        folder_stamp: Default::default(),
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

    let first_album = group_tracks(
        &tracks,
        LocalTab::Albums,
        &album_key(&tracks[0]),
        LocalSort::Title,
    );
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
fn album_identity_separates_namesakes_and_keeps_compilations_searchable() {
    let mut a = sample_track("a", "Song", "Alice", "Hits", Some(2), 0);
    a.album_artist = "Band A".into();
    let mut guest = sample_track("b", "Guest", "Bob", "Hits", Some(1), 0);
    guest.album_artist = "Band A".into();
    let mut b = sample_track("c", "Other", "Alice", "Hits", Some(1), 0);
    b.album_artist = "Band B".into();
    let tracks = vec![a, guest, b];
    let cards = group_cards(&tracks, LocalTab::Albums);
    assert_eq!(cards.len(), 2);
    let page = tracks_page(
        &tracks,
        Page::Local {
            tab: LocalTab::Albums,
        },
    );
    let hits = page.query("hits bob", LocalSort::Title);
    assert_eq!(hits.len(), 1);
    let Page::LocalGroup { key, .. } = &page.card(hits[0]).target else {
        panic!()
    };
    let album = group_tracks(&tracks, LocalTab::Albums, key, LocalSort::Title);
    assert_eq!(album, [tracks[1].clone(), tracks[0].clone()]);
    assert_eq!(filter_local_tracks(&tracks, "band other").len(), 1);
    let mut sorted = tracks.clone();
    sort_tracks(&mut sorted, LocalSort::Album);
    assert_eq!(&sorted[..2], album.as_slice());
}

#[test]
fn untagged_album_artist_falls_back_to_album_directory() {
    let mut a = sample_track("a", "Song", "Alice", "Hits", None, 0);
    let mut b = a.clone();
    a.dir_path = "/music/A/Hits/CD1".into();
    b.dir_path = "/music/A/Hits/Disc 2".into();
    assert_eq!(album_key(&a), album_key(&b));
    b.dir_path = "/music/B/Hits".into();
    assert_ne!(album_key(&a), album_key(&b));
}

#[test]
fn searches_and_sorts_tracks() {
    let mut tracks = vec![
        sample_track("a", "Zebra", "Bob", "Album B", Some(1), 100),
        sample_track("b", "Apple", "Alice", "Album A", Some(2), 300),
        sample_track("c", "Apricot", "Alice", "", Some(1), 200),
    ];

    tracks[0].album_artist = "Band".into();
    sort_tracks(&mut tracks, LocalSort::ModifiedDesc);
    assert_eq!(tracks[0].title, "Apple");
    sort_tracks(&mut tracks, LocalSort::Artist);
    assert_eq!(tracks[0].artist, "Alice");
    assert_eq!(tracks[0].title, "Apple");
    sort_tracks(&mut tracks, LocalSort::Album);
    assert_eq!(tracks[0].album, "Album A");
    assert_eq!(tracks[2].album, "");

    let mut hits = filter_local_tracks(&tracks, "alice ap");
    sort_tracks(&mut hits, LocalSort::Title);
    let mapped: Vec<Track> = hits.iter().map(LocalTrack::to_track).collect();
    assert_eq!(
        mapped.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        ["Apple", "Apricot"]
    );
    assert!(mapped.iter().all(|t| t.is_local()));
}

/// 每个磁盘测试使用独立的目录，不读写用户的乐库缓存。
pub(crate) struct TestDir(pub PathBuf);

impl TestDir {
    pub fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("citrus-library-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
