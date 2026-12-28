//! 组装主窗口、导航栏和播放区域，初始化界面状态并连接交互事件。

use super::{
    LoadingSpinner, SidebarAccountButton, Ui, build_radio_menu, column, icon_button, label,
    primary_menu_button,
};
use crate::api::Api;
use crate::catalog::{LocalTab, Page};
use crate::player::Player;
use crate::settings::{LikedSort, LocalSort, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, Settings};
use crate::theme::CoverTheme;
use adw::prelude::*;
use gtk::{gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// 断点需高于双列歌单的最小内容宽度（约 508px），避免窄化窗口时先跳成单列再跳回双列。
const MEDIUM_BREAKPOINT_PX: i32 = 1060;
const COMPACT_BREAKPOINT_PX: i32 = 860;

impl Ui {
    pub fn new(app: &adw::Application, api: Api, runtime: tokio::runtime::Handle) -> Rc<Self> {
        let settings = Settings::load();
        let initial_size = settings.initial_window_size();
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Citrus")
            .default_width(initial_size.width)
            .default_height(initial_size.height)
            .width_request(MIN_WINDOW_WIDTH)
            .height_request(MIN_WINDOW_HEIGHT)
            .build();
        if initial_size.maximized {
            window.maximize();
        }

        let initial_page = settings.home_page.to_page();
        let window_title = adw::WindowTitle::new(initial_page.title(), "");
        let content_header = adw::HeaderBar::builder()
            .title_widget(&window_title)
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();

        let sidebar_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("显示 / 隐藏侧栏")
            .build();
        sidebar_toggle.update_property(&[gtk::accessible::Property::Label("显示 / 隐藏侧栏")]);
        let home = icon_button(
            "go-home-symbolic",
            &format!("主页（{}）", settings.home_page.label()),
        );
        let back = icon_button("go-previous-symbolic", "返回上一页");
        back.set_visible(false);
        content_header.pack_start(&sidebar_toggle);
        content_header.pack_start(&home);
        content_header.pack_start(&back);

        let refresh = icon_button("view-refresh-symbolic", "刷新");
        let header_actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        header_actions.set_valign(gtk::Align::Center);
        header_actions.set_visible(false);
        let search_toggle = gtk::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("搜索")
            .build();
        search_toggle.update_property(&[gtk::accessible::Property::Label("搜索")]);
        content_header.pack_end(&search_toggle);
        content_header.pack_end(&refresh);
        content_header.pack_end(&header_actions);

        let search = gtk::SearchEntry::builder()
            .placeholder_text("搜索歌曲、歌手或歌单")
            .hexpand(true)
            .build();
        let search_clamp = adw::Clamp::builder()
            .maximum_size(440)
            .child(&search)
            .build();
        let search_bar = gtk::SearchBar::builder()
            .child(&search_clamp)
            .show_close_button(false)
            .build();
        search_bar.connect_entry(&search);
        search_toggle
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();

        let update_banner = adw::Banner::builder()
            .button_label("查看更新")
            .revealed(false)
            .build();
        let banner = adw::Banner::builder()
            .title("QQ 音乐只返回了部分内容。")
            .revealed(false)
            .build();

        let primary_menu_model = gio::Menu::new();
        primary_menu_model.append(Some("偏好设置"), Some("win.preferences"));
        if !crate::is_flatpak() {
            primary_menu_model.append(Some("检查更新"), Some("win.check-updates"));
        }
        primary_menu_model.append(Some("关于 Citrus"), Some("win.about"));
        primary_menu_model.append(Some("退出"), Some("app.quit"));

        let music_hall_action = gio::SimpleAction::new_stateful(
            "music-hall-tab",
            Some(glib::VariantTy::STRING),
            &"0".to_variant(),
        );
        let music_hall_items: Vec<(&str, String)> = crate::catalog::MUSIC_HALL_LABELS
            .iter()
            .enumerate()
            .map(|(idx, &item_label)| (item_label, idx.to_string()))
            .collect();
        let music_hall_refs: Vec<(&str, &str)> = music_hall_items
            .iter()
            .map(|(item_label, target)| (*item_label, target.as_str()))
            .collect();
        let music_hall_menu_model = build_radio_menu("win.music-hall-tab", &music_hall_refs);

        let local_tab_action = gio::SimpleAction::new_stateful(
            "local-tab",
            Some(glib::VariantTy::STRING),
            &LocalTab::Tracks.key().to_variant(),
        );
        let local_tab_items: Vec<(&str, &str)> = LocalTab::ALL
            .iter()
            .map(|tab| (tab.label(), tab.key()))
            .collect();
        let local_tab_menu_model = build_radio_menu("win.local-tab", &local_tab_items);

        let local_sort_action = gio::SimpleAction::new_stateful(
            "local-sort",
            Some(glib::VariantTy::STRING),
            &settings.local_sort.as_str().to_variant(),
        );
        let local_sort_items: Vec<(&str, &str)> = LocalSort::ALL
            .iter()
            .map(|sort| (sort.label(), sort.as_str()))
            .collect();
        let local_sort_menu_model = build_radio_menu("win.local-sort", &local_sort_items);

        let liked_sort_action = gio::SimpleAction::new_stateful(
            "liked-sort",
            Some(glib::VariantTy::STRING),
            &settings.liked_sort.as_str().to_variant(),
        );
        let liked_sort_items: Vec<(&str, &str)> = LikedSort::ALL
            .iter()
            .map(|sort| (sort.label(), sort.as_str()))
            .collect();
        let liked_sort_menu_model = build_radio_menu("win.liked-sort", &liked_sort_items);

        let sidebar_header = adw::HeaderBar::builder()
            .show_title(true)
            .show_end_title_buttons(false)
            .build();
        let sidebar_account = SidebarAccountButton::new();
        let sidebar_menu = primary_menu_button();
        sidebar_header.pack_end(&sidebar_menu);

        let sidebar_list = gtk::ListBox::new();
        sidebar_list.add_css_class("navigation-sidebar");
        sidebar_list.set_selection_mode(gtk::SelectionMode::Single);
        sidebar_list.set_activate_on_single_click(true);

        let sidebar_items = [
            (Page::Charts, "view-grid-symbolic"),
            (
                Page::Local {
                    tab: LocalTab::Tracks,
                },
                "folder-music-symbolic",
            ),
            (Page::Liked, "starred-symbolic"),
            (Page::Daily, "x-office-calendar-symbolic"),
            (Page::Guess, "audio-headphones-symbolic"),
            (Page::PersonalFm, "network-wireless-symbolic"),
        ];
        let mut sidebar_pages = Vec::with_capacity(sidebar_items.len());
        for (page, icon) in sidebar_items {
            let row = gtk::ListBoxRow::new();
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            content.append(&gtk::Image::from_icon_name(icon));
            let text = label(page.title(), "nav-label");
            text.set_hexpand(true);
            content.append(&text);
            row.set_child(Some(&content));
            sidebar_list.append(&row);
            sidebar_pages.push(page);
        }
        sidebar_list.set_header_func(|row, _| {
            let title = match row.index() {
                0 => Some(("浏览", true)),
                1 => Some(("我的音乐", false)),
                _ => None,
            };
            if let Some((text, first)) = title {
                if row.header().is_none() {
                    let header = label(text, "sidebar-section-title");
                    header.add_css_class("caption-heading");
                    header.add_css_class("dim-label");
                    if first {
                        header.add_css_class("sidebar-section-first");
                    }
                    row.set_header(Some(&header));
                }
            } else if row.header().is_some() {
                row.set_header(None::<&gtk::Widget>);
            }
        });

        let shell = adw::ToolbarView::new();
        shell.add_css_class("citrus-shell");
        shell.set_bottom_bar_style(adw::ToolbarStyle::Flat);

        let player = Player::new(
            settings.top_bar_lyrics,
            settings.play_mode,
            settings.preload_next,
        );
        let theme = CoverTheme::new(
            shell.clone(),
            player.lyrics_sheet.clone(),
            settings.cover_gradient,
        );

        let owned_playlists_header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        owned_playlists_header.add_css_class("sidebar-playlist-header");
        let owned_title = label("自建歌单", "caption-heading");
        owned_title.add_css_class("dim-label");
        owned_title.set_hexpand(true);
        owned_title.set_valign(gtk::Align::Center);
        let sidebar_create_playlist = icon_button("list-add-symbolic", "新建歌单");
        sidebar_create_playlist.add_css_class("flat");
        sidebar_create_playlist.add_css_class("circular");
        sidebar_create_playlist.add_css_class("sidebar-add-button");
        sidebar_create_playlist.set_valign(gtk::Align::Center);
        owned_playlists_header.append(&owned_title);
        owned_playlists_header.append(&sidebar_create_playlist);

        let owned_playlists_empty = label("暂无自建歌单", "caption");
        owned_playlists_empty.add_css_class("dim-label");
        owned_playlists_empty.add_css_class("sidebar-empty-hint");
        owned_playlists_empty.set_visible(false);

        let owned_playlists_list = gtk::ListBox::new();
        owned_playlists_list.add_css_class("navigation-sidebar");
        owned_playlists_list.set_selection_mode(gtk::SelectionMode::Single);
        owned_playlists_list.set_activate_on_single_click(true);

        let owned_playlists_section = column(0);
        owned_playlists_section.set_visible(false);
        owned_playlists_section.append(&owned_playlists_header);
        owned_playlists_section.append(&owned_playlists_empty);
        owned_playlists_section.append(&owned_playlists_list);

        let collected_title = label("收藏歌单", "sidebar-section-title");
        collected_title.add_css_class("caption-heading");
        collected_title.add_css_class("dim-label");

        let collected_playlists_list = gtk::ListBox::new();
        collected_playlists_list.add_css_class("navigation-sidebar");
        collected_playlists_list.set_selection_mode(gtk::SelectionMode::Single);
        collected_playlists_list.set_activate_on_single_click(true);

        let collected_playlists_section = column(0);
        collected_playlists_section.set_visible(false);
        collected_playlists_section.append(&collected_title);
        collected_playlists_section.append(&collected_playlists_list);

        let sidebar_content = column(0);
        sidebar_content.append(&sidebar_list);
        sidebar_content.append(&owned_playlists_section);
        sidebar_content.append(&collected_playlists_section);

        let rail_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&sidebar_content)
            .build();
        let sidebar_footer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        sidebar_footer.add_css_class("sidebar-account-footer");
        sidebar_footer.append(&sidebar_account.button);

        let sidebar_frame = adw::ToolbarView::new();
        sidebar_frame.add_css_class("citrus-sidebar-frame");
        sidebar_frame.set_top_bar_style(adw::ToolbarStyle::Flat);
        sidebar_frame.set_bottom_bar_style(adw::ToolbarStyle::Flat);
        sidebar_frame.add_top_bar(&sidebar_header);
        sidebar_frame.set_content(Some(&rail_scroll));
        sidebar_frame.add_bottom_bar(&sidebar_footer);

        let sidebar_overlay = gtk::Overlay::new();
        sidebar_overlay.set_child(Some(&theme.drawer_backdrop));
        sidebar_overlay.add_overlay(&sidebar_frame);
        sidebar_overlay.set_measure_overlay(&sidebar_frame, true);

        let sidebar_page = adw::NavigationPage::builder()
            .title("Citrus")
            .tag("sidebar")
            .child(&sidebar_overlay)
            .build();

        let scroll = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        scroll.add_css_class("content-scroll");
        let content_view = column(0);
        content_view.set_hexpand(true);
        content_view.set_vexpand(true);

        let sub_header_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        sub_header_row.add_css_class("content-sub-header");
        sub_header_row.set_visible(false);
        let intro = label("", "dim-label");
        intro.set_hexpand(true);
        intro.set_ellipsize(pango::EllipsizeMode::None);
        intro.set_wrap(true);
        intro.set_valign(gtk::Align::Center);
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        tools.set_valign(gtk::Align::Center);
        sub_header_row.append(&intro);
        sub_header_row.append(&tools);
        let sub_header_clamp = adw::Clamp::builder()
            .maximum_size(920)
            .tightening_threshold(680)
            .child(&sub_header_row)
            .build();
        sub_header_row
            .bind_property("visible", &sub_header_clamp, "visible")
            .sync_create()
            .build();
        content_view.append(&sub_header_clamp);

        let inline_spinner_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inline_spinner_box.add_css_class("content-footer-bar");
        inline_spinner_box.set_halign(gtk::Align::Center);
        inline_spinner_box.set_visible(false);
        let inline_spinner = LoadingSpinner::new();
        let inline_loading_label = label("正在加载…", "dim-label");
        inline_spinner_box.append(&inline_spinner);
        inline_spinner_box.append(&inline_loading_label);

        content_view.append(&scroll);
        content_view.append(&inline_spinner_box);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        footer.add_css_class("content-footer-bar");
        footer.set_halign(gtk::Align::Center);
        footer.set_visible(false);
        content_view.append(&footer);

        let loading_box = column(12);
        loading_box.set_valign(gtk::Align::Center);
        loading_box.set_halign(gtk::Align::Center);
        let page_spinner = LoadingSpinner::new();
        page_spinner.set_size_request(32, 32);
        let loading_label = label("正在加载…", "dim-label");
        loading_label.set_halign(gtk::Align::Center);
        loading_box.append(&page_spinner);
        loading_box.append(&loading_label);

        let status_page = adw::StatusPage::builder().vexpand(true).build();

        let content_stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(150)
            .hexpand(true)
            .vexpand(true)
            .build();
        content_stack.add_named(&content_view, Some("content"));
        content_stack.add_named(&loading_box, Some("loading"));
        content_stack.add_named(&status_page, Some("status"));

        let content_frame = adw::ToolbarView::new();
        content_frame.add_css_class("citrus-content-frame");
        content_frame.set_top_bar_style(adw::ToolbarStyle::Flat);
        content_frame.set_hexpand(true);
        content_frame.add_top_bar(&content_header);
        content_frame.add_top_bar(&search_bar);
        content_frame.add_top_bar(&update_banner);
        content_frame.add_top_bar(&banner);
        content_frame.set_content(Some(&content_stack));

        let main_panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        main_panes.append(&content_frame);
        main_panes.append(&player.side_panel);

        let split = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_page)
            .content(&main_panes)
            .min_sidebar_width(190.0)
            .max_sidebar_width(220.0)
            .sidebar_width_unit(adw::LengthUnit::Px)
            .sidebar_width_fraction(0.20)
            .build();
        sidebar_toggle
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();

        // 两个断点均在中间栏仍能容纳双列歌曲前触发，避免缩小窗口时先变单列又跳回双列。
        let medium = adw::Breakpoint::new(
            adw::BreakpointCondition::parse(&format!("max-width: {MEDIUM_BREAKPOINT_PX}px"))
                .expect("有效的中等宽度断点"),
        );
        medium.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(medium);

        let compact = adw::Breakpoint::new(
            adw::BreakpointCondition::parse(&format!("max-width: {COMPACT_BREAKPOINT_PX}px"))
                .expect("有效的窄窗口断点"),
        );
        compact.add_setter(&split, "collapsed", Some(&true.to_value()));
        compact.add_setter(&player.side_panel, "visible", Some(&false.to_value()));
        compact.add_setter(&player.mini_bar, "visible", Some(&true.to_value()));
        compact.add_setter(
            &content_header,
            "show-end-title-buttons",
            Some(&true.to_value()),
        );
        window.add_breakpoint(compact);

        let sync_drawer = glib::clone!(
            #[weak]
            sidebar_frame,
            #[weak]
            theme,
            move |split: &adw::OverlaySplitView| {
                let collapsed = split.is_collapsed();
                if collapsed {
                    sidebar_frame.add_css_class("drawer-mode");
                } else {
                    sidebar_frame.remove_css_class("drawer-mode");
                }
                theme.set_drawer_mode(collapsed);
            }
        );
        sync_drawer(&split);
        split.connect_collapsed_notify(sync_drawer);

        let sync_title_buttons = glib::clone!(
            #[weak]
            sidebar_header,
            #[weak]
            content_header,
            move |split: &adw::OverlaySplitView| {
                let sidebar_pinned =
                    sidebar_owns_start_title_buttons(split.is_collapsed(), split.shows_sidebar());
                let start_buttons = gtk::Settings::default()
                    .and_then(|settings| settings.gtk_decoration_layout())
                    .map(|layout| start_title_button_count(Some(layout.as_str())))
                    .unwrap_or(0);
                sidebar_header.set_show_start_title_buttons(sidebar_pinned);
                sidebar_header.set_show_title(sidebar_shows_title(sidebar_pinned, start_buttons));
                content_header.set_show_start_title_buttons(!sidebar_pinned);
            }
        );
        sync_title_buttons(&split);
        split.connect_collapsed_notify(sync_title_buttons.clone());
        split.connect_show_sidebar_notify(sync_title_buttons.clone());
        if let Some(gtk_settings) = gtk::Settings::default() {
            gtk_settings.connect_gtk_decoration_layout_notify(glib::clone!(
                #[weak]
                split,
                move |_| {
                    sync_title_buttons(&split);
                }
            ));
        }

        shell.set_content(Some(&split));
        shell.add_bottom_bar(&player.mini_bar);

        let root_overlay = gtk::Overlay::new();
        root_overlay.set_child(Some(&theme.backdrop));
        root_overlay.add_overlay(&shell);
        root_overlay.set_measure_overlay(&shell, true);

        let lyrics_sheet_overlay = gtk::Overlay::new();
        lyrics_sheet_overlay.set_child(Some(&theme.sheet_backdrop));
        lyrics_sheet_overlay.add_overlay(&player.lyrics_sheet);
        lyrics_sheet_overlay.set_measure_overlay(&player.lyrics_sheet, true);

        let window_stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::OverUpDown)
            .transition_duration(260)
            .hhomogeneous(false)
            .vhomogeneous(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        window_stack.add_named(&root_overlay, Some("main"));
        window_stack.add_named(&lyrics_sheet_overlay, Some("lyrics"));
        window_stack.set_visible_child_name("main");

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&window_stack));
        window.set_content(Some(&toasts));

        let ui = Rc::new(Self {
            window,
            api,
            runtime,
            settings_writer: crate::settings::SettingsWriter::new(),
            player,
            theme,
            play_in_background: Cell::new(settings.play_in_background),
            auto_check_updates: Cell::new(settings.auto_check_updates),
            remember_window_size: Cell::new(settings.remember_window_size),
            window_size: Cell::new(settings.window_size),
            local: super::local::LocalState::new(settings.local_folders, settings.local_sort),
            liked: super::liked::LikedState::new(settings.liked_sort),
            home_page: Cell::new(settings.home_page),
            account: RefCell::new(None),
            account_epoch: Cell::new(0),
            restoring_account: Cell::new(false),
            artwork_cache: Default::default(),
            sidebar_account,
            sidebar_menu,
            primary_menu_model,
            music_hall_action,
            music_hall_menu_model,
            local_tab_action,
            local_tab_menu_model,
            local_sort_action,
            local_sort_menu_model,
            liked_sort_action,
            liked_sort_menu_model,
            toasts,
            toast: RefCell::new(None),
            window_stack,
            split,
            window_title,
            search_bar,
            search,
            update_banner,
            available_update: RefCell::new(None),
            banner,
            sidebar_list,
            sidebar_pages,
            sidebar_create_playlist,
            owned_playlists_section,
            owned_playlists_empty,
            owned_playlists_list,
            owned_playlist_pages: RefCell::new(Vec::new()),
            collected_playlists_section,
            collected_playlists_list,
            collected_playlist_pages: RefCell::new(Vec::new()),
            sidebar_playlist_request: Cell::new(0),
            content_stack,
            status_page,
            page_spinner,
            loading_label,
            inline_spinner_box,
            inline_spinner,
            sub_header_row,
            intro,
            home,
            back,
            refresh,
            header_actions,
            tools,
            scroll,
            footer,
            location: RefCell::new((initial_page, 0)),
            history: RefCell::new(Vec::new()),
            view_request: Cell::new(0),
            track_list: RefCell::new(None),
            card_grid: RefCell::new(None),
            next_cursor: Cell::new(None),
            loading_more: Cell::new(false),
            loaded_pages: Cell::new(1),
            queue_feed: RefCell::new(None),
            queue_scan: RefCell::new(None),
        });

        ui.connect(app);
        ui
    }
}

fn sidebar_owns_start_title_buttons(collapsed: bool, show_sidebar: bool) -> bool {
    !collapsed && show_sidebar
}

fn start_title_button_count(layout: Option<&str>) -> usize {
    let Some(layout) = layout else {
        return 0;
    };
    let start = layout.split(':').next().unwrap_or("");
    start
        .split(',')
        .map(str::trim)
        .filter(|token| matches!(*token, "close" | "minimize" | "maximize" | "icon"))
        .count()
}

fn sidebar_shows_title(sidebar_pinned: bool, start_button_count: usize) -> bool {
    !sidebar_pinned || start_button_count <= 1
}

#[cfg(test)]
mod tests {
    use super::{
        COMPACT_BREAKPOINT_PX, MEDIUM_BREAKPOINT_PX, sidebar_owns_start_title_buttons,
        sidebar_shows_title, start_title_button_count,
    };
    use crate::settings::{DEFAULT_WINDOW_WIDTH, MIN_WINDOW_WIDTH};

    #[test]
    fn start_title_buttons_stay_visible_when_sidebar_collapses_or_hides() {
        assert!(sidebar_owns_start_title_buttons(false, true));
        assert!(!sidebar_owns_start_title_buttons(false, false));
        assert!(!sidebar_owns_start_title_buttons(true, true));
        assert!(!sidebar_owns_start_title_buttons(true, false));
    }

    #[test]
    fn sidebar_title_hides_only_when_multiple_left_window_buttons_occupy_header() {
        assert_eq!(start_title_button_count(None), 0);
        assert_eq!(
            start_title_button_count(Some(":minimize,maximize,close")),
            0
        );
        assert_eq!(
            start_title_button_count(Some("menu:minimize,maximize,close")),
            0
        );
        assert_eq!(start_title_button_count(Some("close:minimize,maximize")), 1);
        assert_eq!(
            start_title_button_count(Some("close,minimize,maximize:")),
            3
        );
        assert_eq!(
            start_title_button_count(Some("close,minimize,maximize:menu")),
            3
        );
        assert_eq!(start_title_button_count(Some("icon,close:")), 2);

        assert!(sidebar_shows_title(true, 0));
        assert!(sidebar_shows_title(true, 1));
        assert!(!sidebar_shows_title(true, 2));
        assert!(!sidebar_shows_title(true, 3));
        assert!(sidebar_shows_title(false, 3));
    }

    #[test]
    fn breakpoints_preserve_two_columns_until_pane_collapses() {
        const TWO_COLUMN_MIN_CONTENT_WIDTH: i32 = 508;
        const SIDE_PANEL_WIDTH: i32 = 321;
        const MAX_SIDEBAR_WIDTH: i32 = 220;

        const {
            assert!(DEFAULT_WINDOW_WIDTH > MEDIUM_BREAKPOINT_PX);
            assert!(MEDIUM_BREAKPOINT_PX > COMPACT_BREAKPOINT_PX);
            assert!(COMPACT_BREAKPOINT_PX > MIN_WINDOW_WIDTH);
            assert!(
                MEDIUM_BREAKPOINT_PX - MAX_SIDEBAR_WIDTH - SIDE_PANEL_WIDTH
                    >= TWO_COLUMN_MIN_CONTENT_WIDTH
            );
            assert!(COMPACT_BREAKPOINT_PX - SIDE_PANEL_WIDTH >= TWO_COLUMN_MIN_CONTENT_WIDTH);
        }
    }
}
