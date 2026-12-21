//! 实现可复用的 GTK 歌词视图，负责行布局、高亮、滚动和点击跳转。

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use adw::prelude::*;
use gtk::pango;

use crate::{
    lyrics::TrackLyrics,
    ui::{clear_list, column},
};

pub(super) struct LyricsView {
    pub(super) root: gtk::Box,
    pub(super) header: gtk::Box,
    header_title: gtk::Label,
    header_subtitle: gtk::Label,
    pub(super) trans_toggle: gtk::ToggleButton,
    stack: gtk::Stack,
    status_label: gtk::Label,
    pub(super) scroll: gtk::ScrolledWindow,
    list: gtk::ListBox,
    rows: RefCell<Vec<(gtk::ListBoxRow, gtk::Label, Option<gtk::Label>)>>,
    active_index: Cell<Option<usize>>,
    scroll_animation: RefCell<Option<adw::TimedAnimation>>,
    programmatic_scroll: Cell<bool>,
    manual_scroll_until: Rc<Cell<Option<Instant>>>,
    syncing_trans_toggle: Rc<Cell<bool>>,
    max_width_chars: i32,
}

impl LyricsView {
    pub(super) fn new(show_translation: bool, max_width_chars: i32, show_header: bool) -> Rc<Self> {
        let root = column(10);
        root.set_vexpand(true);
        root.set_hexpand(true);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        header.add_css_class("lyrics-header");
        let meta = column(2);
        meta.set_hexpand(true);
        meta.set_valign(gtk::Align::Center);
        let header_title = gtk::Label::builder()
            .label("尚未播放")
            .xalign(0.0)
            .width_chars(1)
            .max_width_chars(max_width_chars)
            .single_line_mode(true)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        header_title.add_css_class("heading");
        let header_subtitle = gtk::Label::builder()
            .label("")
            .xalign(0.0)
            .width_chars(1)
            .max_width_chars(max_width_chars)
            .single_line_mode(true)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        header_subtitle.add_css_class("caption");
        header_subtitle.add_css_class("dim-label");
        meta.append(&header_title);
        meta.append(&header_subtitle);

        let trans_toggle = gtk::ToggleButton::builder()
            .label("译")
            .tooltip_text("显示 / 隐藏翻译")
            .active(show_translation)
            .visible(false)
            .valign(gtk::Align::Center)
            .build();
        trans_toggle.add_css_class("flat");
        trans_toggle.add_css_class("circular");
        trans_toggle.add_css_class("lyrics-trans-toggle");
        trans_toggle.update_property(&[gtk::accessible::Property::Label("显示 / 隐藏翻译")]);

        if show_header {
            header.append(&meta);
            header.append(&trans_toggle);
        }

        let status_label = gtk::Label::builder()
            .label("播放歌曲后显示歌词")
            .xalign(0.5)
            .justify(gtk::Justification::Center)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .width_chars(1)
            .max_width_chars(max_width_chars)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();
        status_label.add_css_class("dim-label");

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_activate_on_single_click(true);
        list.add_css_class("lyrics-list");

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(false)
            .min_content_width(1)
            .vexpand(true)
            .hexpand(true)
            .child(&list)
            .build();
        scroll.add_css_class("lyrics-scroll");
        let scroll_fade = fade_bin::FadeBin::new(&scroll);

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .hhomogeneous(false)
            .vhomogeneous(false)
            .vexpand(true)
            .hexpand(true)
            .build();
        stack.add_named(&status_label, Some("status"));
        stack.add_named(&scroll_fade, Some("list"));
        stack.set_visible_child_name("status");

        if show_header {
            root.append(&header);
        }
        root.append(&stack);

        let view = Rc::new(Self {
            root,
            header,
            header_title,
            header_subtitle,
            trans_toggle,
            stack,
            status_label,
            scroll,
            list,
            rows: RefCell::new(Vec::new()),
            active_index: Cell::new(None),
            scroll_animation: RefCell::new(None),
            programmatic_scroll: Cell::new(false),
            manual_scroll_until: Rc::new(Cell::new(None)),
            syncing_trans_toggle: Rc::new(Cell::new(false)),
            max_width_chars,
        });

        let vadj = view.scroll.vadjustment();
        let weak = Rc::downgrade(&view);
        vadj.connect_value_changed(move |_| {
            if let Some(view) = weak.upgrade()
                && !view.programmatic_scroll.get()
            {
                view.cancel_scroll();
                view.manual_scroll_until
                    .set(Some(Instant::now() + Duration::from_secs(3)));
            }
        });

        view
    }

    pub(super) fn connect_controls<FSeek, FTrans>(
        &self,
        lyrics: Rc<RefCell<Option<TrackLyrics>>>,
        on_seek: FSeek,
        on_toggle_trans: FTrans,
    ) where
        FSeek: Fn(u64) + 'static,
        FTrans: Fn(bool) + 'static,
    {
        let manual_scroll = Rc::clone(&self.manual_scroll_until);
        self.list.connect_row_activated(move |_, row| {
            let Ok(idx) = usize::try_from(row.index()) else {
                return;
            };
            let start_ms = lyrics
                .borrow()
                .as_ref()
                .and_then(|l| l.lines.get(idx))
                .and_then(|entry| entry.start_ms);
            if let Some(ms) = start_ms {
                manual_scroll.set(None);
                on_seek(ms);
            }
        });

        let syncing = Rc::clone(&self.syncing_trans_toggle);
        self.trans_toggle.connect_toggled(move |btn| {
            if !syncing.get() {
                on_toggle_trans(btn.is_active());
            }
        });
    }

    pub(super) fn set_track_info(&self, title: &str, subtitle: &str) {
        self.header_title.set_text(title);
        self.header_subtitle.set_text(subtitle);
        self.header_subtitle.set_visible(!subtitle.is_empty());
    }

    pub(super) fn set_status(&self, message: &str) {
        self.cancel_scroll();
        clear_list(&self.list);
        self.rows.borrow_mut().clear();
        self.active_index.set(None);
        self.manual_scroll_until.set(None);
        self.trans_toggle.set_visible(false);
        self.status_label.set_text(message);
        self.stack.set_visible_child_name("status");
    }

    pub(super) fn set_translation_visible(&self, visible: bool) {
        self.syncing_trans_toggle.set(true);
        self.trans_toggle.set_active(visible);
        self.syncing_trans_toggle.set(false);
        for (_, _, trans_lbl) in self.rows.borrow().iter() {
            if let Some(lbl) = trans_lbl {
                lbl.set_visible(visible);
            }
        }
    }

    pub(super) fn set_lyrics(&self, lyrics: &TrackLyrics, show_translation: bool) {
        self.cancel_scroll();
        clear_list(&self.list);
        self.active_index.set(None);
        self.manual_scroll_until.set(None);

        self.syncing_trans_toggle.set(true);
        self.trans_toggle.set_active(show_translation);
        self.syncing_trans_toggle.set(false);
        self.trans_toggle.set_visible(lyrics.has_translation);

        let mut rows = Vec::with_capacity(lyrics.lines.len());
        for entry in &lyrics.lines {
            let row = gtk::ListBoxRow::new();
            row.set_activatable(entry.start_ms.is_some());
            let box_ = column(2);
            box_.set_halign(gtk::Align::Fill);

            let main_lbl = gtk::Label::builder()
                .label(&entry.text)
                .xalign(0.5)
                .justify(gtk::Justification::Center)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .width_chars(1)
                .max_width_chars(self.max_width_chars)
                .build();
            main_lbl.add_css_class("lyric-line");
            box_.append(&main_lbl);

            let trans_lbl = entry.translation.as_ref().map(|trans| {
                let lbl = gtk::Label::builder()
                    .label(trans)
                    .xalign(0.5)
                    .justify(gtk::Justification::Center)
                    .wrap(true)
                    .wrap_mode(pango::WrapMode::WordChar)
                    .width_chars(1)
                    .max_width_chars(self.max_width_chars + 2)
                    .visible(show_translation)
                    .build();
                lbl.add_css_class("caption");
                lbl.add_css_class("dim-label");
                lbl.add_css_class("lyric-trans");
                box_.append(&lbl);
                lbl
            });

            row.set_child(Some(&box_));
            self.list.append(&row);
            rows.push((row, main_lbl, trans_lbl));
        }

        *self.rows.borrow_mut() = rows;
        self.stack.set_visible_child_name("list");

        self.set_scroll_position(0.0);
    }

    fn set_scroll_position(&self, value: f64) {
        self.programmatic_scroll.set(true);
        self.scroll.vadjustment().set_value(value);
        self.programmatic_scroll.set(false);
    }

    fn cancel_scroll(&self) {
        if let Some(animation) = self.scroll_animation.take() {
            animation.pause();
        }
    }

    fn follow_line(self: &Rc<Self>, target: f64, force: bool) {
        let adj = self.scroll.vadjustment();
        let start = adj.value();
        // 初次定位和跨屏跳转直接居中，避免快速扫过大量歌词。
        if force || (target - start).abs() >= adj.page_size() || (target - start).abs() < 1.0 {
            self.set_scroll_position(target);
            return;
        }

        let weak = Rc::downgrade(self);
        let callback = adw::CallbackAnimationTarget::new(move |value| {
            if let Some(view) = weak.upgrade() {
                view.set_scroll_position(value);
            }
        });
        let animation = adw::TimedAnimation::new(&self.scroll, start, target, 280, callback);
        animation.set_easing(adw::Easing::EaseOutCubic);
        let weak = Rc::downgrade(self);
        animation.connect_done(move |_| {
            if let Some(view) = weak.upgrade() {
                view.scroll_animation.take();
            }
        });
        self.scroll_animation.replace(Some(animation.clone()));
        animation.play();
    }

    pub(super) fn set_active(self: &Rc<Self>, index: Option<usize>, force_scroll: bool) {
        self.cancel_scroll();
        if force_scroll {
            self.manual_scroll_until.set(None);
        }
        let prev = self.active_index.replace(index);
        let rows = self.rows.borrow();
        if let Some(prev_idx) = prev
            && prev_idx != index.unwrap_or(usize::MAX)
            && let Some((_, main_lbl, _)) = rows.get(prev_idx)
        {
            main_lbl.remove_css_class("active");
        }
        if let Some(idx) = index
            && let Some((row, main_lbl, _)) = rows.get(idx)
        {
            main_lbl.add_css_class("active");
            let allow_scroll = force_scroll
                || self
                    .manual_scroll_until
                    .get()
                    .is_none_or(|until| Instant::now() >= until);
            if allow_scroll && let Some(bounds) = row.compute_bounds(&self.list) {
                let adj = self.scroll.vadjustment();
                let page = adj.page_size();
                let upper = adj.upper();
                if page > 0.0 && upper > page {
                    let center_y = f64::from(bounds.y()) + f64::from(bounds.height()) * 0.5;
                    let target = (center_y - page * 0.5).clamp(0.0, upper - page);
                    self.follow_line(target, force_scroll);
                }
            }
        }
    }
}

mod fade_bin {
    use std::cell::RefCell;

    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct FadeBin {
            pub(super) child: RefCell<Option<gtk::Widget>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for FadeBin {
            const NAME: &'static str = "EchoLyricsFadeBin";
            type Type = super::FadeBin;
            type ParentType = gtk::Widget;
        }

        impl ObjectImpl for FadeBin {
            fn constructed(&self) {
                self.parent_constructed();
                let obj = self.obj();
                obj.set_layout_manager(Some(gtk::BinLayout::new()));
                obj.set_overflow(gtk::Overflow::Hidden);
            }

            fn dispose(&self) {
                if let Some(child) = self.child.borrow_mut().take() {
                    child.unparent();
                }
            }
        }

        impl WidgetImpl for FadeBin {
            fn snapshot(&self, snapshot: &gtk::Snapshot) {
                let obj = self.obj();
                let child = self.child.borrow();
                let Some(child) = child.as_ref() else {
                    return;
                };
                crate::fade::snapshot(&*obj, child, snapshot, 36.0, 28.0);
            }
        }
    }

    glib::wrapper! {
        pub struct FadeBin(ObjectSubclass<imp::FadeBin>)
            @extends gtk::Widget,
            @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
    }

    impl FadeBin {
        pub fn new(child: &impl IsA<gtk::Widget>) -> Self {
            let obj: Self = glib::Object::new();
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            let widget = child.upcast_ref::<gtk::Widget>().clone();
            widget.set_parent(&obj);
            obj.imp().child.replace(Some(widget));
            obj
        }
    }
}

#[test]
#[ignore = "requires a GTK display"]
fn lyric_follow_can_be_interrupted() {
    adw::init().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(true);
    let view = LyricsView::new(false, 32, false);
    let trans_toggles = Rc::new(Cell::new(0usize));
    let trans_toggles_cb = Rc::clone(&trans_toggles);
    let data = Rc::new(RefCell::new(Some(TrackLyrics {
        lines: (0..60)
            .map(|i| crate::lyrics::LyricEntry {
                start_ms: Some(i * 1000),
                text: format!("Line {i}"),
                translation: Some(format!("Trans {i}")),
            })
            .collect(),
        has_translation: true,
        ..Default::default()
    })));
    let sought = Rc::new(Cell::new(None));
    let target = sought.clone();
    view.connect_controls(
        data.clone(),
        move |ms| target.set(Some(ms)),
        move |_| {
            trans_toggles_cb.set(trans_toggles_cb.get() + 1);
        },
    );
    let window = gtk::Window::builder()
        .default_width(320)
        .default_height(300)
        .child(&view.root)
        .build();
    view.set_lyrics(data.borrow().as_ref().unwrap(), true);
    view.set_translation_visible(false);
    assert_eq!(trans_toggles.get(), 0);
    window.present();
    let settle = |ms| {
        gtk::glib::MainContext::default()
            .block_on(gtk::glib::timeout_future(Duration::from_millis(ms)))
    };
    settle(230);
    let adj = view.scroll.vadjustment();
    view.set_active(Some(20), true);
    settle(80);
    let start = adj.value();
    assert!(start > 0.0);
    view.set_active(Some(22), false);
    settle(100);
    let middle = adj.value();
    settle(300);
    assert!(start < middle && middle < adj.value());
    assert!(view.scroll_animation.borrow().is_none());
    assert!(view.manual_scroll_until.get().is_none());
    view.set_active(Some(23), false);
    assert!(view.scroll_animation.borrow().is_some());
    adj.set_value(15.0);
    assert!(view.scroll_animation.borrow().is_none());
    assert!(view.manual_scroll_until.get().is_some());
    view.list.row_at_index(24).unwrap().activate();
    assert_eq!(sought.get(), Some(24_000));
    assert!(view.manual_scroll_until.get().is_none());
    adj.set_value(16.0);
    assert!(view.manual_scroll_until.get().is_some());
    view.set_active(Some(24), false);
    settle(320);
    assert_eq!(adj.value(), 16.0);
    view.set_active(Some(24), true);
    assert!(adj.value() > 15.0);
    view.set_active(Some(25), false);
    view.set_status("Loading");
    assert!(view.scroll_animation.borrow().is_none());
    window.destroy();
}
