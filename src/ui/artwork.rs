//! 异步下载并缓存封面纹理，按播放请求更新背景和 MPRIS 封面地址。

use super::Ui;
use crate::mpris;
use adw::prelude::*;
use gtk::{gdk, glib};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::{Rc, Weak},
};
use tokio::sync::Semaphore;

impl Ui {
    pub fn artwork(&self, url: String, picture: &gtk::Picture) {
        self.load_artwork(url, &[picture], None);
    }

    pub fn player_artwork(
        self: &Rc<Self>,
        url: String,
        main_picture: &gtk::Picture,
        mini_picture: &gtk::Picture,
        sheet_picture: &gtk::Picture,
        request: u64,
    ) {
        self.load_artwork(
            url,
            &[main_picture, mini_picture, sheet_picture],
            Some((self, request)),
        );
    }

    fn load_artwork(
        &self,
        url: String,
        pictures: &[&gtk::Picture],
        player_req: Option<(&Rc<Self>, u64)>,
    ) {
        for pic in pictures {
            pic.set_paintable(None::<&gdk::Texture>);
        }
        if url.is_empty() {
            if player_req.is_some() {
                self.theme.set_texture(None);
                self.player.set_mpris_art_url(None);
            }
            return;
        }
        let cache = self.artwork_cache.clone();
        let target = Target {
            pictures: pictures.iter().map(|p| p.downgrade()).collect(),
            player: player_req.map(|(ui, id)| (Rc::downgrade(ui), id)),
        };
        let key = (url, player_req.is_some());
        // 桌面组件的文件可能已被磁盘缓存淘汰，重新读取以保证本地 URI 有效。
        let hit = if key.1 {
            None
        } else {
            cache.ready.borrow_mut().get(&key).cloned()
        };
        if let Some(cover) = hit {
            target.display(Some(&cover));
            return;
        }
        {
            let mut pending = cache.pending.borrow_mut();
            let targets = pending.entry(key.clone()).or_default();
            targets.push(target);
            if targets.len() > 1 {
                return;
            }
        }
        let api = self.api.clone();
        let runtime = self.runtime.clone();
        glib::spawn_future_local(async move {
            // 为当前歌曲保留独立的下载名额，避免排在整页缩略图之后。
            let slots = if key.1 {
                &cache.player_slots
            } else {
                &cache.slots
            };
            let _permit = slots.acquire().await.expect("artwork semaphore open");
            if !cache.pending.borrow()[&key].iter().any(Target::alive) {
                cache.pending.borrow_mut().remove(&key);
                return;
            }
            let (url, player) = key.clone();
            let cover = runtime.spawn(fetch(api, url, player)).await.ok().flatten();
            let targets = cache.pending.borrow_mut().remove(&key).unwrap_or_default();
            if !player && let Some(value) = cover.as_ref() {
                cache.ready.borrow_mut().insert(key, value.clone());
            }
            for target in targets {
                target.display(cover.as_ref());
            }
        });
    }
}

type Key = (String, bool);
type Cover = (gdk::Texture, Option<String>);

pub(super) struct ArtworkCache {
    ready: RefCell<Lru<Cover>>,
    pending: RefCell<HashMap<Key, Vec<Target>>>,
    slots: Semaphore,
    player_slots: Semaphore,
}

impl Default for ArtworkCache {
    fn default() -> Self {
        Self {
            ready: RefCell::new(Lru(VecDeque::new())),
            pending: Default::default(),
            slots: Semaphore::new(5),
            player_slots: Semaphore::new(1),
        }
    }
}

// 固定的小缓存，队首为最久未使用的封面。
struct Lru<T>(VecDeque<(Key, T)>);

impl<T> Lru<T> {
    fn get(&mut self, key: &Key) -> Option<&T> {
        let pos = self.0.iter().position(|(k, _)| k == key)?;
        let entry = self.0.remove(pos)?;
        self.0.push_back(entry);
        self.0.back().map(|(_, value)| value)
    }

    fn insert(&mut self, key: Key, value: T) {
        if self.0.len() >= 200 {
            self.0.pop_front();
        }
        self.0.push_back((key, value));
    }
}

struct Target {
    pictures: Vec<glib::WeakRef<gtk::Picture>>,
    player: Option<(Weak<Ui>, u64)>,
}

impl Target {
    fn alive(&self) -> bool {
        if let Some((ui, id)) = &self.player {
            return ui.upgrade().is_some_and(|ui| ui.player.is_request(*id));
        }
        self.pictures.iter().any(|p| p.upgrade().is_some())
    }

    fn display(self, cover: Option<&Cover>) {
        let texture = cover.map(|c| &c.0);
        if let Some((ui, id)) = self.player {
            let Some(ui) = ui.upgrade().filter(|ui| ui.player.is_request(id)) else {
                return;
            };
            ui.theme.set_texture(texture);
            if let Some((_, Some(uri))) = cover {
                ui.player.set_mpris_art_url(Some(uri.clone()));
            }
        }
        for pic in self.pictures {
            if let Some(pic) = pic.upgrade() {
                pic.set_paintable(texture);
            }
        }
    }
}

async fn fetch(api: crate::api::Api, url: String, player: bool) -> Option<Cover> {
    if url.starts_with("file://") {
        let local_uri = url.clone();
        return tokio::task::spawn_blocking(move || {
            let bytes = crate::local::read_file_uri_cover(&local_uri)?;
            let texture = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()?;
            Some((texture, player.then_some(local_uri)))
        })
        .await
        .ok()
        .flatten();
    }

    let key = url.clone();
    let cached = tokio::task::spawn_blocking(move || {
        let bytes = mpris::cached_bytes(&key, player)?;
        let texture = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()?;
        Some((
            texture,
            if player {
                mpris::cached_art_uri(&key)
            } else {
                None
            },
        ))
    })
    .await
    .ok()
    .flatten();
    if cached.is_some() {
        return cached;
    }

    if url.starts_with(crate::local::EMBEDDED_ART_PREFIX) {
        return tokio::task::spawn_blocking(move || {
            let bytes = crate::local::extract_embedded_cover(&url)?;
            let data = glib::Bytes::from_owned(bytes);
            let texture = gdk::Texture::from_bytes(&data).ok()?;
            let uri = if player {
                mpris::cache_art_bytes(&url, &data)
            } else {
                mpris::cache_thumbnail(&url, &data);
                None
            };
            Some((texture, uri))
        })
        .await
        .ok()
        .flatten();
    }

    let bytes = api.artwork(url.clone()).await?;
    tokio::task::spawn_blocking(move || {
        let data = glib::Bytes::from_owned(bytes);
        let texture = gdk::Texture::from_bytes(&data).ok()?;
        let uri = if player {
            mpris::cache_art_bytes(&url, &data)
        } else {
            mpris::cache_thumbnail(&url, &data);
            None
        };
        Some((texture, uri))
    })
    .await
    .ok()
    .flatten()
}

#[test]
fn recently_read_cover_survives_eviction() {
    let mut cache = Lru(VecDeque::new());
    let key = |i: usize| (i.to_string(), false);
    for i in 0..200 {
        cache.insert(key(i), i);
    }
    assert_eq!(cache.get(&key(0)), Some(&0));
    cache.insert(key(200), 200);
    assert_eq!(cache.get(&key(1)), None);
    assert_eq!(cache.get(&key(0)), Some(&0));
    assert_eq!(cache.0.len(), 200);
}
