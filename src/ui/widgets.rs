//! 提供列表清理、标签、图标按钮和封面容器等可复用的 GTK 组件工具。

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::{glib, pango, subclass::prelude::*};

const MIN_SQUARE_SIZE: i32 = 104;
const NAT_SQUARE_SIZE: i32 = 120;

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

pub fn artwork_box(icon: &str, size: i32) -> (gtk::Overlay, gtk::Picture) {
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
    (cover, picture)
}

pub fn card_artwork_box(icon: &str, adapt_ratio: bool) -> (SquareFrame, gtk::Picture) {
    let (cover, picture) = artwork_box(icon, 148);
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
    (frame, picture)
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
}
