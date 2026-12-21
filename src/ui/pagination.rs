//! 追加当前页面的卡片与歌曲，协调视口补满、自动翻页和播放队列更新。

use super::{Ui, clear};
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

fn shifted_offset(cursor: Option<u64>, inserted: bool) -> Option<u64> {
    cursor.map(|n| {
        if inserted {
            n.saturating_add(1)
        } else {
            n.saturating_sub(1)
        }
    })
}

fn should_fill_viewport(upper: f64, page_size: f64, loaded_pages: usize) -> bool {
    upper > 0.0 && upper <= page_size + 120.0 && loaded_pages < super::MAX_AUTO_PAGES
}

impl Ui {
    // 仅用于按 song_begin 分页的列表。游标包含被过滤的歌曲，不能用可见行数代替。
    pub(super) fn adjust_offset(self: &Rc<Self>, inserted: bool) {
        self.next_cursor
            .set(shifted_offset(self.next_cursor.get(), inserted));
        if self.loading_more.get() {
            self.retry_after_edit();
        } else if !inserted {
            self.schedule_fill_viewport(self.view_request.get());
        }
    }

    pub(super) fn retry_after_edit(self: &Rc<Self>) {
        self.loading_more.set(false);
        self.view_request.set(self.view_request.get() + 1);
        self.load_more();
    }

    pub(super) fn schedule_fill_viewport(self: &Rc<Self>, expected_request: u64) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if ui.view_request.get() != expected_request
                || ui.next_cursor.get().is_none()
                || ui.loading_more.get()
            {
                return;
            }
            let adj = ui.scroll.vadjustment();
            if should_fill_viewport(adj.upper(), adj.page_size(), ui.loaded_pages.get()) {
                ui.load_more();
            }
        });
    }

    pub(super) fn load_more(self: &Rc<Self>) {
        let Some(cursor) = self.next_cursor.get() else {
            return;
        };
        if self.loading_more.get() {
            return;
        }
        let page = self.location.borrow().0.clone();
        let request = self.view_request.get();
        let account_epoch = self.account_epoch();
        let queue_id = self
            .track_list
            .borrow()
            .as_ref()
            .and_then(|v| v.queue_id.get());

        self.loading_more.set(true);
        if let Some(qid) = queue_id
            && let Some(feed) = self.queue_feed.borrow_mut().as_mut()
            && feed.queue_id == qid
        {
            feed.loading = true;
        }
        self.busy(true, true);
        clear(&self.footer);
        self.footer.set_visible(false);

        let task = self.request_page(page.clone(), cursor);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            // 用户已经离开原页面，不能改动新页面的列表或加载状态。
            // 原页面创建的队列可能仍在播放，匹配队列编号后继续补充曲目。
            if ui.view_request.get() != request {
                let target_qid = queue_id.or_else(|| {
                    ui.queue_feed
                        .borrow()
                        .as_ref()
                        .filter(|f| f.page == page && ui.player.is_queue(f.queue_id))
                        .map(|f| f.queue_id)
                });
                match result {
                    Ok(content) => {
                        if page.is_continuous_feed()
                            && let Some(qid) = target_qid
                            && ui.player.is_queue(qid)
                        {
                            ui.player.append_queue_tracks(qid, &content.tracks);
                            ui.finish_queue_page(qid, content.next, !content.tracks.is_empty());
                        }
                    }
                    Err(_) => {
                        if let Some(qid) = target_qid {
                            ui.fail_queue_page(qid);
                        }
                    }
                }
                return;
            }

            ui.loading_more.set(false);
            ui.busy(false, true);
            let active_qid = ui
                .track_list
                .borrow()
                .as_ref()
                .and_then(|v| v.queue_id.get())
                .or(queue_id);
            match result {
                Ok(content) => {
                    clear(&ui.footer);
                    ui.footer.set_visible(false);
                    ui.next_cursor.set(content.next);
                    ui.loaded_pages.set(ui.loaded_pages.get() + 1);
                    if content.partial {
                        ui.banner.set_revealed(true);
                    }
                    let added_tracks = !content.tracks.is_empty();
                    let added_cards = !content.cards.is_empty();
                    if let Some(qid) = active_qid
                        && added_tracks
                    {
                        ui.player.append_queue_tracks(qid, &content.tracks);
                    }
                    if added_cards
                        && let Some(grid) = ui
                            .card_grid
                            .borrow()
                            .as_ref()
                            .and_then(|m| m.downcast_ref::<gtk::gio::ListStore>())
                    {
                        super::lists::append_cards(grid, content.cards);
                    }
                    if added_tracks {
                        let model =
                            ui.track_list.borrow().as_ref().and_then(|v| {
                                v.model.clone().downcast::<gtk::gio::ListStore>().ok()
                            });
                        if let Some(model) = model {
                            super::lists::append_tracks(&model, content.tracks);
                        } else {
                            ui.tracks(content.tracks);
                        }
                    }
                    if let Some(qid) = active_qid {
                        ui.finish_queue_page(qid, content.next, added_tracks);
                    }
                    if content.next.is_some() && (added_tracks || added_cards) {
                        ui.schedule_fill_viewport(request);
                    }
                }
                Err(error) => {
                    if let Some(qid) = active_qid {
                        ui.fail_queue_page(qid);
                    }
                    if !ui.expire_account(&error, account_epoch) {
                        let retry = gtk::Button::with_label("加载更多");
                        retry.add_css_class("pill");
                        retry.connect_clicked(glib::clone!(
                            #[weak]
                            ui,
                            move |_| {
                                ui.load_more();
                            }
                        ));
                        ui.footer.append(&retry);
                        ui.footer.set_visible(true);
                    }
                }
            }
        });
    }
}

#[test]
fn edits_shift_offsets_without_reopening_finished_pages() {
    assert_eq!(shifted_offset(Some(40), false), Some(39));
    assert_eq!(shifted_offset(Some(40), true), Some(41));
    assert_eq!(shifted_offset(None, true), None);
    assert_eq!(shifted_offset(Some(0), false), Some(0));
}

#[test]
fn should_fill_viewport_guards_zero_height_and_page_cap() {
    assert!(!should_fill_viewport(0.0, 0.0, 1));
    assert!(should_fill_viewport(500.0, 600.0, 1));
    assert!(should_fill_viewport(720.0, 600.0, 1));
    assert!(!should_fill_viewport(721.0, 600.0, 1));
    assert!(!should_fill_viewport(500.0, 600.0, super::MAX_AUTO_PAGES));
}
