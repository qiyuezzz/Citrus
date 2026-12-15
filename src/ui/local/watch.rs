//! GIO 不递归监听子目录。按扫描结果维护监听器，合并同一次复制、改名产生的事件。
use super::{ScanMode, Ui};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

#[derive(Default)]
pub(super) struct Watch {
    monitors: RefCell<HashMap<PathBuf, gio::FileMonitor>>,
    directories: RefCell<Arc<HashSet<PathBuf>>>,
    pending: RefCell<Option<ScanMode>>,
    timer: RefCell<Option<glib::SourceId>>,
}

impl Ui {
    pub fn start_local_watch(self: &Rc<Self>) {
        if self.local_folders_count() == 0 {
            return;
        }
        let task = self.local.library.start(
            &self.runtime,
            self.local.folders(),
            ScanMode::Reuse,
            |index| index.directories.clone(),
        );
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if let Some(Ok(dirs)) = task.await
                && let Some(ui) = weak.upgrade()
            {
                ui.local.watch.sync(&ui, dirs);
            }
        });
    }
}

impl Watch {
    pub(super) fn sync(&self, ui: &Rc<Ui>, dirs: Arc<HashSet<PathBuf>>) {
        if Arc::ptr_eq(&self.directories.borrow(), &dirs) {
            return;
        }
        let mut monitors = self.monitors.borrow_mut();
        monitors.retain(|path, monitor| {
            if dirs.contains(path) {
                return true;
            }
            monitor.cancel();
            false
        });
        for path in dirs.iter() {
            if monitors.contains_key(path) {
                continue;
            }
            let monitor = gio::File::for_path(path).monitor_directory(
                gio::FileMonitorFlags::WATCH_MOVES,
                None::<&gio::Cancellable>,
            );
            let Ok(monitor) = monitor else {
                eprintln!("无法监听本地目录 {}", path.display());
                continue;
            };
            let weak = Rc::downgrade(ui);
            monitor.connect_changed(move |_, file, other, event| {
                let Some(ui) = weak.upgrade() else { return };
                let watch = &ui.local.watch;
                for path in file.path().into_iter().chain(other.and_then(|f| f.path())) {
                    if path
                        .file_name()
                        .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
                    {
                        continue;
                    }
                    use gio::FileMonitorEvent::*;
                    let topology = watch.directories.borrow().contains(&path)
                        || matches!(event, Unmounted | PreUnmount)
                        || (matches!(event, Created | Renamed | MovedIn | Moved) && path.is_dir());
                    if topology {
                        watch.pending.replace(Some(ScanMode::Refresh));
                    } else if crate::local::affects_library(&path) {
                        if let Some(parent) = path.parent()
                            && let ScanMode::Changed(dirs) = watch
                                .pending
                                .borrow_mut()
                                .get_or_insert_with(|| ScanMode::Changed(HashSet::new()))
                        {
                            dirs.insert(parent.to_owned());
                        }
                    } else {
                        continue;
                    }
                    watch.schedule(&ui);
                }
            });
            monitors.insert(path.clone(), monitor);
        }
        self.directories.replace(dirs);
    }

    fn schedule(&self, ui: &Rc<Ui>) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        let weak = Rc::downgrade(ui);
        self.timer.replace(Some(glib::timeout_add_local_once(
            Duration::from_millis(450),
            move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.local.watch.timer.take();
                if let Some(mode) = ui.local.watch.pending.take() {
                    ui.scan_local(mode, None, false);
                }
            },
        )));
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        for monitor in self.monitors.get_mut().values() {
            monitor.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{LocalTab, Page},
        local::tests::TestDir,
    };
    use std::{fs, time::Instant};

    #[test]
    #[ignore = "requires GTK display and GIO directory monitors"]
    fn local_watch_tracks_nested_changes_moves_and_removed_roots() {
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
        let dir = TestDir::new();
        let nested = dir.0.join("nested");
        ui.local
            .set_test_folder(dir.0.to_string_lossy().into_owned());
        ui.start_local_watch();
        ui.open(
            Page::Local {
                tab: LocalTab::Tracks,
            },
            false,
        );
        let wait = |ready: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !ready() {
                assert!(start.elapsed() < Duration::from_secs(6), "watch timeout");
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        let watched = || ui.local.watch.monitors.borrow().len();
        wait(&|| watched() == 1);
        fs::create_dir(&nested).unwrap();
        wait(&|| watched() == 2);
        let first = nested.join("first.mp3");
        let second = dir.0.join("second.mp3");
        fs::write(&first, b"audio").unwrap();
        fs::write(&second, b"audio").unwrap();
        wait(&|| ui.local.model().is_some_and(|m| m.n_items() == 2));
        ui.search_bar.set_search_mode(true);
        ui.search.set_text("second");
        ui.apply_local_filter("second");
        wait(&|| ui.local.model().is_some_and(|m| m.n_items() == 1));
        let moved = nested.join("second.mp3");
        fs::rename(second, &moved).unwrap();
        fs::remove_file(first).unwrap();
        wait(&|| {
            ui.local.library.cached_track_count() == 1
                && ui.local.model().is_some_and(|m| {
                    m.queue().first().and_then(|t| t.local_path.as_ref()) == Some(&moved)
                })
        });
        assert_eq!(ui.active_local_filter(), "second");
        fs::remove_file(moved).unwrap();
        wait(&|| ui.local.model().is_none() && ui.local.library.cached_track_count() == 0);
        fs::remove_dir(nested).unwrap();
        wait(&|| watched() == 1);
        ui.local.remove(&dir.0.to_string_lossy());
        ui.rescan_local_library();
        wait(&|| watched() == 0);
        ui.window.close();
    }
}
