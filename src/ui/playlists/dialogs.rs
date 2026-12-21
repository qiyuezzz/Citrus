//! 新建、重命名和删除歌单的确认流程。

use crate::{
    api::validate_playlist_name,
    catalog::{Page, Track},
    ui::Ui,
};
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

impl Ui {
    pub fn show_create_playlist_dialog(self: &Rc<Self>, initial_track: Option<Track>) {
        if self.credential().is_none() {
            self.report("请先登录 QQ 音乐");
            return;
        }
        let body = if initial_track.is_some() {
            "输入歌单名称，创建后将自动添加当前歌曲。"
        } else {
            "输入新歌单的名称。"
        };
        let dialog = adw::AlertDialog::new(Some("新建歌单"), Some(body));
        let entry = gtk::Entry::builder()
            .placeholder_text("歌单名称")
            .max_length(60)
            .activates_default(true)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_responses(&[("cancel", "取消"), ("create", "创建")]);
        dialog.set_default_response(Some("create"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("create", false);

        entry.connect_changed(glib::clone!(
            #[weak]
            dialog,
            move |input| {
                let valid = validate_playlist_name(&input.text()).is_ok();
                dialog.set_response_enabled("create", valid);
            }
        ));

        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = ui)]
                self,
                #[weak]
                entry,
                move |_, response| {
                    if response != "create" {
                        return;
                    }
                    let name = match validate_playlist_name(&entry.text()) {
                        Ok(name) => name,
                        Err(err) => {
                            ui.report(&err.message);
                            return;
                        }
                    };
                    let Some(cred) = ui.credential() else {
                        ui.report("请先登录 QQ 音乐");
                        return;
                    };
                    let account_epoch = ui.account_epoch();
                    let api = ui.api.clone();
                    let track_to_add = initial_track.clone();
                    let task = ui.run_request(async move {
                        let created = api.create_playlist(&name, &cred).await?;
                        if let Some(track) = track_to_add {
                            let Some(playlist) = created.as_ref() else {
                                return Ok((name, true, false));
                            };
                            api.update_playlist_track(
                                playlist.dir_id,
                                playlist.tid,
                                &track.mid,
                                track.id,
                                track.song_type,
                                true,
                                &cred,
                            )
                            .await?;
                            return Ok((playlist.name.clone(), true, true));
                        }
                        Ok((created.map_or(name, |p| p.name), false, false))
                    });
                    let weak = Rc::downgrade(&ui);
                    glib::spawn_future_local(async move {
                        let result = task.await;
                        let Some(ui) = weak.upgrade() else { return };
                        if ui.account_epoch() != account_epoch {
                            return;
                        }
                        match result {
                            Ok((playlist_name, had_track, added)) => {
                                ui.refresh_sidebar_playlists(false);
                                if had_track && !added {
                                    ui.report(&format!(
                                        "已创建歌单「{playlist_name}」，请刷新后手动添加歌曲"
                                    ));
                                } else if had_track {
                                    ui.report(&format!("已创建歌单「{playlist_name}」并添加歌曲"));
                                } else {
                                    ui.report(&format!("已创建歌单「{playlist_name}」"));
                                }
                            }
                            Err(error) => {
                                if !ui.expire_account(&error, account_epoch) {
                                    ui.report(&error.message);
                                }
                            }
                        }
                    });
                }
            ),
        );

        dialog.present(Some(&self.window));
        entry.grab_focus();
    }

    pub(super) fn show_rename_playlist_dialog(self: &Rc<Self>, dir_id: u64, current_name: String) {
        if self.credential().is_none() {
            self.report("请先登录 QQ 音乐");
            return;
        }
        let dialog = adw::AlertDialog::new(Some("重命名歌单"), Some("输入新的歌单名称。"));
        let entry = gtk::Entry::builder()
            .text(&current_name)
            .placeholder_text("歌单名称")
            .max_length(60)
            .activates_default(true)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_responses(&[("cancel", "取消"), ("save", "保存")]);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("save", false);

        let original = current_name.trim().to_owned();
        entry.connect_changed(glib::clone!(
            #[weak]
            dialog,
            move |input| {
                let valid =
                    validate_playlist_name(&input.text()).is_ok_and(|trimmed| trimmed != original);
                dialog.set_response_enabled("save", valid);
            }
        ));

        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = ui)]
                self,
                #[weak]
                entry,
                move |_, response| {
                    if response != "save" {
                        return;
                    }
                    let new_name = match validate_playlist_name(&entry.text()) {
                        Ok(name) => name,
                        Err(err) => {
                            ui.report(&err.message);
                            return;
                        }
                    };
                    let Some(cred) = ui.credential() else {
                        ui.report("请先登录 QQ 音乐");
                        return;
                    };
                    let account_epoch = ui.account_epoch();
                    let api = ui.api.clone();
                    let saved_name = new_name.clone();
                    let task = ui.run_request(async move {
                        api.rename_playlist(dir_id, &new_name, &cred).await
                    });
                    let weak = Rc::downgrade(&ui);
                    glib::spawn_future_local(async move {
                        let result = task.await;
                        let Some(ui) = weak.upgrade() else { return };
                        if ui.account_epoch() != account_epoch {
                            return;
                        }
                        match result {
                            Ok(()) => {
                                ui.apply_playlist_renamed(dir_id, &saved_name);
                                ui.report(&format!("已将歌单重命名为「{saved_name}」"));
                            }
                            Err(error) => {
                                if !ui.expire_account(&error, account_epoch) {
                                    ui.report(&error.message);
                                }
                            }
                        }
                    });
                }
            ),
        );

        dialog.present(Some(&self.window));
        entry.grab_focus();
        entry.select_region(0, -1);
    }

    fn apply_playlist_renamed(self: &Rc<Self>, dir_id: u64, new_name: &str) {
        let mut renamed_current = false;
        if let Page::Playlist {
            dir_id: cur_dir,
            name,
            ..
        } = &mut self.location.borrow_mut().0
            && *cur_dir == Some(dir_id)
        {
            *name = new_name.to_owned();
            renamed_current = true;
        }
        if renamed_current {
            self.window_title.set_title(new_name);
        }
        if let Some(view) = self.track_list.borrow_mut().as_mut()
            && let Page::Playlist {
                dir_id: view_dir,
                name,
                ..
            } = &mut view.page
            && *view_dir == Some(dir_id)
        {
            *name = new_name.to_owned();
        }
        for entry in self.history.borrow_mut().iter_mut() {
            let page = &mut entry.location.0;
            if let Page::Playlist {
                dir_id: hist_dir,
                name,
                ..
            } = page
                && *hist_dir == Some(dir_id)
            {
                *name = new_name.to_owned();
            }
        }
        self.refresh_sidebar_playlists(false);
    }

    pub(super) fn confirm_delete_playlist(self: &Rc<Self>, id: String, dir_id: u64, name: String) {
        if self.credential().is_none() {
            self.report("请先登录 QQ 音乐");
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("删除歌单"),
            Some(&format!("确定要删除自建歌单「{name}」吗？此操作无法撤销。")),
        );
        dialog.add_responses(&[("cancel", "取消"), ("delete", "删除")]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);

        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, response| {
                    if response != "delete" {
                        return;
                    }
                    let Some(cred) = ui.credential() else {
                        ui.report("请先登录 QQ 音乐");
                        return;
                    };
                    let account_epoch = ui.account_epoch();
                    let api = ui.api.clone();
                    let deleted_name = name.clone();
                    let deleted_id = id.clone();
                    let task =
                        ui.run_request(async move { api.delete_playlist(dir_id, &cred).await });
                    let weak = Rc::downgrade(&ui);
                    glib::spawn_future_local(async move {
                        let result = task.await;
                        let Some(ui) = weak.upgrade() else { return };
                        if ui.account_epoch() != account_epoch {
                            return;
                        }
                        match result {
                            Ok(()) => {
                                {
                                    let mut history = ui.history.borrow_mut();
                                    history.retain(|entry| {
                                        let page = &entry.location.0;
                                        !matches!(
                                            page,
                                            Page::Playlist {
                                                id: h_id,
                                                dir_id: h_dir,
                                                ..
                                            } if *h_dir == Some(dir_id) || *h_id == deleted_id
                                        )
                                    });
                                    let has_history = !history.is_empty();
                                    ui.back.set_visible(has_history);
                                    ui.back.set_sensitive(has_history);
                                }
                                ui.refresh_sidebar_playlists(false);
                                ui.report(&format!("已删除歌单「{deleted_name}」"));
                                let on_deleted_page = matches!(
                                    &ui.location.borrow().0,
                                    Page::Playlist {
                                        id: cur_id,
                                        dir_id: cur_dir,
                                        ..
                                    } if *cur_dir == Some(dir_id) || *cur_id == deleted_id
                                );
                                if on_deleted_page {
                                    ui.open(Page::Liked, false);
                                }
                            }
                            Err(error) => {
                                if !ui.expire_account(&error, account_epoch) {
                                    ui.report(&error.message);
                                }
                            }
                        }
                    });
                }
            ),
        );

        dialog.present(Some(&self.window));
    }
}
