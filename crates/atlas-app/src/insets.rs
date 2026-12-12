//! Map insets (#127, SDD 17.6): how much of the window the panels cover,
//! and the rectangle of the surface that is left for the camera. Pure.

use atlas_api::MapInsets;

use crate::layout::PxRect;

/// The most one inset can be, in CSS pixels. Far above any real window;
/// it only keeps the arithmetic below from overflowing on a bad value.
pub const MAX_INSET: u32 = 16_384;

/// The smallest map rectangle worth framing, in physical pixels on each
/// side. Below it the insets are ignored (the camera frames the whole
/// surface) rather than squeezing the map to a sliver.
pub const MIN_MAP_PX: u32 = 64;

/// Caps each inset at [`MAX_INSET`].
#[must_use]
pub fn cap(insets: MapInsets) -> MapInsets {
    MapInsets {
        left: insets.left.min(MAX_INSET),
        top: insets.top.min(MAX_INSET),
        right: insets.right.min(MAX_INSET),
        bottom: insets.bottom.min(MAX_INSET),
    }
}

/// The map rectangle in a surface of `surface` physical pixels: the
/// insets (CSS pixels) times `scale`, rounded to whole pixels. An empty
/// rectangle means "no inset, frame the whole surface": it is returned when
/// every inset is zero, when `scale` is not a positive finite number, or
/// when the insets would leave less than [`MIN_MAP_PX`] on either side.
#[must_use]
pub fn map_rect(insets: MapInsets, scale: f64, surface: (u32, u32)) -> PxRect {
    let none = PxRect::default();
    if insets == MapInsets::default() || !scale.is_finite() || scale <= 0.0 {
        return none;
    }
    let px = |css: u32| (f64::from(css.min(MAX_INSET)) * scale).round() as u32;
    let (left, top, right, bottom) = (
        px(insets.left),
        px(insets.top),
        px(insets.right),
        px(insets.bottom),
    );
    let (w, h) = surface;
    let width = w.saturating_sub(left.saturating_add(right));
    let height = h.saturating_sub(top.saturating_add(bottom));
    if width < MIN_MAP_PX || height < MIN_MAP_PX {
        return none;
    }
    PxRect {
        x: left,
        y: top,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn right(px: u32) -> MapInsets {
        MapInsets {
            right: px,
            ..MapInsets::default()
        }
    }

    #[test]
    fn no_insets_mean_no_rectangle() {
        assert!(map_rect(MapInsets::default(), 1.0, (1280, 800)).is_empty());
    }

    #[test]
    fn the_inspector_inset_leaves_the_area_beside_it() {
        let r = map_rect(right(420), 1.0, (1280, 800));
        assert_eq!(
            r,
            PxRect {
                x: 0,
                y: 0,
                width: 860,
                height: 800
            }
        );
        assert_eq!(r.centre(), (430.0, 400.0));
    }

    #[test]
    fn css_pixels_scale_to_physical_pixels() {
        let r = map_rect(right(420), 2.0, (2560, 1600));
        assert_eq!((r.x, r.width, r.height), (0, 1720, 1600));
        // A fractional scale rounds each inset once.
        let r = map_rect(right(421), 1.5, (1920, 1080));
        assert_eq!(r.width, 1920 - 632);
    }

    #[test]
    fn insets_that_leave_no_room_are_ignored() {
        assert!(map_rect(right(1250), 1.0, (1280, 800)).is_empty());
        assert!(map_rect(right(5000), 1.0, (1280, 800)).is_empty());
        let tall = MapInsets {
            top: 400,
            bottom: 380,
            ..MapInsets::default()
        };
        assert!(map_rect(tall, 1.0, (1280, 800)).is_empty());
    }

    #[test]
    fn a_bad_scale_is_ignored() {
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(map_rect(right(420), scale, (1280, 800)).is_empty());
        }
    }

    #[test]
    fn huge_values_are_capped_and_cannot_overflow() {
        let huge = MapInsets {
            left: u32::MAX,
            top: u32::MAX,
            right: u32::MAX,
            bottom: u32::MAX,
        };
        assert_eq!(cap(huge).left, MAX_INSET);
        assert!(map_rect(huge, 3.0, (u32::MAX, u32::MAX)).width > 0);
        assert!(map_rect(huge, 1.0, (1280, 800)).is_empty());
    }
}
