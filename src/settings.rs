//! 定义播放模式和偏好设置，负责本地配置读写及偏好对话框。

use std::{collections::HashSet, fs, path::PathBuf, rc::Rc};

use adw::prelude::*;
use serde_json::json;

use crate::{
    catalog::{LocalTab, Page},
    ui::Ui,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalSort {
    #[default]
    Title,
    Artist,
    Album,
    ModifiedDesc,
}

impl LocalSort {
    pub const ALL: [Self; 4] = [Self::Title, Self::Artist, Self::Album, Self::ModifiedDesc];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::ModifiedDesc => "modified_desc",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "artist" => Self::Artist,
            "album" => Self::Album,
            "modified_desc" => Self::ModifiedDesc,
            _ => Self::Title,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Title => "按歌名",
            Self::Artist => "按歌手",
            Self::Album => "按专辑",
            Self::ModifiedDesc => "最近修改",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LikedSort {
    #[default]
    Default,
    Oldest,
    Title,
    Artist,
    Album,
}

impl LikedSort {
    pub const ALL: [Self; 5] = [
        Self::Default,
        Self::Oldest,
        Self::Title,
        Self::Artist,
        Self::Album,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Oldest => "oldest",
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "oldest" => Self::Oldest,
            "title" => Self::Title,
            "artist" => Self::Artist,
            "album" => Self::Album,
            _ => Self::Default,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "最近收藏",
            Self::Oldest => "最早收藏",
            Self::Title => "按歌名",
            Self::Artist => "按歌手",
            Self::Album => "按专辑",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HomePage {
    #[default]
    Liked,
    Local,
}

impl HomePage {
    pub const ALL: [Self; 2] = [Self::Liked, Self::Local];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Liked => "liked",
            Self::Local => "local",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "local" => Self::Local,
            _ => Self::Liked,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Liked => "收藏列表",
            Self::Local => "本地乐库",
        }
    }

    pub fn to_page(self) -> Page {
        match self {
            Self::Liked => Page::Liked,
            Self::Local => Page::Local {
                tab: LocalTab::Tracks,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayMode {
    #[default]
    Sequential,
    RepeatOne,
    Shuffle,
}

impl PlayMode {
    pub fn next(self) -> Self {
        match self {
            Self::Sequential => Self::RepeatOne,
            Self::RepeatOne => Self::Shuffle,
            Self::Shuffle => Self::Sequential,
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Sequential => "media-playlist-consecutive-symbolic",
            Self::RepeatOne => "media-playlist-repeat-song-symbolic",
            Self::Shuffle => "media-playlist-shuffle-symbolic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sequential => "顺序播放",
            Self::RepeatOne => "单曲循环",
            Self::Shuffle => "随机播放",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sequential => "sequential",
            Self::RepeatOne => "repeat_one",
            Self::Shuffle => "shuffle",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "repeat_one" => Self::RepeatOne,
            "shuffle" => Self::Shuffle,
            _ => Self::Sequential,
        }
    }

    pub fn mpris_loop_status(self) -> &'static str {
        match self {
            Self::RepeatOne => "Track",
            Self::Sequential | Self::Shuffle => "None",
        }
    }

    pub fn is_shuffle(self) -> bool {
        matches!(self, Self::Shuffle)
    }
}

pub const DEFAULT_WINDOW_WIDTH: i32 = 1180;
pub const DEFAULT_WINDOW_HEIGHT: i32 = 780;
pub const MIN_WINDOW_WIDTH: i32 = 360;
pub const MIN_WINDOW_HEIGHT: i32 = 480;
const MAX_WINDOW_WIDTH: i32 = 7680;
const MAX_WINDOW_HEIGHT: i32 = 4320;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSize {
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for WindowSize {
    fn default() -> Self {
        Self {
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
            maximized: false,
        }
    }
}

impl WindowSize {
    pub fn clamped(width: i32, height: i32, maximized: bool) -> Self {
        Self {
            width: width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH),
            height: height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT),
            maximized,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub cover_gradient: bool,
    pub top_bar_lyrics: bool,
    pub preload_next: bool,
    pub play_in_background: bool,
    pub auto_check_updates: bool,
    pub remember_window_size: bool,
    pub window_size: WindowSize,
    pub play_mode: PlayMode,
    pub local_folders: Vec<String>,
    pub local_sort: LocalSort,
    pub liked_sort: LikedSort,
    pub home_page: HomePage,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cover_gradient: true,
            top_bar_lyrics: true,
            preload_next: true,
            play_in_background: false,
            auto_check_updates: true,
            remember_window_size: true,
            window_size: WindowSize::default(),
            play_mode: PlayMode::Sequential,
            local_folders: Vec::new(),
            local_sort: LocalSort::Title,
            liked_sort: LikedSort::Default,
            home_page: HomePage::Liked,
        }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("citrus").join("settings.json"))
    }

    pub fn initial_window_size(&self) -> WindowSize {
        if self.remember_window_size {
            self.window_size
        } else {
            WindowSize::default()
        }
    }

    #[cfg(test)]
    pub fn from_json(raw: &str) -> Self {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
            return Self::default();
        };
        Self::from_value(value)
    }

    fn from_value(value: serde_json::Value) -> Self {
        let window_width = value["window_width"]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(DEFAULT_WINDOW_WIDTH);
        let window_height = value["window_height"]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(DEFAULT_WINDOW_HEIGHT);
        let window_maximized = value["window_maximized"].as_bool().unwrap_or(false);
        let mut seen_folders = HashSet::new();
        let local_folders = value["local_folders"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::trim))
                    .filter(|s| !s.is_empty())
                    .filter(|s| seen_folders.insert((*s).to_owned()))
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            cover_gradient: value["cover_gradient"].as_bool().unwrap_or(true),
            top_bar_lyrics: value["top_bar_lyrics"].as_bool().unwrap_or(true),
            preload_next: value["preload_next"].as_bool().unwrap_or(true),
            play_in_background: value["play_in_background"].as_bool().unwrap_or(false),
            auto_check_updates: value["auto_check_updates"].as_bool().unwrap_or(true),
            remember_window_size: value["remember_window_size"].as_bool().unwrap_or(true),
            window_size: WindowSize::clamped(window_width, window_height, window_maximized),
            play_mode: value["play_mode"]
                .as_str()
                .map(PlayMode::parse)
                .unwrap_or_default(),
            local_folders,
            local_sort: value["local_sort"]
                .as_str()
                .map(LocalSort::parse)
                .unwrap_or_default(),
            liked_sort: value["liked_sort"]
                .as_str()
                .map(LikedSort::parse)
                .unwrap_or_default(),
            home_page: value["home_page"]
                .as_str()
                .map(HomePage::parse)
                .unwrap_or_default(),
        }
    }

    pub fn to_json_value(&self) -> serde_json::Value {
        json!({
            "cover_gradient": self.cover_gradient,
            "top_bar_lyrics": self.top_bar_lyrics,
            "preload_next": self.preload_next,
            "play_in_background": self.play_in_background,
            "auto_check_updates": self.auto_check_updates,
            "remember_window_size": self.remember_window_size,
            "window_width": self.window_size.width,
            "window_height": self.window_size.height,
            "window_maximized": self.window_size.maximized,
            "play_mode": self.play_mode.as_str(),
            "local_folders": self.local_folders,
            "local_sort": self.local_sort.as_str(),
            "liked_sort": self.liked_sort.as_str(),
            "home_page": self.home_page.as_str(),
        })
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    fn load_from(path: &std::path::Path) -> Self {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("无法读取偏好设置：{e}");
                }
                return Self::default();
            }
        };
        if let Ok(value @ serde_json::Value::Object(_)) = serde_json::from_slice(&bytes) {
            return Self::from_value(value);
        }
        let backup = path.with_extension("json.corrupt");
        match fs::write(&backup, bytes) {
            Ok(()) => eprintln!("偏好设置文件已损坏，已备份至 {}", backup.display()),
            Err(e) => eprintln!("偏好设置文件已损坏，备份失败：{e}"),
        }
        Self::default()
    }
}

enum SettingsCommand {
    Save(Settings),
    Flush(std::sync::mpsc::SyncSender<()>),
}

// 后台串行落盘，合并短时间内的多次修改。窗口关闭或销毁时支持显式冲刷，
// 让最后一份设置立即写完，再退出进程。
pub(crate) struct SettingsWriter {
    sender: Option<std::sync::mpsc::Sender<SettingsCommand>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl SettingsWriter {
    pub fn new() -> Self {
        Self::start(Settings::path())
    }

    fn start(path: Option<PathBuf>) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel::<SettingsCommand>();
        let worker = std::thread::spawn(move || {
            while let Ok(cmd) = receiver.recv() {
                let (mut latest, mut flush_ack) = match cmd {
                    SettingsCommand::Save(settings) => (Some(settings), None),
                    SettingsCommand::Flush(ack) => {
                        let _ = ack.send(());
                        continue;
                    }
                };
                loop {
                    match receiver.recv_timeout(std::time::Duration::from_millis(80)) {
                        Ok(SettingsCommand::Save(next)) => latest = Some(next),
                        Ok(SettingsCommand::Flush(ack)) => {
                            flush_ack = Some(ack);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                if let (Some(path), Some(latest)) = (&path, latest)
                    && let Err(e) = crate::storage::save_pretty(path, &latest.to_json_value())
                {
                    eprintln!("无法保存偏好设置：{e}");
                }
                if let Some(ack) = flush_ack {
                    let _ = ack.send(());
                }
            }
        });
        Self {
            sender: Some(sender),
            worker: Some(worker),
        }
    }

    pub fn save(&self, settings: Settings) {
        if let Some(sender) = &self.sender
            && sender.send(SettingsCommand::Save(settings)).is_err()
        {
            eprintln!("偏好设置写入线程已停止");
        }
    }

    pub fn flush(&self) {
        let Some(sender) = &self.sender else {
            return;
        };
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
        if sender.send(SettingsCommand::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv();
        }
    }
}

impl Drop for SettingsWriter {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            eprintln!("偏好设置写入线程异常退出");
        }
    }
}

#[test]
fn settings_writer_flushes_latest_snapshot_on_flush_and_shutdown() {
    let dir = crate::local::tests::TestDir::new();
    let path = dir.0.join("settings.json");
    let writer = SettingsWriter::start(Some(path.clone()));
    writer.flush();
    writer.save(Settings::default());
    let first = Settings {
        cover_gradient: false,
        ..Settings::default()
    };
    writer.save(first.clone());
    writer.flush();
    assert_eq!(Settings::load_from(&path), first);

    let latest = Settings {
        cover_gradient: false,
        top_bar_lyrics: false,
        ..Settings::default()
    };
    writer.save(latest.clone());
    drop(writer);
    assert_eq!(Settings::load_from(&path), latest);
}

fn switch_row(
    ui: &Rc<Ui>,
    icon: &str,
    title: &str,
    tooltip: Option<&str>,
    active: bool,
    on_toggle: impl Fn(&Ui, bool) + 'static,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(title)
        .active(active)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name(icon));
    if let Some(tooltip) = tooltip {
        row.set_tooltip_text(Some(tooltip));
    }
    let weak_ui = Rc::downgrade(ui);
    row.connect_active_notify(move |row| {
        if let Some(ui) = weak_ui.upgrade() {
            on_toggle(&ui, row.is_active());
        }
    });
    row
}

pub fn show(ui: &Rc<Ui>) {
    let dialog = adw::PreferencesDialog::builder()
        .title("偏好设置")
        .content_width(480)
        .content_height(500)
        .build();
    let page = adw::PreferencesPage::builder()
        .title("常规")
        .icon_name("preferences-desktop-appearance-symbolic")
        .build();

    let general_group = adw::PreferencesGroup::builder().title("常规").build();
    let home_labels = HomePage::ALL.map(HomePage::label);
    let home_model = gtk::StringList::new(&home_labels);
    let home_selected = HomePage::ALL
        .iter()
        .position(|item| *item == ui.home_page())
        .unwrap_or(0) as u32;
    let home_row = adw::ComboRow::builder()
        .title("主页")
        .subtitle("点击左上角主页按钮及启动时打开的页面")
        .model(&home_model)
        .selected(home_selected)
        .build();
    home_row.add_prefix(&gtk::Image::from_icon_name("go-home-symbolic"));
    let weak_ui_home = Rc::downgrade(ui);
    home_row.connect_selected_notify(move |row| {
        if let Some(ui) = weak_ui_home.upgrade()
            && let Some(&next) = HomePage::ALL.get(row.selected() as usize)
        {
            ui.set_home_page(next);
        }
    });
    general_group.add(&home_row);
    general_group.add(&switch_row(
        ui,
        "image-x-generic-symbolic",
        "封面动态渐变背景",
        None,
        ui.theme.is_enabled(),
        |ui, enabled| ui.set_cover_gradient(enabled),
    ));
    general_group.add(&switch_row(
        ui,
        "window-restore-symbolic",
        "记住窗口大小",
        None,
        ui.remember_window_size(),
        |ui, enabled| ui.set_remember_window_size(enabled),
    ));
    general_group.add(&switch_row(
        ui,
        "media-playback-start-symbolic",
        "关闭窗口后继续播放",
        Some("关闭主窗口时隐藏到后台运行，按 Ctrl+Q 或从菜单「退出」可彻底关闭"),
        ui.play_in_background(),
        |ui, enabled| ui.set_play_in_background(enabled),
    ));
    general_group.add(&switch_row(
        ui,
        "format-justify-left-symbolic",
        "顶部栏同步显示歌词",
        Some("播放时通过 MPRIS 在桌面顶部栏同步当前歌词"),
        ui.top_bar_lyrics(),
        |ui, enabled| ui.set_top_bar_lyrics(enabled),
    ));
    general_group.add(&switch_row(
        ui,
        "go-next-symbolic",
        "预加载下一首歌曲",
        Some("当前歌曲即将播完时提前缓冲下一首音频、封面和歌词，减少切歌等待"),
        ui.preload_next(),
        |ui, enabled| ui.set_preload_next(enabled),
    ));
    page.add(&general_group);

    let local_group = adw::PreferencesGroup::builder().title("本地乐库").build();
    let folder_count = ui.local_folders_count();
    let folder_subtitle = if folder_count == 0 {
        "尚未添加目录".to_owned()
    } else {
        format!("已添加 {folder_count} 个目录")
    };
    let manage_folders_btn = gtk::Button::with_label("管理");
    manage_folders_btn.set_valign(gtk::Align::Center);
    let folders_row = adw::ActionRow::builder()
        .title("扫描目录")
        .subtitle(folder_subtitle)
        .activatable_widget(&manage_folders_btn)
        .build();
    folders_row.add_prefix(&gtk::Image::from_icon_name("folder-music-symbolic"));
    folders_row.add_suffix(&manage_folders_btn);

    let weak_ui_folders = Rc::downgrade(ui);
    let weak_dialog_folders = dialog.downgrade();
    manage_folders_btn.connect_clicked(move |_| {
        if let Some(dialog) = weak_dialog_folders.upgrade() {
            dialog.close();
        }
        if let Some(ui) = weak_ui_folders.upgrade() {
            ui.show_local_folders_dialog();
        }
    });
    local_group.add(&folders_row);
    page.add(&local_group);

    if !crate::is_flatpak() {
        let update_group = adw::PreferencesGroup::builder().title("更新").build();
        update_group.add(&switch_row(
            ui,
            "view-refresh-symbolic",
            "启动时自动检查更新",
            None,
            ui.auto_check_updates(),
            |ui, enabled| ui.set_auto_check_updates(enabled),
        ));

        let version_label = gtk::Label::new(Some(&format!("v{}", env!("CARGO_PKG_VERSION"))));
        version_label.add_css_class("dim-label");
        version_label.add_css_class("numeric");
        let check_now_btn = gtk::Button::with_label("立即检查");
        check_now_btn.set_valign(gtk::Align::Center);
        let check_suffix = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        check_suffix.set_valign(gtk::Align::Center);
        check_suffix.append(&version_label);
        check_suffix.append(&check_now_btn);

        let check_now_row = adw::ActionRow::builder()
            .title("检查更新")
            .activatable_widget(&check_now_btn)
            .build();
        check_now_row.add_prefix(&gtk::Image::from_icon_name(
            "software-update-available-symbolic",
        ));
        check_now_row.add_suffix(&check_suffix);

        let weak_ui_check = Rc::downgrade(ui);
        let weak_dialog = dialog.downgrade();
        check_now_btn.connect_clicked(move |_| {
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
            if let Some(ui) = weak_ui_check.upgrade() {
                crate::update::show(&ui);
            }
        });
        update_group.add(&check_now_row);
        page.add(&update_group);
    }

    dialog.add(&page);
    dialog.present(Some(&ui.window));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_mode_cycles_and_parses() {
        assert_eq!(PlayMode::Sequential.next(), PlayMode::RepeatOne);
        assert_eq!(PlayMode::RepeatOne.next(), PlayMode::Shuffle);
        assert_eq!(PlayMode::Shuffle.next(), PlayMode::Sequential);

        for mode in [PlayMode::Sequential, PlayMode::RepeatOne, PlayMode::Shuffle] {
            assert_eq!(PlayMode::parse(mode.as_str()), mode);
        }
        assert_eq!(PlayMode::parse("unknown"), PlayMode::Sequential);
        assert_eq!(PlayMode::RepeatOne.mpris_loop_status(), "Track");
        assert_eq!(PlayMode::Sequential.mpris_loop_status(), "None");
        assert!(PlayMode::Shuffle.is_shuffle());
        assert!(!PlayMode::Sequential.is_shuffle());
    }

    #[test]
    fn local_sort_parses_and_formats() {
        for sort in LocalSort::ALL {
            assert_eq!(LocalSort::parse(sort.as_str()), sort);
        }
        assert_eq!(LocalSort::parse("unknown"), LocalSort::Title);
    }

    #[test]
    fn liked_sort_parses_and_formats() {
        for sort in LikedSort::ALL {
            assert_eq!(LikedSort::parse(sort.as_str()), sort);
        }
        assert_eq!(LikedSort::parse("unknown"), LikedSort::Default);
    }

    #[test]
    fn home_page_parses_and_converts() {
        for home in HomePage::ALL {
            assert_eq!(HomePage::parse(home.as_str()), home);
        }
        assert_eq!(HomePage::parse("unknown"), HomePage::Liked);
        assert_eq!(HomePage::Liked.to_page(), Page::Liked);
        assert_eq!(
            HomePage::Local.to_page(),
            Page::Local {
                tab: LocalTab::Tracks,
            }
        );
    }

    #[test]
    fn settings_default_and_json_roundtrip() {
        let defaults = Settings::default();
        assert!(defaults.preload_next);
        assert!(!defaults.play_in_background);
        assert!(defaults.auto_check_updates);
        assert!(defaults.remember_window_size);
        assert_eq!(defaults.window_size, WindowSize::default());
        assert_eq!(defaults.initial_window_size(), WindowSize::default());
        assert!(defaults.local_folders.is_empty());
        assert_eq!(defaults.local_sort, LocalSort::Title);
        assert_eq!(defaults.liked_sort, LikedSort::Default);
        assert_eq!(defaults.home_page, HomePage::Liked);

        let legacy = Settings::from_json(r#"{"cover_gradient":false,"play_mode":"shuffle"}"#);
        assert!(!legacy.cover_gradient);
        assert!(legacy.top_bar_lyrics);
        assert!(legacy.preload_next);
        assert!(!legacy.play_in_background);
        assert!(legacy.auto_check_updates);
        assert!(legacy.remember_window_size);
        assert_eq!(legacy.window_size, WindowSize::default());
        assert_eq!(legacy.play_mode, PlayMode::Shuffle);
        assert!(legacy.local_folders.is_empty());
        assert_eq!(legacy.local_sort, LocalSort::Title);
        assert_eq!(legacy.liked_sort, LikedSort::Default);
        assert_eq!(legacy.home_page, HomePage::Liked);

        let dedup = Settings::from_json(
            r#"{"local_folders":[" /music/a ","","/music/a","/music/b"],"local_sort":"modified_desc","liked_sort":"artist","home_page":"local"}"#,
        );
        assert_eq!(dedup.local_folders, vec!["/music/a", "/music/b"]);
        assert_eq!(dedup.local_sort, LocalSort::ModifiedDesc);
        assert_eq!(dedup.liked_sort, LikedSort::Artist);
        assert_eq!(dedup.home_page, HomePage::Local);

        for flag in [false, true] {
            let window_size = WindowSize::clamped(1440, 900, flag);
            let original = Settings {
                cover_gradient: false,
                top_bar_lyrics: false,
                preload_next: flag,
                play_in_background: flag,
                auto_check_updates: !flag,
                remember_window_size: flag,
                window_size,
                play_mode: PlayMode::RepeatOne,
                local_folders: vec!["/home/user/Music".into(), "/mnt/flac".into()],
                local_sort: if flag {
                    LocalSort::Album
                } else {
                    LocalSort::Artist
                },
                liked_sort: if flag {
                    LikedSort::Album
                } else {
                    LikedSort::Oldest
                },
                home_page: if flag {
                    HomePage::Local
                } else {
                    HomePage::Liked
                },
            };
            let serialized = original.to_json_value().to_string();
            assert_eq!(Settings::from_json(&serialized), original);
            assert_eq!(
                original.initial_window_size(),
                if flag {
                    window_size
                } else {
                    WindowSize::default()
                }
            );
        }

        let clamped = WindowSize::clamped(100, 99_999, true);
        assert_eq!(clamped.width, MIN_WINDOW_WIDTH);
        assert_eq!(clamped.height, MAX_WINDOW_HEIGHT);
        assert!(clamped.maximized);

        assert_eq!(Settings::from_json("not json"), defaults);
    }

    #[test]
    fn load_from_backs_up_corrupt_settings_and_save_pretty_roundtrips() {
        let dir = crate::local::tests::TestDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, "{broken").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        assert_eq!(
            fs::read_to_string(path.with_extension("json.corrupt")).unwrap(),
            "{broken"
        );

        fs::write(&path, [0xff, 0xfe]).unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        assert_eq!(
            fs::read(path.with_extension("json.corrupt")).unwrap(),
            [0xff, 0xfe]
        );
        let custom = Settings {
            cover_gradient: false,
            local_folders: vec!["/music/a".into()],
            ..Settings::default()
        };
        crate::storage::save_pretty(&path, &custom.to_json_value()).unwrap();
        assert_eq!(Settings::load_from(&path), custom);
    }
}
