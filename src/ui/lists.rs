//! 构建卡片和歌曲列表，维护行与曲目的对应关系，并把用户选择交给播放队列。

use super::{QueueFeed, TrackListView, Ui, artwork_box, clear, column, label};
use crate::catalog;
use crate::catalog::{Card, Content, Page, Track};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

impl Ui {
    pub fn sync_liked_page_track(self: &Rc<Self>, track: &Track, liked: bool) {
        let (page, cursor) = self.location.borrow().clone();
        if page != Page::Liked {
            return;
        }
        if !liked {
            let became_empty = {
                let mut slot = self.track_list.borrow_mut();
                let Some(view) = slot.as_mut().filter(|v| v.page == Page::Liked) else {
                    return;
                };
                let Some(pos) = view.rows.iter().position(|(mid, _, _)| mid == &track.mid) else {
                    return;
                };
                let (_, row, _) = view.rows.remove(pos);
                view.tracks.borrow_mut().remove(pos);
                view.list.remove(&row);
                for (i, (_, _, num_label)) in view.rows.iter().enumerate() {
                    num_label.set_text(&format!("{:02}", i + 1));
                }
                view.rows.is_empty()
            };
            if became_empty && self.next_cursor.get().is_none() {
                self.track_list.replace(None);
                clear(&self.tools);
                clear(&self.results);
                self.sync_sub_header();
                self.show_status(
                    "folder-music-symbolic",
                    "这里暂时没有内容",
                    "换个关键词或稍后再试。",
                    None::<&gtk::Widget>,
                );
            }
            return;
        }
        if cursor != 0 {
            return;
        }
        let has_list = self
            .track_list
            .borrow()
            .as_ref()
            .is_some_and(|v| v.page == Page::Liked);
        if has_list {
            let already_present = self
                .track_list
                .borrow()
                .as_ref()
                .is_some_and(|view| view.rows.iter().any(|(mid, _, _)| mid == &track.mid));
            if already_present {
                return;
            }
            let (row, number) = self.track_row(0, track, &Page::Liked);
            let mut slot = self.track_list.borrow_mut();
            if let Some(view) = slot.as_mut() {
                view.list.prepend(&row);
                view.tracks.borrow_mut().insert(0, track.clone());
                view.rows.insert(0, (track.mid.clone(), row, number));
                for (i, (_, _, num_label)) in view.rows.iter().enumerate() {
                    num_label.set_text(&format!("{:02}", i + 1));
                }
            }
        } else {
            self.render(
                &Page::Liked,
                Content {
                    tracks: vec![track.clone()],
                    ..Default::default()
                },
                false,
            );
        }
    }

    pub(super) fn cards(self: &Rc<Self>, cards: Vec<Card>, container: &gtk::Box, shortcuts: bool) {
        if shortcuts {
            self.shortcut_grid(cards, container);
            return;
        }
        let grid = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(4)
            .column_spacing(12)
            .row_spacing(12)
            .build();
        grid.add_css_class("card-grid");
        self.append_cards(&grid, cards);
        container.append(&grid);
        self.card_grid.replace(Some(grid));
    }

    fn shortcut_grid(self: &Rc<Self>, cards: Vec<Card>, container: &gtk::Box) {
        let grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .row_homogeneous(true)
            .column_spacing(12)
            .row_spacing(12)
            .hexpand(true)
            .build();
        grid.add_css_class("shortcut-grid");

        for (index, card) in cards.into_iter().enumerate() {
            let button = gtk::Button::new();
            button.add_css_class("card");
            button.add_css_class("shortcut-tile");
            button.set_hexpand(true);

            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.set_valign(gtk::Align::Center);

            let badge = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            badge.add_css_class("shortcut-icon");
            badge.set_size_request(38, 38);
            badge.set_hexpand(false);
            badge.set_vexpand(false);
            badge.set_halign(gtk::Align::Start);
            badge.set_valign(gtk::Align::Center);

            let icon = gtk::Image::from_icon_name(card.icon);
            icon.set_pixel_size(18);
            icon.set_hexpand(true);
            icon.set_halign(gtk::Align::Center);
            icon.set_valign(gtk::Align::Center);
            badge.append(&icon);

            let text_col = column(2);
            text_col.set_hexpand(true);
            text_col.set_valign(gtk::Align::Center);
            let title = label(&card.title, "heading");
            title.set_width_chars(1);
            title.set_hexpand(true);
            text_col.append(&title);
            if !card.subtitle.is_empty() {
                let sub = label(&card.subtitle, "caption");
                sub.add_css_class("dim-label");
                sub.set_width_chars(1);
                sub.set_hexpand(true);
                text_col.append(&sub);
            }

            let arrow = gtk::Image::from_icon_name("go-next-symbolic");
            arrow.add_css_class("dim-label");
            arrow.set_valign(gtk::Align::Center);
            arrow.set_hexpand(false);

            row.append(&badge);
            row.append(&text_col);
            row.append(&arrow);
            button.set_child(Some(&row));
            button.set_tooltip_text(Some(&card.title));

            let target = card.target;
            button.connect_clicked(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_| {
                    ui.open(target.clone(), true);
                }
            ));

            let col = (index % 2) as i32;
            let grid_row = (index / 2) as i32;
            grid.attach(&button, col, grid_row, 1, 1);
        }

        container.append(&grid);
    }

    pub(super) fn append_cards(self: &Rc<Self>, grid: &gtk::FlowBox, cards: Vec<Card>) {
        for card in cards {
            let button = gtk::Button::new();
            button.add_css_class("card");
            button.add_css_class("media-card");
            let content = column(8);
            let cover = artwork_box(card.icon, 148);
            cover.0.set_size_request(116, 148);
            cover.0.set_hexpand(true);
            content.append(&cover.0);
            let title = label(&card.title, "heading");
            title.set_width_chars(1);
            title.set_max_width_chars(14);
            content.append(&title);
            if !card.subtitle.is_empty() {
                let sub = label(&card.subtitle, "caption");
                sub.add_css_class("dim-label");
                sub.set_width_chars(1);
                sub.set_max_width_chars(14);
                content.append(&sub);
            }
            button.set_child(Some(&content));
            if !card.cover.is_empty() {
                self.artwork(card.cover, &cover.1);
            }
            button.set_tooltip_text(Some(&card.title));
            let target = card.target;
            button.connect_clicked(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_| {
                    ui.open(target.clone(), true);
                }
            ));
            grid.append(&button);
        }
    }

    pub(super) fn track_row(
        self: &Rc<Self>,
        index: usize,
        track: &Track,
        page: &Page,
    ) -> (gtk::FlowBoxChild, gtk::Label) {
        let row = gtk::FlowBoxChild::new();
        row.add_css_class("track-list-row");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.set_width_request(220);
        line.add_css_class("track-row");

        let number = label(&format!("{:02}", index + 1), "caption");
        number.add_css_class("dim-label");
        number.add_css_class("numeric");
        number.set_width_chars(3);
        number.set_max_width_chars(3);
        number.set_xalign(1.0);

        let (cover, picture) = artwork_box("audio-x-generic-symbolic", 36);
        cover.set_size_request(36, 36);
        cover.set_hexpand(false);
        cover.set_vexpand(false);
        cover.set_halign(gtk::Align::Center);
        cover.set_valign(gtk::Align::Center);
        cover.add_css_class("track-artwork");
        if !track.cover.is_empty() {
            self.artwork(track.cover.clone(), &picture);
        }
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
        let name = label(&track.title, "heading");
        name.set_width_chars(1);
        name.set_max_width_chars(10);
        name.set_hexpand(true);
        name.set_tooltip_text(Some(&track.title));
        let artist = label(&track.artist, "caption");
        artist.add_css_class("dim-label");
        artist.set_width_chars(1);
        artist.set_max_width_chars(12);
        artist.set_hexpand(true);
        words.append(&name);
        words.append(&artist);

        let duration_text = if track.seconds == 0 {
            "—".into()
        } else {
            catalog::time(track.seconds)
        };
        let duration = label(&duration_text, "caption");
        duration.add_css_class("dim-label");
        duration.add_css_class("numeric");
        duration.set_width_chars(4);
        duration.set_max_width_chars(5);
        duration.set_xalign(1.0);

        line.append(&number);
        line.append(&cover);
        line.append(&words);
        line.append(&duration);
        if self.credential().is_some()
            && let Page::Playlist {
                id,
                dir_id: Some(dir_id),
                ..
            } = page
        {
            let tid = id.parse::<i64>().unwrap_or(0);
            let menu_box = column(2);
            menu_box.add_css_class("track-action-menu");

            let popover = gtk::Popover::builder().child(&menu_box).build();

            let add_btn = super::popover_action_button("list-add-symbolic", "添加到歌单", false);
            let add_track = track.clone();
            add_btn.connect_clicked(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                #[weak]
                popover,
                move |_| {
                    popover.popdown();
                    ui.show_add_to_playlist_dialog(add_track.clone());
                }
            ));

            let remove_btn =
                super::popover_action_button("user-trash-symbolic", "从歌单移除", true);
            let remove_track = track.clone();
            let target_dir_id = *dir_id;
            remove_btn.connect_clicked(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                #[weak]
                popover,
                move |_| {
                    popover.popdown();
                    ui.remove_track_from_playlist(target_dir_id, tid, remove_track.clone());
                }
            ));

            menu_box.append(&add_btn);
            menu_box.append(&remove_btn);

            let action = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .tooltip_text("歌曲操作")
                .popover(&popover)
                .valign(gtk::Align::Center)
                .build();
            action.add_css_class("flat");
            action.add_css_class("circular");
            action.add_css_class("track-row-action");
            action.update_property(&[gtk::accessible::Property::Label("歌曲操作")]);
            line.append(&action);
        }
        row.set_child(Some(&line));
        (row, number)
    }

    pub(super) fn tracks(self: &Rc<Self>, tracks: Vec<Track>) {
        let tracks = Rc::new(RefCell::new(tracks));
        let page = self.location.borrow().0.clone();

        let list = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(true)
            .homogeneous(true)
            .min_children_per_line(1)
            .max_children_per_line(2)
            .column_spacing(8)
            .row_spacing(2)
            .valign(gtk::Align::Start)
            .build();
        list.add_css_class("ambient-track-list");
        let mut track_rows = Vec::new();
        for (index, track) in tracks.borrow().iter().enumerate() {
            let (row, number) = self.track_row(index, track, &page);
            list.append(&row);
            track_rows.push((track.mid.clone(), row, number));
        }
        let queue = tracks.clone();
        list.connect_child_activated(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, child| {
                if let Ok(index) = usize::try_from(child.index()) {
                    let snapshot = Rc::new(queue.borrow().clone());
                    ui.play_track_list(snapshot, index);
                }
            }
        ));
        self.results.append(&list);
        self.track_list.replace(Some(TrackListView {
            page,
            list,
            tracks,
            rows: track_rows,
            queue_id: Cell::new(None),
        }));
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
