//! 仅在 GTK 主线程访问，目录与排序跨页面保留，模型和筛选只属于当前页面。
use super::LocalModel;
use crate::{local::LocalLibrary, settings::LocalSort};
use std::cell::{Cell, RefCell};

pub(in crate::ui) struct LocalState {
    pub(super) watch: super::watch::Watch,
    pub(super) collections: crate::local::collections::Store,
    pub(super) library: LocalLibrary,
    folders: RefCell<Vec<String>>,
    sort: Cell<LocalSort>,
    model: RefCell<Option<LocalModel>>,
    filter: RefCell<Option<(String, LocalSort)>>,
    serial: Cell<u64>,
}

impl LocalState {
    pub(in crate::ui) fn new(folders: Vec<String>, sort: LocalSort) -> Self {
        Self {
            library: LocalLibrary::default(),
            watch: Default::default(),
            collections: Default::default(),
            folders: RefCell::new(folders),
            sort: Cell::new(sort),
            model: Default::default(),
            filter: Default::default(),
            serial: Default::default(),
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn set_test_folder(&self, path: String) {
        self.folders.replace(vec![path]);
    }

    pub(in crate::ui) fn folders(&self) -> Vec<String> {
        self.folders.borrow().clone()
    }

    pub(super) fn count(&self) -> usize {
        self.folders.borrow().len()
    }

    pub(super) fn add(&self, path: String) -> bool {
        let mut folders = self.folders.borrow_mut();
        if folders.contains(&path) {
            return false;
        }
        folders.push(path);
        true
    }

    pub(super) fn remove(&self, path: &str) -> bool {
        let mut folders = self.folders.borrow_mut();
        let old = folders.len();
        folders.retain(|f| f != path);
        folders.len() != old
    }

    pub(in crate::ui) fn sort(&self) -> LocalSort {
        self.sort.get()
    }

    pub(in crate::ui) fn set_sort(&self, sort: LocalSort) {
        self.sort.set(sort);
    }

    pub(in crate::ui) fn serial(&self) -> u64 {
        self.serial.get()
    }

    pub(in crate::ui) fn reset_page(&self) {
        self.model.take();
        self.filter.take();
        self.serial.set(self.serial.get() + 1);
    }

    pub(super) fn attach(&self, model: LocalModel) {
        self.reset_page();
        self.model.replace(Some(model));
    }

    pub(super) fn model(&self) -> Option<LocalModel> {
        self.model.borrow().clone()
    }

    pub(super) fn begin_filter(&self, query: &str) -> Option<u64> {
        let filter = (query.trim().to_owned(), self.sort());
        if self.filter.borrow().as_ref() == Some(&filter) {
            return None;
        }
        self.filter.replace(Some(filter));
        self.serial.set(self.serial.get() + 1);
        Some(self.serial())
    }

    pub(super) fn retry_filter(&self) {
        self.filter.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_folders_is_idempotent_and_preserves_order() {
        let local = LocalState::new(vec!["/a".into()], LocalSort::Title);
        assert!(!local.add("/a".into()));
        assert!(local.add("/b".into()));
        assert_eq!(local.folders(), ["/a", "/b"]);
        assert!(local.remove("/a"));
        assert!(!local.remove("/a"));
        assert_eq!(local.folders(), ["/b"]);
    }

    #[test]
    fn filter_identity_includes_sort_and_is_scoped_to_the_page() {
        let local = LocalState::new(vec!["/music".into()], LocalSort::Title);
        let first = local.begin_filter(" song ").unwrap();
        assert!(local.begin_filter("song").is_none());
        assert_eq!(local.serial(), first);
        local.set_sort(LocalSort::Album);
        let sorted = local.begin_filter("song").unwrap();
        assert_ne!(first, sorted);
        local.retry_filter();
        let retry = local.begin_filter("song").unwrap();
        assert_ne!(sorted, retry);
        local.reset_page();
        assert_ne!(local.serial(), retry);
        assert!(local.begin_filter("song").is_some());
        assert_eq!(local.sort(), LocalSort::Album);
        assert_eq!(local.folders(), ["/music"]);
    }
}
