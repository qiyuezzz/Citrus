//! 持有主窗口、页面和账号状态，在 GTK 主线程协调用户操作及 Tokio 请求结果。

mod account;
mod actions;
mod artwork;
mod lists;
mod local;
mod navigation;
mod pagination;
mod playlists;
mod queue_feed;
mod track_grid;
mod widgets;
mod window;

use std::{
    cell::{Cell, RefCell},
    future::Future,
    rc::Rc,
};

use adw::prelude::*;
use gtk::{gdk, gio};

use crate::{
    api::{Api, Error, Result},
    catalog::{self, Content, LocalTab, Page},
    local::{LocalLibrary, LocalPageSnapshot, group_cards, group_tracks, sort_tracks},
    player::Player,
    settings::{HomePage, LikedSort, LocalSort, PlayMode, Settings, WindowSize},
    theme::CoverTheme,
};

pub use widgets::{
    artwork_box, clear, clear_list, column, icon_button, label, popover_action_button,
};

const MAX_AUTO_PAGES: usize = 20;
const QUEUE_PREFETCH_THRESHOLD: usize = 3;

type Location = (Page, u64);

struct QueueFeed {
    queue_id: u64,
    page: Page,
    next_cursor: Option<u64>,
    loading: bool,
    advance_when_loaded: bool,
}

#[derive(Clone)]
pub struct Account {
    pub credential: qqmusic_api::Credential,
    pub name: String,
    pub avatar: Option<gdk::Texture>,
}

struct TrackListView {
    page: Page,
    model: gio::ListStore,
    queue_id: Cell<Option<u64>>,
}

pub(super) struct LikedSnapshot {
    pub(super) account_epoch: u64,
    pub(super) tracks: Vec<crate::catalog::Track>,
    pub(super) partial: bool,
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub api: Api,
    pub runtime: tokio::runtime::Handle,
    pub player: Player,
    pub theme: Rc<CoverTheme>,
    play_in_background: Cell<bool>,
    auto_check_updates: Cell<bool>,
    remember_window_size: Cell<bool>,
    window_size: Cell<WindowSize>,
    pub local_library: LocalLibrary,
    local_folders: RefCell<Vec<String>>,
    local_sort: Cell<LocalSort>,
    local_snapshot: RefCell<Option<LocalPageSnapshot>>,
    liked_sort: Cell<LikedSort>,
    liked_snapshot: RefCell<Option<LikedSnapshot>>,
    home_page: Cell<HomePage>,
    pub account: RefCell<Option<Account>>,
    account_epoch: Cell<u64>,
    restoring_account: Cell<bool>,
    artwork_cache: Rc<artwork::ArtworkCache>,
    sidebar_account: SidebarAccountButton,
    sidebar_menu: gtk::MenuButton,
    primary_menu_model: gio::Menu,
    music_hall_action: gio::SimpleAction,
    music_hall_menu_model: gio::Menu,
    local_tab_action: gio::SimpleAction,
    local_tab_menu_model: gio::Menu,
    local_sort_action: gio::SimpleAction,
    local_sort_menu_model: gio::Menu,
    liked_sort_action: gio::SimpleAction,
    liked_sort_menu_model: gio::Menu,
    toasts: adw::ToastOverlay,
    toast: RefCell<Option<adw::Toast>>,
    window_stack: gtk::Stack,
    split: adw::OverlaySplitView,
    window_title: adw::WindowTitle,
    search_bar: gtk::SearchBar,
    search: gtk::SearchEntry,
    update_banner: adw::Banner,
    available_update: RefCell<Option<crate::update::ReleaseInfo>>,
    banner: adw::Banner,
    sidebar_list: gtk::ListBox,
    sidebar_pages: Vec<Page>,
    sidebar_create_playlist: gtk::Button,
    owned_playlists_section: gtk::Box,
    owned_playlists_empty: gtk::Label,
    owned_playlists_list: gtk::ListBox,
    owned_playlist_pages: RefCell<Vec<Page>>,
    collected_playlists_section: gtk::Box,
    collected_playlists_list: gtk::ListBox,
    collected_playlist_pages: RefCell<Vec<Page>>,
    sidebar_playlist_request: Cell<u64>,
    content_stack: gtk::Stack,
    status_page: adw::StatusPage,
    page_spinner: gtk::Spinner,
    inline_spinner_box: gtk::Box,
    inline_spinner: gtk::Spinner,
    sub_header_row: gtk::Box,
    intro: gtk::Label,
    home: gtk::Button,
    back: gtk::Button,
    refresh: gtk::Button,
    header_actions: gtk::Box,
    tools: gtk::Box,
    scroll: gtk::ScrolledWindow,
    results_clamp: adw::Clamp,
    results: gtk::Box,
    footer: gtk::Box,
    location: RefCell<Location>,
    history: RefCell<Vec<Location>>,
    view_request: Cell<u64>,
    track_list: RefCell<Option<TrackListView>>,
    card_grid: RefCell<Option<gtk::FlowBox>>,
    next_cursor: Cell<Option<u64>>,
    loading_more: Cell<bool>,
    loaded_pages: Cell<usize>,
    queue_feed: RefCell<Option<QueueFeed>>,
    queue_scan: RefCell<Option<(Page, Rc<Cell<bool>>)>>,
}

impl Ui {
    pub fn is_lyrics_sheet_open(&self) -> bool {
        self.window_stack.visible_child_name().as_deref() == Some("lyrics")
    }

    pub fn set_lyrics_sheet_open(&self, open: bool) {
        if open == self.is_lyrics_sheet_open() {
            return;
        }
        self.window_stack.set_transition_type(if open {
            gtk::StackTransitionType::OverUp
        } else {
            gtk::StackTransitionType::UnderDown
        });
        self.window_stack
            .set_visible_child_name(if open { "lyrics" } else { "main" });
        if open {
            self.player.scroll_sheet_to_active();
        }
    }

    /// 立即在 Tokio 上启动请求，返回的 Future 不借用 Ui。
    /// 调用方可在 GTK 主线程等待结果，再通过弱引用判断窗口是否仍然存在。
    pub fn run_request<F, T>(&self, future: F) -> impl Future<Output = Result<T>> + use<F, T>
    where
        F: Future<Output = Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        let task = self.runtime.spawn(future);
        async move {
            task.await
                .unwrap_or_else(|_| Err(Error::new("网络任务已中断")))
        }
    }

    /// 启动请求时复制当前凭据。调用方在结果返回后检查页面、队列或账号是否仍然匹配。
    fn request_page(
        &self,
        page: Page,
        cursor: u64,
    ) -> impl Future<Output = Result<Content>> + use<> {
        if page.is_local() {
            let library = self.local_library.clone();
            let folders = self.local_folders();
            let sort = self.local_sort();
            let task = self.runtime.spawn_blocking(move || {
                let mut tracks = library.ensure_loaded(&folders, false);
                let mut content = Content::default();
                match page {
                    Page::Local {
                        tab: LocalTab::Tracks,
                    } => {
                        sort_tracks(&mut tracks, sort, false);
                        content.tracks = tracks
                            .iter()
                            .map(crate::local::LocalTrack::to_track)
                            .collect();
                    }
                    Page::Local { tab } => {
                        content.cards = group_cards(&tracks, tab);
                    }
                    Page::LocalGroup { tab, key, .. } => {
                        let matched = group_tracks(&tracks, tab, &key, sort);
                        content.tracks = matched
                            .iter()
                            .map(crate::local::LocalTrack::to_track)
                            .collect();
                    }
                    _ => {}
                }
                Ok(content)
            });
            return futures_box(async move {
                task.await
                    .unwrap_or_else(|_| Err(Error::new("本地乐库读取已中断")))
            });
        }
        if page == Page::Liked && cursor == 0 {
            let epoch = self.account_epoch();
            if let Some(snapshot) = self
                .liked_snapshot
                .borrow()
                .as_ref()
                .filter(|s| s.account_epoch == epoch)
            {
                let content = Content {
                    tracks: snapshot.tracks.clone(),
                    cards: Vec::new(),
                    next: None,
                    partial: snapshot.partial,
                };
                return futures_box(async move { Ok(content) });
            }
            if self.liked_sort() != LikedSort::Default {
                let api = self.api.clone();
                let credential = self.credential();
                let fut = self.run_request(async move {
                    catalog::load_all_liked(&api, credential.as_ref()).await
                });
                return futures_box(fut);
            }
        }
        let api = self.api.clone();
        let credential = self.credential();
        let fut = self.run_request(async move {
            catalog::load(&api, &page, cursor, credential.as_ref()).await
        });
        futures_box(fut)
    }

    pub fn local_folders(&self) -> Vec<String> {
        self.local_folders.borrow().clone()
    }

    pub fn local_folders_count(&self) -> usize {
        self.local_folders.borrow().len()
    }

    pub fn local_sort(&self) -> LocalSort {
        self.local_sort.get()
    }

    pub fn set_local_sort(&self, sort: LocalSort) {
        self.local_sort.set(sort);
        self.save_settings();
    }

    pub fn liked_sort(&self) -> LikedSort {
        self.liked_sort.get()
    }

    pub fn set_liked_sort(&self, sort: LikedSort) {
        self.liked_sort.set(sort);
        self.save_settings();
    }

    pub fn home_page(&self) -> HomePage {
        self.home_page.get()
    }

    pub fn set_home_page(&self, home: HomePage) {
        self.home_page.set(home);
        self.home
            .set_tooltip_text(Some(&format!("主页（{}）", home.label())));
        self.save_settings();
    }

    pub fn go_home(self: &Rc<Self>) {
        self.set_lyrics_sheet_open(false);
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
        let target = self.home_page().to_page();
        if self.location.borrow().0 != target {
            self.open(target, true);
        }
    }

    fn save_settings(&self) {
        Settings {
            cover_gradient: self.theme.is_enabled(),
            top_bar_lyrics: self.player.top_bar_lyrics(),
            play_in_background: self.play_in_background.get(),
            auto_check_updates: self.auto_check_updates.get(),
            remember_window_size: self.remember_window_size.get(),
            window_size: self.window_size.get(),
            play_mode: self.player.play_mode(),
            local_folders: self.local_folders.borrow().clone(),
            local_sort: self.local_sort.get(),
            liked_sort: self.liked_sort.get(),
            home_page: self.home_page.get(),
        }
        .save();
    }

    pub fn set_cover_gradient(&self, enabled: bool) {
        self.theme.set_enabled(enabled);
        self.save_settings();
    }

    pub fn top_bar_lyrics(&self) -> bool {
        self.player.top_bar_lyrics()
    }

    pub fn set_top_bar_lyrics(&self, enabled: bool) {
        self.player.set_top_bar_lyrics(enabled);
        self.save_settings();
    }

    pub fn play_in_background(&self) -> bool {
        self.play_in_background.get()
    }

    pub fn set_play_in_background(&self, enabled: bool) {
        self.play_in_background.set(enabled);
        self.save_settings();
    }

    pub fn auto_check_updates(&self) -> bool {
        self.auto_check_updates.get()
    }

    pub fn set_auto_check_updates(&self, enabled: bool) {
        self.auto_check_updates.set(enabled);
        self.save_settings();
    }

    pub fn remember_window_size(&self) -> bool {
        self.remember_window_size.get()
    }

    pub fn set_remember_window_size(&self, enabled: bool) {
        self.remember_window_size.set(enabled);
        if enabled {
            self.capture_window_size();
        }
        self.save_settings();
    }

    pub fn capture_window_size(&self) {
        if !self.window.is_visible() {
            return;
        }
        let maximized = self.window.is_maximized();
        let mut size = self.window_size.get();
        size.maximized = maximized;
        if !maximized && !self.window.is_fullscreen() {
            let (width, height) = self.window.default_size();
            if width > 0 && height > 0 {
                size = WindowSize::clamped(width, height, false);
            }
        }
        self.window_size.set(size);
    }

    pub fn save_window_size(&self) {
        self.capture_window_size();
        if self.remember_window_size.get() {
            self.save_settings();
        }
    }

    pub fn available_update(&self) -> Option<crate::update::ReleaseInfo> {
        self.available_update.borrow().clone()
    }

    pub fn set_available_update(&self, release: Option<crate::update::ReleaseInfo>) {
        match &release {
            Some(info) => {
                self.update_banner
                    .set_title(&format!("发现新版本 EchoPlayer {}", info.tag));
                self.update_banner.set_revealed(true);
            }
            None => {
                self.update_banner.set_revealed(false);
            }
        }
        self.available_update.replace(release);
    }

    pub fn should_hide_on_close(&self) -> bool {
        should_hide_on_close(self.play_in_background.get())
    }

    pub fn set_play_mode(&self, mode: PlayMode) {
        self.player.set_play_mode(mode);
        self.save_settings();
    }

    pub fn cycle_play_mode(&self) {
        let next = self.player.play_mode().next();
        self.set_play_mode(next);
        self.report(&format!("播放模式：{}", next.label()));
    }

    pub fn report(&self, message: &str) {
        if let Some(toast) = self.toast.take() {
            toast.dismiss();
        }
        if !message.is_empty() {
            let toast = adw::Toast::new(message);
            toast.set_use_markup(false);
            self.toasts.add_toast(toast.clone());
            self.toast.replace(Some(toast));
        }
    }
}

fn futures_box<T>(
    fut: impl Future<Output = T> + 'static,
) -> std::pin::Pin<Box<dyn Future<Output = T> + 'static>> {
    Box::pin(fut)
}

struct SidebarAccountButton {
    button: gtk::Button,
    avatar: adw::Avatar,
    name: gtk::Label,
}

impl SidebarAccountButton {
    fn new() -> Self {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_valign(gtk::Align::Center);
        let avatar = adw::Avatar::new(26, None, true);
        let name = label("未登录", "sidebar-account-name");
        name.set_max_width_chars(12);
        row.append(&avatar);
        row.append(&name);

        let button = gtk::Button::builder()
            .child(&row)
            .action_name("win.qq-account")
            .valign(gtk::Align::Center)
            .build();
        button.add_css_class("flat");
        button.add_css_class("sidebar-account-button");

        let account_button = Self {
            button,
            avatar,
            name,
        };
        account_button.apply(None);
        account_button
    }

    fn apply(&self, account: Option<&Account>) {
        match account {
            Some(account) => {
                self.name.set_text(&account.name);
                self.name.remove_css_class("dim-label");
                self.avatar.set_text(Some(&account.name));
                self.avatar.set_custom_image(account.avatar.as_ref());
                self.button
                    .set_tooltip_text(Some(&format!("{} · 管理 QQ 音乐账号", account.name)));
                self.button
                    .update_property(&[gtk::accessible::Property::Label("管理 QQ 音乐账号")]);
            }
            None => {
                self.name.set_text("未登录");
                self.name.add_css_class("dim-label");
                self.avatar.set_text(None);
                self.avatar.set_custom_image(None::<&gdk::Paintable>);
                self.button.set_tooltip_text(Some("登录 QQ 音乐"));
                self.button
                    .update_property(&[gtk::accessible::Property::Label("登录 QQ 音乐")]);
            }
        }
    }
}

fn primary_menu_button() -> gtk::MenuButton {
    let menu = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text("主菜单")
        .build();
    menu.update_property(&[gtk::accessible::Property::Label("主菜单")]);
    menu
}

fn build_primary_popover(model: &gio::Menu) -> gtk::PopoverMenu {
    gtk::PopoverMenu::from_model(Some(model))
}

pub(super) fn build_radio_menu(action: &str, items: &[(&str, &str)]) -> gio::Menu {
    let menu = gio::Menu::new();
    for (item_label, target) in items {
        let item = gio::MenuItem::new(Some(item_label), None);
        item.set_action_and_target_value(Some(action), Some(&target.to_variant()));
        menu.append_item(&item);
    }
    menu
}

pub(super) fn header_radio_menu_button(
    icon: &str,
    tooltip: &str,
    model: &gio::Menu,
) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .build();
    button.add_css_class("flat");
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    let model = model.clone();
    button.set_create_popup_func(move |menu_btn| {
        let popover = gtk::PopoverMenu::from_model(Some(&model));
        menu_btn.set_popover(Some(&popover));
    });
    button
}

pub(super) fn remaining_auto_pages(loaded_pages: usize) -> usize {
    MAX_AUTO_PAGES.saturating_sub(loaded_pages)
}

fn should_hide_on_close(play_in_background: bool) -> bool {
    play_in_background
}

#[cfg(test)]
mod tests {
    use super::{MAX_AUTO_PAGES, remaining_auto_pages, should_hide_on_close};

    #[test]
    fn hides_on_close_whenever_background_mode_is_enabled() {
        assert!(!should_hide_on_close(false));
        assert!(should_hide_on_close(true));
    }

    #[test]
    fn remaining_auto_pages_saturates_at_limit() {
        assert_eq!(remaining_auto_pages(1), 19);
        assert_eq!(remaining_auto_pages(MAX_AUTO_PAGES), 0);
        assert_eq!(remaining_auto_pages(MAX_AUTO_PAGES + 5), 0);
    }

    #[test]
    fn build_radio_menu_sets_labels_actions_and_string_targets() {
        use adw::prelude::*;
        use gtk::gio;

        let menu = super::build_radio_menu(
            "win.local-tab",
            &[("全部歌曲", "tracks"), ("专辑", "albums")],
        );
        assert_eq!(menu.n_items(), 2);

        for (index, (expected_label, expected_target)) in
            [("全部歌曲", "tracks"), ("专辑", "albums")]
                .into_iter()
                .enumerate()
        {
            let idx = index as i32;
            let label = menu
                .item_attribute_value(idx, gio::MENU_ATTRIBUTE_LABEL, None)
                .and_then(|v| v.get::<String>());
            let action = menu
                .item_attribute_value(idx, gio::MENU_ATTRIBUTE_ACTION, None)
                .and_then(|v| v.get::<String>());
            let target = menu
                .item_attribute_value(idx, gio::MENU_ATTRIBUTE_TARGET, None)
                .and_then(|v| v.get::<String>());
            assert_eq!(label.as_deref(), Some(expected_label));
            assert_eq!(action.as_deref(), Some("win.local-tab"));
            assert_eq!(target.as_deref(), Some(expected_target));
        }
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn primary_menu_recreates_popover_on_each_popup() {
        use adw::prelude::*;
        use gtk::gio;

        adw::init().unwrap();
        let model = gio::Menu::new();
        model.append(Some("偏好设置"), Some("win.preferences"));

        let menu = super::primary_menu_button();
        assert!(menu.is_sensitive());
        assert!(menu.popover().is_none());

        menu.set_create_popup_func(move |btn| {
            let popover = super::build_primary_popover(&model);
            btn.set_popover(Some(&popover));
        });
        assert!(menu.is_sensitive());

        let window = gtk::Window::builder().child(&menu).build();
        window.present();

        menu.popup();
        let first = menu.popover().expect("first popup creates popover");
        menu.popdown();

        menu.popup();
        let second = menu.popover().expect("second popup creates popover");
        assert_ne!(first, second);

        menu.popdown();
        window.destroy();
    }
}
