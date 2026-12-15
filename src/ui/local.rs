//! 本地乐库工具栏、实时筛选、排序菜单、空状态引导与扫描目录管理弹窗。

use std::{path::PathBuf, rc::Rc};

use adw::prelude::*;
use gtk::glib;

use crate::{
    catalog::{Content, LocalTab, Page},
    local::{
        LocalPageSnapshot, LocalTrack, filter_cards, filter_local_tracks, shorten_home_path,
        sort_tracks,
    },
    settings::LocalSort,
};

use super::{Ui, clear, clear_list, column, icon_button, label};

impl Ui {
    pub(super) fn setup_local_tools(self: &Rc<Self>, page: &Page) {
        let manage_btn = gtk::Button::builder()
            .icon_name("folder-symbolic")
            .tooltip_text("管理本地音乐文件夹")
            .build();
        manage_btn.add_css_class("flat");
        manage_btn.update_property(&[gtk::accessible::Property::Label("管理本地音乐文件夹")]);
        manage_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.show_local_folders_dialog();
            }
        ));
        self.header_actions.append(&manage_btn);
        self.header_actions.set_visible(true);

        self.tools.set_hexpand(true);

        if let Page::Local { tab } = page {
            let current_tab = *tab;
            let labels = LocalTab::ALL.map(LocalTab::label);
            let dropdown = gtk::DropDown::from_strings(&labels);
            let selected = LocalTab::ALL
                .iter()
                .position(|t| *t == current_tab)
                .unwrap_or(0) as u32;
            dropdown.set_selected(selected);
            dropdown.update_property(&[gtk::accessible::Property::Label("切换本地乐库视图")]);
            dropdown.connect_selected_notify(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |dd| {
                    if let Some(&target_tab) = LocalTab::ALL.get(dd.selected() as usize)
                        && target_tab != current_tab
                    {
                        ui.open(Page::Local { tab: target_tab }, false);
                    }
                }
            ));
            self.tools.append(&dropdown);
        }

        let filter_entry = gtk::SearchEntry::builder()
            .placeholder_text("筛选…")
            .width_chars(6)
            .hexpand(true)
            .build();
        filter_entry.update_property(&[gtk::accessible::Property::Label("筛选当前本地列表")]);
        filter_entry.connect_search_changed(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |entry| {
                ui.apply_local_filter(&entry.text());
            }
        ));
        self.tools.append(&filter_entry);

        let show_sort = matches!(
            page,
            Page::Local {
                tab: LocalTab::Tracks
            } | Page::LocalGroup { .. }
        );
        if show_sort {
            let sort_btn = gtk::MenuButton::builder()
                .icon_name("view-sort-ascending-symbolic")
                .tooltip_text("排序方式")
                .build();
            sort_btn.add_css_class("flat");
            sort_btn.update_property(&[gtk::accessible::Property::Label("排序方式")]);
            sort_btn.set_create_popup_func(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                #[weak]
                filter_entry,
                move |menu_btn| {
                    let menu_box = column(2);
                    menu_box.add_css_class("track-action-menu");
                    let popover = gtk::Popover::builder().child(&menu_box).build();
                    let current = ui.local_sort();
                    for sort in LocalSort::ALL {
                        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                        let check = gtk::Image::from_icon_name("object-select-symbolic");
                        check.set_opacity(if sort == current { 1.0 } else { 0.0 });
                        row.append(&check);
                        row.append(&label(sort.label(), "body"));
                        let item_btn = gtk::Button::builder().child(&row).build();
                        item_btn.add_css_class("flat");
                        item_btn.add_css_class("track-action-item");
                        item_btn.connect_clicked(glib::clone!(
                            #[weak]
                            ui,
                            #[weak]
                            popover,
                            #[weak]
                            filter_entry,
                            move |_| {
                                popover.popdown();
                                if ui.local_sort() != sort {
                                    ui.set_local_sort(sort);
                                    ui.apply_local_filter(&filter_entry.text());
                                }
                            }
                        ));
                        menu_box.append(&item_btn);
                    }
                    menu_btn.set_popover(Some(&popover));
                }
            ));
            self.tools.append(&sort_btn);
        }
    }

    pub(super) fn update_local_snapshot_and_subtitle(&self, page: &Page, content: &Content) {
        let all = self.local_library.snapshot_tracks();
        match page {
            Page::Local {
                tab: LocalTab::Tracks,
            } => {
                self.window_title
                    .set_subtitle(&format!("{} 首歌曲", content.tracks.len()));
                self.local_snapshot.replace(Some(LocalPageSnapshot::Tracks {
                    tracks: all,
                    album_order: false,
                }));
            }
            Page::Local { tab } => {
                self.window_title.set_subtitle(&format!(
                    "{} {}",
                    content.cards.len(),
                    card_unit(*tab)
                ));
                self.local_snapshot.replace(Some(LocalPageSnapshot::Cards {
                    tab: *tab,
                    cards: content.cards.clone(),
                }));
            }
            Page::LocalGroup { tab, key, .. } => {
                let tracks = crate::local::group_tracks(&all, *tab, key, self.local_sort());
                self.window_title
                    .set_subtitle(&format!("{} 首歌曲", content.tracks.len()));
                self.local_snapshot.replace(Some(LocalPageSnapshot::Tracks {
                    tracks,
                    album_order: *tab == LocalTab::Albums,
                }));
            }
            _ => {}
        }
    }

    fn apply_local_filter(self: &Rc<Self>, query: &str) {
        let Some(snapshot) = self.local_snapshot.borrow().clone() else {
            return;
        };
        let trimmed = query.trim();

        match snapshot {
            LocalPageSnapshot::Tracks {
                tracks,
                album_order,
            } => {
                let mut filtered = filter_local_tracks(&tracks, trimmed);
                sort_tracks(&mut filtered, self.local_sort(), album_order);
                let subtitle = if trimmed.is_empty() {
                    format!("{} 首歌曲", filtered.len())
                } else {
                    format!("显示 {} / {} 首歌曲", filtered.len(), tracks.len())
                };
                self.window_title.set_subtitle(&subtitle);

                if filtered.is_empty() {
                    self.track_list.replace(None);
                    self.card_grid.replace(None);
                    clear(&self.results);
                    if self.results_clamp.parent().is_none() {
                        self.scroll.set_child(Some(&self.results_clamp));
                    }
                    let empty = adw::StatusPage::builder()
                        .icon_name("edit-find-symbolic")
                        .title("没有匹配的本地歌曲")
                        .description("试试其他关键词，或清空筛选条件。")
                        .build();
                    empty.add_css_class("compact");
                    self.results.append(&empty);
                } else {
                    clear(&self.results);
                    self.tracks(filtered.iter().map(LocalTrack::to_track).collect());
                }
            }
            LocalPageSnapshot::Cards { tab, cards } => {
                let filtered = filter_cards(&cards, trimmed);
                let unit = card_unit(tab);
                let subtitle = if trimmed.is_empty() {
                    format!("{} {unit}", filtered.len())
                } else {
                    format!("显示 {} / {} {unit}", filtered.len(), cards.len())
                };
                self.window_title.set_subtitle(&subtitle);

                self.track_list.replace(None);
                self.card_grid.replace(None);
                clear(&self.results);
                if self.results_clamp.parent().is_none() {
                    self.scroll.set_child(Some(&self.results_clamp));
                }
                if filtered.is_empty() {
                    let empty = adw::StatusPage::builder()
                        .icon_name("edit-find-symbolic")
                        .title("没有匹配的本地项目")
                        .description("试试其他关键词，或清空筛选条件。")
                        .build();
                    empty.add_css_class("compact");
                    self.results.append(&empty);
                } else {
                    self.cards(filtered, &self.results);
                }
            }
        }
    }

    pub(super) fn render_local_empty_state(self: &Rc<Self>, _page: &Page) {
        if self.local_folders_count() == 0 {
            let add_btn = gtk::Button::with_label("添加本地文件夹");
            add_btn.add_css_class("pill");
            add_btn.add_css_class("suggested-action");
            add_btn.set_halign(gtk::Align::Center);
            add_btn.connect_clicked(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_| {
                    ui.show_local_folders_dialog();
                }
            ));
            self.show_status(
                "folder-music-symbolic",
                "尚未添加本地音乐文件夹",
                "添加包含音乐文件的目录后，即可离线浏览并播放本地曲库。",
                Some(&add_btn),
            );
            return;
        }

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        actions.set_halign(gtk::Align::Center);
        let manage_btn = gtk::Button::with_label("管理文件夹");
        manage_btn.add_css_class("pill");
        manage_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.show_local_folders_dialog();
            }
        ));
        let rescan_btn = gtk::Button::with_label("重新扫描");
        rescan_btn.add_css_class("pill");
        rescan_btn.add_css_class("suggested-action");
        rescan_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.rescan_local_library();
            }
        ));
        actions.append(&manage_btn);
        actions.append(&rescan_btn);
        self.show_status(
            "folder-music-symbolic",
            "未找到本地音频文件",
            "所选目录中没有受支持的音频文件，或者目录已被移动。",
            Some(&actions),
        );
    }

    pub fn rescan_local_library(self: &Rc<Self>) {
        let library = self.local_library.clone();
        let folders = self.local_folders();
        let task = self
            .runtime
            .spawn_blocking(move || library.ensure_loaded(&folders, true).len());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(count) = task.await else { return };
            let Some(ui) = weak.upgrade() else { return };
            ui.report(&format!("扫描完成，共 {count} 首本地歌曲"));
            if ui.location.borrow().0.is_local() {
                ui.reload();
            }
        });
    }

    pub fn show_local_folders_dialog(self: &Rc<Self>) {
        let dialog = adw::Dialog::builder()
            .title("本地音乐文件夹")
            .follows_content_size(true)
            .build();

        let add_btn = icon_button("list-add-symbolic", "添加文件夹");
        let rescan_btn = icon_button("view-refresh-symbolic", "立即重新扫描");
        let header = adw::HeaderBar::new();
        header.pack_start(&add_btn);
        header.pack_end(&rescan_btn);

        let hint = label(
            "应用会自动递归扫描以下目录中的本地音频、封面与同目录 .lrc 歌词。",
            "dim-label",
        );
        hint.add_css_class("local-folders-header");
        hint.set_wrap(true);
        hint.set_ellipsize(gtk::pango::EllipsizeMode::None);

        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_valign(gtk::Align::Start);
        list.set_hexpand(true);
        let list_wrap = column(0);
        list_wrap.add_css_class("local-folders-list-wrap");
        list_wrap.append(&list);

        let empty_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        empty_actions.set_halign(gtk::Align::Center);
        let empty_add_btn = gtk::Button::with_label("选择文件夹");
        empty_add_btn.add_css_class("pill");
        empty_add_btn.add_css_class("suggested-action");
        empty_actions.append(&empty_add_btn);

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(150)
            .hhomogeneous(false)
            .vhomogeneous(false)
            .build();

        let list_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(320)
            .hexpand(true)
            .child(&list_wrap)
            .build();

        let empty_status = adw::StatusPage::builder()
            .icon_name("folder-music-symbolic")
            .title("暂无扫描目录")
            .description("点击左上角「+」或下方按钮添加本地音乐目录。")
            .child(&empty_actions)
            .build();
        empty_status.add_css_class("compact");
        empty_status.add_css_class("local-folders-state");

        stack.add_named(&list_scroll, Some("list"));
        stack.add_named(&empty_status, Some("empty"));

        let summary_label = label("", "caption");
        summary_label.add_css_class("dim-label");
        summary_label.add_css_class("local-folders-footer");
        summary_label.set_halign(gtk::Align::Center);

        let body = column(8);
        body.add_css_class("local-folders-body");
        body.append(&hint);
        body.append(&stack);
        body.append(&summary_label);

        let clamp = adw::Clamp::builder()
            .maximum_size(460)
            .tightening_threshold(380)
            .width_request(380)
            .child(&body)
            .build();

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&clamp));
        dialog.set_child(Some(&toolbar));

        let rebuild_list = Rc::new(std::cell::RefCell::new(None::<Rc<dyn Fn()>>));
        let rebuild_impl: Rc<dyn Fn()> = {
            let ui_weak = Rc::downgrade(self);
            let list_weak = list.downgrade();
            let stack_weak = stack.downgrade();
            let summary_weak = summary_label.downgrade();
            let self_weak = Rc::downgrade(&rebuild_list);
            Rc::new(move || {
                let (Some(ui), Some(list), Some(stack), Some(summary)) = (
                    ui_weak.upgrade(),
                    list_weak.upgrade(),
                    stack_weak.upgrade(),
                    summary_weak.upgrade(),
                ) else {
                    return;
                };
                clear_list(&list);
                let folders = ui.local_folders();
                if folders.is_empty() {
                    stack.set_visible_child_name("empty");
                    summary.set_text("尚未配置本地扫描目录");
                    return;
                }
                stack.set_visible_child_name("list");
                let count = ui.local_library.cached_track_count();
                summary.set_text(&format!(
                    "已配置 {} 个目录 · 当前缓存 {} 首歌曲",
                    folders.len(),
                    count
                ));
                for folder in folders {
                    let path = PathBuf::from(&folder);
                    let title_text = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| shorten_home_path(&path));
                    let missing = !path.is_dir();
                    let subtitle_text = if missing {
                        format!("{}（目录不存在）", shorten_home_path(&path))
                    } else {
                        shorten_home_path(&path)
                    };
                    let row = adw::ActionRow::builder()
                        .title(&title_text)
                        .subtitle(&subtitle_text)
                        .use_markup(false)
                        .build();
                    let icon = gtk::Image::from_icon_name(if missing {
                        "dialog-warning-symbolic"
                    } else {
                        "folder-music-symbolic"
                    });
                    if missing {
                        icon.add_css_class("warning");
                    }
                    row.add_prefix(&icon);

                    let remove_btn = icon_button("user-trash-symbolic", "移除目录");
                    remove_btn.add_css_class("flat");
                    remove_btn.add_css_class("circular");
                    remove_btn.set_valign(gtk::Align::Center);
                    let folder_to_remove = folder.clone();
                    let ui_inner = Rc::downgrade(&ui);
                    let self_inner = self_weak.clone();
                    remove_btn.connect_clicked(move |_| {
                        let Some(ui) = ui_inner.upgrade() else { return };
                        let Some(rebuild) =
                            self_inner.upgrade().and_then(|slot| slot.borrow().clone())
                        else {
                            return;
                        };
                        {
                            let mut folders = ui.local_folders.borrow_mut();
                            folders.retain(|f| f != &folder_to_remove);
                        }
                        ui.save_settings();
                        rebuild();
                        ui.rescan_local_and_refresh_dialog(rebuild);
                    });
                    row.add_suffix(&remove_btn);
                    list.append(&row);
                }
            })
        };
        rebuild_list.replace(Some(rebuild_impl.clone()));

        let add_folder_and_scan = {
            let ui_weak = Rc::downgrade(self);
            let rebuild = rebuild_impl.clone();
            Rc::new(move |folder_str: String| {
                let Some(ui) = ui_weak.upgrade() else { return };
                let added = {
                    let mut folders = ui.local_folders.borrow_mut();
                    if folders.contains(&folder_str) {
                        false
                    } else {
                        folders.push(folder_str);
                        true
                    }
                };
                if !added {
                    ui.report("该目录已在本地乐库列表中");
                    return;
                }
                ui.save_settings();
                rebuild();
                ui.rescan_local_and_refresh_dialog(rebuild.clone());
            })
        };

        let pick_folder: Rc<dyn Fn()> = {
            let ui_weak = Rc::downgrade(self);
            let add_fn = add_folder_and_scan.clone();
            Rc::new(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let chooser = gtk::FileDialog::builder()
                    .title("选择本地音乐文件夹")
                    .modal(true)
                    .build();
                if let Some(music_dir) = default_music_dir() {
                    chooser.set_initial_folder(Some(&gtk::gio::File::for_path(music_dir)));
                }
                let window = ui.window.clone();
                let add_fn = add_fn.clone();
                glib::spawn_future_local(async move {
                    let Ok(file) = chooser.select_folder_future(Some(&window)).await else {
                        return;
                    };
                    if let Some(path) = file.path() {
                        add_fn(path.to_string_lossy().into_owned());
                    }
                });
            })
        };

        let pick_for_header = pick_folder.clone();
        add_btn.connect_clicked(move |_| pick_for_header());

        let pick_for_empty = pick_folder.clone();
        empty_add_btn.connect_clicked(move |_| pick_for_empty());

        if let Some(music_dir) = default_music_dir() {
            let quick_path = music_dir.to_string_lossy().into_owned();
            let add_quick = add_folder_and_scan.clone();
            let quick_btn = gtk::Button::with_label("添加「音乐」目录");
            quick_btn.add_css_class("pill");
            quick_btn.connect_clicked(move |_| add_quick(quick_path.clone()));
            empty_actions.append(&quick_btn);
        }

        let rebuild_for_rescan = rebuild_impl.clone();
        rescan_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.rescan_local_and_refresh_dialog(rebuild_for_rescan.clone());
            }
        ));

        let rebuild_slot_for_close = rebuild_list.clone();
        dialog.connect_closed(move |_| {
            rebuild_slot_for_close.borrow_mut().take();
        });

        rebuild_impl();
        dialog.present(Some(&self.window));
    }

    fn rescan_local_and_refresh_dialog(self: &Rc<Self>, on_done: Rc<dyn Fn()>) {
        let library = self.local_library.clone();
        let folders = self.local_folders();
        let task = self
            .runtime
            .spawn_blocking(move || library.ensure_loaded(&folders, true).len());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(count) = task.await else { return };
            let Some(ui) = weak.upgrade() else { return };
            on_done();
            ui.report(&format!("扫描完成，共 {count} 首本地歌曲"));
            if ui.location.borrow().0.is_local() {
                ui.reload();
            }
        });
    }
}

fn card_unit(tab: LocalTab) -> &'static str {
    match tab {
        LocalTab::Albums => "张专辑",
        LocalTab::Artists => "位歌手",
        LocalTab::Folders => "个文件夹",
        LocalTab::Tracks => "首歌曲",
    }
}

fn default_music_dir() -> Option<PathBuf> {
    glib::user_special_dir(glib::UserDirectory::Music).filter(|p| p.is_dir())
}
