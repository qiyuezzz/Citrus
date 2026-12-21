//! 提供列表清理、标签、图标按钮和封面容器等可复用的 GTK 组件工具。

use std::{
    cell::{Cell, RefCell},
    f64::consts::{FRAC_PI_2, TAU},
};

use adw::prelude::*;
use gtk::{cairo, glib, graphene, pango, subclass::prelude::*};

const MIN_SQUARE_SIZE: i32 = 104;
const NAT_SQUARE_SIZE: i32 = 120;
const DEFAULT_SPINNER_SIZE: i32 = 16;
const SPINNER_ROT_PERIOD_SECS: f64 = 1.2;
const SPINNER_BREATH_PERIOD_SECS: f64 = 1.8;
const SPINNER_CYCLE_SECS: f64 = 3.6;

pub fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

pub fn clear_list(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

pub fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    label.add_css_class(class);
    label
}

pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    button
}

pub fn popover_action_button(icon: &str, text: &str, destructive: bool) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&gtk::Image::from_icon_name(icon));
    row.append(&label(text, "body"));
    let button = gtk::Button::builder().child(&row).build();
    button.add_css_class("flat");
    button.add_css_class("track-action-item");
    if destructive {
        button.add_css_class("destructive-action");
    }
    button
}

fn artwork_box_parts(icon: &str, size: i32) -> (gtk::Overlay, gtk::Image, gtk::Picture) {
    let cover = gtk::Overlay::new();
    cover.set_height_request(size);
    cover.set_overflow(gtk::Overflow::Hidden);
    cover.add_css_class("artwork");
    let image = gtk::Image::from_icon_name(icon);
    image.set_pixel_size((size / 3).clamp(17, 36));
    cover.set_child(Some(&image));
    let picture = gtk::Picture::builder()
        .can_shrink(true)
        .content_fit(gtk::ContentFit::Cover)
        .build();
    cover.add_overlay(&picture);
    (cover, image, picture)
}

pub fn artwork_box(icon: &str, size: i32) -> (gtk::Overlay, gtk::Picture) {
    let (cover, _, picture) = artwork_box_parts(icon, size);
    (cover, picture)
}

pub fn card_artwork_box(icon: &str, adapt_ratio: bool) -> (SquareFrame, gtk::Image, gtk::Picture) {
    let (cover, image, picture) = artwork_box_parts(icon, 148);
    cover.set_height_request(-1);
    let frame = SquareFrame::new(&cover);
    frame.set_hexpand(true);
    if adapt_ratio {
        frame.set_ratio(16.0 / 9.0);
        frame.set_valign(gtk::Align::Center);
        picture.set_content_fit(gtk::ContentFit::Contain);
        let weak_frame = frame.downgrade();
        picture.connect_paintable_notify(move |pic| {
            let Some(frame) = weak_frame.upgrade() else {
                return;
            };
            if let Some(paintable) = pic.paintable() {
                let w = paintable.intrinsic_width();
                let h = paintable.intrinsic_height();
                if w > 0 && h > 0 {
                    let ratio = (f64::from(w) / f64::from(h)).clamp(1.0, 2.6);
                    frame.set_ratio(ratio);
                }
            }
        });
    }
    (frame, image, picture)
}

fn ratio_measure(
    orientation: gtk::Orientation,
    for_size: i32,
    child_min: i32,
    ratio: f64,
) -> (i32, i32) {
    let safe_ratio = if ratio.is_finite() && ratio > 0.1 {
        ratio
    } else {
        1.0
    };
    match orientation {
        gtk::Orientation::Horizontal => (
            child_min.max(MIN_SQUARE_SIZE),
            child_min.max(NAT_SQUARE_SIZE),
        ),
        gtk::Orientation::Vertical if for_size >= 0 => {
            let height = ((f64::from(for_size) / safe_ratio).round() as i32).max(child_min);
            (height, height)
        }
        gtk::Orientation::Vertical => (
            ((f64::from(MIN_SQUARE_SIZE) / safe_ratio).round() as i32).max(child_min),
            ((f64::from(NAT_SQUARE_SIZE) / safe_ratio).round() as i32).max(child_min),
        ),
        _ => (
            child_min.max(MIN_SQUARE_SIZE),
            child_min.max(NAT_SQUARE_SIZE),
        ),
    }
}

fn advance_spinner_phase(elapsed: f64, dt_secs: f64) -> f64 {
    let base = if elapsed.is_finite() { elapsed } else { 0.0 };
    let dt = if dt_secs.is_finite() {
        dt_secs.clamp(0.0, 0.1)
    } else {
        0.0
    };
    (base + dt).rem_euclid(SPINNER_CYCLE_SECS)
}

fn spinner_arc(elapsed: f64) -> (f64, f64) {
    let t = if elapsed.is_finite() { elapsed } else { 0.0 };
    let base = -FRAC_PI_2 + (t / SPINNER_ROT_PERIOD_SECS) * TAU;
    let breath = 0.5 - 0.5 * ((t / SPINNER_BREATH_PERIOD_SECS) * TAU).cos();
    let sweep = (0.22 + 0.33 * breath) * TAU;
    (base, base + sweep)
}

mod imp {
    use super::*;

    pub struct SquareFrame {
        pub child: RefCell<Option<gtk::Widget>>,
        pub ratio: Cell<f64>,
    }

    impl Default for SquareFrame {
        fn default() -> Self {
            Self {
                child: RefCell::new(None),
                ratio: Cell::new(1.0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SquareFrame {
        const NAME: &'static str = "EchoSquareFrame";
        type Type = super::SquareFrame;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for SquareFrame {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take()
                && child.parent().is_some()
            {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SquareFrame {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let child_min = self
                .child
                .borrow()
                .as_ref()
                .filter(|child| child.should_layout())
                .map_or(0, |child| child.measure(orientation, for_size).0);
            let (min, nat) = ratio_measure(orientation, for_size, child_min, self.ratio.get());
            (min, nat, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref()
                && child.should_layout()
            {
                child.allocate(width, height, baseline, None);
            }
        }
    }

    #[derive(Default)]
    pub struct LoadingSpinner {
        pub spinning: Cell<bool>,
        pub elapsed: Cell<f64>,
        pub last_frame_time: Cell<Option<i64>>,
        pub tick_id: RefCell<Option<gtk::TickCallbackId>>,
    }

    impl LoadingSpinner {
        pub fn stop_tick(&self) {
            if let Some(tick_id) = self.tick_id.borrow_mut().take() {
                tick_id.remove();
            }
            self.last_frame_time.set(None);
        }

        pub fn sync_tick(&self) {
            let obj = self.obj();
            if self.spinning.get() && obj.is_mapped() {
                if self.tick_id.borrow().is_none() {
                    self.last_frame_time.set(None);
                    let id = obj.add_tick_callback(|widget, frame_clock| {
                        let imp = widget.imp();
                        let now = frame_clock.frame_time();
                        if let Some(prev) = imp.last_frame_time.replace(Some(now)) {
                            let dt_secs = (now - prev) as f64 / 1_000_000.0;
                            imp.elapsed
                                .set(advance_spinner_phase(imp.elapsed.get(), dt_secs));
                        }
                        widget.queue_draw();
                        glib::ControlFlow::Continue
                    });
                    self.tick_id.replace(Some(id));
                }
                obj.queue_draw();
            } else {
                self.stop_tick();
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LoadingSpinner {
        const NAME: &'static str = "EchoLoadingSpinner";
        type Type = super::LoadingSpinner;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("spinner");
            klass.set_accessible_role(gtk::AccessibleRole::ProgressBar);
        }
    }

    impl ObjectImpl for LoadingSpinner {
        fn dispose(&self) {
            self.stop_tick();
        }
    }

    impl WidgetImpl for LoadingSpinner {
        fn map(&self) {
            self.parent_map();
            self.sync_tick();
        }

        fn unmap(&self) {
            self.stop_tick();
            self.parent_unmap();
        }

        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (DEFAULT_SPINNER_SIZE, DEFAULT_SPINNER_SIZE, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if !self.spinning.get() {
                return;
            }
            let widget = self.obj();
            let w = f64::from(widget.width());
            let h = f64::from(widget.height());
            let size = w.min(h);
            if size <= 1.0 {
                return;
            }
            let cx = w / 2.0;
            let cy = h / 2.0;
            let stroke = (size / 8.0).clamp(2.0, 4.0);
            let radius = (size - stroke) / 2.0;
            if radius <= 0.0 {
                return;
            }
            let color = widget.color();
            let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
            cr.set_line_width(stroke);
            cr.set_line_cap(cairo::LineCap::Round);

            let (r, g, b, a) = (
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                f64::from(color.alpha()),
            );
            cr.set_source_rgba(r, g, b, a * 0.2);
            cr.arc(cx, cy, radius, 0.0, TAU);
            let _ = cr.stroke();

            let (start, end) = spinner_arc(self.elapsed.get());
            cr.set_source_rgba(r, g, b, a);
            cr.arc(cx, cy, radius, start, end);
            let _ = cr.stroke();
        }
    }
}

glib::wrapper! {
    pub struct SquareFrame(ObjectSubclass<imp::SquareFrame>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SquareFrame {
    pub fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        let widget = child.upcast_ref::<gtk::Widget>();
        widget.set_parent(&obj);
        obj.imp().child.replace(Some(widget.clone()));
        obj
    }

    pub fn set_ratio(&self, ratio: f64) {
        let clamped = if ratio.is_finite() && ratio > 0.1 {
            ratio
        } else {
            1.0
        };
        if (self.imp().ratio.get() - clamped).abs() > 0.01 {
            self.imp().ratio.set(clamped);
            self.queue_resize();
        }
    }
}

glib::wrapper! {
    /// 基于帧时钟自绘的加载指示器，规避 GTK 4.24 `GtkSpinner` 在反复 map/unmap 后动画卡死的问题。
    pub struct LoadingSpinner(ObjectSubclass<imp::LoadingSpinner>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for LoadingSpinner {
    fn default() -> Self {
        Self::new()
    }
}

impl LoadingSpinner {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn set_spinning(&self, spinning: bool) {
        let imp = self.imp();
        imp.spinning.set(spinning);
        self.update_state(&[gtk::accessible::State::Busy(spinning)]);
        imp.sync_tick();
        self.queue_draw();
    }

    pub fn start(&self) {
        self.set_spinning(true);
    }

    pub fn stop(&self) {
        self.set_spinning(false);
    }

    pub fn is_spinning(&self) -> bool {
        self.imp().spinning.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_measure_enforces_aspect_height_for_width() {
        assert_eq!(
            ratio_measure(gtk::Orientation::Horizontal, -1, 0, 1.0),
            (MIN_SQUARE_SIZE, NAT_SQUARE_SIZE)
        );
        assert_eq!(
            ratio_measure(gtk::Orientation::Horizontal, -1, 110, 2.0),
            (110, NAT_SQUARE_SIZE)
        );
        assert_eq!(
            ratio_measure(gtk::Orientation::Horizontal, -1, 140, 2.0),
            (140, 140)
        );
        assert_eq!(
            ratio_measure(gtk::Orientation::Vertical, 184, 36, 1.0),
            (184, 184)
        );
        assert_eq!(
            ratio_measure(gtk::Orientation::Vertical, 200, 36, 2.0),
            (100, 100)
        );
        assert_eq!(
            ratio_measure(gtk::Orientation::Vertical, 120, 36, 16.0 / 9.0),
            (68, 68)
        );
        assert_eq!(
            ratio_measure(gtk::Orientation::Vertical, 100, 120, 1.0),
            (120, 120)
        );
        assert_eq!(
            ratio_measure(gtk::Orientation::Vertical, -1, 0, 1.0),
            (MIN_SQUARE_SIZE, NAT_SQUARE_SIZE)
        );
    }

    #[test]
    fn spinner_arc_advances_monotonically_and_wraps_seamlessly() {
        assert_eq!(advance_spinner_phase(0.0, -0.5), 0.0);
        assert!((advance_spinner_phase(0.0, 2.0) - 0.1).abs() < 1e-12);
        assert!((advance_spinner_phase(3.55, 0.1) - 0.05).abs() < 1e-12);

        let (start_0, end_0) = spinner_arc(0.0);
        let (start_wrap, end_wrap) = spinner_arc(SPINNER_CYCLE_SECS);
        assert!(
            (start_wrap - start_0).rem_euclid(TAU).abs() < 1e-9
                || (TAU - (start_wrap - start_0).rem_euclid(TAU)).abs() < 1e-9
        );
        assert!(((end_wrap - start_wrap) - (end_0 - start_0)).abs() < 1e-9);

        let mut prev = spinner_arc(0.0);
        let steps = 360;
        for step in 1..=steps {
            let t = SPINNER_CYCLE_SECS * (f64::from(step) / f64::from(steps));
            let curr = spinner_arc(t);
            assert!(
                curr.0 > prev.0,
                "arc start must advance clockwise at step {step}"
            );
            assert!(
                curr.1 > prev.1,
                "arc end must advance clockwise at step {step}"
            );
            let sweep = curr.1 - curr.0;
            assert!(
                (0.20 * TAU..=0.60 * TAU).contains(&sweep),
                "unexpected sweep {sweep} at step {step}"
            );
            prev = curr;
        }
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn loading_spinner_resumes_animation_across_stack_remap() {
        use std::time::Duration;

        adw::init().unwrap();
        let stack = gtk::Stack::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let spinner = LoadingSpinner::new();
        spinner.set_size_request(32, 32);
        stack.add_named(&content, Some("content"));
        stack.add_named(&spinner, Some("loading"));
        stack.set_visible_child_name("content");

        let window = gtk::Window::builder().child(&stack).build();
        window.present();

        let settle = |ms| {
            glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(ms)));
        };

        spinner.start();
        stack.set_visible_child_name("loading");
        settle(120);
        let first_elapsed = spinner.imp().elapsed.get();
        assert!(first_elapsed > 0.0);

        spinner.stop();
        stack.set_visible_child_name("content");
        settle(60);

        // Simulate Ui::load calling set_spinning(true) before switching the stack page.
        spinner.set_spinning(true);
        stack.set_visible_child_name("loading");
        settle(120);
        let second_elapsed = spinner.imp().elapsed.get();
        let delta = (second_elapsed - first_elapsed).rem_euclid(SPINNER_CYCLE_SECS);
        assert!(delta > 0.01 && delta < SPINNER_CYCLE_SECS - 0.01);

        window.destroy();
    }
}
