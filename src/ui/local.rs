//! 本地页面的加载、筛选与扫描结果展示。
mod collections;
mod folders;
mod model;
mod state;
mod watch;
pub(super) use model::LocalModel;
pub(super) use state::LocalState;

use super::Ui;
use crate::{
    catalog::{LocalTab, Page},
    local::{LocalPageSnapshot, ScanMode},
};
use adw::prelude::*;
use gtk::glib;
use std::{rc::Rc, sync::Arc};

impl Ui {
    pub fn local_folders_count(&self) -> usize {
        self.local.count()
    }

    pub(super) fn setup_local_tools(self: &Rc<Self>, page: &Page) {
        let show_sort = matches!(
            page,
            Page::Local {
                tab: LocalTab::Tracks | LocalTab::Favorites
            } | Page::LocalGroup {
                tab: LocalTab::Albums | LocalTab::Artists | LocalTab::Folders,
                ..
            }
        );
        if show_sort {
            self.local_sort_action
                .set_state(&self.local.sort().as_str().to_variant());
            let sort_btn = super::header_radio_menu_button(
                "view-sort-ascending-symbolic",
                "排序方式",
                &self.local_sort_menu_model,
            );
            self.header_actions.append(&sort_btn);
        }

        if let Page::Local { tab } = page {
            self.local_tab_action.set_state(&tab.key().to_variant());
            let view_btn = super::header_radio_menu_button(
                tab.icon(),
                &format!("切换本地乐库视图（当前：{}）", tab.label()),
                &self.local_tab_menu_model,
            );
            self.header_actions.append(&view_btn);
        }

        self.setup_collection_tools(page);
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
    }

    pub(super) fn load_local_page(self: &Rc<Self>, page: Page, request: u64, scroll: f64) {
        let initial = self.active_local_filter();
        let collections = self.local.collections.snapshot();
        let task = self.local.library.start(
            &self.runtime,
            self.local.folders(),
            ScanMode::Reuse,
            move |index| {
                (
                    index.directories.clone(),
                    Arc::new(LocalPageSnapshot::with_collections(
                        index,
                        &page,
                        &collections,
                    )),
                )
            },
        );
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Some(result) = task.await else { return };
            let Some(ui) = weak.upgrade().filter(|ui| ui.view_request.get() == request) else {
                return;
            };
            let Ok((dirs, page)) = result else {
                ui.local_error();
                return;
            };
            ui.local.watch.sync(&ui, dirs);
            if page.is_empty() {
                ui.busy(false, false);
                ui.render_local_empty_state();
                return;
            }
            ui.local.attach(LocalModel::new(page));
            let query = ui.active_local_filter();
            ui.filter_local(&query, if initial == query { scroll } else { 0.0 });
        });
    }

    fn local_error(&self) {
        self.busy(false, false);
        self.local.retry_filter();
        self.show_status(
            "dialog-error-symbolic",
            "本地乐库读取中断",
            "请刷新后重试。",
            None::<&gtk::Widget>,
        );
    }

    pub(super) fn active_local_filter(&self) -> String {
        if self.search_bar.is_search_mode() {
            self.search.text().to_string()
        } else {
            String::new()
        }
    }

    pub(super) fn apply_local_filter(self: &Rc<Self>, query: &str) {
        self.filter_local(query, 0.0);
    }

    fn filter_local(self: &Rc<Self>, query: &str, scroll: f64) {
        let Some(model) = self.local.model() else {
            return;
        };
        let Some(serial) = self.local.begin_filter(query) else {
            return;
        };
        let request = self.view_request.get();
        let query = query.to_owned();
        let sort = self.local.sort();
        let page = model.page().clone();
        let task = self
            .runtime
            .spawn_blocking(move || page.query(&query, sort));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            if ui.view_request.get() != request || ui.local.serial() != serial {
                return;
            }
            let Ok(rows) = result else {
                ui.local_error();
                return;
            };
            ui.busy(false, false);
            model.replace_rows(rows);
            if model.n_items() == 0 {
                let title = if model.page().is_cards() {
                    "没有匹配的本地项目"
                } else {
                    "没有匹配的本地歌曲"
                };
                ui.show_status(
                    "edit-find-symbolic",
                    title,
                    "试试其他关键词，或清空筛选条件。",
                    None::<&gtk::Widget>,
                );
                return;
            }
            if model.page().is_cards() {
                if ui.card_grid.borrow().is_none() {
                    ui.mount_cards(model.upcast());
                }
            } else if ui.track_list.borrow().is_none() {
                ui.mount_tracks(model.upcast());
            }
            ui.content_stack.set_visible_child_name("content");
            ui.scroll.vadjustment().set_value(0.0);
            ui.restore_scroll(request, scroll);
        });
    }

    fn render_local_empty_state(self: &Rc<Self>) {
        let empty = match self.location.borrow().0 {
            Page::Local {
                tab: LocalTab::Favorites,
            } => Some((
                "暂无本地收藏",
                "播放本地歌曲时点击星标，或通过歌曲菜单加入收藏。",
            )),
            Page::Local {
                tab: LocalTab::Playlists,
            } => Some((
                "暂无本地歌单",
                "点击标题栏的加号新建歌单，或导入 M3U / M3U8。",
            )),
            Page::LocalGroup {
                tab: LocalTab::Playlists,
                ..
            } => Some((
                "此歌单暂无可播放歌曲",
                "通过歌曲菜单添加本地歌曲，或检查文件是否已移动。",
            )),
            _ => None,
        };
        if let Some((title, description)) = empty {
            self.show_status(
                "folder-music-symbolic",
                title,
                description,
                None::<&gtk::Widget>,
            );
            return;
        }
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
        self.rescan_local(None);
    }

    fn rescan_local(self: &Rc<Self>, dialog: Option<folders::FolderList>) {
        self.scan_local(ScanMode::Refresh, dialog, true);
    }

    fn scan_local(
        self: &Rc<Self>,
        mode: ScanMode,
        dialog: Option<folders::FolderList>,
        manual: bool,
    ) {
        let task = self
            .local
            .library
            .start(&self.runtime, self.local.folders(), mode, |index| {
                (index.len(), index.directories.clone())
            });
        // 当前页面可能仍在等上一批扫描，先废弃它的渲染回调。
        if self.location.borrow().0.is_local() {
            self.view_request.set(self.view_request.get() + 1);
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Some(result) = task.await else { return };
            let Some(ui) = weak.upgrade() else { return };
            if let Some(view) = dialog {
                view.refresh(&ui);
            }
            match result {
                Ok((count, dirs)) => {
                    ui.local.watch.sync(&ui, dirs);
                    if manual {
                        ui.report(&format!("扫描完成，共 {count} 首本地歌曲"));
                    }
                }
                Err(_) => ui.report("本地乐库扫描中断，请重试。"),
            }
            if ui.location.borrow().0.is_local() {
                ui.reload();
            }
        });
    }
}
