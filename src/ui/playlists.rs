//! 管理歌单的新建、重命名、删除、收藏，以及将歌曲添加到歌单或从中移除。

use super::{Ui, clear_list, column, icon_button, label, popover_action_button};
mod add_track;
mod dialogs;
use crate::api::PlaylistRelation;
use crate::catalog::{Page, Track};
use adw::prelude::*;
use gtk::glib;
use std::cell::Cell;
use std::rc::Rc;

impl Ui {
    pub(super) fn sync_sidebar_selection(&self, page: &Page) {
        let selected = if page.is_local() {
            self.sidebar_pages
                .iter()
                .position(|target| matches!(target, Page::Local { .. }))
        } else if page.is_music_hall()
            || matches!(
                page,
                Page::Chart(..) | Page::Category(..) | Page::Singer { .. }
            )
        {
            self.sidebar_pages
                .iter()
                .position(|target| *target == Page::Discover)
        } else {
            self.sidebar_pages.iter().position(|target| target == page)
        };
        if let Some(index) = selected {
            let row = self.sidebar_list.row_at_index(index as i32);
            self.sidebar_list.select_row(row.as_ref());
        } else {
            self.sidebar_list.unselect_all();
        }

        if let Page::Playlist { id, dir_id, .. } = page {
            let owned_index = self
                .owned_playlist_pages
                .borrow()
                .iter()
                .position(|target| {
                    matches!(
                        target,
                        Page::Playlist {
                            id: target_id,
                            dir_id: target_dir,
                            ..
                        } if (dir_id.is_some() && *target_dir == *dir_id) || target_id == id
                    )
                });
            if let Some(index) = owned_index {
                let row = self.owned_playlists_list.row_at_index(index as i32);
                self.owned_playlists_list.select_row(row.as_ref());
                self.collected_playlists_list.unselect_all();
                return;
            }
            self.owned_playlists_list.unselect_all();

            let collected_index = self.collected_playlist_pages.borrow().iter().position(
                |target| matches!(target, Page::Playlist { id: target_id, .. } if target_id == id),
            );
            if let Some(index) = collected_index {
                let row = self.collected_playlists_list.row_at_index(index as i32);
                self.collected_playlists_list.select_row(row.as_ref());
            } else {
                self.collected_playlists_list.unselect_all();
            }
        } else {
            self.owned_playlists_list.unselect_all();
            self.collected_playlists_list.unselect_all();
        }
    }

    pub(super) fn clear_sidebar_playlists(&self) {
        self.sidebar_playlist_request
            .set(self.sidebar_playlist_request.get() + 1);
        clear_list(&self.owned_playlists_list);
        self.owned_playlist_pages.borrow_mut().clear();
        self.owned_playlists_empty.set_visible(false);
        self.owned_playlists_section.set_visible(false);
        clear_list(&self.collected_playlists_list);
        self.collected_playlist_pages.borrow_mut().clear();
        self.collected_playlists_section.set_visible(false);
    }

    pub(super) fn refresh_sidebar_playlists(self: &Rc<Self>, force_refresh: bool) {
        let Some(credential) = self.credential() else {
            self.clear_sidebar_playlists();
            return;
        };
        let request = self.sidebar_playlist_request.get() + 1;
        self.sidebar_playlist_request.set(request);
        let account_epoch = self.account_epoch();
        self.owned_playlists_section.set_visible(true);

        let api = self.api.clone();
        let task = self
            .run_request(async move { api.sidebar_playlists(&credential, force_refresh).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            if ui.sidebar_playlist_request.get() != request || ui.account_epoch() != account_epoch {
                return;
            }
            match result {
                Ok((owned, collected)) => {
                    clear_list(&ui.owned_playlists_list);
                    let mut owned_pages = Vec::with_capacity(owned.len());
                    for playlist in owned {
                        ui.owned_playlists_list
                            .append(&sidebar_playlist_row(&playlist.name));
                        owned_pages.push(Page::Playlist {
                            id: playlist.id,
                            name: playlist.name,
                            dir_id: Some(playlist.dir_id),
                        });
                    }
                    ui.owned_playlists_empty.set_visible(owned_pages.is_empty());
                    ui.owned_playlists_list.set_visible(!owned_pages.is_empty());
                    ui.owned_playlist_pages.replace(owned_pages);
                    ui.owned_playlists_section.set_visible(true);

                    clear_list(&ui.collected_playlists_list);
                    let mut collected_pages = Vec::with_capacity(collected.len());
                    for playlist in collected {
                        ui.collected_playlists_list
                            .append(&sidebar_playlist_row(&playlist.name));
                        collected_pages.push(Page::Playlist {
                            id: playlist.id,
                            name: playlist.name,
                            dir_id: None,
                        });
                    }
                    ui.collected_playlists_section
                        .set_visible(!collected_pages.is_empty());
                    ui.collected_playlist_pages.replace(collected_pages);

                    let current = ui.location.borrow().0.clone();
                    ui.sync_sidebar_selection(&current);
                }
                Err(error) => {
                    let _ = ui.expire_account(&error, account_epoch);
                }
            }
        });
    }

    pub(super) fn setup_playlist_tools(
        self: &Rc<Self>,
        id: String,
        dir_id: Option<u64>,
        expected_request: u64,
    ) {
        let Some(credential) = self.credential() else {
            return;
        };
        if let Some(dir_id) = dir_id {
            self.append_owned_playlist_tools(id, dir_id);
            return;
        }

        let account_epoch = self.account_epoch();
        let api = self.api.clone();
        let playlist_id = id.clone();
        let task =
            self.run_request(async move { api.playlist_relation(&playlist_id, &credential).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            if ui.view_request.get() != expected_request || ui.account_epoch() != account_epoch {
                return;
            }
            match result {
                Ok(PlaylistRelation::Owned { dir_id }) => {
                    if let Page::Playlist {
                        id: cur_id,
                        dir_id: cur_dir,
                        ..
                    } = &mut ui.location.borrow_mut().0
                        && *cur_id == id
                        && cur_dir.is_none()
                    {
                        *cur_dir = Some(dir_id);
                    }
                    // 已经从公开歌单入口进入，切换到账号接口并重建行菜单。
                    ui.reload();
                }
                Ok(PlaylistRelation::External { collected }) => {
                    ui.append_collect_playlist_tool(id, collected);
                }
                Err(error) => {
                    let _ = ui.expire_account(&error, account_epoch);
                }
            }
        });
    }

    fn append_owned_playlist_tools(self: &Rc<Self>, id: String, dir_id: u64) {
        let menu_box = column(2);
        menu_box.add_css_class("track-action-menu");
        let popover = gtk::Popover::builder().child(&menu_box).build();

        let rename = popover_action_button("document-edit-symbolic", "重命名歌单", false);
        rename.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[weak]
            popover,
            move |_| {
                popover.popdown();
                let current_name = match &ui.location.borrow().0 {
                    Page::Playlist { name, .. } => name.clone(),
                    _ => String::new(),
                };
                ui.show_rename_playlist_dialog(dir_id, current_name);
            }
        ));

        let delete = popover_action_button("user-trash-symbolic", "删除歌单", true);
        delete.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[weak]
            popover,
            move |_| {
                popover.popdown();
                let current_name = match &ui.location.borrow().0 {
                    Page::Playlist { name, .. } => name.clone(),
                    _ => String::new(),
                };
                ui.confirm_delete_playlist(id.clone(), dir_id, current_name);
            }
        ));

        menu_box.append(&rename);
        menu_box.append(&delete);

        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("歌单操作")
            .popover(&popover)
            .build();
        menu.add_css_class("flat");
        menu.update_property(&[gtk::accessible::Property::Label("歌单操作")]);

        self.header_actions.append(&menu);
        self.header_actions.set_visible(true);
    }

    fn append_collect_playlist_tool(self: &Rc<Self>, playlist_id: String, initial_collected: bool) {
        let button = icon_button("non-starred-symbolic", "收藏歌单");
        button.add_css_class("flat");
        sync_collect_button(&button, initial_collected);

        let collected_state = Rc::new(Cell::new(initial_collected));
        button.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[weak]
            button,
            move |_| {
                let Some(credential) = ui.credential() else {
                    ui.report("请先登录 QQ 音乐");
                    return;
                };
                let target = !collected_state.get();
                button.set_sensitive(false);
                let account_epoch = ui.account_epoch();
                let api = ui.api.clone();
                let pid = playlist_id.clone();
                let playlist_name = match &ui.location.borrow().0 {
                    Page::Playlist { name, .. } => name.clone(),
                    _ => String::new(),
                };
                let task = ui.run_request(async move {
                    api.set_playlist_collected(&pid, &playlist_name, target, &credential)
                        .await
                });
                let weak = Rc::downgrade(&ui);
                let state = collected_state.clone();
                glib::spawn_future_local(async move {
                    let result = task.await;
                    let Some(ui) = weak.upgrade() else { return };
                    if ui.account_epoch() != account_epoch {
                        return;
                    }
                    button.set_sensitive(true);
                    match result {
                        Ok(()) => {
                            state.set(target);
                            sync_collect_button(&button, target);
                            ui.refresh_sidebar_playlists(false);
                            ui.report(if target {
                                "已收藏歌单"
                            } else {
                                "已取消收藏歌单"
                            });
                        }
                        Err(error) => {
                            if !ui.expire_account(&error, account_epoch) {
                                ui.report(&error.message);
                            }
                        }
                    }
                });
            }
        ));
        self.header_actions.append(&button);
        self.header_actions.set_visible(true);
    }

    pub(super) fn remove_track_from_playlist(self: &Rc<Self>, dir_id: u64, tid: i64, track: Track) {
        let Some(credential) = self.credential() else {
            self.report("请先登录 QQ 音乐");
            return;
        };
        let account_epoch = self.account_epoch();
        let api = self.api.clone();
        let mid = track.mid.clone();
        let id = track.id;
        let song_type = track.song_type;
        let track_title = track.title.clone();
        let task = self.run_request(async move {
            api.update_playlist_track(dir_id, tid, &mid, id, song_type, false, &credential)
                .await
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            if ui.account_epoch() != account_epoch {
                return;
            }
            match result {
                Ok(()) => {
                    ui.sync_owned_playlist_track_removed(dir_id, &track.mid);
                    ui.report(&format!("已从歌单移除「{track_title}」"));
                }
                Err(error) => {
                    if !ui.expire_account(&error, account_epoch) {
                        ui.report(&error.message);
                    }
                }
            }
        });
    }

    fn sync_owned_playlist_track_removed(self: &Rc<Self>, dir_id: u64, mid: &str) {
        self.invalidate_queue_scan(Some(dir_id));
        let on_playlist = matches!(
            &self.location.borrow().0,
            Page::Playlist {
                dir_id: Some(cur),
                ..
            } if *cur == dir_id
        );
        if !on_playlist {
            return;
        }
        self.remove_visible_track(mid, true);
    }
}

fn sidebar_playlist_row(name: &str) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    content.append(&gtk::Image::from_icon_name("folder-music-symbolic"));
    let text = label(name, "nav-label");
    text.set_width_chars(1);
    text.set_hexpand(true);
    content.append(&text);
    row.set_tooltip_text(Some(name));
    row.set_child(Some(&content));
    row
}

fn sync_collect_button(button: &gtk::Button, collected: bool) {
    let tip = if collected {
        button.set_icon_name("starred-symbolic");
        button.add_css_class("liked");
        "取消收藏歌单"
    } else {
        button.set_icon_name("non-starred-symbolic");
        button.remove_css_class("liked");
        "收藏歌单"
    };
    button.set_tooltip_text(Some(tip));
    button.update_property(&[gtk::accessible::Property::Label(tip)]);
}
