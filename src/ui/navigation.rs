//! 管理页面历史、登录提示、首屏请求及加载结果展示。后续翻页见 `pagination`。

use super::{Location, Ui, clear};
use crate::catalog::{self, Content, LocalTab, Page};
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

pub(super) struct HistoryEntry {
    pub(super) location: Location,
    local: Option<LocalView>,
}

struct LocalView {
    query: Option<String>,
    scroll: f64,
    sort: crate::settings::LocalSort,
}

impl Ui {
    fn local_view(&self) -> Option<LocalView> {
        self.location.borrow().0.is_local().then(|| LocalView {
            query: self
                .search_bar
                .is_search_mode()
                .then(|| self.search.text().to_string()),
            scroll: self.scroll.vadjustment().value(),
            sort: self.local.sort(),
        })
    }

    pub(super) fn restore_scroll(self: &Rc<Self>, request: u64, value: f64) {
        if value <= 0.0 {
            return;
        }
        let weak = Rc::downgrade(self);
        let filter = self.local.serial();
        let wait_layout = std::cell::Cell::new(true);
        self.scroll.add_tick_callback(move |scroll, _| {
            let Some(_ui) = weak
                .upgrade()
                .filter(|ui| ui.view_request.get() == request && ui.local.serial() == filter)
            else {
                return glib::ControlFlow::Break;
            };
            // 首帧完成布局之后才有新列表的滚动范围。
            if wait_layout.take() {
                return glib::ControlFlow::Continue;
            }
            scroll.vadjustment().set_value(value);
            glib::ControlFlow::Break
        });
    }

    pub(super) fn go_back(self: &Rc<Self>) {
        let previous = self.history.borrow_mut().pop();
        if let Some(previous) = previous {
            self.load(previous.location, previous.local);
        }
    }

    pub fn open(self: &Rc<Self>, page: Page, remember: bool) {
        self.navigate((page, 0), remember);
    }

    fn navigate(self: &Rc<Self>, location: Location, remember: bool) {
        let old = self.location.borrow().clone();
        if remember && location != old {
            self.history.borrow_mut().push(HistoryEntry {
                location: old,
                local: self.local_view(),
            });
        }
        self.load(location, None);
    }

    pub fn reload(self: &Rc<Self>) {
        let current = self.location.borrow().clone();
        if current.0 == Page::Liked {
            self.liked.invalidate();
        }
        self.load(current, self.local_view());
    }

    pub(super) fn sync_sub_header(&self) {
        let visible = self.intro.is_visible() || self.tools.first_child().is_some();
        self.sub_header_row.set_visible(visible);
    }

    fn load(self: &Rc<Self>, location: Location, restore: Option<LocalView>) {
        self.liked.cancel();
        self.loading_label.set_text("正在加载…");
        let (page, cursor) = location.clone();
        let (previous_page, _) = self.location.replace(location);
        // 刷新同一页也会产生新编号，仅比较页面类型无法识别先发后到的响应。
        let request = self.view_request.get() + 1;
        self.view_request.set(request);

        let has_history = !self.history.borrow().is_empty();
        self.back.set_visible(has_history);
        self.back.set_sensitive(has_history);

        self.window_title.set_title(page.title());
        self.window_title.set_subtitle("");
        self.intro.set_text(page.intro());
        self.intro.set_visible(!page.intro().is_empty());
        self.banner.set_revealed(false);

        self.sync_sidebar_selection(&page);

        self.track_list.replace(None);
        self.card_grid.replace(None);
        self.local.reset_page();
        self.search
            .set_placeholder_text(Some(search_placeholder(&page)));
        if let Some(state) = &restore {
            self.local.set_sort(state.sort);
            self.search_bar.set_search_mode(state.query.is_some());
            let query = state.query.as_deref().unwrap_or_default();
            if self.search.text() != query {
                self.search.set_text(query);
            }
        } else if page.is_local()
            || (previous_page.is_local() && !matches!(page, Page::Search { .. }))
        {
            self.search_bar.set_search_mode(false);
            if !self.search.text().is_empty() {
                self.search.set_text("");
            }
        }
        self.next_cursor.set(None);
        self.scroll.set_child(None::<&gtk::Widget>);
        self.scroll.vadjustment().set_value(0.0);
        self.loading_more.set(false);
        self.loaded_pages.set(1);
        clear(&self.header_actions);
        self.header_actions.set_visible(false);
        clear(&self.tools);
        self.tools.set_hexpand(false);
        clear(&self.footer);
        self.footer.set_visible(false);
        self.busy(false, false);

        if let Page::Search { keyword, playlists } = &page {
            self.search_bar.set_search_mode(true);
            if self.search.text() != *keyword {
                self.search.set_text(keyword);
            }
            let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            switcher.add_css_class("linked");
            let songs_btn = gtk::ToggleButton::with_label("歌曲");
            let playlists_btn = gtk::ToggleButton::with_label("歌单");
            playlists_btn.set_group(Some(&songs_btn));
            songs_btn.set_active(!*playlists);
            playlists_btn.set_active(*playlists);
            for (kind, button) in [(false, &songs_btn), (true, &playlists_btn)] {
                let target = Page::Search {
                    keyword: keyword.clone(),
                    playlists: kind,
                };
                let is_current = kind == *playlists;
                button.connect_toggled(glib::clone!(
                    #[weak(rename_to = ui)]
                    self,
                    move |btn| {
                        if btn.is_active() && !is_current {
                            ui.open(target.clone(), true);
                        }
                    }
                ));
                switcher.append(button);
            }
            self.tools.append(&switcher);
        } else if let Some(current_idx) = page.music_hall_tab_index() {
            self.music_hall_action
                .set_state(&current_idx.to_string().to_variant());
            let menu_btn = super::header_radio_menu_button(
                catalog::music_hall_icon(current_idx),
                &format!(
                    "切换乐馆分类（当前：{}）",
                    catalog::MUSIC_HALL_LABELS[current_idx]
                ),
                &self.music_hall_menu_model,
            );
            self.header_actions.append(&menu_btn);
            self.header_actions.set_visible(true);
            if let Page::Singers { area, sex, index } = page {
                let (cur_area, cur_sex, cur_index) = (area, sex, index);
                self.tools.append(&singer_filter_dropdown(
                    self,
                    catalog::SINGER_AREAS,
                    cur_area,
                    "按地区筛选",
                    move |next_area| Page::Singers {
                        area: next_area,
                        sex: cur_sex,
                        index: cur_index,
                    },
                ));
                self.tools.append(&singer_filter_dropdown(
                    self,
                    catalog::SINGER_SEXES,
                    cur_sex,
                    "按性别筛选",
                    move |next_sex| Page::Singers {
                        area: cur_area,
                        sex: next_sex,
                        index: cur_index,
                    },
                ));
                self.tools.append(&singer_filter_dropdown(
                    self,
                    catalog::SINGER_INDEXES,
                    cur_index,
                    "按首字母筛选",
                    move |next_index| Page::Singers {
                        area: cur_area,
                        sex: cur_sex,
                        index: next_index,
                    },
                ));
            }
        } else if page.is_local() {
            self.setup_local_tools(&page);
        } else if page == Page::Liked && self.credential().is_some() {
            let current_sort = self.liked.sort();
            self.liked_sort_action
                .set_state(&current_sort.as_str().to_variant());
            let sort_btn = super::header_radio_menu_button(
                "view-sort-ascending-symbolic",
                "排序方式",
                &self.liked_sort_menu_model,
            );
            self.header_actions.append(&sort_btn);
            self.header_actions.set_visible(true);
        } else if let Page::Playlist { id, dir_id, .. } = &page
            && self.credential().is_some()
        {
            self.setup_playlist_tools(id.clone(), *dir_id, request);
        }
        self.sync_sub_header();

        let account_epoch = self.account_epoch();

        if page.needs_account() && self.account.borrow().is_none() {
            if self.restoring_account.get() {
                self.busy(true, false);
                self.content_stack.set_visible_child_name("loading");
                return;
            }
            let login_btn = gtk::Button::with_label("登录 QQ 音乐");
            login_btn.add_css_class("pill");
            login_btn.add_css_class("suggested-action");
            login_btn.set_halign(gtk::Align::Center);
            login_btn.connect_clicked(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_| {
                    crate::login::show(&ui);
                }
            ));
            self.show_status(
                "avatar-default-symbolic",
                "需要登录 QQ 音乐",
                "登录后即可访问你的歌单、收藏列表、每日推荐和私人 FM。",
                Some(&login_btn),
            );
            return;
        }

        self.busy(true, false);
        self.content_stack.set_visible_child_name("loading");

        if page.is_local() {
            self.load_local_page(page, request, restore.map(|s| s.scroll).unwrap_or_default());
            return;
        }
        let task = self.request_page(page.clone(), cursor);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            if ui.view_request.get() != request {
                return;
            }
            ui.busy(false, false);
            match result {
                Ok(content) => ui.render(&page, content),
                Err(error) => {
                    if !ui.expire_account(&error, account_epoch) {
                        let retry_btn = gtk::Button::with_label("重新加载");
                        retry_btn.add_css_class("pill");
                        retry_btn.set_halign(gtk::Align::Center);
                        retry_btn.connect_clicked(glib::clone!(
                            #[weak]
                            ui,
                            move |_| {
                                ui.reload();
                            }
                        ));
                        ui.show_status(
                            "network-error-symbolic",
                            "无法加载页面",
                            &error.message,
                            Some(&retry_btn),
                        );
                    }
                }
            }
        });
    }

    pub(super) fn busy(&self, busy: bool, inline: bool) {
        self.refresh.set_sensitive(!busy);
        if inline || !busy {
            self.inline_spinner_box.set_visible(busy && inline);
            self.inline_spinner.set_spinning(busy && inline);
        }
        if !inline || !busy {
            self.page_spinner.set_spinning(busy && !inline);
        }
    }

    pub(super) fn show_status(
        &self,
        icon: &str,
        title: &str,
        description: &str,
        child: Option<&impl IsA<gtk::Widget>>,
    ) {
        self.status_page.set_icon_name(Some(icon));
        self.status_page.set_title(title);
        self.status_page.set_description(Some(description));
        self.status_page
            .set_child(child.map(|widget| widget.as_ref()));
        self.content_stack.set_visible_child_name("status");
    }

    pub(super) fn render(self: &Rc<Self>, page: &Page, mut content: Content) {
        if *page == Page::Liked {
            self.liked.prepare(self.account_epoch(), &mut content);
        }
        self.render_content(page, content);
    }

    pub(super) fn render_content(self: &Rc<Self>, page: &Page, content: Content) {
        let has_content = !content.cards.is_empty() || !content.tracks.is_empty();
        if !content.cards.is_empty() {
            self.cards(content.cards);
        }
        if !content.tracks.is_empty() {
            self.tracks(content.tracks);
        }
        self.sync_sub_header();
        self.banner.set_revealed(content.partial);
        self.next_cursor.set(content.next);
        if !has_content {
            if matches!(page, Page::Playlist { .. }) {
                self.show_status(
                    "folder-music-symbolic",
                    "歌单暂无歌曲",
                    "可以在播放面板中将歌曲添加到此歌单。",
                    None::<&gtk::Widget>,
                );
            } else {
                self.show_status(
                    "folder-music-symbolic",
                    "这里暂时没有内容",
                    "换个关键词或稍后再试。",
                    None::<&gtk::Widget>,
                );
            }
        } else {
            self.content_stack.set_visible_child_name("content");
            if content.next.is_some() {
                self.schedule_fill_viewport(self.view_request.get());
            }
        }
    }
}

fn singer_filter_dropdown(
    ui: &Rc<Ui>,
    options: &[(i64, &str)],
    current_value: i64,
    label_text: &str,
    build_page: impl Fn(i64) -> Page + 'static,
) -> gtk::DropDown {
    let labels: Vec<&str> = options.iter().map(|(_, label)| *label).collect();
    let dropdown = gtk::DropDown::from_strings(&labels);
    let selected = options
        .iter()
        .position(|(value, _)| *value == current_value)
        .unwrap_or(0) as u32;
    dropdown.set_selected(selected);
    dropdown.set_tooltip_text(Some(label_text));
    dropdown.update_property(&[gtk::accessible::Property::Label(label_text)]);
    let values: Vec<i64> = options.iter().map(|(value, _)| *value).collect();
    dropdown.connect_selected_notify(glib::clone!(
        #[weak]
        ui,
        move |dd| {
            if let Some(&next_value) = values.get(dd.selected() as usize)
                && next_value != current_value
            {
                ui.open(build_page(next_value), false);
            }
        }
    ));
    dropdown
}

fn search_placeholder(page: &Page) -> &'static str {
    match page {
        Page::Local {
            tab: LocalTab::Tracks,
        }
        | Page::LocalGroup { .. } => "搜索本地歌曲、歌手或专辑",
        Page::Local {
            tab: LocalTab::Albums,
        } => "搜索本地专辑或歌手",
        Page::Local {
            tab: LocalTab::Artists,
        } => "搜索本地歌手",
        Page::Local {
            tab: LocalTab::Folders,
        } => "搜索本地文件夹",
        Page::Local {
            tab: LocalTab::Favorites,
        } => "搜索本地收藏",
        Page::Local {
            tab: LocalTab::Playlists,
        } => "搜索本地歌单",
        _ => "搜索歌曲、歌手或歌单",
    }
}

#[cfg(test)]
mod tests {
    use super::search_placeholder;
    use crate::catalog::{LocalTab, Page};

    #[test]
    #[ignore = "requires a GTK display"]
    fn local_back_and_rescan_restore_filter_sort_and_scroll() {
        use super::Ui;
        use crate::settings::LocalSort;
        use adw::prelude::*;
        use gtk::{gio, glib};
        use std::{
            fs,
            time::{Duration, SystemTime, UNIX_EPOCH},
        };

        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
        let dir = std::env::temp_dir().join(format!(
            "citrus-navigation-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        for i in 0..120 {
            fs::write(dir.join(format!("Artist - Hit {i}.mp3")), b"test").unwrap();
        }
        fs::write(dir.join("Artist - Miss.mp3"), b"test").unwrap();
        ui.local.set_test_folder(dir.to_string_lossy().into_owned());
        let settle = || {
            let main = glib::MainLoop::new(None, false);
            let stop = main.clone();
            glib::timeout_add_local_once(Duration::from_millis(450), move || stop.quit());
            main.run();
        };
        ui.window.present();
        ui.local.set_sort(LocalSort::Artist);
        ui.open(
            Page::Local {
                tab: LocalTab::Tracks,
            },
            false,
        );
        settle();
        let original = ui.track_list.borrow().as_ref().unwrap().model.clone();
        ui.search_bar.set_search_mode(true);
        ui.search.set_text("Hit");
        ui.apply_local_filter("Miss");
        ui.apply_local_filter("no such track");
        ui.apply_local_filter("Hit");
        settle();
        assert_eq!(original, ui.track_list.borrow().as_ref().unwrap().model);
        assert_eq!(original.n_items(), 120);
        ui.apply_local_filter("no such track");
        settle();
        assert_eq!(original.n_items(), 0);
        ui.apply_local_filter("Hit");
        settle();
        ui.scroll.vadjustment().set_value(240.0);
        settle();
        let verify = || {
            assert_eq!(ui.active_local_filter(), "Hit");
            assert_eq!(ui.local.sort(), LocalSort::Artist);
            assert_eq!(
                ui.track_list.borrow().as_ref().unwrap().model.n_items(),
                120
            );
            let position = ui.scroll.vadjustment().value();
            assert!((position - 240.0).abs() < 2.0, "scroll = {position}");
        };
        verify();
        ui.open(
            Page::LocalGroup {
                tab: LocalTab::Artists,
                key: "Artist".into(),
                title: "Artist".into(),
            },
            true,
        );
        settle();
        assert!(!ui.search_bar.is_search_mode());
        ui.local.set_sort(LocalSort::Album);
        ui.go_back();
        settle();
        verify();
        let request = ui.view_request.get();
        ui.rescan_local_library();
        settle();
        assert!(ui.view_request.get() > request);
        verify();
        ui.window.destroy();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn picks_contextual_search_placeholder_for_local_and_online_pages() {
        assert_eq!(
            search_placeholder(&Page::Local {
                tab: LocalTab::Tracks,
            }),
            "搜索本地歌曲、歌手或专辑"
        );
        assert_eq!(
            search_placeholder(&Page::Local {
                tab: LocalTab::Albums,
            }),
            "搜索本地专辑或歌手"
        );
        assert_eq!(
            search_placeholder(&Page::Local {
                tab: LocalTab::Artists,
            }),
            "搜索本地歌手"
        );
        assert_eq!(
            search_placeholder(&Page::Local {
                tab: LocalTab::Folders,
            }),
            "搜索本地文件夹"
        );
        assert_eq!(
            search_placeholder(&Page::LocalGroup {
                tab: LocalTab::Albums,
                key: "a".into(),
                title: "A".into(),
            }),
            "搜索本地歌曲、歌手或专辑"
        );
        assert_eq!(search_placeholder(&Page::Liked), "搜索歌曲、歌手或歌单");
        assert_eq!(search_placeholder(&Page::Charts), "搜索歌曲、歌手或歌单");
    }
}
