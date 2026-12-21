//! 异步下载并缓存封面纹理，按播放请求更新背景和 MPRIS 封面地址。

use super::Ui;
use crate::mpris;
use adw::prelude::*;
use gtk::{
    gdk,
    gdk_pixbuf::{Colorspace, InterpType, Pixbuf, PixbufLoader, prelude::PixbufLoaderExt},
    gio, glib,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::{Rc, Weak},
};
use tokio::sync::{Notify, Semaphore, SemaphorePermit};

impl Ui {
    pub(super) fn artwork_guarded(
        &self,
        url: String,
        picture: &gtk::Picture,
        size: Size,
        guard: Rc<Cell<u64>>,
        expected: u64,
    ) {
        self.load_artwork(url, &[picture], size, None, Some((guard, expected)));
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
            Size::Player,
            Some((self, request)),
            None,
        );
    }

    pub(crate) fn preload_player_artwork(&self, url: String, guard: Rc<Cell<u64>>, expected: u64) {
        self.load_artwork(url, &[], Size::Player, None, Some((guard, expected)));
    }

    fn load_artwork(
        &self,
        url: String,
        pictures: &[&gtk::Picture],
        size: Size,
        player_req: Option<(&Rc<Self>, u64)>,
        guard: Option<(Rc<Cell<u64>>, u64)>,
    ) {
        for pic in pictures {
            pic.set_paintable(None::<&gdk::Texture>);
        }
        if url.is_empty() {
            if player_req.is_some() {
                self.theme.set_blurred_cover(None);
                self.player.set_mpris_art_url(None);
            }
            return;
        }
        let cache = self.artwork_cache.clone();
        let is_preload = pictures.is_empty() && size == Size::Player;
        let target = Target {
            pictures: pictures.iter().map(|p| p.downgrade()).collect(),
            player: player_req.map(|(ui, id)| (Rc::downgrade(ui), id)),
            guard,
            is_preload,
        };
        let key = (url, size);
        let hit = cache.ready.borrow_mut().get(&key).cloned().filter(|cover| {
            if size != Size::Player {
                return true;
            }
            match cover.art_uri.as_deref() {
                Some(uri) if uri.starts_with("file://") => {
                    gio::File::for_uri(uri).path().is_some_and(|p| p.is_file())
                }
                _ => true,
            }
        });
        if let Some(cover) = hit {
            target.display(Some(&cover));
            return;
        }
        let promotion = {
            let mut pending = cache.pending.borrow_mut();
            let job = pending.entry(key.clone()).or_default();
            job.targets.push(target);
            if job.targets.len() > 1 {
                if player_req.is_some() {
                    job.promotion.notify_one();
                }
                return;
            }
            job.promotion.clone()
        };
        let api = self.api.clone();
        let runtime = self.runtime.clone();
        glib::spawn_future_local(async move {
            let _permit = cache.acquire_slot(size, is_preload, &promotion).await;
            if !cache.pending.borrow()[&key]
                .targets
                .iter()
                .any(Target::alive)
            {
                cache.pending.borrow_mut().remove(&key);
                return;
            }
            let url = key.0.clone();
            let cover = runtime.spawn(fetch(api, url, size)).await.ok().flatten();
            let targets = cache
                .pending
                .borrow_mut()
                .remove(&key)
                .expect("pending artwork")
                .targets;
            if let Some(value) = cover.as_ref() {
                cache
                    .ready
                    .borrow_mut()
                    .insert(key, value.clone(), texture_bytes(&value.texture));
            }
            for target in targets {
                target.display(cover.as_ref());
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Size {
    Row,
    Card,
    Player,
}
impl Size {
    fn edge(self) -> Option<i32> {
        match self {
            Self::Row => Some(96),
            Self::Card => Some(384),
            Self::Player => Some(1024),
        }
    }
}
type Key = (String, Size);

#[derive(Clone)]
struct Cover {
    texture: gdk::Texture,
    art_uri: Option<String>,
    blurred: Option<crate::theme::BlurredCover>,
}

#[derive(Default)]
struct PendingArtwork {
    targets: Vec<Target>,
    promotion: Rc<Notify>,
}

impl ArtworkCache {
    async fn acquire_slot(
        &self,
        size: Size,
        preload: bool,
        promotion: &Notify,
    ) -> SemaphorePermit<'_> {
        // 正在排队的预加载转为当前播放时，切换到专用名额，仍只下载一次。
        if preload {
            tokio::select! {
                biased;
                _ = promotion.notified() => {}
                permit = self.slots.acquire() => return permit.expect("artwork semaphore open"),
            }
        }
        let slots = if size == Size::Player {
            &self.player_slots
        } else {
            &self.slots
        };
        slots.acquire().await.expect("artwork semaphore open")
    }
}

pub(super) struct ArtworkCache {
    ready: RefCell<Lru<Cover>>,
    pending: RefCell<HashMap<Key, PendingArtwork>>,
    slots: Semaphore,
    player_slots: Semaphore,
}

impl Default for ArtworkCache {
    fn default() -> Self {
        Self {
            ready: RefCell::new(Lru::new()),
            pending: Default::default(),
            slots: Semaphore::new(5),
            player_slots: Semaphore::new(1),
        }
    }
}

const MAX_BYTES: usize = 48 * 1024 * 1024;
const MAX_ITEMS: usize = 200;
fn texture_bytes(texture: &gdk::Texture) -> usize {
    texture.width() as usize * texture.height() as usize * 4
}

struct Lru<T> {
    entries: VecDeque<(Key, T, usize)>,
    bytes: usize,
}

impl<T> Lru<T> {
    fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
        }
    }
    fn get(&mut self, key: &Key) -> Option<&T> {
        let pos = self.entries.iter().position(|(k, _, _)| k == key)?;
        let entry = self.entries.remove(pos)?;
        self.entries.push_back(entry);
        self.entries.back().map(|(_, value, _)| value)
    }
    fn insert(&mut self, key: Key, value: T, bytes: usize) {
        if bytes > MAX_BYTES {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(k, _, _)| k == &key)
            && let Some((_, _, old_cost)) = self.entries.remove(pos)
        {
            self.bytes -= old_cost;
        }
        while self.entries.len() >= MAX_ITEMS || self.bytes + bytes > MAX_BYTES {
            let (_, _, cost) = self.entries.pop_front().unwrap();
            self.bytes -= cost;
        }
        self.entries.push_back((key, value, bytes));
        self.bytes += bytes;
    }
}

struct Target {
    pictures: Vec<glib::WeakRef<gtk::Picture>>,
    player: Option<(Weak<Ui>, u64)>,
    guard: Option<(Rc<Cell<u64>>, u64)>,
    is_preload: bool,
}

impl Target {
    fn alive(&self) -> bool {
        if let Some((cell, expected)) = &self.guard
            && cell.get() != *expected
        {
            return false;
        }
        if self.is_preload {
            return true;
        }
        if let Some((ui, id)) = &self.player {
            return ui.upgrade().is_some_and(|ui| ui.player.is_request(*id));
        }
        self.pictures.iter().any(|p| p.upgrade().is_some())
    }

    fn display(self, cover: Option<&Cover>) {
        if self.is_preload {
            return;
        }
        if let Some((cell, expected)) = &self.guard
            && cell.get() != *expected
        {
            return;
        }
        let texture = cover.map(|c| &c.texture);
        if let Some((ui, id)) = self.player {
            let Some(ui) = ui.upgrade().filter(|ui| ui.player.is_request(id)) else {
                return;
            };
            ui.theme
                .set_blurred_cover(cover.and_then(|c| c.blurred.clone()));
            match cover.and_then(|c| c.art_uri.as_ref()) {
                Some(uri) => ui.player.set_mpris_art_url(Some(uri.clone())),
                None if cover.is_none() => ui.player.set_mpris_art_url(None),
                None => {}
            }
        }
        for pic in self.pictures {
            if let Some(pic) = pic.upgrade() {
                pic.set_paintable(texture);
            }
        }
    }
}

fn fit(w: i32, h: i32, edge: i32) -> (i32, i32) {
    let scale = (f64::from(edge) / f64::from(w.max(h))).min(1.0);
    let scaled = |v: i32| ((f64::from(v) * scale).round() as i32).max(1);
    (scaled(w), scaled(h))
}

// JPEG 在逆变换时先按 1/2、1/4 或 1/8 降采样，最后只缩放小图。
fn scaled_jpeg(bytes: &[u8], edge: i32) -> Option<Pixbuf> {
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(16 * 1024 * 1024);
    let (w, h) = decoder.scale(edge as u16, edge as u16).ok()?;
    if decoder.info()?.pixel_format != jpeg_decoder::PixelFormat::RGB24 {
        return None;
    }
    let pixels = glib::Bytes::from_owned(decoder.decode().ok()?);
    Some(Pixbuf::from_bytes(
        &pixels,
        Colorspace::Rgb,
        false,
        8,
        w.into(),
        h.into(),
        i32::from(w) * 3,
    ))
}

fn decode(bytes: &glib::Bytes, size: Size) -> Option<gdk::Texture> {
    let Some(edge) = size.edge() else {
        return gdk::Texture::from_bytes(bytes).ok();
    };
    let pixbuf = if bytes.starts_with(&[0xff, 0xd8])
        && let Some(pb) = scaled_jpeg(bytes, edge)
    {
        pb
    } else if bytes.starts_with(b"\x89PNG") {
        let loader = PixbufLoader::new();
        loader.connect_size_prepared(move |loader, w, h| {
            let (w, h) = fit(w, h, edge);
            loader.set_size(w, h);
        });
        let write = loader.write_bytes(bytes);
        loader.close().ok()?;
        write.ok()?;
        loader.pixbuf()?
    } else {
        let texture = gdk::Texture::from_bytes(bytes).ok()?;
        if texture.width().max(texture.height()) <= edge {
            return Some(texture);
        }
        gdk::pixbuf_get_from_texture(&texture)?
    };
    let (w, h) = fit(pixbuf.width(), pixbuf.height(), edge);
    if (w, h) == (pixbuf.width(), pixbuf.height()) {
        Some(gdk::Texture::for_pixbuf(&pixbuf))
    } else {
        Some(gdk::Texture::for_pixbuf(&pixbuf.scale_simple(
            w,
            h,
            InterpType::Bilinear,
        )?))
    }
}

async fn fetch(api: crate::api::Api, url: String, size: Size) -> Option<Cover> {
    let player = size == Size::Player;
    let key = match size.edge() {
        Some(edge) => format!("{url}#thumb-{edge}"),
        None => url.clone(),
    };
    let cache_key = key.clone();
    let cached = tokio::task::spawn_blocking(move || {
        let bytes = mpris::cached_bytes(&cache_key, player)?;
        let data = glib::Bytes::from_owned(bytes);
        let texture = decode(&data, size)?;
        let (art_uri, blurred) = if player {
            (
                mpris::cached_art_uri(&cache_key),
                crate::theme::BlurredCover::from_texture(&texture),
            )
        } else {
            (None, None)
        };
        Some(Cover {
            texture,
            art_uri,
            blurred,
        })
    })
    .await
    .ok()
    .flatten();
    if cached.is_some() {
        return cached;
    }
    let file = url.starts_with("file://");
    let embedded = url.starts_with(crate::local::EMBEDDED_ART_PREFIX);
    let remote = if file || embedded {
        None
    } else {
        Some(api.artwork(url.clone()).await?)
    };
    tokio::task::spawn_blocking(move || {
        let bytes = if file {
            crate::local::read_file_uri_cover(url.split('#').next()?)?
        } else if embedded {
            crate::local::extract_embedded_cover(&url)?
        } else {
            remote?
        };
        let data = glib::Bytes::from_owned(bytes);
        let texture = decode(&data, size)?;
        let (art_uri, blurred) = if player && file {
            (
                Some(url),
                crate::theme::BlurredCover::from_texture(&texture),
            )
        } else if player {
            (
                mpris::cache_art_bytes(&key, &data),
                crate::theme::BlurredCover::from_texture(&texture),
            )
        } else {
            let thumb = texture.save_to_png_bytes();
            mpris::cache_thumbnail(&key, &thumb);
            (None, None)
        };
        Some(Cover {
            texture,
            art_uri,
            blurred,
        })
    })
    .await
    .ok()
    .flatten()
}

#[test]
fn recently_read_cover_survives_eviction() {
    let mut cache = Lru::new();
    let key = |i: usize| (i.to_string(), Size::Row);
    for i in 0..200 {
        cache.insert(key(i), i, 1);
    }
    assert_eq!(cache.get(&key(0)), Some(&0));
    cache.insert(key(200), 200, 1);
    assert_eq!(cache.get(&key(1)), None);
    assert_eq!(cache.get(&key(0)), Some(&0));
    assert_eq!(cache.entries.len(), 200);
    cache.insert(key(201), 201, MAX_BYTES - 1);
    assert_eq!(cache.bytes, MAX_BYTES);
    assert_eq!(cache.entries.len(), 2);
    assert_eq!(cache.get(&key(0)), Some(&0));
    cache.insert(key(202), 202, MAX_BYTES + 1);
    assert!(cache.get(&key(202)).is_none());

    cache.insert(key(0), 999, 1);
    assert_eq!(cache.entries.len(), 2);
    assert_eq!(cache.bytes, MAX_BYTES);
    assert_eq!(cache.get(&key(0)), Some(&999));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: i32, h: i32, format: &str) -> glib::Bytes {
        let source = Pixbuf::new(Colorspace::Rgb, false, 8, w, h).unwrap();
        source.fill(0x3570a0ff);
        glib::Bytes::from_owned(source.save_to_bufferv(format, &[]).unwrap())
    }

    #[test]
    fn thumbnails_preserve_ratio_and_never_enlarge_small_covers() {
        for format in ["jpeg", "png"] {
            let data = image(800, 400, format);
            for (size, expected) in [
                (Size::Row, (96, 48)),
                (Size::Card, (384, 192)),
                (Size::Player, (800, 400)),
            ] {
                let t = decode(&data, size).unwrap();
                assert_eq!((t.width(), t.height()), expected);
            }
            let t = decode(&image(20, 40, format), Size::Card).unwrap();
            assert_eq!((t.width(), t.height()), (20, 40));
        }
        let large = image(2400, 1200, "png");
        let capped = decode(&large, Size::Player).unwrap();
        assert_eq!((capped.width(), capped.height()), (1024, 512));
    }

    #[test]
    fn guard_invalidates_stale_artwork_target() {
        let guard = Rc::new(Cell::new(1_u64));
        let target = Target {
            pictures: Vec::new(),
            player: None,
            guard: Some((Rc::clone(&guard), 1)),
            is_preload: false,
        };
        guard.set(2);
        assert!(!target.alive());

        let preload_guard = Rc::new(Cell::new(3_u64));
        let preload_target = Target {
            pictures: Vec::new(),
            player: None,
            guard: Some((Rc::clone(&preload_guard), 3)),
            is_preload: true,
        };
        assert!(preload_target.alive());
        preload_guard.set(4);
        assert!(!preload_target.alive());
    }

    #[test]
    #[ignore = "release benchmark"]
    fn perf_cover_decode() {
        let data = image(2400, 2400, "jpeg");
        assert_eq!(scaled_jpeg(&data, 96).unwrap().width(), 300);
        for size in [Size::Player, Size::Card, Size::Row] {
            let t = decode(&data, size).unwrap();
            let duration = crate::benchmarks::median(|| decode(&data, size).unwrap());
            if size != Size::Player {
                let thumb = t.save_to_png_bytes();
                let cached =
                    crate::benchmarks::median(|| gdk::Texture::from_bytes(&thumb).unwrap());
                let encode = crate::benchmarks::median(|| t.save_to_png_bytes());
                eprintln!(
                    "{}px thumbnail: encode={encode:?}, cached PNG decode={cached:?}",
                    t.width()
                );
            }
            eprintln!(
                "JPEG 2400x2400 -> {}x{}: {duration:?}, {} estimated RGBA bytes",
                t.width(),
                t.height(),
                texture_bytes(&t)
            );
        }
    }
}

#[test]
fn queued_preload_can_use_the_player_slot() {
    let cache = ArtworkCache::default();
    let _busy = cache.slots.try_acquire_many(5).unwrap();
    let promotion = Notify::new();
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            let acquire = cache.acquire_slot(Size::Player, true, &promotion);
            tokio::pin!(acquire);
            tokio::select! {
                biased;
                _ = &mut acquire => panic!("预加载提前占用了播放名额"),
                _ = tokio::task::yield_now() => promotion.notify_one(),
            }
            let _permit = tokio::time::timeout(std::time::Duration::from_secs(1), acquire)
                .await
                .unwrap();
            assert_eq!(cache.player_slots.available_permits(), 0);
        });
}
