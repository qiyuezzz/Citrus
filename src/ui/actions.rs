//! 绑定窗口操作、快捷键、侧栏导航、搜索和滚动事件。

use super::Ui;
use crate::catalog::{self, LocalTab, Page};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::rc::Rc;

impl Ui {
    pub(super) fn connect(self: &Rc<Self>, app: &adw::Application) {
        let account = gio::SimpleAction::new("qq-account", None);
        account.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                crate::login::show(&ui);
            }
        ));
        self.window.add_action(&account);

        let preferences = gio::SimpleAction::new("preferences", None);
        preferences.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                crate::settings::show(&ui);
            }
        ));
        self.window.add_action(&preferences);

        if !crate::is_flatpak() {
            let check_updates = gio::SimpleAction::new("check-updates", None);
            check_updates.connect_activate(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, _| {
                    crate::update::show(&ui);
                }
            ));
            self.window.add_action(&check_updates);
        }

        let about = gio::SimpleAction::new("about", None);
        about.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                let dialog = adw::AboutDialog::builder()
                    .application_name("Citrus")
                    .version(env!("CARGO_PKG_VERSION"))
                    .comments("使用 Rust、GTK4 与 libadwaita 编写的 QQ 音乐桌面播放器")
                    .website("https://github.com/qiyuezzz/Citrus")
                    .issue_url("https://github.com/qiyuezzz/Citrus/issues")
                    .application_icon(crate::APP_ID)
                    .license_type(gtk::License::Gpl30)
                    .build();
                dialog.present(Some(&ui.window));
            }
        ));
        self.window.add_action(&about);

        let search_action = gio::SimpleAction::new("search", None);
        search_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                ui.set_lyrics_sheet_open(false);
                if ui.split.is_collapsed() {
                    ui.split.set_show_sidebar(false);
                }
                ui.search_bar.set_search_mode(true);
                ui.search.grab_focus();
            }
        ));
        self.window.add_action(&search_action);

        let refresh_action = gio::SimpleAction::new("refresh", None);
        refresh_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                if ui.location.borrow().0.is_local() {
                    ui.rescan_local_library();
                } else {
                    ui.reload();
                    if ui.credential().is_some() {
                        ui.refresh_sidebar_playlists(true);
                    }
                }
            }
        ));
        self.window.add_action(&refresh_action);
        self.refresh
            .bind_property("sensitive", &refresh_action, "enabled")
            .sync_create()
            .build();

        let back_action = gio::SimpleAction::new("back", None);
        back_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                ui.go_back();
            }
        ));
        self.window.add_action(&back_action);
        self.back
            .bind_property("visible", &back_action, "enabled")
            .sync_create()
            .build();

        let home_action = gio::SimpleAction::new("home", None);
        home_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                ui.go_home();
            }
        ));
        self.window.add_action(&home_action);

        let lyrics_action = gio::SimpleAction::new("lyrics", None);
        lyrics_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                ui.player.toggle_lyrics_view(&ui);
            }
        ));
        self.window.add_action(&lyrics_action);

        let play_mode_action = gio::SimpleAction::new("play-mode", None);
        play_mode_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _| {
                ui.cycle_play_mode();
            }
        ));
        self.window.add_action(&play_mode_action);

        self.music_hall_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |action, param| {
                let Some(key) = param.and_then(|v| v.str()) else {
                    return;
                };
                if action.state().as_ref().and_then(|v| v.str()) == Some(key) {
                    return;
                }
                if let Ok(index) = key.parse::<usize>()
                    && let Some(target) = catalog::music_hall_page(index)
                {
                    action.set_state(&key.to_variant());
                    ui.open(target, false);
                }
            }
        ));
        self.window.add_action(&self.music_hall_action);

        self.local_tab_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |action, param| {
                let Some(key) = param.and_then(|v| v.str()) else {
                    return;
                };
                if action.state().as_ref().and_then(|v| v.str()) == Some(key) {
                    return;
                }
                if let Some(tab) = LocalTab::from_key(key) {
                    action.set_state(&key.to_variant());
                    ui.open(Page::Local { tab }, false);
                }
            }
        ));
        self.window.add_action(&self.local_tab_action);

        self.local_sort_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |action, param| {
                let Some(key) = param.and_then(|v| v.str()) else {
                    return;
                };
                let sort = crate::settings::LocalSort::parse(key);
                if ui.local.sort() == sort {
                    return;
                }
                action.set_state(&sort.as_str().to_variant());
                ui.local.set_sort(sort);
                ui.save_settings();
                ui.apply_local_filter(&ui.active_local_filter());
            }
        ));
        self.window.add_action(&self.local_sort_action);

        self.liked_sort_action.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |action, param| {
                let Some(key) = param.and_then(|v| v.str()) else {
                    return;
                };
                let sort = crate::settings::LikedSort::parse(key);
                if ui.liked.sort() == sort {
                    return;
                }
                action.set_state(&sort.as_str().to_variant());
                ui.liked.set_sort(sort);
                ui.save_settings();
                if ui.location.borrow().0 == Page::Liked {
                    ui.apply_liked_sort();
                }
            }
        ));
        self.window.add_action(&self.liked_sort_action);

        if app.lookup_action("quit").is_none() {
            let quit = gio::SimpleAction::new("quit", None);
            quit.connect_activate(glib::clone!(
                #[weak]
                app,
                move |_, _| {
                    app.quit();
                }
            ));
            app.add_action(&quit);
        }

        app.set_accels_for_action("win.preferences", &["<Primary>comma"]);
        app.set_accels_for_action("win.search", &["<Primary>f"]);
        app.set_accels_for_action("win.refresh", &["F5", "<Primary>r"]);
        app.set_accels_for_action("win.back", &["<Alt>Left"]);
        app.set_accels_for_action("win.home", &["<Alt>Home"]);
        app.set_accels_for_action("win.lyrics", &["<Primary>l"]);
        app.set_accels_for_action("win.play-mode", &["<Primary>m"]);
        app.set_accels_for_action("app.quit", &["<Primary>q"]);

        self.search_bar
            .connect_search_mode_enabled_notify(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |bar| {
                    if bar.is_search_mode() {
                        ui.search.grab_focus();
                    } else if ui.location.borrow().0.is_local() {
                        ui.apply_local_filter("");
                    }
                }
            ));

        self.search.connect_search_changed(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |entry| {
                if ui.location.borrow().0.is_local() && ui.search_bar.is_search_mode() {
                    ui.apply_local_filter(&entry.text());
                }
            }
        ));

        self.update_banner.connect_button_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                crate::update::show_cached_or_check(&ui);
            }
        ));

        self.home.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.go_home();
            }
        ));
        self.back.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.go_back();
            }
        ));
        self.refresh.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                if ui.location.borrow().0.is_local() {
                    ui.rescan_local_library();
                } else {
                    ui.reload();
                    if ui.credential().is_some() {
                        ui.refresh_sidebar_playlists(true);
                    }
                }
            }
        ));
        self.search.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |entry| {
                if ui.location.borrow().0.is_local() {
                    ui.apply_local_filter(&entry.text());
                    return;
                }
                let keyword = entry.text().trim().to_owned();
                if keyword.chars().count() > 60 {
                    ui.report("搜索关键词最多 60 个字符。");
                } else if !keyword.is_empty() {
                    ui.report("");
                    if ui.split.is_collapsed() {
                        ui.split.set_show_sidebar(false);
                    }
                    ui.open(
                        Page::Search {
                            keyword,
                            playlists: false,
                        },
                        true,
                    );
                }
            }
        ));
        self.sidebar_list.connect_row_activated(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, row| {
                if let Ok(index) = usize::try_from(row.index())
                    && let Some(page) = ui.sidebar_pages.get(index)
                {
                    ui.open(page.clone(), true);
                    if ui.split.is_collapsed() {
                        ui.split.set_show_sidebar(false);
                    }
                }
            }
        ));
        self.sidebar_create_playlist.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.show_create_playlist_dialog(None);
            }
        ));
        self.owned_playlists_list
            .connect_row_activated(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, row| {
                    if let Ok(index) = usize::try_from(row.index())
                        && let Some(page) = ui.owned_playlist_pages.borrow().get(index).cloned()
                    {
                        ui.open(page, true);
                        if ui.split.is_collapsed() {
                            ui.split.set_show_sidebar(false);
                        }
                    }
                }
            ));
        self.collected_playlists_list
            .connect_row_activated(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, row| {
                    if let Ok(index) = usize::try_from(row.index())
                        && let Some(page) = ui.collected_playlist_pages.borrow().get(index).cloned()
                    {
                        ui.open(page, true);
                        if ui.split.is_collapsed() {
                            ui.split.set_show_sidebar(false);
                        }
                    }
                }
            ));
        self.scroll
            .vadjustment()
            .connect_value_changed(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |adj| {
                    if ui.next_cursor.get().is_some()
                        && !ui.loading_more.get()
                        && adj.upper() > 0.0
                        && adj.value() + adj.page_size() >= adj.upper() - 280.0
                    {
                        ui.load_more();
                    }
                }
            ));
        self.player.side_panel.connect_visible_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |panel| {
                if panel.is_visible() && ui.is_lyrics_sheet_open() {
                    ui.window_stack
                        .set_transition_type(gtk::StackTransitionType::None);
                    ui.window_stack.set_visible_child_name("main");
                }
            }
        ));
        let key_controller = gtk::EventControllerKey::new();
        key_controller.connect_key_pressed(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape && ui.is_lyrics_sheet_open() {
                    ui.set_lyrics_sheet_open(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        self.window.add_controller(key_controller);
        self.window.connect_default_width_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.capture_window_size();
            }
        ));
        self.window.connect_default_height_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.capture_window_size();
            }
        ));
        self.window.connect_maximized_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.capture_window_size();
            }
        ));
        self.sidebar_menu.set_create_popup_func(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |menu| {
                let popover = super::build_primary_popover(&ui.primary_menu_model);
                menu.set_popover(Some(&popover));
            }
        ));
        self.player.connect(self, app);
    }
}
