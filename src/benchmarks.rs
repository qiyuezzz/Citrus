//! 离线基准。使用 cargo test --release perf_ -- --ignored --nocapture --test-threads=1。
use crate::{
    catalog::{LocalTab, Page},
    local::{Index, LocalPageSnapshot, LocalTrack},
    settings::LocalSort,
};
use std::{
    hint::black_box,
    sync::Arc,
    time::{Duration, Instant},
};

pub fn median<T>(mut run: impl FnMut() -> T) -> Duration {
    drop(black_box(run()));
    let mut times = [Duration::ZERO; 9];
    for time in &mut times {
        let start = Instant::now();
        let result = black_box(run());
        *time = start.elapsed();
        drop(result);
    }
    times.sort_unstable();
    times[4]
}

pub fn library(count: usize) -> Vec<LocalTrack> {
    (0..count)
        .map(|i| {
            let n = i * 7919 % count;
            let album = format!("专辑 {:05}", n / 12);
            let dir_path = std::path::PathBuf::from("/music").join(&album);
            LocalTrack {
                path: dir_path.join(format!("file-{n:06}.flac")),
                dir_path,
                title: format!("Song {n:06}"),
                artist: format!("Artist-{:03}", n % 200),
                album,
                album_artist: String::new(),
                mtime_secs: n as u64,
                mtime_nanos: 0,
                track_number: Some((n % 12 + 1) as u32),
                disc_number: Some(1),
                seconds: 180,
                size: 10000,
                has_embedded_cover: false,
                folder_cover: None,
                folder_stamp: Default::default(),
            }
        })
        .collect()
}

// 对照第一阶段按歌名搜索的核心步骤，双方均不计 GTK 对象和播放队列构建。
fn baseline(source: &[LocalTrack], q: &str) -> Vec<LocalTrack> {
    let snapshot = source.to_vec();
    let terms: Vec<_> = q.split_whitespace().map(str::to_lowercase).collect();
    let mut hits: Vec<_> = snapshot
        .iter()
        .filter(|t| {
            let title = t.title.to_lowercase();
            let artist = t.artist.to_lowercase();
            let album = t.album.to_lowercase();
            let album_artist = t.album_artist.to_lowercase();
            let file = t.path.file_name().unwrap().to_string_lossy().to_lowercase();
            terms.iter().all(|q| {
                title.contains(q)
                    || artist.contains(q)
                    || album.contains(q)
                    || album_artist.contains(q)
                    || file.contains(q)
            })
        })
        .cloned()
        .collect();
    hits.sort_by(|a, b| (a.title.to_lowercase(), &a.path).cmp(&(b.title.to_lowercase(), &b.path)));
    hits
}

#[test]
#[ignore = "release benchmark"]
fn perf_library_queries() {
    let page = Page::Local {
        tab: LocalTab::Tracks,
    };
    for n in [10_000, 50_000] {
        let tracks = library(n);
        let mut builds = Vec::new();
        for _ in 0..9 {
            let data = tracks.clone();
            let start = Instant::now();
            let index = black_box(Index::new(data));
            builds.push(start.elapsed());
            drop(index);
        }
        builds.sort_unstable();
        let index = Arc::new(Index::new(tracks.clone()));
        let first_sort = median(|| {
            let snapshot = LocalPageSnapshot::new(index.clone(), &page);
            snapshot.query("", LocalSort::Title)
        });
        let snapshot = LocalPageSnapshot::new(index, &page);
        let warm_sort = median(|| snapshot.query("", LocalSort::Title));
        eprintln!(
            "{n} tracks: build={:?}, first title order={first_sort:?}, cached order={warm_sort:?}",
            builds[4]
        );
        for q in ["Song 00", "artist-003"] {
            let expected = baseline(&tracks, q);
            let hits = snapshot.query(q, LocalSort::Title);
            assert!(hits.iter().map(|&i| snapshot.track(i)).eq(expected.iter()));
            let old = median(|| baseline(&tracks, q));
            let new = median(|| snapshot.query(q, LocalSort::Title));
            eprintln!(
                "{n} tracks, {q:?}, {} hits: baseline={old:?}, indexed={new:?}",
                hits.len()
            );
        }
    }
}
