//! 将歌词请求结果和播放进度同步到歌词视图与单行预览，控制译文显示。

use super::Player;
use crate::api::Result as ApiResult;
use crate::lyrics::TrackLyrics;
use crate::ui::Ui;
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;
use std::time::Duration;

impl Player {
    pub fn toggle_lyrics_view(&self, ui: &Rc<Ui>) {
        if self.side_panel.is_visible() {
            self.lyrics_view.set_active(self.active_lyric.get(), true);
        } else {
            ui.set_lyrics_sheet_open(!ui.is_lyrics_sheet_open());
        }
    }

    pub fn scroll_sheet_to_active(&self) {
        let Some(weak_ui) = self.ui_ref.borrow().clone() else {
            return;
        };
        let request = self.request.get();
        glib::idle_add_local_once(move || {
            let Some(ui) = weak_ui.upgrade() else {
                return;
            };
            if !ui.player.is_request(request) || !ui.is_lyrics_sheet_open() {
                return;
            }
            if ui.player.sheet_lyrics.scroll.vadjustment().page_size() > 0.0 {
                let active = ui.player.active_lyric.get();
                ui.player.sheet_lyrics.set_active(active, true);
            } else {
                let weak_retry = weak_ui.clone();
                glib::timeout_add_local_once(Duration::from_millis(60), move || {
                    let Some(ui) = weak_retry.upgrade() else {
                        return;
                    };
                    if !ui.player.is_request(request) || !ui.is_lyrics_sheet_open() {
                        return;
                    }
                    let active = ui.player.active_lyric.get();
                    ui.player.sheet_lyrics.set_active(active, true);
                });
            }
        });
    }

    pub(super) fn set_translation_visible(&self, visible: bool) {
        self.show_translation.set(visible);
        self.lyrics_view.set_translation_visible(visible);
        self.sheet_lyrics.set_translation_visible(visible);
    }

    pub(super) fn reset_lyrics(&self, title: &str, subtitle: &str, status: &str) {
        self.lyrics.replace(None);
        self.lyrics_loading.set(false);
        self.active_lyric.set(None);
        for view in [&self.lyrics_view, &self.sheet_lyrics] {
            view.set_track_info(title, subtitle);
            view.set_status(status);
        }
    }

    pub(super) fn begin_lyrics_loading(&self, title: &str, subtitle: &str) {
        self.reset_lyrics(title, subtitle, "正在加载歌词…");
        self.lyrics_loading.set(true);
    }

    pub(super) fn apply_lyrics(&self, result: ApiResult<Option<TrackLyrics>>) {
        self.lyrics_loading.set(false);
        match result {
            Ok(Some(lyrics)) => {
                let show_trans = self.show_translation.get();
                self.lyrics_view.set_lyrics(&lyrics, show_trans);
                self.sheet_lyrics.set_lyrics(&lyrics, show_trans);
                self.lyrics.replace(Some(lyrics));
                let pos_ms = self.current_lyric_position_ms();
                let next_active = pos_ms.and_then(|ms| {
                    self.lyrics
                        .borrow()
                        .as_ref()
                        .and_then(|l| l.active_index(ms))
                });
                self.active_lyric.set(next_active);
                self.update_lyric_highlight(true);
                if let Some(weak_ui) = self.ui_ref.borrow().clone() {
                    let request = self.request.get();
                    glib::idle_add_local_once(move || {
                        let Some(ui) = weak_ui.upgrade() else {
                            return;
                        };
                        if !ui.player.is_request(request) {
                            return;
                        }
                        let active = ui.player.active_lyric.get();
                        ui.player.lyrics_view.set_active(active, true);
                        ui.player.sheet_lyrics.set_active(active, true);
                    });
                }
            }
            Ok(None) => {
                self.lyrics.replace(None);
                self.active_lyric.set(None);
                self.lyrics_view.set_status("暂无歌词");
                self.sheet_lyrics.set_status("暂无歌词");
            }
            Err(_) => {
                self.lyrics.replace(None);
                self.active_lyric.set(None);
                self.lyrics_view.set_status("歌词加载失败");
                self.sheet_lyrics.set_status("歌词加载失败");
            }
        }
        self.sync_mpris();
    }

    pub(super) fn current_lyric_position_ms(&self) -> Option<u64> {
        let media = self.current_media();
        if self.loaded.get() && media.error().is_none() && !media.is_ended() {
            Some((media.timestamp().max(0) / 1000) as u64)
        } else {
            None
        }
    }

    pub(super) fn sync_lyric_position(&self, position_ms: Option<u64>) -> bool {
        let next_active = position_ms.and_then(|ms| {
            self.lyrics
                .borrow()
                .as_ref()
                .and_then(|l| l.active_index(ms))
        });
        if next_active != self.active_lyric.get() {
            self.active_lyric.set(next_active);
            self.update_lyric_highlight(false);
            true
        } else {
            false
        }
    }

    fn update_lyric_highlight(&self, force_scroll: bool) {
        let active = self.active_lyric.get();
        self.lyrics_view.set_active(active, force_scroll);
        self.sheet_lyrics.set_active(active, force_scroll);
    }
}
