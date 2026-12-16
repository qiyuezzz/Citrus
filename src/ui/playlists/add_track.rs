//! 选择目标歌单，按需加载歌单列表并提交添加操作。

use crate::{
    catalog::{Page, Track},
    ui::{LoadingSpinner, Ui, clear_list, column, icon_button, label},
};
use adw::prelude::*;
use gtk::glib;
use std::{cell::Cell, rc::Rc};

impl Ui {
    pub fn add_current_track_to_playlist(self: &Rc<Self>) {
        if let Some(track) = self.player.track() {
            self.show_add_to_playlist_dialog(track);
        }
    }

    pub fn show_add_to_playlist_dialog(self: &Rc<Self>, track: Track) {
        if let Some(path) = track.local_path {
            self.choose_local_playlist(path);
            return;
        }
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

        let spinner = LoadingSpinner::new();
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
                                                    ui.invalidate_queue_scan(Some(dir_id));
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
}
