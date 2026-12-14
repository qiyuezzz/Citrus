//! 用透明度遮罩让歌词和歌曲列表自然过渡到窗口背景。
use gtk::{gdk, graphene, gsk, prelude::*};

fn fade_stops(height: f32, top_px: f32, bottom_px: f32) -> (f32, f32) {
    if !height.is_finite() || height <= 1.0 {
        return (0.0, 1.0);
    }
    let top = (top_px / height).clamp(0.0, 0.35);
    let bottom = (1.0 - (bottom_px / height).clamp(0.0, 0.35)).max(top);
    (top, bottom)
}

pub fn snapshot(
    obj: &impl IsA<gtk::Widget>,
    child: &impl IsA<gtk::Widget>,
    snapshot: &gtk::Snapshot,
    top_px: f32,
    bottom_px: f32,
) {
    let width = obj.width() as f32;
    let height = obj.height() as f32;
    if width <= 0.0 || height <= 1.0 || (top_px <= 0.0 && bottom_px <= 0.0) {
        obj.snapshot_child(child, snapshot);
        return;
    }

    let (top, bottom) = fade_stops(height, top_px, bottom_px);
    let bounds = graphene::Rect::new(0.0, 0.0, width, height);
    let start = graphene::Point::new(0.0, 0.0);
    let end = graphene::Point::new(0.0, height);
    let clear = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
    let opaque = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
    let stops = [
        gsk::ColorStop::new(0.0, if top_px > 0.0 { clear } else { opaque }),
        gsk::ColorStop::new(top, opaque),
        gsk::ColorStop::new(bottom, opaque),
        gsk::ColorStop::new(1.0, if bottom_px > 0.0 { clear } else { opaque }),
    ];

    snapshot.push_mask(gsk::MaskMode::Alpha);
    snapshot.append_linear_gradient(&bounds, &start, &end, &stops);
    snapshot.pop();
    obj.snapshot_child(child, snapshot);
    snapshot.pop();
}
#[cfg(test)]
mod tests {
    fn fade_stops(height: f32) -> (f32, f32) {
        super::fade_stops(height, 36.0, 28.0)
    }

    #[test]
    fn computes_monotonic_vertical_fade_stops() {
        assert_eq!(fade_stops(0.0), (0.0, 1.0));
        assert_eq!(fade_stops(f32::NAN), (0.0, 1.0));

        let (small_top, small_bottom) = fade_stops(60.0);
        assert!(small_top > 0.0 && small_top <= 0.35);
        assert!(small_bottom >= small_top && small_bottom < 1.0);

        let (top, bottom) = fade_stops(360.0);
        assert!((top - 0.1).abs() < 1e-5);
        assert!((bottom - (1.0 - 28.0 / 360.0)).abs() < 1e-5);
    }
}
