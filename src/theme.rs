//! 管理封面背景层，响应主题和布局变化，在新旧封面间执行淡入淡出。

mod blur;

pub(crate) use blur::BlurredCover;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gtk::{gdk, glib};

pub struct CoverTheme {
    pub backdrop: gtk::Overlay,
    pub drawer_backdrop: gtk::Overlay,
    pub sheet_backdrop: gtk::Overlay,
    bg_back: gtk::Picture,
    bg_front: gtk::Picture,
    drawer_back: gtk::Picture,
    drawer_front: gtk::Picture,
    sheet_back: gtk::Picture,
    sheet_front: gtk::Picture,
    shell: adw::ToolbarView,
    sheet: adw::ToolbarView,
    dialog_css: gtk::CssProvider,
    last_dialog_css: RefCell<String>,
    dark_notify_id: Cell<Option<glib::SignalHandlerId>>,
    enabled: Cell<bool>,
    drawer_mode: Cell<bool>,
    cover: RefCell<Option<BlurredCover>>,
    crossfade: RefCell<Option<adw::TimedAnimation>>,
}

impl CoverTheme {
    pub fn new(shell: adw::ToolbarView, sheet: adw::ToolbarView, enabled: bool) -> Rc<Self> {
        let make_layer = |fit: gtk::ContentFit, opacity: f64| {
            gtk::Picture::builder()
                .content_fit(fit)
                .can_shrink(true)
                .hexpand(true)
                .vexpand(true)
                .opacity(opacity)
                .build()
        };

        let bg_back = make_layer(gtk::ContentFit::Fill, 1.0);
        let bg_front = make_layer(gtk::ContentFit::Fill, 0.0);
        bg_front.set_visible(false);
        let backdrop = gtk::Overlay::new();
        backdrop.set_hexpand(true);
        backdrop.set_vexpand(true);
        backdrop.set_visible(false);
        backdrop.set_child(Some(&bg_back));
        backdrop.add_overlay(&bg_front);

        let drawer_back = make_layer(gtk::ContentFit::Fill, 1.0);
        let drawer_front = make_layer(gtk::ContentFit::Fill, 0.0);
        drawer_front.set_visible(false);
        let drawer_backdrop = gtk::Overlay::new();
        drawer_backdrop.set_hexpand(true);
        drawer_backdrop.set_vexpand(true);
        drawer_backdrop.set_visible(false);
        drawer_backdrop.set_child(Some(&drawer_back));
        drawer_backdrop.add_overlay(&drawer_front);

        let sheet_back = make_layer(gtk::ContentFit::Fill, 1.0);
        let sheet_front = make_layer(gtk::ContentFit::Fill, 0.0);
        sheet_front.set_visible(false);
        let sheet_backdrop = gtk::Overlay::new();
        sheet_backdrop.set_hexpand(true);
        sheet_backdrop.set_vexpand(true);
        sheet_backdrop.set_visible(false);
        sheet_backdrop.set_child(Some(&sheet_back));
        sheet_backdrop.add_overlay(&sheet_front);

        let dialog_css = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &dialog_css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }

        let theme = Rc::new(Self {
            backdrop,
            drawer_backdrop,
            sheet_backdrop,
            bg_back,
            bg_front,
            drawer_back,
            drawer_front,
            sheet_back,
            sheet_front,
            shell,
            sheet,
            dialog_css,
            last_dialog_css: RefCell::new(String::new()),
            dark_notify_id: Cell::new(None),
            enabled: Cell::new(enabled),
            drawer_mode: Cell::new(false),
            cover: RefCell::new(None),
            crossfade: RefCell::new(None),
        });

        let style_manager = adw::StyleManager::default();
        let weak = Rc::downgrade(&theme);
        let dark_notify_id = style_manager.connect_dark_notify(move |manager| {
            if let Some(theme) = weak.upgrade()
                && theme.enabled.get()
                && let Some(cover) = theme.cover.borrow().as_ref()
            {
                theme.cancel_crossfade();
                let dark = manager.is_dark();
                let tex = cover.to_texture(dark);
                let drawer_tex = cover.to_drawer_texture(dark);
                theme.bg_back.set_paintable(Some(&tex));
                theme.drawer_back.set_paintable(Some(&drawer_tex));
                theme.sheet_back.set_paintable(Some(&tex));
                theme.apply_dialog_css(Some(cover), dark);
                theme.finish_front_layers();
            }
        });
        theme.dark_notify_id.set(Some(dark_notify_id));
        theme
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.get()
    }

    pub fn set_drawer_mode(&self, drawer: bool) {
        self.drawer_mode.set(drawer);
        self.drawer_backdrop
            .set_visible(drawer && self.backdrop.is_visible());
    }

    pub fn set_enabled(self: &Rc<Self>, enabled: bool) {
        self.enabled.set(enabled);
        if enabled {
            if let Some(cover) = self.cover.borrow().clone() {
                self.crossfade_to(&cover);
            }
        } else {
            self.clear_visuals();
        }
    }

    pub fn set_blurred_cover(self: &Rc<Self>, cover: Option<BlurredCover>) {
        self.cover.replace(cover.clone());
        if !self.enabled.get() {
            return;
        }
        if let Some(cover) = cover {
            self.crossfade_to(&cover);
        } else {
            self.clear_visuals();
        }
    }

    pub fn set_texture(self: &Rc<Self>, texture: Option<&gdk::Texture>) {
        let next = texture.and_then(BlurredCover::from_texture);
        self.set_blurred_cover(next);
    }

    fn apply_dialog_css(&self, cover: Option<&BlurredCover>, dark: bool) {
        let css = cover.map(|c| c.dialog_css(dark)).unwrap_or_default();
        if *self.last_dialog_css.borrow() == css {
            return;
        }
        self.dialog_css.load_from_data(&css);
        self.last_dialog_css.replace(css);
    }

    fn cancel_crossfade(&self) {
        if let Some(animation) = self.crossfade.take() {
            animation.pause();
        }
    }

    fn finish_front_layers(&self) {
        for layer in [&self.bg_front, &self.drawer_front, &self.sheet_front] {
            layer.set_visible(false);
            layer.set_paintable(None::<&gdk::Paintable>);
            layer.set_opacity(0.0);
        }
    }

    fn clear_visuals(&self) {
        self.cancel_crossfade();
        self.shell.remove_css_class("cover-gradient");
        self.sheet.remove_css_class("cover-gradient");
        self.apply_dialog_css(None, false);
        self.backdrop.set_visible(false);
        self.drawer_backdrop.set_visible(false);
        self.sheet_backdrop.set_visible(false);
        self.bg_back.set_paintable(None::<&gdk::Paintable>);
        self.drawer_back.set_paintable(None::<&gdk::Paintable>);
        self.sheet_back.set_paintable(None::<&gdk::Paintable>);
        self.finish_front_layers();
    }

    fn crossfade_to(self: &Rc<Self>, cover: &BlurredCover) {
        self.cancel_crossfade();
        let dark = adw::StyleManager::default().is_dark();
        self.apply_dialog_css(Some(cover), dark);
        let next_tex = cover.to_texture(dark);
        let drawer_tex = cover.to_drawer_texture(dark);

        if self.backdrop.is_visible() {
            if self.bg_front.is_visible() && self.bg_front.opacity() >= 0.5 {
                if let Some(prev) = self.bg_front.paintable() {
                    self.bg_back.set_paintable(Some(&prev));
                }
                if let Some(prev_drawer) = self.drawer_front.paintable() {
                    self.drawer_back.set_paintable(Some(&prev_drawer));
                }
                if let Some(prev_sheet) = self.sheet_front.paintable() {
                    self.sheet_back.set_paintable(Some(&prev_sheet));
                }
            }
        } else {
            self.bg_back.set_paintable(None::<&gdk::Paintable>);
            self.drawer_back.set_paintable(None::<&gdk::Paintable>);
            self.sheet_back.set_paintable(None::<&gdk::Paintable>);
        }

        self.bg_front.set_paintable(Some(&next_tex));
        self.bg_front.set_opacity(0.0);
        self.bg_front.set_visible(true);
        self.drawer_front.set_paintable(Some(&drawer_tex));
        self.drawer_front.set_opacity(0.0);
        self.drawer_front.set_visible(true);
        self.sheet_front.set_paintable(Some(&next_tex));
        self.sheet_front.set_opacity(0.0);
        self.sheet_front.set_visible(true);
        self.backdrop.set_visible(true);
        self.drawer_backdrop.set_visible(self.drawer_mode.get());
        self.sheet_backdrop.set_visible(true);
        self.shell.add_css_class("cover-gradient");
        self.sheet.add_css_class("cover-gradient");

        // 两个页面共用窗口的帧时钟，切换到歌词页时继续过渡。
        let weak = Rc::downgrade(self);
        let target = adw::CallbackAnimationTarget::new(move |opacity| {
            if let Some(theme) = weak.upgrade() {
                for layer in [&theme.bg_front, &theme.drawer_front, &theme.sheet_front] {
                    layer.set_opacity(opacity);
                }
            }
        });
        let clock_widget = self
            .shell
            .root()
            .and_downcast::<gtk::Window>()
            .map(|window| window.upcast::<gtk::Widget>())
            .unwrap_or_else(|| self.shell.clone().upcast());
        let animation = adw::TimedAnimation::new(&clock_widget, 0.0, 1.0, 450, target);
        animation.set_easing(adw::Easing::EaseOutCubic);
        let weak = Rc::downgrade(self);
        animation.connect_done(move |_| {
            if let Some(theme) = weak.upgrade() {
                theme.crossfade.take();
                theme.bg_back.set_paintable(Some(&next_tex));
                theme.drawer_back.set_paintable(Some(&drawer_tex));
                theme.sheet_back.set_paintable(Some(&next_tex));
                theme.finish_front_layers();
            }
        });
        self.crossfade.replace(Some(animation.clone()));
        animation.play();
    }
}

impl Drop for CoverTheme {
    fn drop(&mut self) {
        if let Some(id) = self.dark_notify_id.take() {
            adw::StyleManager::default().disconnect(id);
        }
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_remove_provider_for_display(&display, &self.dialog_css);
        }
    }
}

#[test]
#[ignore = "requires a GTK display"]
fn cover_transition_handles_replacement_and_disable() {
    use gtk::glib;
    use std::time::Duration;
    adw::init().unwrap();
    let settings = gtk::Settings::default().unwrap();
    settings.set_gtk_enable_animations(true);
    let theme = CoverTheme::new(adw::ToolbarView::new(), adw::ToolbarView::new(), true);
    let window = gtk::Window::builder().child(&theme.shell).build();
    window.present();
    let settle =
        |ms| glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(ms)));
    settle(150);
    let texture = gdk::MemoryTexture::new(
        1,
        1,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_static(&[255, 0, 0, 255]),
        4,
    );
    theme.set_texture(Some(texture.upcast_ref()));
    settle(120);
    assert!(theme.bg_front.opacity() > 0.0 && theme.bg_front.opacity() < 1.0);
    theme.set_texture(Some(texture.upcast_ref()));
    theme.set_enabled(false);
    settle(550);
    assert!(theme.bg_back.paintable().is_none());
    assert!(theme.crossfade.borrow().is_none());
    settings.set_gtk_enable_animations(false);
    theme.set_enabled(true);
    assert!(theme.bg_back.paintable().is_some());
    assert!(theme.crossfade.borrow().is_none());
    window.destroy();
}
