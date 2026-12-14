//! 仅对网格内容应用渐隐，滚动条由外层 ScrolledWindow 独立绘制。
use gtk::{glib, prelude::*, subclass::prelude::*};

fn edges(value: f64, lower: f64, upper: f64, page: f64) -> (f32, f32) {
    if page <= 0.0 || upper - lower <= page {
        return (0.0, 0.0);
    }
    // 靠近首尾时逐渐缩短遮罩，避免滚动一像素就遮住整行。
    let top = (value - lower).clamp(0.0, 16.0);
    let bottom = (upper - page - value).clamp(0.0, 24.0);
    (top as f32, bottom as f32)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TrackGrid {
        pub grid: gtk::GridView,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TrackGrid {
        const NAME: &'static str = "EchoTrackGrid";
        type Type = super::TrackGrid;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Scrollable,);
    }

    impl ObjectImpl for TrackGrid {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_layout_manager(Some(gtk::BinLayout::new()));
            self.grid.set_parent(&*obj);
        }

        fn dispose(&self) {
            if self.grid.parent().is_some() {
                self.grid.unparent();
            }
        }

        // 直接转发滚动属性，避免额外的 GtkViewport 破坏 GridView 的行复用。
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPS: std::sync::LazyLock<[glib::ParamSpec; 4]> =
                std::sync::LazyLock::new(|| {
                    [
                        "hadjustment",
                        "vadjustment",
                        "hscroll-policy",
                        "vscroll-policy",
                    ]
                    .map(glib::ParamSpecOverride::for_interface::<gtk::Scrollable>)
                });
            PROPS.as_ref()
        }

        fn set_property(&self, _: usize, value: &glib::Value, spec: &glib::ParamSpec) {
            self.grid.set_property_from_value(spec.name(), value);
        }

        fn property(&self, _: usize, spec: &glib::ParamSpec) -> glib::Value {
            self.grid.property_value(spec.name())
        }
    }

    impl ScrollableImpl for TrackGrid {}

    impl WidgetImpl for TrackGrid {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let (top, bottom) = self.obj().fade_edges();
            crate::fade::snapshot(&*self.obj(), &self.grid, snapshot, top, bottom);
        }
    }
}

glib::wrapper! {
    pub struct TrackGrid(ObjectSubclass<imp::TrackGrid>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl TrackGrid {
    pub(super) fn grid(&self) -> &gtk::GridView {
        &self.imp().grid
    }

    pub(super) fn fade_edges(&self) -> (f32, f32) {
        self.vadjustment().map_or((0.0, 0.0), |adj| {
            edges(adj.value(), adj.lower(), adj.upper(), adj.page_size())
        })
    }
}

#[test]
fn fades_only_where_more_tracks_can_scroll_into_view() {
    assert_eq!(edges(0., 0., 80., 100.), (0., 0.));
    assert_eq!(edges(0., 0., 500., 100.), (0., 24.));
    assert_eq!(edges(4., 0., 500., 100.), (4., 24.));
    assert_eq!(edges(200., 0., 500., 100.), (16., 24.));
    assert_eq!(edges(392., 0., 500., 100.), (16., 8.));
    assert_eq!(edges(400., 0., 500., 100.), (16., 0.));
}
