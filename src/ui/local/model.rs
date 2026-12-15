//! 本地页面只替换行号。GTK 请求可见行时才创建对应的歌曲或卡片对象。
use crate::{catalog::Track, local::LocalPageSnapshot};
use gtk::{gio, glib, prelude::*, subclass::prelude::*};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    sync::Arc,
};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LocalModel {
        pub page: OnceCell<Arc<LocalPageSnapshot>>,
        pub rows: RefCell<Vec<usize>>,
        pub items: RefCell<HashMap<u32, glib::WeakRef<glib::BoxedAnyObject>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LocalModel {
        const NAME: &'static str = "EchoLocalModel";
        type Type = super::LocalModel;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for LocalModel {}

    impl ListModelImpl for LocalModel {
        fn item_type(&self) -> glib::Type {
            glib::BoxedAnyObject::static_type()
        }
        fn n_items(&self) -> u32 {
            self.rows.borrow().len() as u32
        }
        fn item(&self, position: u32) -> Option<glib::Object> {
            let i = *self.rows.borrow().get(position as usize)?;
            let page = self.page.get()?;
            let mut items = self.items.borrow_mut();
            if let Some(obj) = items.get(&position).and_then(glib::WeakRef::upgrade) {
                return Some(obj.upcast());
            }
            let item = if page.is_cards() {
                glib::BoxedAnyObject::new(page.card(i).clone())
            } else {
                glib::BoxedAnyObject::new(page.track(i).to_track())
            };
            // 浏览长列表时定期清掉已经离开视口的弱引用。
            if items.len() >= 512 && items.len().is_multiple_of(512) {
                items.retain(|_, item| item.upgrade().is_some());
            }
            items.insert(position, item.downgrade());
            Some(item.upcast())
        }
    }
}

glib::wrapper! {
    pub struct LocalModel(ObjectSubclass<imp::LocalModel>) @implements gio::ListModel;
}

impl LocalModel {
    pub fn new(page: Arc<LocalPageSnapshot>) -> Self {
        let model: Self = glib::Object::new();
        model.imp().page.set(page).ok().unwrap();
        model
    }

    pub fn page(&self) -> &Arc<LocalPageSnapshot> {
        self.imp().page.get().unwrap()
    }

    pub fn replace_rows(&self, rows: Vec<usize>) {
        let old = self.n_items();
        self.imp().items.borrow_mut().clear();
        self.imp().rows.replace(rows);
        self.items_changed(0, old, self.n_items());
    }

    pub fn queue(&self) -> Vec<Track> {
        self.imp()
            .rows
            .borrow()
            .iter()
            .map(|&i| self.page().track(i).to_track())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{LocalTab, Page},
        local::Index,
        settings::LocalSort,
    };

    #[test]
    fn lazy_model_reuses_items_and_replaces_queue_in_visible_order() {
        let index = Arc::new(Index::new(crate::benchmarks::library(10_000)));
        let page = Arc::new(LocalPageSnapshot::new(
            index.clone(),
            &Page::Local {
                tab: LocalTab::Tracks,
            },
        ));
        let model = LocalModel::new(page.clone());
        model.replace_rows(page.query("", LocalSort::Title));
        assert_eq!(model.n_items(), 10_000);
        assert!(model.imp().items.borrow().is_empty());
        let first = model.item(0).unwrap();
        assert_eq!(model.item(0).unwrap(), first);
        assert_eq!(model.imp().items.borrow().len(), 1);
        for i in 1..2000 {
            drop(model.item(i));
        }
        assert!(model.imp().items.borrow().len() <= 512);
        assert_eq!(model.item(0).unwrap(), first);
        let hits = page.query("aRTIst-003 .FLAC", LocalSort::ModifiedDesc);
        model.replace_rows(hits.clone());
        assert_ne!(model.item(0).unwrap(), first);
        assert!(model.item(50).is_none());
        let queue = model.queue();
        assert_eq!(queue.len(), 50);
        assert_eq!(queue[0].title, "Song 009803");
        assert_eq!(queue[49].title, "Song 000003");
        let other = LocalPageSnapshot::new(
            index,
            &Page::LocalGroup {
                tab: LocalTab::Artists,
                key: "Artist-003".into(),
                title: String::new(),
            },
        );
        assert_eq!(other.query("", LocalSort::ModifiedDesc), hits);
        assert!(std::ptr::eq(other.track(hits[0]), page.track(hits[0])));
    }
}
