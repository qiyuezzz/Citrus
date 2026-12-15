//! 管理页面历史、登录提示、首屏请求及加载结果展示。后续翻页见 `pagination`。

use super::{Location, Ui, clear};
use crate::catalog;
use crate::catalog::{Content, Page};
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

impl Ui {
    pub(super) fn go_back(self: &Rc<Self>) {
        let previous = self.history.borrow_mut().pop();
        if let Some(previous) = previous {
            self.load(previous);
        }
    }

    pub fn open(self: &Rc<Self>, page: Page, remember: bool) {
        self.navigate((page, 0), remember);
    }

    fn navigate(self: &Rc<Self>, location: Location, remember: bool) {
        let old = self.location.borrow().clone();
        if remember && location != old {
            self.history.borrow_mut().push(old);
        }
        self.load(location);
    }

    pub fn reload(self: &Rc<Self>) {
        let current = self.location.borrow().clone();
        self.load(current);
    }

    pub(super) fn sync_sub_header(&self) {
        let visible = self.intro.is_visible() || self.tools.first_child().is_some();
        self.sub_header_row.set_visible(visible);
    }

    pub(super) fn load(self: &Rc<Self>, location: Location) {
        let (page, cursor) = location.clone();
        self.location.replace(location);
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
        self.local_snapshot.replace(None);
        self.next_cursor.set(None);
        if self.results_clamp.parent().is_none() {
            self.scroll.set_child(Some(&self.results_clamp));
        }
        self.scroll.vadjustment().set_value(0.0);
        self.loading_more.set(false);
        self.loaded_pages.set(1);
        clear(&self.header_actions);
        self.header_actions.set_visible(false);
        clear(&self.tools);
        self.tools.set_hexpand(false);
        clear(&self.results);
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
            let dropdown = gtk::DropDown::from_strings(&catalog::MUSIC_HALL_LABELS);
            dropdown.set_selected(current_idx as u32);
            dropdown.update_property(&[gtk::accessible::Property::Label("切换乐馆视图")]);
            dropdown.connect_selected_notify(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |dd| {
                    let selected = dd.selected() as usize;
                    if selected != current_idx
                        && let Some(target) = catalog::music_hall_page(selected)
                    {
                        ui.open(target, false);
                    }
                }
            ));
            self.tools.append(&dropdown);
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

    pub(super) fn render(self: &Rc<Self>, page: &Page, content: Content) {
        let has_content = !content.cards.is_empty() || !content.tracks.is_empty();
        if page.is_local() && has_content {
            self.update_local_snapshot_and_subtitle(page, &content);
        }
        if !content.cards.is_empty() {
            self.cards(content.cards, &self.results);
        }
        if !content.tracks.is_empty() {
            self.tracks(content.tracks);
        }
        self.sync_sub_header();
        self.banner.set_revealed(content.partial);
        self.next_cursor.set(content.next);
        if !has_content {
            if page.is_local() {
                self.render_local_empty_state(page);
            } else if matches!(page, Page::Playlist { .. }) {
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
