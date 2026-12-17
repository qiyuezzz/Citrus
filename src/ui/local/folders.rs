//! 扫描目录管理弹窗，目录变更统一保存并刷新乐库。
use super::Ui;
use crate::{
    local::shorten_home_path,
    ui::{clear_list, column, icon_button, label},
};
use adw::prelude::*;
use gtk::glib;
use std::{path::PathBuf, rc::Rc};

// 回调只持有控件的弱引用，关闭弹窗后到达的扫描结果不会延长控件生命周期。
#[derive(Clone)]
pub(super) struct FolderList {
    list: glib::WeakRef<gtk::ListBox>,
    stack: glib::WeakRef<gtk::Stack>,
    summary: glib::WeakRef<gtk::Label>,
}

impl FolderList {
    fn changed(&self, ui: &Rc<Ui>) {
        ui.save_settings();
        self.refresh(ui);
        ui.rescan_local(Some(self.clone()));
    }

    pub(super) fn refresh(&self, ui: &Rc<Ui>) {
        let (Some(list), Some(stack), Some(summary)) = (
            self.list.upgrade(),
            self.stack.upgrade(),
            self.summary.upgrade(),
        ) else {
            return;
        };
        clear_list(&list);
        let folders = ui.local.folders();
        if folders.is_empty() {
            stack.set_visible_child_name("empty");
            summary.set_text("尚未配置本地扫描目录");
            return;
        }
        stack.set_visible_child_name("list");
        let count = ui.local.library.cached_track_count();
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

            let view = self.clone();
            let weak = Rc::downgrade(ui);
            remove_btn.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade()
                    && ui.local.remove(&folder)
                {
                    view.changed(&ui);
                }
            });
            row.add_suffix(&remove_btn);
            list.append(&row);
        }
    }
}

impl Ui {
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

        let view = FolderList {
            list: list.downgrade(),
            stack: stack.downgrade(),
            summary: summary_label.downgrade(),
        };
        let add_folder_and_scan = {
            let ui_weak = Rc::downgrade(self);
            let view = view.clone();
            Rc::new(move |folder_str: String| {
                let Some(ui) = ui_weak.upgrade() else { return };
                if !ui.local.add(folder_str) {
                    ui.report("该目录已在本地乐库列表中");
                    return;
                }
                view.changed(&ui);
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

        view.refresh(self);
        rescan_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.rescan_local(Some(view.clone()));
            }
        ));
        dialog.present(Some(&self.window));
    }
}

fn default_music_dir() -> Option<PathBuf> {
    glib::user_special_dir(glib::UserDirectory::Music)
        .filter(|p| p.is_dir() && std::fs::read_dir(p).is_ok())
}

#[test]
#[ignore = "requires a GTK display"]
fn folder_list_refresh_replaces_rows_and_releases_closed_widgets() {
    use gtk::gio;
    adw::init().unwrap();
    let app = adw::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
    let view = {
        let list = gtk::ListBox::new();
        let stack = gtk::Stack::new();
        let summary = gtk::Label::new(None);
        stack.add_named(&list, Some("list"));
        stack.add_named(&gtk::Label::new(None), Some("empty"));
        let view = FolderList {
            list: list.downgrade(),
            stack: stack.downgrade(),
            summary: summary.downgrade(),
        };
        ui.local.set_test_folder("/music".into());
        view.refresh(&ui);
        view.refresh(&ui);
        assert_eq!(list.observe_children().n_items(), 1);
        assert_eq!(stack.visible_child_name().as_deref(), Some("list"));
        assert!(ui.local.remove("/music"));
        view.refresh(&ui);
        assert_eq!(stack.visible_child_name().as_deref(), Some("empty"));
        assert_eq!(list.observe_children().n_items(), 0);
        assert!(ui.local.add("/music".into()));
        view.refresh(&ui);
        view
    };
    assert!(view.list.upgrade().is_none());
    assert!(view.stack.upgrade().is_none());
    view.refresh(&ui);
    ui.window.destroy();
}
