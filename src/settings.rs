//! 定义播放模式和偏好设置，负责本地配置读写及偏好对话框。

use std::{fs, path::PathBuf, rc::Rc};

use adw::prelude::*;
use serde_json::json;

use crate::ui::Ui;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub cover_gradient: bool,
    pub top_bar_lyrics: bool,
    pub play_in_background: bool,
    pub auto_check_updates: bool,
    pub remember_window_size: bool,
    pub window_size: WindowSize,
    pub play_mode: PlayMode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cover_gradient: true,
            top_bar_lyrics: true,
            play_in_background: false,
            auto_check_updates: true,
            remember_window_size: true,
            window_size: WindowSize::default(),
            play_mode: PlayMode::Sequential,
        }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("echoplayer").join("settings.json"))
    }

    pub fn initial_window_size(&self) -> WindowSize {
        if self.remember_window_size {
            self.window_size
        } else {
            WindowSize::default()
        }
    }

    pub fn from_json(raw: &str) -> Self {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
            return Self::default();
        };
        let window_width = value["window_width"]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(DEFAULT_WINDOW_WIDTH);
        let window_height = value["window_height"]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(DEFAULT_WINDOW_HEIGHT);
        let window_maximized = value["window_maximized"].as_bool().unwrap_or(false);
        Self {
            cover_gradient: value["cover_gradient"].as_bool().unwrap_or(true),
            top_bar_lyrics: value["top_bar_lyrics"].as_bool().unwrap_or(true),
            play_in_background: value["play_in_background"].as_bool().unwrap_or(false),
            auto_check_updates: value["auto_check_updates"].as_bool().unwrap_or(true),
            remember_window_size: value["remember_window_size"].as_bool().unwrap_or(true),
            window_size: WindowSize::clamped(window_width, window_height, window_maximized),
            play_mode: value["play_mode"]
                .as_str()
                .map(PlayMode::parse)
                .unwrap_or_default(),
        }
    }

    pub fn to_json_value(&self) -> serde_json::Value {
        json!({
            "cover_gradient": self.cover_gradient,
            "top_bar_lyrics": self.top_bar_lyrics,
            "play_in_background": self.play_in_background,
            "auto_check_updates": self.auto_check_updates,
            "remember_window_size": self.remember_window_size,
            "window_width": self.window_size.width,
            "window_height": self.window_size.height,
            "window_maximized": self.window_size.maximized,
            "play_mode": self.play_mode.as_str(),
        })
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_json(&raw)
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = self.to_json_value();
        if let Ok(serialized) = serde_json::to_string_pretty(&body) {
            let _ = fs::write(path, serialized);
        }
    }
}

pub fn show(ui: &Rc<Ui>) {
    let dialog = adw::PreferencesDialog::builder().title("偏好设置").build();
    let page = adw::PreferencesPage::builder()
        .title("外观")
        .icon_name("preferences-desktop-appearance-symbolic")
        .build();
    let group = adw::PreferencesGroup::builder()
        .title("外观")
        .description("自定义播放器视觉效果")
        .build();

    let gradient_row = adw::SwitchRow::builder()
        .title("封面动态渐变背景")
        .subtitle("根据当前播放歌曲的专辑封面提取主色调，为窗口呈现柔和渐变背景")
        .active(ui.theme.is_enabled())
        .build();

    let weak_ui = Rc::downgrade(ui);
    gradient_row.connect_active_notify(move |row| {
        if let Some(ui) = weak_ui.upgrade() {
            ui.set_cover_gradient(row.is_active());
        }
    });

    group.add(&gradient_row);

    let remember_size_row = adw::SwitchRow::builder()
        .title("记住窗口大小")
        .subtitle("下次启动时恢复上次关闭时的窗口尺寸和最大化状态")
        .active(ui.remember_window_size())
        .build();
    let weak_ui_size = Rc::downgrade(ui);
    remember_size_row.connect_active_notify(move |row| {
        if let Some(ui) = weak_ui_size.upgrade() {
            ui.set_remember_window_size(row.is_active());
        }
    });
    group.add(&remember_size_row);
    page.add(&group);

    let integration_group = adw::PreferencesGroup::builder()
        .title("播放与系统集成")
        .build();
    let background_row = adw::SwitchRow::builder()
        .title("关闭窗口后继续播放")
        .subtitle("正在播放时关闭主窗口将隐藏到后台继续播放，可通过应用图标或系统媒体控制重新打开；按 Ctrl+Q 或菜单中的「退出」可彻底退出")
        .active(ui.play_in_background())
        .build();
    let weak_ui_background = Rc::downgrade(ui);
    background_row.connect_active_notify(move |row| {
        if let Some(ui) = weak_ui_background.upgrade() {
            ui.set_play_in_background(row.is_active());
        }
    });
    integration_group.add(&background_row);

    let top_bar_row = adw::SwitchRow::builder()
        .title("顶部栏同步显示歌词")
        .subtitle("播放时通过 MPRIS 同步当前句歌词，在 GNOME 顶部栏及媒体控制扩展中显示")
        .active(ui.top_bar_lyrics())
        .build();
    let weak_ui_lyrics = Rc::downgrade(ui);
    top_bar_row.connect_active_notify(move |row| {
        if let Some(ui) = weak_ui_lyrics.upgrade() {
            ui.set_top_bar_lyrics(row.is_active());
        }
    });
    integration_group.add(&top_bar_row);
    page.add(&integration_group);

    let update_group = adw::PreferencesGroup::builder().title("更新").build();
    let auto_update_row = adw::SwitchRow::builder()
        .title("启动时自动检查更新")
        .subtitle("打开应用时在后台检查 GitHub Releases 是否有新版本")
        .active(ui.auto_check_updates())
        .build();
    let weak_ui_auto_update = Rc::downgrade(ui);
    auto_update_row.connect_active_notify(move |row| {
        if let Some(ui) = weak_ui_auto_update.upgrade() {
            ui.set_auto_check_updates(row.is_active());
        }
    });
    update_group.add(&auto_update_row);

    let check_now_btn = gtk::Button::with_label("立即检查");
    check_now_btn.add_css_class("pill");
    check_now_btn.set_valign(gtk::Align::Center);
    let check_now_row = adw::ActionRow::builder()
        .title("检查更新")
        .subtitle(format!("当前版本 v{}", env!("CARGO_PKG_VERSION")))
        .activatable_widget(&check_now_btn)
        .build();
    check_now_row.add_suffix(&check_now_btn);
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
    fn settings_default_and_json_roundtrip() {
        let defaults = Settings::default();
        assert!(!defaults.play_in_background);
        assert!(defaults.auto_check_updates);
        assert!(defaults.remember_window_size);
        assert_eq!(defaults.window_size, WindowSize::default());
        assert_eq!(defaults.initial_window_size(), WindowSize::default());

        let legacy = Settings::from_json(r#"{"cover_gradient":false,"play_mode":"shuffle"}"#);
        assert!(!legacy.cover_gradient);
        assert!(legacy.top_bar_lyrics);
        assert!(!legacy.play_in_background);
        assert!(legacy.auto_check_updates);
        assert!(legacy.remember_window_size);
        assert_eq!(legacy.window_size, WindowSize::default());
        assert_eq!(legacy.play_mode, PlayMode::Shuffle);

        for flag in [false, true] {
            let window_size = WindowSize::clamped(1440, 900, flag);
            let original = Settings {
                cover_gradient: false,
                top_bar_lyrics: false,
                play_in_background: flag,
                auto_check_updates: !flag,
                remember_window_size: flag,
                window_size,
                play_mode: PlayMode::RepeatOne,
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
}
