//! 本地收藏与歌单入口。所有操作只更新本机数据，不经过在线歌单接口。
use super::Ui;
use crate::{
    catalog::{LocalTab, Page, Track},
    local::collections::{Collections, import_m3u},
    ui::icon_button,
};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

impl Ui {
    pub(crate) fn is_local_favorite(&self, path: &Path) -> bool {
        self.local.collections.snapshot().favorite(path)
    }

    fn edit_collection<T>(
        &self,
        edit: impl FnOnce(&mut Collections) -> Result<T, &'static str>,
    ) -> Option<T> {
        self.local
            .collections
            .update(edit)
            .map_err(|msg| self.report(msg))
            .ok()
    }

    pub(crate) fn toggle_local_favorite(self: &Rc<Self>, path: PathBuf) {
        let Some(added) = self.edit_collection(|data| Ok(data.toggle(path))) else {
            return;
        };
        if self.player.track().is_some_and(|t| t.is_local()) {
            self.update_liked();
        }
        if matches!(
            self.location.borrow().0,
            Page::Local {
                tab: LocalTab::Favorites
            }
        ) {
            self.reload();
        }
        self.report(if added {
            "已加入本地收藏"
        } else {
            "已移出本地收藏"
        });
    }

    fn refresh_local_lists(self: &Rc<Self>) {
        if matches!(
            self.location.borrow().0,
            Page::Local {
                tab: LocalTab::Playlists
            } | Page::LocalGroup {
                tab: LocalTab::Playlists,
                ..
            }
        ) {
            self.reload();
        }
    }

    pub(crate) fn choose_local_playlist(self: &Rc<Self>, path: PathBuf) {
        let data = self.local.collections.snapshot();
        if data.lists.is_empty() {
            self.name_local_list(None, "", vec![path]);
            return;
        }
        let names: Vec<_> = data.lists.iter().map(|l| l.name.as_str()).collect();
        let chooser = gtk::DropDown::from_strings(&names);
        let dialog = adw::AlertDialog::new(Some("添加到本地歌单"), None);
        dialog.set_extra_child(Some(&chooser));
        dialog.add_responses(&[("cancel", "取消"), ("new", "新建歌单"), ("add", "添加")]);
        dialog.set_default_response(Some("add"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, action| {
            let Some(ui) = weak.upgrade() else { return };
            if action == "new" {
                ui.name_local_list(None, "", vec![path.clone()]);
            } else if action == "add"
                && let Some(list) = data.lists.get(chooser.selected() as usize)
                && ui
                    .edit_collection(|d| d.add(&list.id, path.clone()))
                    .is_some()
            {
                ui.refresh_local_lists();
                ui.report(&format!("已添加到「{}」", list.name));
            }
        });
        dialog.present(Some(&self.window));
    }

    fn name_local_list(self: &Rc<Self>, id: Option<String>, name: &str, paths: Vec<PathBuf>) {
        let title = if id.is_some() {
            "重命名本地歌单"
        } else {
            "新建本地歌单"
        };
        let body = if paths.is_empty() {
            "输入歌单名称".to_owned()
        } else {
            format!("创建后将添加 {} 首本地歌曲", paths.len())
        };
        let dialog = adw::AlertDialog::new(Some(title), Some(&body));
        let entry = gtk::Entry::builder()
            .text(name)
            .max_length(60)
            .activates_default(true)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_responses(&[("cancel", "取消"), ("save", "保存")]);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        let weak = Rc::downgrade(self);
        dialog.connect_response(
            Some("save"),
            glib::clone!(
                #[weak]
                entry,
                move |_, _| {
                    let Some(ui) = weak.upgrade() else { return };
                    let name = entry.text().trim().to_owned();
                    if let Some(id) = &id {
                        if ui.edit_collection(|d| d.rename(id, &name)).is_none() {
                            return;
                        }
                        for entry in ui.history.borrow_mut().iter_mut() {
                            if let Page::LocalGroup {
                                tab: LocalTab::Playlists,
                                key,
                                title,
                            } = &mut entry.location.0
                                && key == id
                            {
                                *title = name.clone();
                            }
                        }
                        if let Page::LocalGroup {
                            tab: LocalTab::Playlists,
                            key,
                            title,
                        } = &mut ui.location.borrow_mut().0
                            && key == id
                        {
                            *title = name.clone();
                        }
                        ui.report("本地歌单已重命名");
                    } else {
                        if ui
                            .edit_collection(|d| d.create(&name, paths.clone()))
                            .is_none()
                        {
                            return;
                        }
                        ui.report(&format!("已创建本地歌单「{name}」"));
                    }
                    ui.refresh_local_lists();
                }
            ),
        );
        dialog.present(Some(&self.window));
        entry.grab_focus();
    }

    fn delete_local_list(self: &Rc<Self>, id: String, name: &str) {
        let dialog = adw::AlertDialog::new(
            Some("删除本地歌单？"),
            Some(&format!("将删除「{name}」，保留所有音频文件。")),
        );
        dialog.set_body_use_markup(false);
        dialog.add_responses(&[("cancel", "取消"), ("delete", "删除")]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.connect_response(Some("delete"), move |_, _| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.edit_collection(|d| d.delete(&id)).is_none() { return; }
            ui.history.borrow_mut().retain(|h| {
                !matches!(&h.location.0, Page::LocalGroup { tab: LocalTab::Playlists, key, .. } if key == &id)
            });
            let lists = Page::Local { tab: LocalTab::Playlists };
            let back_to_lists = ui.history.borrow().last().is_some_and(|h| h.location.0 == lists);
            if back_to_lists {
                ui.go_back();
            } else {
                ui.open(lists, false);
            }
            ui.report("已删除本地歌单");
        });
        dialog.present(Some(&self.window));
    }

    fn import_local_list(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("M3U / M3U8"));
        filter.add_suffix("m3u");
        filter.add_suffix("m3u8");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("导入本地歌单")
            .filters(&filters)
            .modal(true)
            .build();
        let window = self.window.clone();
        let weak = Rc::downgrade(self);
        let runtime = self.runtime.clone();
        glib::spawn_future_local(async move {
            let Ok(file) = dialog.open_future(Some(&window)).await else {
                return;
            };
            let Some(path) = file.path() else { return };
            let name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let result = runtime.spawn_blocking(move || import_m3u(&path)).await;
            let Some(ui) = weak.upgrade() else { return };
            match result {
                Ok(Ok(paths)) => ui.name_local_list(None, &name, paths),
                Ok(Err(message)) => ui.report(message),
                Err(_) => ui.report("导入歌单中断"),
            }
        });
    }

    fn collection_button(
        self: &Rc<Self>,
        icon: &str,
        tip: &str,
        callback: impl Fn(&Rc<Ui>) + 'static,
    ) {
        let btn = icon_button(icon, tip);
        btn.add_css_class("flat");
        let weak = Rc::downgrade(self);
        btn.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                callback(&ui)
            }
        });
        self.header_actions.append(&btn);
    }

    pub(super) fn setup_collection_tools(self: &Rc<Self>, page: &Page) {
        match page {
            Page::Local {
                tab: LocalTab::Playlists,
            } => {
                self.collection_button("list-add-symbolic", "新建本地歌单", |ui| {
                    ui.name_local_list(None, "", vec![])
                });
                self.collection_button(
                    "document-open-symbolic",
                    "导入 M3U / M3U8",
                    Ui::import_local_list,
                );
            }
            Page::LocalGroup {
                tab: LocalTab::Playlists,
                key,
                title,
            } => {
                let (id, name) = (key.clone(), title.clone());
                self.collection_button(
                    "document-edit-symbolic",
                    "重命名本地歌单",
                    move |ui| ui.name_local_list(Some(id.clone()), &name, vec![]),
                );
                let (id, name) = (key.clone(), title.clone());
                self.collection_button("user-trash-symbolic", "删除本地歌单", move |ui| {
                    ui.delete_local_list(id.clone(), &name)
                });
            }
            _ => {}
        }
    }

    pub(in crate::ui) fn local_track_actions(self: &Rc<Self>, track: &Track) {
        let Some(path) = track.local_path.clone() else {
            return;
        };
        let dialog = adw::AlertDialog::new(Some(&track.title), None);
        dialog.set_heading_use_markup(false);
        dialog.add_response(
            "heart",
            if self.is_local_favorite(&path) {
                "移出本地收藏"
            } else {
                "加入本地收藏"
            },
        );
        dialog.add_response("add", "添加到本地歌单");
        let id = match &self.location.borrow().0 {
            Page::LocalGroup {
                tab: LocalTab::Playlists,
                key,
                ..
            } => {
                dialog.add_response("remove", "从此歌单移除");
                dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
                Some(key.clone())
            }
            _ => None,
        };
        dialog.add_response("cancel", "取消");
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, action| {
            let Some(ui) = weak.upgrade() else { return };
            match action {
                "heart" => ui.toggle_local_favorite(path.clone()),
                "add" => ui.choose_local_playlist(path.clone()),
                "remove" => {
                    if let Some(id) = &id
                        && ui.edit_collection(|d| d.remove(id, &path)).is_some()
                    {
                        ui.refresh_local_lists();
                    }
                }
                _ => {}
            }
        });
        dialog.present(Some(&self.window));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::tests::TestDir;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires GTK display"]
    fn offline_playlist_dialogs_update_cards_tracks_and_history() {
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
        let dir = TestDir::new();
        let audio = dir.0.join("artist - song.mp3");
        fs::write(&audio, b"audio").unwrap();
        ui.local
            .set_test_folder(dir.0.to_string_lossy().into_owned());
        ui.window.present();
        let wait = |ready: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !ready() {
                assert!(
                    start.elapsed() < Duration::from_secs(4),
                    "dialog or model update timed out"
                );
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let respond = |response: &str, name: Option<&str>| {
            let dialog = ui
                .window
                .visible_dialog()
                .and_downcast::<adw::AlertDialog>()
                .unwrap();
            if let Some(name) = name {
                dialog
                    .extra_child()
                    .and_downcast::<gtk::Entry>()
                    .unwrap()
                    .set_text(name);
            }
            dialog.emit_by_name_with_details::<()>(
                "response",
                glib::Quark::from_str(response),
                &[&response],
            );
            dialog.force_close();
            wait(&|| ui.window.visible_dialog().is_none());
        };
        let lists = Page::Local {
            tab: LocalTab::Playlists,
        };
        ui.open(lists.clone(), false);
        ui.choose_local_playlist(audio.clone());
        respond("save", Some("第一张"));
        wait(&|| ui.local.model().is_some_and(|m| m.n_items() == 1));
        let page = ui.local.model().unwrap().page().card(0).target.clone();
        let id = ui.local.collections.snapshot().lists[0].id.clone();
        ui.open(page, true);
        wait(&|| {
            ui.local
                .model()
                .is_some_and(|m| !m.page().is_cards() && m.n_items() == 1)
        });
        ui.name_local_list(Some(id.clone()), "第一张", vec![]);
        respond("save", Some("改名"));
        assert!(matches!(&ui.location.borrow().0,Page::LocalGroup{title,..} if title=="改名"));
        wait(&|| ui.local.model().is_some_and(|m| m.n_items() == 1));
        let track = ui.local.model().unwrap().queue().remove(0);
        ui.local_track_actions(&track);
        respond("remove", None);
        assert!(ui.local.collections.snapshot().lists[0].paths.is_empty());
        ui.show_add_to_playlist_dialog(track);
        respond("add", None);
        wait(&|| ui.local.model().is_some_and(|m| m.n_items() == 1));
        ui.delete_local_list(id, "改名");
        respond("delete", None);
        assert!(ui.local.collections.snapshot().lists.is_empty());
        assert!(ui.location.borrow().0 == lists);
        assert!(audio.is_file());
        ui.window.close();
    }
}
