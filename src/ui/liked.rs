//! 收藏的原始顺序、会话隔离、全量请求和红心变更同步。
use super::{PageRequest, Ui, clear};
use crate::{
    api::Error,
    catalog::{self, Content, Page, Track},
    settings::LikedSort,
};
use adw::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tokio::task::AbortHandle;

struct Snapshot {
    epoch: u64,
    tracks: Vec<Track>,
}

pub(super) struct LikedState {
    sort: Cell<LikedSort>,
    snapshot: RefCell<Option<Snapshot>>,
    task: RefCell<Option<AbortHandle>>,
}

impl LikedState {
    pub(super) fn new(sort: LikedSort) -> Self {
        Self {
            sort: Cell::new(sort),
            snapshot: Default::default(),
            task: Default::default(),
        }
    }

    pub(super) fn sort(&self) -> LikedSort {
        self.sort.get()
    }

    pub(super) fn set_sort(&self, sort: LikedSort) {
        self.sort.set(sort);
    }

    pub(super) fn cancel(&self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    pub(super) fn invalidate(&self) {
        self.cancel();
        self.snapshot.take();
    }

    fn cached(&self, epoch: u64) -> Option<Vec<Track>> {
        self.snapshot
            .borrow()
            .as_ref()
            .filter(|s| s.epoch == epoch)
            .map(|s| s.tracks.clone())
    }

    // 只保存完整、未经排序的服务端结果。排序只作用于展示副本。
    pub(super) fn prepare(&self, epoch: u64, content: &mut Content) {
        self.task.take();
        self.snapshot.replace(
            (content.next.is_none() && !content.partial).then(|| Snapshot {
                epoch,
                tracks: content.tracks.clone(),
            }),
        );
        catalog::sort_liked_tracks(&mut content.tracks, self.sort());
    }

    fn edit(&self, epoch: u64, track: &Track, liked: bool) -> bool {
        let mut current = self.snapshot.borrow_mut();
        let Some(snapshot) = current.as_mut().filter(|s| s.epoch == epoch) else {
            return false;
        };
        if liked {
            if !snapshot.tracks.iter().any(|t| t.mid == track.mid) {
                snapshot.tracks.insert(0, track.clone());
            }
        } else {
            snapshot.tracks.retain(|t| t.mid != track.mid);
        }
        true
    }
}

impl Drop for LikedState {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Ui {
    /// 默认排序没有完整快照时走普通分页。
    pub(super) fn request_liked(self: &Rc<Self>) -> Option<PageRequest> {
        if let Some(tracks) = self.liked.cached(self.account_epoch()) {
            return Some(Box::pin(std::future::ready(Ok(Content {
                tracks,
                ..Default::default()
            }))));
        }
        if self.liked.sort() == LikedSort::Default {
            return None;
        }
        self.liked.cancel();
        let api = self.api.clone();
        let credential = self.credential();
        let (progress, mut counts) = tokio::sync::watch::channel(0);
        let task = self.runtime.spawn(async move {
            catalog::load_all_liked(&api, credential.as_ref(), progress).await
        });
        self.liked.task.replace(Some(task.abort_handle()));
        let weak = Rc::downgrade(self);
        let request = self.view_request.get();
        Some(Box::pin(async move {
            while counts.changed().await.is_ok() {
                let Some(ui) = weak.upgrade().filter(|ui| ui.view_request.get() == request) else {
                    break;
                };
                ui.loading_label.set_text(&format!(
                    "正在加载收藏，已读取 {} 首…",
                    *counts.borrow_and_update()
                ));
            }
            task.await
                .unwrap_or_else(|_| Err(Error::new("收藏加载已中断")))
        }))
    }

    pub(super) fn apply_liked_sort(self: &Rc<Self>) {
        let Some(mut tracks) = self.liked.cached(self.account_epoch()) else {
            self.reload();
            return;
        };
        catalog::sort_liked_tracks(&mut tracks, self.liked.sort());
        self.view_request.set(self.view_request.get() + 1);
        self.track_list.take();
        self.loading_more.set(false);
        clear(&self.footer);
        self.footer.set_visible(false);
        self.scroll.set_child(None::<&gtk::Widget>);
        self.scroll.vadjustment().set_value(0.0);
        self.render_content(
            &Page::Liked,
            Content {
                tracks,
                ..Default::default()
            },
        );
    }

    pub fn sync_liked_page_track(self: &Rc<Self>, track: &Track, liked: bool) {
        self.invalidate_queue_scan(None);
        let has_snapshot = self.liked.edit(self.account_epoch(), track, liked);
        let (page, cursor) = self.location.borrow().clone();
        if page != Page::Liked {
            return;
        }
        if !liked {
            self.remove_visible_track(&track.mid, false);
        } else if self.liked.sort() != LikedSort::Default && has_snapshot {
            self.apply_liked_sort();
        } else if cursor == 0 {
            self.prepend_visible_track(track);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> Content {
        Content {
            tracks: crate::benchmarks::library(3)
                .iter()
                .map(|t| t.to_track())
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn liked_snapshot_preserves_original_order_and_isolates_accounts() {
        let state = LikedState::new(LikedSort::Oldest);
        let mut page = content();
        let newest = page.tracks[0].clone();
        let oldest = page.tracks[2].clone();
        state.prepare(1, &mut page);
        assert_eq!(page.tracks[0].mid, oldest.mid);
        assert_eq!(state.cached(1).unwrap()[0].mid, newest.mid);
        assert!(state.cached(2).is_none());
        assert!(!state.edit(2, &newest, false));
        assert_eq!(state.cached(1).unwrap().len(), 3);
        assert!(state.edit(1, &oldest, false));
        assert_eq!(state.cached(1).unwrap().len(), 2);
        assert!(state.edit(1, &oldest, true));
        assert!(state.edit(1, &oldest, true));
        state.set_sort(LikedSort::Default);
        let updated = state.cached(1).unwrap();
        assert_eq!(updated.len(), 3);
        assert_eq!(updated[0].mid, oldest.mid);
        state.invalidate();
        assert!(state.cached(1).is_none());
    }

    #[test]
    fn partial_and_paged_results_cannot_be_reused_as_complete_snapshots() {
        let state = LikedState::new(LikedSort::Default);
        for (next, partial) in [(Some(40), false), (None, true)] {
            state.prepare(1, &mut content());
            assert!(state.cached(1).is_some());
            let mut page = Content {
                next,
                partial,
                ..content()
            };
            state.prepare(1, &mut page);
            assert!(state.cached(1).is_none());
        }
    }

    #[test]
    fn cancelling_load_keeps_snapshot_but_invalidation_clears_it() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let state = LikedState::new(LikedSort::Artist);
        state.prepare(1, &mut content());
        let task = rt.spawn(std::future::pending::<()>());
        state.task.replace(Some(task.abort_handle()));
        state.cancel();
        assert!(rt.block_on(task).unwrap_err().is_cancelled());
        assert!(state.cached(1).is_some());
        state.invalidate();
        assert!(state.cached(1).is_none());
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn liked_view_tracks_edits_sort_and_account_reset() {
        use gtk::{gio, glib};
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
        ui.location.replace((Page::Liked, 0));
        ui.liked.set_sort(LikedSort::Oldest);
        let page = content();
        let first = page.tracks[0].clone();
        let last = page.tracks[2].clone();
        let visible = || {
            let list = ui.track_list.borrow();
            list.as_ref()
                .unwrap()
                .model
                .iter::<glib::BoxedAnyObject>()
                .map(|row| row.unwrap().borrow::<Track>().mid.clone())
                .collect::<Vec<_>>()
        };
        ui.render(&Page::Liked, page);
        assert_eq!(visible()[0], last.mid);
        ui.sync_liked_page_track(&last, false);
        assert_eq!(visible().len(), 2);
        ui.sync_liked_page_track(&last, true);
        assert_eq!(visible()[2], last.mid);
        ui.liked.set_sort(LikedSort::Default);
        ui.apply_liked_sort();
        assert_eq!(visible()[0], last.mid);
        assert_eq!(visible()[1], first.mid);
        let epoch = ui.account_epoch();
        ui.set_account(None);
        assert!(ui.liked.cached(epoch).is_none());
        assert!(ui.track_list.borrow().is_none());
        ui.window.destroy();
    }
}
