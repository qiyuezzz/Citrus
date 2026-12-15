//! 每批扫描共享元数据和搜索字段。每页按需记住不同排序的行号，筛选不复制曲目。
use super::{
    LocalTrack,
    collections::Collections,
    group::{album_key, group_cards, split_artists},
};
use crate::{
    catalog::{Card, LocalTab, Page},
    settings::LocalSort,
};
use std::{
    cmp::Reverse,
    sync::{Arc, OnceLock},
};

struct Fields {
    title: String,
    artist: String,
    album: String,
    search: String,
    album_key: String,
}

pub struct Index {
    pub(super) tracks: Vec<LocalTrack>,
    pub directories: Arc<std::collections::HashSet<std::path::PathBuf>>,
    fields: Vec<Fields>,
}

impl Index {
    pub fn new(tracks: Vec<LocalTrack>) -> Self {
        let fields = tracks
            .iter()
            .map(|t| Fields {
                title: t.title.to_lowercase(),
                artist: t.artist.to_lowercase(),
                album: t.album.to_lowercase(),
                search: format!(
                    "{}\0{}\0{}\0{}\0{}",
                    t.title,
                    t.artist,
                    t.album,
                    t.album_artist,
                    t.path
                        .file_name()
                        .and_then(|f| f.to_str())
                        .unwrap_or_default()
                )
                .to_lowercase(),
                album_key: album_key(t),
            })
            .collect();
        Self {
            tracks,
            fields,
            directories: Default::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    fn matches_group(&self, i: usize, tab: LocalTab, key: &str) -> bool {
        let t = &self.tracks[i];
        match tab {
            LocalTab::Tracks => true,
            LocalTab::Favorites | LocalTab::Playlists => false,
            LocalTab::Albums => self.fields[i].album_key == key,
            LocalTab::Artists => {
                let artists = split_artists(&t.artist);
                if key.is_empty() {
                    artists.is_empty()
                } else {
                    artists.iter().any(|a| a == key)
                }
            }
            LocalTab::Folders => t.dir_path.to_string_lossy() == key,
        }
    }

    fn sort(&self, rows: &mut [usize], sort: LocalSort, album_order: bool) {
        rows.sort_unstable_by(|&a, &b| {
            let (x, y) = (&self.fields[a], &self.fields[b]);
            let (t, u) = (&self.tracks[a], &self.tracks[b]);
            let disc = |t: &LocalTrack| {
                (
                    t.disc_number.unwrap_or(u32::MAX),
                    t.track_number.unwrap_or(u32::MAX),
                )
            };
            let by = match sort {
                LocalSort::Title if album_order => disc(t).cmp(&disc(u)),
                LocalSort::Title => std::cmp::Ordering::Equal,
                LocalSort::Artist => (x.artist.trim().is_empty(), &x.artist)
                    .cmp(&(y.artist.trim().is_empty(), &y.artist)),
                LocalSort::Album => (x.album.trim().is_empty(), &x.album, &x.album_key, disc(t))
                    .cmp(&(y.album.trim().is_empty(), &y.album, &y.album_key, disc(u))),
                LocalSort::ModifiedDesc => Reverse((t.mtime_secs, t.mtime_nanos))
                    .cmp(&Reverse((u.mtime_secs, u.mtime_nanos))),
            };
            by.then_with(|| x.title.cmp(&y.title))
                .then_with(|| t.path.cmp(&u.path))
        });
    }
}

enum Source {
    Tracks {
        index: Arc<Index>,
        album_order: bool,
    },
    Cards(Vec<(Card, String)>),
}

pub struct LocalPageSnapshot {
    source: Source,
    rows: Vec<usize>,
    orders: [OnceLock<Vec<usize>>; 4],
    keep_order: bool,
}

impl LocalPageSnapshot {
    #[cfg(test)]
    pub fn new(index: Arc<Index>, page: &Page) -> Self {
        Self::with_collections(index, page, &Collections::default())
    }

    pub fn with_collections(index: Arc<Index>, page: &Page, collections: &Collections) -> Self {
        let mut keep_order = false;
        let (source, rows) = match page {
            Page::Local {
                tab: LocalTab::Favorites,
            }
            | Page::LocalGroup {
                tab: LocalTab::Playlists,
                ..
            } => {
                let paths = match page {
                    Page::LocalGroup { key, .. } => {
                        keep_order = true;
                        collections
                            .lists
                            .iter()
                            .find(|l| l.id == *key)
                            .map(|l| l.paths.as_slice())
                            .unwrap_or_default()
                    }
                    _ => collections.favorites.as_slice(),
                };
                let by_path: std::collections::HashMap<_, _> = index
                    .tracks
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (&t.path, i))
                    .collect();
                let (source_index, rows) = if paths.iter().all(|p| by_path.contains_key(p)) {
                    (index.clone(), paths.iter().map(|p| by_path[p]).collect())
                } else {
                    let tracks: Vec<_> = paths
                        .iter()
                        .filter_map(|p| {
                            by_path
                                .get(p)
                                .map(|&i| index.tracks[i].clone())
                                .or_else(|| super::scan::external_track(p))
                        })
                        .collect();
                    let rows = (0..tracks.len()).collect();
                    (Arc::new(Index::new(tracks)), rows)
                };
                (
                    Source::Tracks {
                        index: source_index,
                        album_order: false,
                    },
                    rows,
                )
            }
            Page::Local { tab } if *tab != LocalTab::Tracks => {
                let cards = if *tab == LocalTab::Playlists {
                    collections.cards()
                } else {
                    group_cards(&index.tracks, *tab)
                };
                let rows = (0..cards.len()).collect();
                let cards = cards
                    .into_iter()
                    .map(|c| {
                        let terms = format!("{}\0{}\0{}", c.title, c.subtitle, c.search_terms)
                            .to_lowercase();
                        (c, terms)
                    })
                    .collect();
                (Source::Cards(cards), rows)
            }
            Page::LocalGroup { tab, key, .. } => {
                let rows = (0..index.len())
                    .filter(|&i| index.matches_group(i, *tab, key))
                    .collect();
                (
                    Source::Tracks {
                        index,
                        album_order: *tab == LocalTab::Albums,
                    },
                    rows,
                )
            }
            Page::Local { .. } => {
                let rows = (0..index.len()).collect();
                (
                    Source::Tracks {
                        index,
                        album_order: false,
                    },
                    rows,
                )
            }
            _ => unreachable!("local page required"),
        };
        Self {
            source,
            rows,
            orders: Default::default(),
            keep_order,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub fn is_cards(&self) -> bool {
        matches!(self.source, Source::Cards(_))
    }

    pub fn query(&self, query: &str, sort: LocalSort) -> Vec<usize> {
        let terms = split_query_terms(query);
        match &self.source {
            Source::Tracks { index, album_order } => {
                let order = self.orders[sort as usize].get_or_init(|| {
                    let mut rows = self.rows.clone();
                    if !self.keep_order {
                        index.sort(&mut rows, sort, *album_order);
                    }
                    rows
                });
                if terms.is_empty() {
                    return order.clone();
                }
                order
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let text = &index.fields[i].search;
                        terms.iter().all(|q| text.contains(q))
                    })
                    .collect()
            }
            Source::Cards(cards) => self
                .rows
                .iter()
                .copied()
                .filter(|&i| terms.iter().all(|q| cards[i].1.contains(q)))
                .collect(),
        }
    }

    pub fn track(&self, i: usize) -> &LocalTrack {
        let Source::Tracks { index, .. } = &self.source else {
            unreachable!()
        };
        &index.tracks[i]
    }

    pub fn card(&self, i: usize) -> &Card {
        let Source::Cards(cards) = &self.source else {
            unreachable!()
        };
        &cards[i].0
    }
}

fn split_query_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|s| !s.is_empty())
        .collect()
}
