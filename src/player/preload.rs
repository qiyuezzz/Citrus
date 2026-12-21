//! 在当前歌曲即将播完时预加载下一首的音频流（限制 1 MiB）、歌词与封面模糊背景。

use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gtk::glib;

use super::Player;
use crate::{stream::HttpAudioStream, ui::Ui};

const PRELOAD_REMAINING_SECS: f64 = 15.0;
const PRELOAD_MIN_ELAPSED_SECS: f64 = 5.0;
const PRELOAD_MAX_AGE: Duration = Duration::from_secs(300);

pub(super) fn should_preload(position_s: f64, duration_s: f64) -> bool {
    if !position_s.is_finite() || !duration_s.is_finite() || duration_s <= 0.0 || position_s < 0.0 {
        return false;
    }
    let remaining = duration_s - position_s;
    remaining > 0.0
        && remaining <= PRELOAD_REMAINING_SECS
        && (position_s >= PRELOAD_MIN_ELAPSED_SECS || remaining <= duration_s * 0.5)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PreloadKey {
    queue_id: u64,
    index: usize,
    mid: String,
    account_epoch: u64,
}

pub(super) struct PreloadedAudio {
    pub(super) preview: bool,
    pub(super) stream: HttpAudioStream,
    opened_at: Instant,
}

enum PreloadEntry {
    Loading {
        key: PreloadKey,
        task: tokio::task::AbortHandle,
    },
    Ready {
        key: PreloadKey,
        audio: PreloadedAudio,
    },
    Attempted {
        key: PreloadKey,
    },
}

impl PreloadEntry {
    fn key(&self) -> &PreloadKey {
        match self {
            Self::Loading { key, .. } | Self::Ready { key, .. } | Self::Attempted { key } => key,
        }
    }
}

#[derive(Default)]
pub(super) struct PreloadState {
    entry: Option<PreloadEntry>,
    generation: Rc<Cell<u64>>,
    lyrics_task: Option<tokio::task::AbortHandle>,
}

impl PreloadState {
    fn artwork_guard(&self) -> (Rc<Cell<u64>>, u64) {
        (Rc::clone(&self.generation), self.generation.get())
    }

    pub(super) fn clear(&mut self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Some(task) = self.lyrics_task.take() {
            task.abort();
        }
        if let Some(entry) = self.entry.take() {
            match entry {
                PreloadEntry::Loading { task, .. } => task.abort(),
                PreloadEntry::Ready { audio, .. } => audio.stream.abort(),
                PreloadEntry::Attempted { .. } => {}
            }
        }
    }

    fn matches(&self, key: &PreloadKey) -> bool {
        self.entry.as_ref().is_some_and(|entry| entry.key() == key)
    }

    fn is_loading_key(&self, key: &PreloadKey, generation: u64) -> bool {
        self.generation.get() == generation
            && matches!(self.entry.as_ref(), Some(PreloadEntry::Loading { key: current, .. }) if current == key)
    }

    fn take_ready(&mut self, key: &PreloadKey) -> Option<PreloadedAudio> {
        let matches_ready = matches!(
            self.entry.as_ref(),
            Some(PreloadEntry::Ready { key: current, .. }) if current == key
        );
        if !matches_ready {
            return None;
        }
        let Some(PreloadEntry::Ready { audio, .. }) = self.entry.take() else {
            return None;
        };
        if audio.opened_at.elapsed() < PRELOAD_MAX_AGE && audio.stream.try_activate() {
            Some(audio)
        } else {
            audio.stream.abort();
            None
        }
    }
}

impl Player {
    pub(crate) fn clear_preload(&self) {
        self.preload.borrow_mut().clear();
    }

    pub(super) fn take_preloaded(
        &self,
        queue_id: u64,
        index: usize,
        mid: &str,
        account_epoch: u64,
    ) -> Option<PreloadedAudio> {
        let key = PreloadKey {
            queue_id,
            index,
            mid: mid.to_owned(),
            account_epoch,
        };
        self.preload.borrow_mut().take_ready(&key)
    }
}

impl Ui {
    pub(super) fn maybe_preload_next(self: &Rc<Self>) {
        if !self.player.preload_next.get() {
            return;
        }
        let next_index = {
            let len = self.player.queue.borrow().len();
            let current = self.player.index.get();
            self.player.order.borrow().peek_next_on_ended(len, current)
        };
        let Some(next_index) = next_index else {
            return;
        };
        let Some(track) = self.player.queue.borrow().get(next_index).cloned() else {
            return;
        };
        let key = PreloadKey {
            queue_id: self.player.current_queue_id(),
            index: next_index,
            mid: track.mid.clone(),
            account_epoch: self.account_epoch(),
        };
        if self.player.preload.borrow().matches(&key) {
            return;
        }
        self.player.clear_preload();

        let (art_gen, expected) = self.player.preload.borrow().artwork_guard();
        self.preload_player_artwork(track.cover.clone(), art_gen, expected);

        if track.is_local() {
            self.player
                .preload
                .borrow_mut()
                .entry
                .replace(PreloadEntry::Attempted { key });
            return;
        }

        let api = self.api.clone();
        let lyric_api = api.clone();
        let refresh_api = api.clone();
        let credential = self.credential();
        let refresh_cred = credential.clone();
        let mid = track.mid.clone();
        let lyric_mid = mid.clone();
        let refresh_mid = mid.clone();
        let song_type = track.song_type;
        let runtime = self.runtime.clone();

        // 歌词请求只负责填充缓存，音频连接就绪后立即开始预读。
        let lyrics = self.runtime.spawn(async move {
            let _ = lyric_api.lyrics(&lyric_mid, song_type).await;
        });
        let handle = self.runtime.spawn(async move {
            let playback = api.playback(&mid, credential.as_ref()).await?;
            let opened = api.open_audio(&playback.url, runtime, true).await?;
            Ok::<_, crate::api::Error>((playback.preview, opened))
        });

        {
            let mut state = self.player.preload.borrow_mut();
            state.lyrics_task = Some(lyrics.abort_handle());
            state.entry = Some(PreloadEntry::Loading {
                key: key.clone(),
                task: handle.abort_handle(),
            });
        }

        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = handle.await;
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if !ui.player.preload.borrow().is_loading_key(&key, expected) {
                return;
            }
            match result {
                Ok(Ok((preview, opened))) => {
                    let refresher: crate::stream::UrlRefresher = Arc::new(move || {
                        let api = refresh_api.clone();
                        let mid = refresh_mid.clone();
                        let cred = refresh_cred.clone();
                        Box::pin(async move {
                            api.refresh_audio_url(&mid, cred.as_ref())
                                .await
                                .map_err(|e| e.message)
                        })
                    });
                    let stream = HttpAudioStream::from_opened_preloaded(
                        opened.with_url_refresher(refresher),
                    );
                    ui.player
                        .preload
                        .borrow_mut()
                        .entry
                        .replace(PreloadEntry::Ready {
                            key,
                            audio: PreloadedAudio {
                                preview,
                                stream,
                                opened_at: Instant::now(),
                            },
                        });
                }
                _ => {
                    ui.player
                        .preload
                        .borrow_mut()
                        .entry
                        .replace(PreloadEntry::Attempted { key });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_preload_handles_normal_short_and_invalid_durations() {
        // 4-minute track
        assert!(!should_preload(0.0, 240.0));
        assert!(!should_preload(224.9, 240.0));
        assert!(should_preload(225.0, 240.0));
        assert!(should_preload(239.0, 240.0));
        assert!(!should_preload(240.0, 240.0));
        assert!(!should_preload(245.0, 240.0));

        // Short tracks
        assert!(!should_preload(3.0, 8.0));
        assert!(should_preload(4.0, 8.0));
        assert!(!should_preload(4.0, 20.0));
        assert!(should_preload(5.0, 20.0));

        // Invalid inputs
        assert!(!should_preload(0.0, 0.0));
        assert!(!should_preload(-1.0, 100.0));
        assert!(!should_preload(f64::NAN, 100.0));
        assert!(!should_preload(10.0, f64::INFINITY));
    }

    #[test]
    fn preload_state_invalidates_old_tasks_for_the_same_track() {
        let key = PreloadKey {
            queue_id: 1,
            index: 2,
            mid: "abc".into(),
            account_epoch: 0,
        };
        let mut state = PreloadState::default();
        let (art_gen, initial_gen) = state.artwork_guard();
        assert!(!state.matches(&key));
        state.entry = Some(PreloadEntry::Attempted { key: key.clone() });
        assert!(state.matches(&key));
        assert!(!state.is_loading_key(&key, initial_gen));
        assert!(state.take_ready(&key).is_none());

        state.clear();
        assert!(!state.matches(&key));
        assert_eq!(art_gen.get(), initial_gen.wrapping_add(1));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let audio = rt.spawn(std::future::pending::<()>());
        let lyrics = rt.spawn(std::future::pending::<()>());
        state.entry = Some(PreloadEntry::Loading {
            key: key.clone(),
            task: audio.abort_handle(),
        });
        state.lyrics_task = Some(lyrics.abort_handle());
        assert!(!state.is_loading_key(&key, initial_gen));
        assert!(state.is_loading_key(&key, art_gen.get()));
        state.clear();
        assert!(rt.block_on(audio).unwrap_err().is_cancelled());
        assert!(rt.block_on(lyrics).unwrap_err().is_cancelled());
    }
}
