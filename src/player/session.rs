//! 正常退出时保存队列。恢复时只展示元数据，第一次播放才打开音源并定位。
use super::Player;
use crate::{catalog::Track, storage, ui::Ui};
use gtk::{glib, prelude::*};
use serde::{Deserialize, Serialize};
use std::{fs, rc::Rc};

#[derive(Serialize, Deserialize)]
pub(super) struct Session<T = Vec<Track>> {
    version: u8,
    account: Option<String>,
    volume: f64,
    index: usize,
    position_us: i64,
    tracks: T,
}

impl Session {
    fn read(path: &std::path::Path) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        let mut session: Self = serde_json::from_slice(&bytes).ok()?;
        if session.version != 1 {
            return None;
        }
        session.prepare();
        Some(session)
    }

    fn prepare(&mut self) {
        self.volume = self.volume.clamp(0.0, 1.0);
        let selected = self.index;
        let mut before = 0;
        let mut found = false;
        let mut i = 0;
        self.tracks.retain(|t| {
            let valid = match &t.local_path {
                Some(p) => p.is_absolute() && p.is_file(),
                None => crate::catalog::valid_mid(&t.mid),
            };
            if valid && i < selected {
                before += 1;
            }
            if i == selected {
                found = valid;
            }
            i += 1;
            valid
        });
        self.index = before.min(self.tracks.len().saturating_sub(1));
        self.position_us = if found { self.position_us.max(0) } else { 0 };
    }
}

impl Ui {
    fn session_account(&self) -> Option<String> {
        self.credential().map(|c| c.musicid.to_string())
    }

    pub fn save_playback(&self) {
        self.save_playback_to(&storage::data_file("playback.json"));
    }

    fn save_playback_to(&self, path: &std::path::Path) {
        let p = &self.player;
        // 启动后立即退出时不覆盖尚未读完的快照。
        if p.reading_session.get() && p.queue_id.get() == 0 {
            return;
        }
        let volume = p.volume.value();
        let result = if let Some(state) = p
            .deferred_session
            .borrow_mut()
            .as_mut()
            .filter(|_| p.queue_id.get() == 0)
        {
            state.volume = volume;
            storage::save(path, state)
        } else {
            // 直接序列化现有队列，避免退出时复制整座乐库。
            let queue = p.queue.borrow();
            let state = Session {
                version: 1,
                account: if queue.iter().any(|t| !t.is_local()) {
                    self.session_account()
                } else {
                    None
                },
                tracks: queue.as_slice(),
                index: p.index.get(),
                volume,
                position_us: if p.current_media().is_ended() {
                    0
                } else {
                    p.position_us()
                },
            };
            storage::save(path, &state)
        };
        if let Err(e) = result {
            eprintln!("无法保存播放状态：{e}");
        }
    }

    pub fn restore_playback(self: &Rc<Self>) {
        self.restore_playback_from(storage::data_file("playback.json"));
    }

    fn restore_playback_from(self: &Rc<Self>, path: std::path::PathBuf) {
        let initial = self.player.volume.value();
        self.player.reading_session.set(true);
        let task = self.runtime.spawn_blocking(move || Session::read(&path));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            let p = &ui.player;
            p.reading_session.set(false);
            let Ok(Some(session)) = result else { return };
            if (p.volume.value() - initial).abs() < f64::EPSILON {
                p.set_volume_from_mpris(session.volume);
            }
            if p.queue_id.get() != 0 || session.tracks.is_empty() {
                return;
            }
            p.deferred_session.replace(Some(session));
            ui.restore_matching_queue();
            ui.update_liked();
        });
    }

    pub fn restore_matching_queue(self: &Rc<Self>) {
        let p = &self.player;
        let Some(s) = p.deferred_session.take() else {
            return;
        };
        if p.queue_id.get() != 0 {
            return;
        }
        if s.account.is_some() && self.session_account() != s.account {
            if self.credential().is_none() {
                p.deferred_session.replace(Some(s));
            }
            return;
        }
        let Some(track) = s.tracks.get(s.index).cloned() else {
            return;
        };
        p.order.borrow_mut().reset_queue(s.tracks.len(), s.index);
        p.queue.replace(Rc::new(s.tracks));
        p.queue_id.set(1);
        p.index.set(s.index);
        p.resume_us.set(Some(s.position_us));
        p.set_titles(&track.title, &track.artist);
        p.reset_lyrics(&track.title, &track.artist, "点击播放继续收听");
        let (a, b, c) = p.fresh_pictures();
        self.player_artwork(track.cover, &a, &b, &c, p.request.get());
        p.sync_time();
        p.buttons();
    }
}

impl Player {
    pub(super) fn seek_restored(&self) {
        let Some(us) = self.resume_us.get() else {
            return;
        };
        let media = self.current_media();
        if !self.loaded.get() || !media.is_prepared() {
            return;
        }
        // 部分后端先发 prepared，稍后才提供时长和定位能力。
        if !media.is_seekable() || media.duration() <= 0 {
            if us == 0 || media.timestamp() > 0 {
                self.resume_us.take();
            }
            return;
        }
        self.resume_us.take();
        if us > 0 && us < media.duration() {
            self.seek_to_seconds(us as f64 / 1_000_000.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::tests::TestDir;
    use gtk::gio;

    fn sample() -> Session {
        Session {
            version: 1,
            volume: 0.35,
            account: None,
            index: 1,
            position_us: 8_000_000,
            tracks: crate::benchmarks::library(3)
                .iter()
                .map(|t| t.to_track())
                .collect(),
        }
    }

    #[test]
    fn restore_filters_missing_paths_preserving_only_current_song_position() {
        let dir = TestDir::new();
        let mut state = sample();
        let path = dir.0.join("track.wav");
        fs::write(&path, b"test").unwrap();
        state.tracks[0].local_path = Some(dir.0.join("missing"));
        state.tracks[1].local_path = Some(path.clone());
        state.tracks[2].local_path = None;
        state.tracks[2].mid = "abc123".into();
        state.volume = 2.0;
        state.prepare();
        assert_eq!(
            (state.tracks.len(), state.index, state.position_us),
            (2, 0, 8_000_000)
        );
        assert_eq!(state.volume, 1.0);
        fs::remove_file(path).unwrap();
        state.prepare();
        assert_eq!(
            (state.tracks.len(), state.index, state.position_us),
            (1, 0, 0)
        );
        state.tracks[0].mid = "../invalid".into();
        state.prepare();
        assert!(state.tracks.is_empty());
    }

    #[test]
    fn restore_rejects_corrupt_and_future_sessions() {
        let dir = TestDir::new();
        let file = dir.0.join("state.json");
        fs::write(&file, b"{").unwrap();
        assert!(Session::read(&file).is_none());
        let mut state = sample();
        state.version = 2;
        storage::save(&file, &state).unwrap();
        assert!(Session::read(&file).is_none());
    }

    #[test]
    #[ignore = "requires GTK and GStreamer WAV playback"]
    fn restored_queue_stays_paused_then_seeks_and_supports_offline_favorites() {
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
        let dir = TestDir::new();
        let file = dir.0.join("session.json");
        let mut state = sample();
        // 16 秒单声道 8 kHz PCM 静音。
        let mut wav = b"RIFF".to_vec();
        wav.extend(256036u32.to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(256000u32.to_le_bytes());
        wav.resize(256044, 0);
        for (i, t) in state.tracks.iter_mut().enumerate() {
            let path = dir.0.join(format!("{i}.wav"));
            fs::write(&path, &wav).unwrap();
            t.local_path = Some(path);
            t.seconds = 16;
        }
        storage::save(&file, &state).unwrap();
        let p = &ui.player;
        let mut private = sample();
        private.account = Some("other".into());
        p.deferred_session.replace(Some(private));
        ui.restore_matching_queue();
        assert!(p.track().is_none());
        let pending = dir.0.join("pending.json");
        ui.save_playback_to(&pending);
        assert_eq!(
            Session::read(&pending).unwrap().account.as_deref(),
            Some("other")
        );
        assert!(p.deferred_session.take().is_some());
        ui.restore_playback_from(file.clone());
        let wait = |ready: &dyn Fn() -> bool| {
            let start = std::time::Instant::now();
            while !ready() {
                assert!(
                    start.elapsed().as_secs() < 5,
                    "media error {:?}",
                    p.current_media().error()
                );
                glib::MainContext::default().iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        wait(&|| !p.reading_session.get());
        assert_eq!(p.queue.borrow().len(), 3);
        assert_eq!(p.index.get(), 1);
        assert_eq!(p.position_us(), 8_000_000);
        assert!((p.volume.value() - 0.35).abs() < 0.001);
        assert!(!p.loaded.get() && !p.current_media().is_playing());
        let path = state.tracks[1].local_path.as_ref().unwrap();
        p.heart.emit_clicked();
        assert!(ui.is_local_favorite(path));
        assert!(p.mini_heart.has_css_class("liked"));
        p.sheet_heart.emit_clicked();
        assert!(!ui.is_local_favorite(path));
        ui.save_playback_to(&file);
        let saved = Session::read(&file).unwrap();
        assert_eq!(
            (saved.index, saved.position_us, saved.account),
            (1, 8_000_000, None)
        );
        ui.play_or_resume();
        wait(&|| p.current_media().timestamp() >= 7_900_000);
        assert!(p.resume_us.get().is_none());
        ui.stop_playback();
        assert_eq!(p.position_us(), 0);
        ui.restore_playback_from(file);
        wait(&|| !p.reading_session.get());
        assert_eq!(p.position_us(), 0);
        p.shutdown();
        ui.window.close();
    }
}
