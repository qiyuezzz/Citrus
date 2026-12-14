//! 管理播放队列的后续加载。离开原页面后，播放队列仍可独立获取下一页。

use super::{QUEUE_PREFETCH_THRESHOLD, QueueFeed, Ui};
use crate::catalog::Page;
use gtk::glib;
use std::rc::Rc;

impl QueueFeed {
    /// 只处理当前队列的结果。返回值表示是否需要续播，空页也会消耗本次等待标记。
    fn finish_page(&mut self, queue_id: u64, next: Option<u64>, added_tracks: bool) -> bool {
        if self.queue_id != queue_id {
            return false;
        }
        self.next_cursor = next;
        self.loading = false;
        std::mem::take(&mut self.advance_when_loaded) && added_tracks
    }

    fn fail_page(&mut self, queue_id: u64) {
        // 保留失败页的游标，便于下次从同一位置重试。
        self.finish_page(queue_id, self.next_cursor, false);
    }
}

impl Ui {
    pub(super) fn finish_queue_page(
        self: &Rc<Self>,
        queue_id: u64,
        next: Option<u64>,
        added_tracks: bool,
    ) {
        let advance = self
            .queue_feed
            .borrow_mut()
            .as_mut()
            .is_some_and(|feed| feed.finish_page(queue_id, next, added_tracks));
        // 续播可能再次触发预取，调用前先释放对队列状态的可变借用。
        if advance {
            self.advance_from_ended();
        }
    }

    pub(super) fn fail_queue_page(&self, queue_id: u64) {
        if let Some(feed) = self.queue_feed.borrow_mut().as_mut() {
            feed.fail_page(queue_id);
        }
    }

    pub fn clear_queue_feed(&self) {
        self.queue_feed.replace(None);
        self.queue_scan.replace(None);
    }

    fn active_view_owns_queue(&self, queue_id: u64) -> bool {
        self.track_list
            .borrow()
            .as_ref()
            .and_then(|v| v.queue_id.get())
            == Some(queue_id)
    }

    pub fn maybe_prefetch_queue(self: &Rc<Self>, advance_when_loaded: bool) {
        enum Action {
            None,
            LoadMore,
            Background(u64, Page, u64),
        }

        let current_qid = self.player.current_queue_id();
        let remaining = self.player.remaining_tracks_ahead();
        let owns_active_view = self.active_view_owns_queue(current_qid);

        // 先在借用期间确定加载方式，再释放借用并发起请求。前台翻页会再次访问队列状态。
        let action = {
            let mut slot = self.queue_feed.borrow_mut();
            let Some(feed) = slot.as_mut() else {
                return;
            };
            if feed.queue_id != current_qid {
                *slot = None;
                return;
            }
            if advance_when_loaded {
                feed.advance_when_loaded = true;
            }
            if !advance_when_loaded && remaining > QUEUE_PREFETCH_THRESHOLD {
                Action::None
            } else if owns_active_view {
                if self.next_cursor.get().is_none() || self.loading_more.get() {
                    if self.next_cursor.get().is_none() {
                        feed.advance_when_loaded = false;
                    }
                    Action::None
                } else {
                    feed.loading = true;
                    Action::LoadMore
                }
            } else if feed.loading {
                Action::None
            } else if let Some(cursor) = feed.next_cursor {
                feed.loading = true;
                Action::Background(current_qid, feed.page.clone(), cursor)
            } else {
                feed.advance_when_loaded = false;
                Action::None
            }
        };

        match action {
            Action::None => {}
            Action::LoadMore => self.load_more(),
            Action::Background(qid, page, cursor) => {
                self.prefetch_queue_background(qid, page, cursor);
            }
        }
    }

    fn prefetch_queue_background(self: &Rc<Self>, queue_id: u64, page: Page, cursor: u64) {
        let account_epoch = self.account_epoch();
        let task = self.request_page(page, cursor);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            if !ui.player.is_queue(queue_id) {
                return;
            }
            match result {
                Ok(content) => {
                    let added_tracks = !content.tracks.is_empty();
                    if added_tracks {
                        ui.player.append_queue_tracks(queue_id, &content.tracks);
                    }
                    ui.finish_queue_page(queue_id, content.next, added_tracks);
                }
                Err(error) => {
                    ui.fail_queue_page(queue_id);
                    ui.expire_account(&error, account_epoch);
                }
            }
        });
    }

    // 普通歌单的队列是播放时的快照。编辑后重新扫描未完成的预取，保留已排好的歌曲。
    pub(super) fn invalidate_queue_scan(&self, dir: Option<u64>) {
        if let Some((page, dirty)) = self.queue_scan.borrow().as_ref()
            && matches_source(page, dir)
        {
            dirty.set(true);
        }
    }

    pub(super) fn continue_queue_load(
        self: &Rc<Self>,
        page: Page,
        mut cursor: u64,
        queue_id: u64,
        mut remaining_pages: usize,
    ) {
        let dirty = Rc::new(std::cell::Cell::new(false));
        self.queue_scan.replace(Some((page.clone(), dirty.clone())));
        let epoch = self.account_epoch();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let mut seen = None;
            while remaining_pages > 0 {
                let Some(ui) = weak.upgrade() else { return };
                if !ui.player.is_queue(queue_id) || ui.account_epoch() != epoch {
                    return;
                }
                let task = ui.request_page(page.clone(), cursor);
                drop(ui);
                let result = task.await;
                let Some(ui) = weak.upgrade() else { return };
                if !ui.player.is_queue(queue_id) || ui.account_epoch() != epoch {
                    return;
                }
                if dirty.replace(false) {
                    cursor = 0;
                    remaining_pages = super::MAX_AUTO_PAGES;
                    seen = Some(ui.player.queued_mids());
                    continue;
                }
                let Ok(mut content) = result else { break };
                if let Some(mids) = &mut seen {
                    content.tracks.retain(|t| mids.insert(t.mid.clone()));
                }
                ui.player.append_queue_tracks(queue_id, &content.tracks);
                let Some(next) = content.next else { break };
                cursor = next;
                remaining_pages -= 1;
            }
            if let Some(ui) = weak.upgrade()
                && ui.player.is_queue(queue_id)
            {
                ui.queue_scan.replace(None);
            }
        });
    }
}

fn matches_source(page: &Page, dir: Option<u64>) -> bool {
    match page {
        Page::Liked => dir.is_none(),
        Page::Playlist { dir_id, .. } => dir.is_some() && *dir_id == dir,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_only_invalidate_the_matching_source() {
        let page = Page::Playlist {
            id: "1".into(),
            name: String::new(),
            dir_id: Some(3),
        };
        assert!(matches_source(&page, Some(3)));
        assert!(!matches_source(&page, Some(4)));
        assert!(!matches_source(&page, None));
        assert!(matches_source(&Page::Liked, None));
        assert!(!matches_source(&Page::Guess, None));
    }

    fn waiting_feed() -> QueueFeed {
        QueueFeed {
            queue_id: 7,
            page: Page::Guess,
            next_cursor: Some(30),
            loading: true,
            advance_when_loaded: true,
        }
    }

    #[test]
    fn stale_results_leave_current_feed_untouched() {
        let mut feed = waiting_feed();
        assert!(!feed.finish_page(6, None, true));
        feed.fail_page(6);
        assert_eq!(feed.next_cursor, Some(30));
        assert!(feed.loading && feed.advance_when_loaded);
    }

    #[test]
    fn advances_once_only_if_more_tracks_arrive() {
        let mut feed = waiting_feed();
        assert!(feed.finish_page(7, Some(60), true));
        assert_eq!(feed.next_cursor, Some(60));
        assert!(!feed.loading);
        assert!(!feed.finish_page(7, None, true));
        let mut empty = waiting_feed();
        assert!(!empty.finish_page(7, None, false));
        assert_eq!(empty.next_cursor, None);
        assert!(!empty.loading && !empty.advance_when_loaded);
    }

    #[test]
    fn failure_preserves_cursor_for_retry() {
        let mut feed = waiting_feed();
        feed.fail_page(7);
        assert_eq!(feed.next_cursor, Some(30));
        assert!(!feed.loading && !feed.advance_when_loaded);
    }
}
