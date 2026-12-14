//! 管理歌单的新建、重命名、删除、收藏，以及将歌曲添加到歌单或从中移除。

use super::{Ui, clear_list, column, icon_button, label, popover_action_button};
use crate::api::{PlaylistRelation, validate_playlist_name};
use crate::catalog::{Page, Track};
use adw::prelude::*;
use gtk::glib;
use std::cell::Cell;
use std::rc::Rc;

impl Ui {
    pub(super) fn sync_sidebar_selection(&self, page: &Page) {
        if let Some(index) = self.sidebar_pages.iter().position(|target| target == page) {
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
                    if let Some(view) = ui.track_list.borrow_mut().as_mut()
                        && let Page::Playlist {
                            id: view_id,
                            dir_id: view_dir,
                            ..
                        } = &mut view.page
                        && *view_id == id
                        && view_dir.is_none()
                    {
                        *view_dir = Some(dir_id);
                    }
                    ui.append_owned_playlist_tools(id, dir_id);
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

    pub fn show_create_playlist_dialog(self: &Rc<Self>, initial_track: Option<Track>) {
        let Some(credential) = self.credential() else {
            self.report("请先登录 QQ 音乐");
            return;
        };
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
                    let cred = credential.clone();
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

    fn show_rename_playlist_dialog(self: &Rc<Self>, dir_id: u64, current_name: String) {
        let Some(credential) = self.credential() else {
            self.report("请先登录 QQ 音乐");
            return;
        };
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
                    let cred = credential.clone();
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
        for (page, _) in self.history.borrow_mut().iter_mut() {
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

    fn confirm_delete_playlist(self: &Rc<Self>, id: String, dir_id: u64, name: String) {
        let Some(credential) = self.credential() else {
            self.report("请先登录 QQ 音乐");
            return;
        };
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
                    let cred = credential.clone();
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
                                    history.retain(|(page, _)| {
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

    pub fn add_current_track_to_playlist(self: &Rc<Self>) {
        if let Some(track) = self.player.track() {
            self.show_add_to_playlist_dialog(track);
        }
    }

    pub fn show_add_to_playlist_dialog(self: &Rc<Self>, track: Track) {
        if self.credential().is_none() {
            self.report("请先登录 QQ 音乐");
            return;
        }

        let dialog = adw::Dialog::builder()
            .title("添加到歌单")
            .follows_content_size(true)
            .build();

        let create_btn = icon_button("list-add-symbolic", "新建歌单并添加");
        let refresh_btn = icon_button("view-refresh-symbolic", "刷新歌单列表");
        let header = adw::HeaderBar::new();
        header.pack_start(&create_btn);
        header.pack_end(&refresh_btn);

        let track_meta = column(2);
        track_meta.add_css_class("playlist-picker-header");
        let track_title = label(&track.title, "heading");
        track_meta.append(&track_title);
        if !track.artist.is_empty() {
            let track_artist = label(&track.artist, "caption");
            track_artist.add_css_class("dim-label");
            track_meta.append(&track_artist);
        }

        let create_track = track.clone();
        create_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[weak]
            dialog,
            move |_| {
                dialog.close();
                ui.show_create_playlist_dialog(Some(create_track.clone()));
            }
        ));

        let spinner = gtk::Spinner::new();
        spinner.set_size_request(28, 28);
        let loading_label = label("正在加载歌单…", "dim-label");
        loading_label.set_halign(gtk::Align::Center);
        let loading_box = column(10);
        loading_box.add_css_class("playlist-picker-state");
        loading_box.set_halign(gtk::Align::Center);
        loading_box.set_valign(gtk::Align::Center);
        loading_box.append(&spinner);
        loading_box.append(&loading_label);

        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_valign(gtk::Align::Start);
        list.set_hexpand(true);
        let list_wrap = column(0);
        list_wrap.add_css_class("playlist-picker-list-wrap");
        list_wrap.append(&list);
        let list_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(340)
            .hexpand(true)
            .child(&list_wrap)
            .build();

        let empty_status = adw::StatusPage::builder()
            .icon_name("folder-music-symbolic")
            .title("还没有自建歌单")
            .description("点击左上角「+」即可新建歌单并添加当前歌曲。")
            .build();
        empty_status.add_css_class("compact");
        empty_status.add_css_class("playlist-picker-state");

        let error_status = adw::StatusPage::builder()
            .icon_name("network-error-symbolic")
            .title("无法加载歌单")
            .build();
        error_status.add_css_class("compact");
        error_status.add_css_class("playlist-picker-state");

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(150)
            .hhomogeneous(false)
            .vhomogeneous(false)
            .build();
        stack.add_named(&loading_box, Some("loading"));
        stack.add_named(&list_scroll, Some("list"));
        stack.add_named(&empty_status, Some("empty"));
        stack.add_named(&error_status, Some("error"));

        let body = column(8);
        body.add_css_class("playlist-picker-body");
        body.append(&track_meta);
        body.append(&stack);

        let clamp = adw::Clamp::builder()
            .maximum_size(420)
            .tightening_threshold(360)
            .width_request(360)
            .child(&body)
            .build();

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&clamp));
        dialog.set_child(Some(&toolbar));

        let generation = Rc::new(Cell::new(0u64));
        let trigger_load: Rc<dyn Fn(bool)> = {
            let ui_weak = Rc::downgrade(self);
            let track_for_rows = track.clone();
            let dialog_weak = dialog.downgrade();
            let stack_weak = stack.downgrade();
            let list_weak = list.downgrade();
            let spinner_weak = spinner.downgrade();
            let refresh_weak = refresh_btn.downgrade();
            let error_weak = error_status.downgrade();
            let load_gen = generation.clone();

            Rc::new(move |force_refresh: bool| {
                let (
                    Some(ui),
                    Some(dialog),
                    Some(stack),
                    Some(list),
                    Some(spinner),
                    Some(refresh_btn),
                    Some(error_status),
                ) = (
                    ui_weak.upgrade(),
                    dialog_weak.upgrade(),
                    stack_weak.upgrade(),
                    list_weak.upgrade(),
                    spinner_weak.upgrade(),
                    refresh_weak.upgrade(),
                    error_weak.upgrade(),
                )
                else {
                    return;
                };
                let Some(credential) = ui.credential() else {
                    dialog.close();
                    ui.report("请先登录 QQ 音乐");
                    return;
                };
                let next_gen = load_gen.get() + 1;
                load_gen.set(next_gen);
                let account_epoch = ui.account_epoch();
                refresh_btn.set_sensitive(false);
                spinner.set_spinning(true);
                stack.set_visible_child_name("loading");

                let api = ui.api.clone();
                let task =
                    ui.run_request(
                        async move { api.owned_playlists(&credential, force_refresh).await },
                    );
                let ui_weak = Rc::downgrade(&ui);
                let track_for_rows = track_for_rows.clone();
                let dialog_weak = dialog.downgrade();
                let stack_weak = stack.downgrade();
                let list_weak = list.downgrade();
                let spinner_weak = spinner.downgrade();
                let refresh_weak = refresh_btn.downgrade();
                let error_weak = error_status.downgrade();
                let load_gen = load_gen.clone();

                glib::spawn_future_local(async move {
                    let result = task.await;
                    let (
                        Some(ui),
                        Some(dialog),
                        Some(stack),
                        Some(list),
                        Some(spinner),
                        Some(refresh_btn),
                        Some(error_status),
                    ) = (
                        ui_weak.upgrade(),
                        dialog_weak.upgrade(),
                        stack_weak.upgrade(),
                        list_weak.upgrade(),
                        spinner_weak.upgrade(),
                        refresh_weak.upgrade(),
                        error_weak.upgrade(),
                    )
                    else {
                        return;
                    };
                    if load_gen.get() != next_gen || ui.account_epoch() != account_epoch {
                        return;
                    }
                    spinner.set_spinning(false);
                    refresh_btn.set_sensitive(true);
                    match result {
                        Ok(playlists) if playlists.is_empty() => {
                            clear_list(&list);
                            stack.set_visible_child_name("empty");
                        }
                        Ok(playlists) => {
                            clear_list(&list);
                            for playlist in playlists {
                                let row = adw::ActionRow::builder()
                                    .title(&playlist.name)
                                    .subtitle(format!("{} 首歌曲", playlist.track_count))
                                    .use_markup(false)
                                    .activatable(true)
                                    .build();
                                let add_icon = gtk::Image::from_icon_name("list-add-symbolic");
                                add_icon.add_css_class("dim-label");
                                row.add_suffix(&add_icon);

                                let target_track = track_for_rows.clone();
                                row.connect_activated(glib::clone!(
                                    #[weak]
                                    ui,
                                    #[weak]
                                    dialog,
                                    #[weak]
                                    list,
                                    move |_| {
                                        let Some(credential) = ui.credential() else {
                                            dialog.close();
                                            ui.report("请先登录 QQ 音乐");
                                            return;
                                        };
                                        list.set_sensitive(false);
                                        let account_epoch = ui.account_epoch();
                                        let api = ui.api.clone();
                                        let dir_id = playlist.dir_id;
                                        let tid = playlist.tid;
                                        let playlist_name = playlist.name.clone();
                                        let mid = target_track.mid.clone();
                                        let id = target_track.id;
                                        let song_type = target_track.song_type;
                                        let task = ui.run_request(async move {
                                            api.update_playlist_track(
                                                dir_id,
                                                tid,
                                                &mid,
                                                id,
                                                song_type,
                                                true,
                                                &credential,
                                            )
                                            .await
                                        });
                                        let ui_weak = Rc::downgrade(&ui);
                                        let dialog_weak = dialog.downgrade();
                                        let list_weak = list.downgrade();
                                        glib::spawn_future_local(async move {
                                            let result = task.await;
                                            let Some(ui) = ui_weak.upgrade() else { return };
                                            if ui.account_epoch() != account_epoch {
                                                return;
                                            }
                                            match result {
                                                Ok(()) => {
                                                    if let Some(dialog) = dialog_weak.upgrade() {
                                                        dialog.close();
                                                    }
                                                    ui.report(&format!(
                                                        "已添加到「{playlist_name}」"
                                                    ));
                                                    let viewing_target = matches!(
                                                        &ui.location.borrow().0,
                                                        Page::Playlist { dir_id: Some(cur), .. }
                                                            if *cur == dir_id
                                                    );
                                                    if viewing_target {
                                                        ui.reload();
                                                    }
                                                }
                                                Err(error) => {
                                                    if ui.expire_account(&error, account_epoch) {
                                                        if let Some(dialog) = dialog_weak.upgrade()
                                                        {
                                                            dialog.close();
                                                        }
                                                        return;
                                                    }
                                                    if let Some(list) = list_weak.upgrade() {
                                                        list.set_sensitive(true);
                                                    }
                                                    ui.report(&error.message);
                                                }
                                            }
                                        });
                                    }
                                ));
                                list.append(&row);
                            }
                            stack.set_visible_child_name("list");
                        }
                        Err(error) => {
                            if ui.expire_account(&error, account_epoch) {
                                dialog.close();
                                return;
                            }
                            error_status.set_description(Some(&error.message));
                            stack.set_visible_child_name("error");
                        }
                    }
                });
            })
        };

        let reload_fn = trigger_load.clone();
        refresh_btn.connect_clicked(move |_| {
            reload_fn(true);
        });

        trigger_load(false);
        dialog.present(Some(&self.window));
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
        let became_empty = {
            let mut slot = self.track_list.borrow_mut();
            let Some(view) = slot.as_mut().filter(
                |v| matches!(v.page, Page::Playlist { dir_id: Some(d), .. } if d == dir_id),
            ) else {
                return;
            };
            let Some(pos) = view.rows.iter().position(|(row_mid, _, _)| row_mid == mid) else {
                return;
            };
            let (_, row, _) = view.rows.remove(pos);
            view.tracks.borrow_mut().remove(pos);
            view.list.remove(&row);
            for (i, (_, _, num_label)) in view.rows.iter().enumerate() {
                num_label.set_text(&format!("{:02}", i + 1));
            }
            view.rows.is_empty()
        };
        if became_empty && self.next_cursor.get().is_none() {
            self.track_list.replace(None);
            self.show_status(
                "folder-music-symbolic",
                "歌单暂无歌曲",
                "可以在播放面板中将歌曲添加到此歌单。",
                None::<&gtk::Widget>,
            );
        }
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
