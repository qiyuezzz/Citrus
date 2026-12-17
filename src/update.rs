//! 管理应用更新检查、下载进度对话框以及本地安装程序唤起。

mod release;
mod sha256;

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use adw::prelude::*;
use gtk::{gio, glib, pango};

pub use release::ReleaseInfo;
use release::{
    CURRENT_VERSION, CheckOutcome, DownloadProgress, DownloadStage, DownloadedPackage,
    RELEASES_PAGE_URL, check_for_update, download_package, format_bytes,
    format_release_notes_markup,
};

use crate::ui::{LoadingSpinner, Ui, column, label};

pub fn schedule_startup_check(ui: &Rc<Ui>) {
    if crate::is_flatpak() || !ui.auto_check_updates() {
        return;
    }
    let weak = Rc::downgrade(ui);
    glib::timeout_add_local_once(Duration::from_secs(2), move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if !ui.auto_check_updates() {
            return;
        }
        let task = ui.runtime.spawn(check_for_update());
        let weak_ui = Rc::downgrade(&ui);
        glib::spawn_future_local(async move {
            let Ok(Ok(CheckOutcome::Available(info))) = task.await else {
                return;
            };
            if let Some(ui) = weak_ui.upgrade() {
                ui.set_available_update(Some(*info));
            }
        });
    });
}

pub fn show(ui: &Rc<Ui>) {
    if crate::is_flatpak() {
        return;
    }
    present_dialog(ui, None);
}

pub fn show_cached_or_check(ui: &Rc<Ui>) {
    if crate::is_flatpak() {
        return;
    }
    let cached = ui.available_update();
    present_dialog(ui, cached);
}

struct UpdateDialog {
    ui: Weak<Ui>,
    closed: Cell<bool>,
    stack: gtk::Stack,
    spinner: LoadingSpinner,
    generation: Cell<u64>,
    download_abort: RefCell<Option<tokio::task::AbortHandle>>,
    current_release: RefCell<Option<ReleaseInfo>>,
    downloaded_path: RefCell<Option<PathBuf>>,
    install_command: RefCell<Option<String>>,
    up_to_date_detail: gtk::Label,
    error_detail: gtk::Label,
    available_heading: gtk::Label,
    available_meta: gtk::Label,
    notes_label: gtk::Label,
    package_label: gtk::Label,
    progress_box: gtk::Box,
    progress_bar: gtk::ProgressBar,
    progress_label: gtk::Label,
    download_error: gtk::Label,
    ready_box: gtk::Box,
    ready_status: gtk::Label,
    command_box: gtk::Box,
    command_label: gtk::Label,
    download_btn: gtk::Button,
    recheck_btn: gtk::Button,
}

fn present_dialog(ui: &Rc<Ui>, initial_release: Option<ReleaseInfo>) {
    let dialog = adw::Dialog::builder()
        .title("软件更新")
        .follows_content_size(true)
        .build();

    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(150)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .build();

    let body = column(16);
    body.add_css_class("update-dialog-body");
    body.append(&stack);

    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .min_content_width(420)
        .max_content_width(500)
        .child(&body)
        .build();

    let frame = adw::ToolbarView::new();
    frame.add_top_bar(&adw::HeaderBar::new());
    frame.set_content(Some(&scroll));
    dialog.set_child(Some(&frame));

    // 1. Checking page
    let checking_box = column(12);
    checking_box.set_halign(gtk::Align::Center);
    checking_box.set_valign(gtk::Align::Center);
    let spinner = LoadingSpinner::new();
    spinner.set_size_request(32, 32);
    let checking_title = label("正在检查更新…", "title-3");
    checking_title.set_halign(gtk::Align::Center);
    let checking_sub = label(&format!("当前版本 v{CURRENT_VERSION}"), "dim-label");
    checking_sub.set_halign(gtk::Align::Center);
    checking_box.append(&spinner);
    checking_box.append(&checking_title);
    checking_box.append(&checking_sub);
    stack.add_named(&checking_box, Some("checking"));

    // 2. Up-to-date page
    let up_to_date_box = column(12);
    up_to_date_box.set_halign(gtk::Align::Center);
    let ok_icon = gtk::Image::from_icon_name("emblem-ok-symbolic");
    ok_icon.set_pixel_size(48);
    ok_icon.add_css_class("success");
    let ok_title = label("已是最新版本", "title-2");
    ok_title.set_halign(gtk::Align::Center);
    let up_to_date_detail = wrapped_center_label(&format!("当前版本 v{CURRENT_VERSION}"));
    let up_to_date_recheck = gtk::Button::with_label("重新检查");
    up_to_date_recheck.add_css_class("pill");
    up_to_date_recheck.set_halign(gtk::Align::Center);
    up_to_date_box.append(&ok_icon);
    up_to_date_box.append(&ok_title);
    up_to_date_box.append(&up_to_date_detail);
    up_to_date_box.append(&up_to_date_recheck);
    stack.add_named(&up_to_date_box, Some("up_to_date"));

    // 3. Error page
    let error_box = column(12);
    error_box.set_halign(gtk::Align::Center);
    let err_icon = gtk::Image::from_icon_name("network-error-symbolic");
    err_icon.set_pixel_size(48);
    let err_title = label("检查更新失败", "title-2");
    err_title.set_halign(gtk::Align::Center);
    let error_detail = wrapped_center_label("");
    let err_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    err_actions.set_halign(gtk::Align::Center);
    let retry_btn = gtk::Button::with_label("重试");
    retry_btn.add_css_class("pill");
    retry_btn.add_css_class("suggested-action");
    let err_releases_btn = gtk::Button::with_label("前往发布页");
    err_releases_btn.add_css_class("pill");
    err_actions.append(&retry_btn);
    err_actions.append(&err_releases_btn);
    error_box.append(&err_icon);
    error_box.append(&err_title);
    error_box.append(&error_detail);
    error_box.append(&err_actions);
    stack.add_named(&error_box, Some("error"));

    // 4. Available page
    let available_box = column(12);
    let available_heading = label("", "title-2");
    available_heading.set_wrap(true);
    available_heading.set_ellipsize(pango::EllipsizeMode::None);
    let available_meta = label("", "dim-label");
    available_meta.set_wrap(true);
    available_meta.set_ellipsize(pango::EllipsizeMode::None);

    let notes_heading = label("更新内容", "heading");
    let notes_label = gtk::Label::builder()
        .xalign(0.0)
        .yalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .selectable(true)
        .build();
    notes_label.add_css_class("update-notes-text");
    let notes_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(240)
        .propagate_natural_height(true)
        .child(&notes_label)
        .build();
    notes_scroll.add_css_class("card");
    notes_scroll.add_css_class("update-notes-frame");

    let package_label = label("", "caption");
    package_label.add_css_class("dim-label");
    package_label.set_wrap(true);
    package_label.set_ellipsize(pango::EllipsizeMode::None);

    let progress_bar = gtk::ProgressBar::new();
    let progress_label = label("", "caption");
    progress_label.add_css_class("dim-label");
    let progress_box = column(6);
    progress_box.set_visible(false);
    progress_box.append(&progress_bar);
    progress_box.append(&progress_label);

    let download_error = label("", "caption");
    download_error.add_css_class("error");
    download_error.set_wrap(true);
    download_error.set_ellipsize(pango::EllipsizeMode::None);
    download_error.set_visible(false);

    let ready_status = label("", "caption");
    ready_status.add_css_class("success");
    ready_status.set_wrap(true);
    ready_status.set_ellipsize(pango::EllipsizeMode::None);

    let command_label = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::Char)
        .selectable(true)
        .hexpand(true)
        .build();
    command_label.add_css_class("monospace");
    command_label.add_css_class("caption");
    let copy_cmd_btn = gtk::Button::with_label("复制命令");
    copy_cmd_btn.add_css_class("flat");
    copy_cmd_btn.set_valign(gtk::Align::Center);
    let command_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    command_box.add_css_class("card");
    command_box.add_css_class("update-command-box");
    command_box.append(&command_label);
    command_box.append(&copy_cmd_btn);

    let ready_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let install_btn = gtk::Button::with_label("打开安装程序");
    install_btn.add_css_class("pill");
    install_btn.add_css_class("suggested-action");
    let folder_btn = gtk::Button::with_label("打开所在文件夹");
    folder_btn.add_css_class("pill");
    ready_buttons.append(&install_btn);
    ready_buttons.append(&folder_btn);

    let ready_box = column(8);
    ready_box.set_visible(false);
    ready_box.append(&ready_status);
    ready_box.append(&command_box);
    ready_box.append(&ready_buttons);

    let action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let download_btn = gtk::Button::with_label("下载安装包");
    download_btn.add_css_class("pill");
    download_btn.add_css_class("suggested-action");
    let releases_btn = gtk::Button::with_label("前往发布页");
    releases_btn.add_css_class("pill");
    let recheck_btn = gtk::Button::with_label("重新检查");
    recheck_btn.add_css_class("pill");
    action_row.append(&download_btn);
    action_row.append(&releases_btn);
    action_row.append(&recheck_btn);

    available_box.append(&available_heading);
    available_box.append(&available_meta);
    available_box.append(&notes_heading);
    available_box.append(&notes_scroll);
    available_box.append(&package_label);
    available_box.append(&progress_box);
    available_box.append(&download_error);
    available_box.append(&ready_box);
    available_box.append(&action_row);
    stack.add_named(&available_box, Some("available"));

    let state = Rc::new(UpdateDialog {
        ui: Rc::downgrade(ui),
        closed: Cell::new(false),
        stack,
        spinner,
        generation: Cell::new(0),
        download_abort: RefCell::new(None),
        current_release: RefCell::new(None),
        downloaded_path: RefCell::new(None),
        install_command: RefCell::new(None),
        up_to_date_detail,
        error_detail,
        available_heading,
        available_meta,
        notes_label,
        package_label,
        progress_box,
        progress_bar,
        progress_label,
        download_error,
        ready_box,
        ready_status,
        command_box,
        command_label,
        download_btn,
        recheck_btn,
    });

    for btn in [&up_to_date_recheck, &retry_btn, &state.recheck_btn] {
        let weak = Rc::downgrade(&state);
        btn.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.start_check();
            }
        });
    }

    for btn in [&err_releases_btn, &releases_btn] {
        let weak = Rc::downgrade(&state);
        btn.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.open_releases_page();
            }
        });
    }

    {
        let weak = Rc::downgrade(&state);
        state.download_btn.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.toggle_download();
            }
        });
    }

    {
        let weak = Rc::downgrade(&state);
        copy_cmd_btn.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade()
                && let Some(cmd) = state.install_command.borrow().as_deref()
                && let Some(ui) = state.ui.upgrade()
            {
                ui.window.clipboard().set_text(cmd);
                ui.report("已复制安装命令");
            }
        });
    }

    {
        let weak = Rc::downgrade(&state);
        install_btn.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.launch_downloaded_file(false);
            }
        });
    }

    {
        let weak = Rc::downgrade(&state);
        folder_btn.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.launch_downloaded_file(true);
            }
        });
    }

    let holder = Rc::new(RefCell::new(Some(state.clone())));
    dialog.connect_closed(move |_| {
        if let Some(state) = holder.borrow_mut().take() {
            state.closed.set(true);
            state.cancel_operations();
        }
    });

    dialog.present(Some(&ui.window));
    if let Some(info) = initial_release {
        state.show_available(info);
    } else {
        state.start_check();
    }
}

impl UpdateDialog {
    fn cancel_operations(&self) {
        self.generation.set(self.generation.get() + 1);
        self.spinner.stop();
        if let Some(abort) = self.download_abort.borrow_mut().take() {
            abort.abort();
        }
    }

    fn start_check(self: &Rc<Self>) {
        self.cancel_operations();
        let gen_id = self.generation.get();
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        self.spinner.start();
        self.stack.set_visible_child_name("checking");
        let task = ui.runtime.spawn(check_for_update());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task
                .await
                .unwrap_or_else(|_| Err("检查更新任务被中断。".to_owned()));
            let Some(state) = weak.upgrade() else {
                return;
            };
            if state.generation.get() != gen_id || state.closed.get() {
                return;
            }
            state.spinner.stop();
            match result {
                Ok(CheckOutcome::UpToDate {
                    current,
                    latest_tag,
                }) => {
                    if let Some(ui) = state.ui.upgrade() {
                        ui.set_available_update(None);
                    }
                    let detail = match latest_tag {
                        Some(tag) => format!("当前版本 v{current}（最新发布 {tag}）"),
                        None => format!("当前版本 v{current}（暂无发布版本）"),
                    };
                    state.up_to_date_detail.set_text(&detail);
                    state.stack.set_visible_child_name("up_to_date");
                }
                Ok(CheckOutcome::Available(info)) => {
                    let info = *info;
                    if let Some(ui) = state.ui.upgrade() {
                        ui.set_available_update(Some(info.clone()));
                    }
                    state.show_available(info);
                }
                Err(message) => {
                    state.error_detail.set_text(&message);
                    state.stack.set_visible_child_name("error");
                }
            }
        });
    }

    fn show_available(&self, info: ReleaseInfo) {
        self.available_heading
            .set_text(&format!("发现新版本 {}", info.tag));
        let meta = match info.published_date.as_deref() {
            Some(date) => format!("当前版本 v{CURRENT_VERSION} · 发布于 {date}"),
            None => format!("当前版本 v{CURRENT_VERSION}"),
        };
        self.available_meta.set_text(&meta);
        self.notes_label
            .set_markup(&format_release_notes_markup(&info.notes));

        self.progress_box.set_visible(false);
        self.download_error.set_visible(false);
        self.ready_box.set_visible(false);
        self.downloaded_path.replace(None);
        self.install_command.replace(None);
        self.recheck_btn.set_sensitive(true);

        if let Some(asset) = info.package_asset.as_ref() {
            let size_text = if asset.size > 0 {
                format!("（{}）", format_bytes(asset.size))
            } else {
                String::new()
            };
            self.package_label
                .set_text(&format!("匹配安装包：{}{}", asset.name, size_text));
            self.download_btn.set_label("下载安装包");
            self.download_btn.add_css_class("suggested-action");
            self.download_btn.set_visible(true);
            self.download_btn.set_sensitive(true);
        } else {
            self.package_label
                .set_text("未检测到适用于当前发行版的安装包，请前往 GitHub 发布页手动下载。");
            self.download_btn.set_visible(false);
        }

        self.current_release.replace(Some(info));
        self.stack.set_visible_child_name("available");
    }

    fn toggle_download(self: &Rc<Self>) {
        if let Some(abort) = self.download_abort.borrow_mut().take() {
            self.generation.set(self.generation.get() + 1);
            abort.abort();
            self.progress_box.set_visible(false);
            self.download_btn.set_label("下载安装包");
            self.download_btn.add_css_class("suggested-action");
            self.recheck_btn.set_sensitive(true);
            return;
        }

        let Some(release) = self.current_release.borrow().clone() else {
            return;
        };
        let Some(ui) = self.ui.upgrade() else {
            return;
        };

        let gen_id = self.generation.get() + 1;
        self.generation.set(gen_id);
        self.download_error.set_visible(false);
        self.ready_box.set_visible(false);
        self.progress_box.set_visible(true);
        self.progress_bar.set_fraction(0.0);
        self.progress_label.set_text("正在连接下载服务器…");
        self.download_btn.set_label("取消下载");
        self.download_btn.remove_css_class("suggested-action");
        self.recheck_btn.set_sensitive(false);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = ui
            .runtime
            .spawn(async move { download_package(&release, tx).await });
        self.download_abort.replace(Some(task.abort_handle()));

        let weak_progress = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(progress) = rx.recv().await {
                let Some(state) = weak_progress.upgrade() else {
                    break;
                };
                if state.generation.get() != gen_id {
                    break;
                }
                state.apply_progress(&progress);
            }
        });

        let weak_done = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(state) = weak_done.upgrade() else {
                return;
            };
            if state.generation.get() != gen_id {
                return;
            }
            let _ = state.download_abort.borrow_mut().take();
            state.recheck_btn.set_sensitive(true);
            match result {
                Ok(Ok(pkg)) => state.show_downloaded(pkg),
                Ok(Err(message)) => state.show_download_error(&message),
                Err(_) => state.show_download_error("下载任务已中断。"),
            }
        });
    }

    fn apply_progress(&self, progress: &DownloadProgress) {
        match progress.stage {
            DownloadStage::Downloading => {
                if let Some(total) = progress.total.filter(|&t| t > 0) {
                    let fraction = (progress.downloaded as f64 / total as f64).clamp(0.0, 1.0);
                    self.progress_bar.set_fraction(fraction);
                    self.progress_label.set_text(&format!(
                        "正在下载 {} / {}",
                        format_bytes(progress.downloaded),
                        format_bytes(total)
                    ));
                } else {
                    self.progress_bar.pulse();
                    self.progress_label
                        .set_text(&format!("正在下载 {}", format_bytes(progress.downloaded)));
                }
            }
            DownloadStage::Verifying => {
                self.progress_bar.set_fraction(1.0);
                self.progress_label.set_text("正在校验 SHA-256 摘要…");
            }
        }
    }

    fn show_downloaded(&self, pkg: DownloadedPackage) {
        self.progress_box.set_visible(false);
        self.download_btn.set_visible(false);
        self.ready_status.set_text(if pkg.verified_sha256 {
            "已完成 SHA-256 校验，可以安装"
        } else {
            "安装包已下载（此版本未附带 SHA256SUMS.txt）"
        });
        if let Some(cmd) = pkg.install_command.as_deref() {
            self.command_label.set_text(cmd);
            self.command_box.set_visible(true);
        } else {
            self.command_box.set_visible(false);
        }
        self.downloaded_path.replace(Some(pkg.path));
        self.install_command.replace(pkg.install_command);
        self.ready_box.set_visible(true);
    }

    fn show_download_error(&self, message: &str) {
        self.progress_box.set_visible(false);
        self.download_btn.set_label("重试下载");
        self.download_btn.add_css_class("suggested-action");
        self.download_btn.set_visible(true);
        self.download_error.set_text(message);
        self.download_error.set_visible(true);
    }

    fn open_releases_page(&self) {
        let url = self
            .current_release
            .borrow()
            .as_ref()
            .map_or_else(|| RELEASES_PAGE_URL.to_owned(), |r| r.html_url.clone());
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let launcher = gtk::UriLauncher::new(&url);
        let weak_ui = self.ui.clone();
        launcher.launch(Some(&ui.window), gio::Cancellable::NONE, move |res| {
            if res.is_err()
                && let Some(ui) = weak_ui.upgrade()
            {
                ui.report("无法打开浏览器，请手动访问 GitHub 发布页。");
            }
        });
    }

    fn launch_downloaded_file(&self, containing_folder: bool) {
        let Some(path) = self.downloaded_path.borrow().clone() else {
            return;
        };
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let file = gio::File::for_path(path);
        let launcher = gtk::FileLauncher::new(Some(&file));
        let weak_ui = self.ui.clone();
        if containing_folder {
            launcher.open_containing_folder(Some(&ui.window), gio::Cancellable::NONE, move |res| {
                if res.is_err()
                    && let Some(ui) = weak_ui.upgrade()
                {
                    ui.report("无法打开文件管理器，请使用上方终端命令安装。");
                }
            });
        } else {
            launcher.launch(Some(&ui.window), gio::Cancellable::NONE, move |res| {
                if res.is_err()
                    && let Some(ui) = weak_ui.upgrade()
                {
                    ui.report("未找到可用的图形安装器，请打开所在文件夹或使用终端命令安装。");
                }
            });
        }
    }
}

fn wrapped_center_label(text: &str) -> gtk::Label {
    let lbl = label(text, "dim-label");
    lbl.set_halign(gtk::Align::Center);
    lbl.set_justify(gtk::Justification::Center);
    lbl.set_wrap(true);
    lbl.set_ellipsize(pango::EllipsizeMode::None);
    lbl
}
