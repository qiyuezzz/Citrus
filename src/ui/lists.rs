//! 构建卡片和歌曲列表，维护行与曲目的对应关系，并把用户选择交给播放队列。

use super::{QueueFeed, TrackListView, Ui, artwork_box, column, label};
use crate::catalog::{Card, Page, Track};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::Cell;
use std::rc::Rc;

impl Ui {
    pub(super) fn prepend_visible_track(self: &Rc<Self>, track: &Track) {
        let Some(model) = self.track_model() else {
            self.reload();
            return;
        };
        if track_index(&model, &track.mid).is_none() {
            model.insert(0, &glib::BoxedAnyObject::new(track.clone()));
            self.adjust_offset(true);
        }
    }

    fn track_model(&self) -> Option<gio::ListStore> {
        self.track_list
            .borrow()
            .as_ref()
            .and_then(|view| view.model.clone().downcast().ok())
    }

    pub(super) fn remove_visible_track(self: &Rc<Self>, mid: &str, playlist: bool) {
        let Some(model) = self.track_model() else {
            self.reload();
            return;
        };
        let Some(pos) = track_index(&model, mid) else {
            // 删除的歌曲可能正处于尚未返回的下一页，废弃这次响应并按原偏移重试。
            if self.loading_more.get() {
                self.retry_after_edit();
            }
            return;
        };
        model.remove(pos);
        self.adjust_offset(false);
        if model.n_items() == 0 && self.next_cursor.get().is_none() {
            self.track_list.replace(None);
            let (title, message) = if playlist {
                ("歌单暂无歌曲", "可以在播放面板中将歌曲添加到此歌单。")
            } else {
                ("这里暂时没有内容", "换个关键词或稍后再试。")
            };
            self.show_status(
                "folder-music-symbolic",
                title,
                message,
                None::<&gtk::Widget>,
            );
        }
    }

    pub(super) fn cards(self: &Rc<Self>, cards: Vec<Card>) {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        append_cards(&store, cards);
        self.mount_cards(store.upcast());
    }

    pub(super) fn mount_cards(self: &Rc<Self>, model: gio::ListModel) {
        let adapt = self.location.borrow().0 == Page::Categories;
        let factory = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        factory.connect_setup(move |_, obj| {
            let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
            let button = gtk::Button::new();
            button.add_css_class("card");
            button.add_css_class("media-card");
            let content = column(8);
            let (cover_frame, placeholder_icon, picture) =
                super::widgets::card_artwork_box("image-x-generic-symbolic", adapt);
            content.append(&cover_frame);
            let title = label("", "heading");
            let subtitle = label("", "caption");
            subtitle.add_css_class("dim-label");
            for text in [&title, &subtitle] {
                text.set_width_chars(1);
                text.set_max_width_chars(10);
                text.set_hexpand(true);
                content.append(text);
            }
            button.set_child(Some(&content));
            item.set_child(Some(&button));
            item.set_activatable(false);
            button.connect_clicked(glib::clone!(
                #[weak]
                item,
                #[strong]
                weak,
                move |_| {
                    if let Some(ui) = weak.upgrade()
                        && let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>()
                    {
                        let target = obj.borrow::<Card>().target.clone();
                        ui.open(target, true);
                    }
                }
            ));
            let weak = weak.clone();
            let generation = Rc::new(Cell::new(0_u64));
            item.connect_item_notify(move |item| {
                let next_gen = generation.get().wrapping_add(1);
                generation.set(next_gen);
                let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                    picture.set_paintable(None::<&gtk::gdk::Texture>);
                    return;
                };
                let Some(ui) = weak.upgrade() else { return };
                let card = obj.borrow::<Card>();
                placeholder_icon.set_icon_name(Some(card.icon));
                if adapt {
                    cover_frame.set_ratio(16.0 / 9.0);
                }
                title.set_text(&card.title);
                subtitle.set_text(&card.subtitle);
                subtitle.set_visible(!card.subtitle.is_empty());
                button.set_tooltip_text(Some(&card.title));
                ui.artwork_guarded(
                    card.cover.clone(),
                    &picture,
                    super::artwork::Size::Card,
                    Rc::clone(&generation),
                    next_gen,
                );
            });
        });
        let grid = gtk::GridView::new(
            Some(gtk::NoSelection::new(Some(model.clone()))),
            Some(factory),
        );
        grid.set_min_columns(2);
        grid.set_max_columns(if adapt { 4 } else { 5 });
        grid.add_css_class("card-grid");
        let clamp = adw::ClampScrollable::builder()
            .maximum_size(920)
            .tightening_threshold(680)
            .child(&grid)
            .build();
        self.scroll.set_child(Some(&clamp));
        self.card_grid.replace(Some(model));
    }

    fn setup_track_row(self: &Rc<Self>, item: &gtk::ListItem, page: &Page) {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.set_width_request(220);
        line.add_css_class("track-row");

        let (cover, picture) = artwork_box("audio-x-generic-symbolic", 36);
        cover.set_size_request(36, 36);
        cover.set_hexpand(false);
        cover.set_vexpand(false);
        cover.set_halign(gtk::Align::Center);
        cover.set_valign(gtk::Align::Center);
        cover.add_css_class("track-artwork");
        let play_overlay = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        play_overlay.set_hexpand(false);
        play_overlay.set_vexpand(false);
        play_overlay.add_css_class("track-play-overlay");
        play_overlay.set_can_target(false);
        let play_icon = gtk::Image::from_icon_name("media-playback-start-symbolic");
        play_icon.set_hexpand(true);
        play_icon.set_vexpand(true);
        play_icon.set_halign(gtk::Align::Center);
        play_icon.set_valign(gtk::Align::Center);
        play_overlay.append(&play_icon);
        cover.add_overlay(&play_overlay);

        let words = column(1);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        let name = label("", "heading");
        name.set_width_chars(1);
        name.set_max_width_chars(10);
        name.set_hexpand(true);

        let artist = label("", "caption");
        artist.add_css_class("dim-label");
        artist.set_width_chars(1);
        artist.set_max_width_chars(12);
        artist.set_hexpand(true);
        words.append(&name);
        words.append(&artist);

        let duration = gtk::Label::builder()
            .xalign(1.0)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .single_line_mode(true)
            .visible(false)
            .build();
        duration.add_css_class("caption");
        duration.add_css_class("dim-label");
        duration.add_css_class("numeric");
        duration.add_css_class("track-duration");

        line.append(&cover);
        line.append(&words);
        line.append(&duration);
        if page.is_local() {
            let button = super::icon_button("view-more-symbolic", "本地歌曲操作");
            button.add_css_class("flat");
            button.add_css_class("circular");
            button.add_css_class("track-row-action");
            button.set_valign(gtk::Align::Center);
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                item,
                move |_| {
                    if let Some(row) = item.item().and_downcast::<glib::BoxedAnyObject>() {
                        ui.local_track_actions(&row.borrow::<Track>());
                    }
                }
            ));
            line.append(&button);
        } else if self.credential().is_some()
            && let Page::Playlist {
                id,
                dir_id: Some(dir_id),
                ..
            } = page
        {
            let tid = id.parse::<i64>().unwrap_or(0);
            let target_dir_id = *dir_id;
            let action = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .tooltip_text("歌曲操作")
                .valign(gtk::Align::Center)
                .build();
            action.add_css_class("flat");
            action.add_css_class("circular");
            action.add_css_class("track-row-action");
            action.update_property(&[gtk::accessible::Property::Label("歌曲操作")]);
            action.set_create_popup_func(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                #[weak]
                item,
                move |menu_btn| {
                    let menu_box = column(2);
                    menu_box.add_css_class("track-action-menu");
                    let popover = gtk::Popover::builder().child(&menu_box).build();

                    let add_btn =
                        super::popover_action_button("list-add-symbolic", "添加到歌单", false);
                    add_btn.connect_clicked(glib::clone!(
                        #[weak]
                        ui,
                        #[weak]
                        popover,
                        #[weak]
                        item,
                        move |_| {
                            let Some(track) = item.item().and_downcast::<glib::BoxedAnyObject>()
                            else {
                                return;
                            };
                            let track = track.borrow::<Track>().clone();
                            popover.popdown();
                            ui.show_add_to_playlist_dialog(track);
                        }
                    ));

                    let remove_btn =
                        super::popover_action_button("user-trash-symbolic", "从歌单移除", true);
                    remove_btn.connect_clicked(glib::clone!(
                        #[weak]
                        ui,
                        #[weak]
                        popover,
                        #[weak]
                        item,
                        move |_| {
                            let Some(track) = item.item().and_downcast::<glib::BoxedAnyObject>()
                            else {
                                return;
                            };
                            let track = track.borrow::<Track>().clone();
                            popover.popdown();
                            ui.remove_track_from_playlist(target_dir_id, tid, track);
                        }
                    ));

                    menu_box.append(&add_btn);
                    menu_box.append(&remove_btn);
                    menu_btn.set_popover(Some(&popover));
                }
            ));
            line.append(&action);
        }
        item.set_child(Some(&line));
        let generation = Rc::new(Cell::new(0_u64));
        let weak = Rc::downgrade(self);
        item.connect_item_notify(move |item| {
            let next_gen = generation.get().wrapping_add(1);
            generation.set(next_gen);
            let Some(ui) = weak.upgrade() else { return };
            let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                duration.set_text("");
                duration.set_visible(false);
                picture.set_paintable(None::<&gtk::gdk::Texture>);
                return;
            };
            let track = obj.borrow::<Track>();
            name.set_text(&track.title);
            name.set_tooltip_text(Some(&track.title));
            artist.set_text(&track.artist);
            if track.seconds > 0 {
                duration.set_text(&crate::catalog::time(track.seconds));
                duration.set_visible(true);
            } else {
                duration.set_text("");
                duration.set_visible(false);
            }
            ui.artwork_guarded(
                track.thumbnail.clone(),
                &picture,
                super::artwork::Size::Row,
                Rc::clone(&generation),
                next_gen,
            );
        });
    }

    pub(super) fn tracks(self: &Rc<Self>, tracks: Vec<Track>) {
        let model = gio::ListStore::new::<glib::BoxedAnyObject>();
        append_tracks(&model, tracks);
        self.mount_tracks(model.upcast());
    }

    pub(super) fn mount_tracks(self: &Rc<Self>, model: gio::ListModel) {
        let page = self.location.borrow().0.clone();
        let factory = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        let row_page = page.clone();
        factory.connect_setup(move |_, obj| {
            if let Some(ui) = weak.upgrade() {
                ui.setup_track_row(obj.downcast_ref::<gtk::ListItem>().unwrap(), &row_page);
            }
        });
        let tracks_view: super::track_grid::TrackGrid = glib::Object::new();
        let grid = tracks_view.grid();
        grid.set_min_columns(1);
        grid.set_max_columns(2);
        grid.set_single_click_activate(true);
        grid.set_factory(Some(&factory));
        grid.set_model(Some(&gtk::NoSelection::new(Some(model.clone()))));
        grid.add_css_class("ambient-track-list");
        let queue = model.clone();
        let weak = Rc::downgrade(self);
        grid.connect_activate(move |_, index| {
            if let Some(ui) = weak.upgrade()
                && index < queue.n_items()
            {
                let tracks = if let Some(local) = queue.downcast_ref::<super::local::LocalModel>() {
                    local.queue()
                } else {
                    queue
                        .iter::<glib::BoxedAnyObject>()
                        .flatten()
                        .map(|obj| obj.borrow::<Track>().clone())
                        .collect()
                };
                ui.play_track_list(Rc::new(tracks), index as usize);
            }
        });
        self.track_list.replace(Some(TrackListView {
            page,
            model,
            queue_id: Cell::new(None),
        }));
        let clamped = adw::ClampScrollable::builder()
            .maximum_size(920)
            .tightening_threshold(680)
            .child(&tracks_view)
            .build();
        self.scroll.set_child(Some(&clamped));
    }

    fn play_track_list(self: &Rc<Self>, queue: Rc<Vec<Track>>, index: usize) {
        let qid = self.play_queue(queue, index);
        let current_page = {
            let view_ref = self.track_list.borrow();
            if let Some(view) = view_ref.as_ref() {
                if view.page.is_continuous_feed() {
                    view.queue_id.set(Some(qid));
                } else {
                    view.queue_id.set(None);
                }
                Some(view.page.clone())
            } else {
                None
            }
        };
        let Some(page) = current_page else {
            return;
        };
        if page.is_continuous_feed() {
            self.queue_feed.replace(Some(QueueFeed {
                queue_id: qid,
                page,
                next_cursor: self.next_cursor.get(),
                loading: self.loading_more.get(),
                advance_when_loaded: false,
            }));
            self.maybe_prefetch_queue(false);
        } else if let Some(next) = self.next_cursor.get() {
            let remaining = super::remaining_auto_pages(self.loaded_pages.get());
            if remaining > 0 {
                self.continue_queue_load(page, next, qid, remaining);
            }
        }
    }
}

pub(super) fn append_cards(model: &gio::ListStore, cards: Vec<Card>) {
    let items = cards
        .into_iter()
        .map(glib::BoxedAnyObject::new)
        .collect::<Vec<_>>();
    model.extend_from_slice(&items);
}

pub(super) fn append_tracks(model: &gio::ListStore, tracks: Vec<Track>) {
    let items = tracks
        .into_iter()
        .map(glib::BoxedAnyObject::new)
        .collect::<Vec<_>>();
    model.extend_from_slice(&items);
}

fn track_index(model: &gio::ListStore, mid: &str) -> Option<u32> {
    model
        .iter::<glib::BoxedAnyObject>()
        .position(|obj| obj.is_ok_and(|obj| obj.borrow::<Track>().mid == mid))
        .map(|i| i as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(i: u32) -> Track {
        Track {
            mid: i.to_string(),
            title: format!("Song {i}"),
            artist: "Artist".into(),
            seconds: 60,
            id: None,
            song_type: 0,
            album: String::new(),
            cover: String::new(),
            thumbnail: String::new(),
            local_path: None,
        }
    }

    #[test]
    fn track_model_preserves_order_across_edits_and_pages() {
        let model = gio::ListStore::new::<glib::BoxedAnyObject>();
        append_tracks(&model, (1..=40).map(track).collect());
        model.remove(track_index(&model, "5").unwrap());
        model.insert(0, &glib::BoxedAnyObject::new(track(0)));
        append_tracks(&model, vec![track(41)]);
        assert_eq!(track_index(&model, "0"), Some(0));
        assert_eq!(track_index(&model, "5"), None);
        assert_eq!(track_index(&model, "41"), Some(40));
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn virtual_card_grid_recycles_and_appends() {
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
        let card = |i| Card {
            title: format!("Card {i}"),
            subtitle: String::new(),
            search_terms: String::new(),
            icon: "avatar-default-symbolic",
            cover: String::new(),
            target: if i == 5000 { Page::Liked } else { Page::Daily },
        };
        let settle = || {
            let main = glib::MainLoop::new(None, false);
            let stop = main.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
                stop.quit()
            });
            main.run();
        };
        let data = (0..5000).map(card).collect();
        let start = std::time::Instant::now();
        ui.cards(data);
        let mount = start.elapsed();
        ui.window.present();
        settle();
        let grid = ui
            .scroll
            .child()
            .unwrap()
            .downcast::<adw::ClampScrollable>()
            .unwrap()
            .child()
            .unwrap()
            .downcast::<gtk::GridView>()
            .unwrap();
        let children = grid.observe_children();
        let count = children.n_items();
        eprintln!("5000 cards, mount={mount:?}, grid children={count}");
        assert!(count > 0 && count < 1000);
        let model = ui
            .card_grid
            .borrow()
            .clone()
            .unwrap()
            .downcast::<gio::ListStore>()
            .unwrap();
        append_cards(&model, vec![card(5000)]);
        settle();
        let adj = ui.scroll.vadjustment();
        adj.set_value(adj.upper());
        settle();
        assert!(children.n_items() < 1000);
        assert_eq!(model.n_items(), 5001);
        let last = children
            .iter::<glib::Object>()
            .flatten()
            .filter_map(|c| c.downcast::<gtk::Widget>().ok())
            .filter_map(|c| c.first_child()?.downcast::<gtk::Button>().ok())
            .find(|b| b.tooltip_text().as_deref() == Some("Card 5000"))
            .expect("appended card visible");
        let before = ui.view_request.get();
        last.emit_clicked();
        assert!(ui.view_request.get() > before);
        assert_eq!(ui.location.borrow().0, Page::Liked);
        ui.window.destroy();
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn virtual_grid_recycles_rows() {
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ui = Ui::new(&app, crate::api::Api::new().unwrap(), rt.handle().clone());
        ui.tracks((1..=2000).map(track).collect());
        ui.window.present();
        let settle = || {
            let loop_ = glib::MainLoop::new(None, false);
            let stop = loop_.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                stop.quit()
            });
            loop_.run();
        };
        settle();
        let tracks_view = ui
            .scroll
            .child()
            .unwrap()
            .downcast::<adw::ClampScrollable>()
            .unwrap()
            .child()
            .unwrap()
            .downcast::<crate::ui::track_grid::TrackGrid>()
            .unwrap();
        let grid = tracks_view.grid();
        assert_eq!(tracks_view.fade_edges(), (0.0, 24.0));
        let count = grid.observe_children().n_items();
        eprintln!("grid children: {count}");
        assert!(count > 0 && count < 1000);
        fn contains(widget: &gtk::Widget, text: &str) -> bool {
            if widget
                .downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text() == text)
            {
                return true;
            }
            let mut child = widget.first_child();
            while let Some(w) = child {
                if contains(&w, text) {
                    return true;
                }
                child = w.next_sibling();
            }
            false
        }
        assert!(contains(grid.upcast_ref(), "Song 1"));
        ui.next_cursor.set(Some(2000));
        ui.sync_liked_page_track(&track(1), false);
        assert_eq!(ui.next_cursor.get(), Some(1999));
        ui.sync_liked_page_track(&track(0), true);
        assert_eq!(ui.next_cursor.get(), Some(2000));
        ui.next_cursor.set(None);
        settle();
        assert!(contains(grid.upcast_ref(), "Song 0"));
        let adj = ui.scroll.vadjustment();
        adj.set_value(adj.upper() / 2.0);
        settle();
        assert_eq!(tracks_view.fade_edges(), (16.0, 24.0));
        adj.set_value(adj.upper());
        settle();
        assert_eq!(tracks_view.fade_edges(), (16.0, 0.0));
        assert!(contains(grid.upcast_ref(), "Song 2000"));
        ui.open(Page::Liked, false);
        assert!(ui.scroll.child().is_none());
        ui.window.destroy();
    }
}
