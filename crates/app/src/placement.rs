//! Where the flyout goes on the screen.

use mondeck_win::screen::Rect;

/// Converts a length in logical pixels to physical pixels.
pub fn physical(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

/// Top-left corner that puts a flyout of `size` into the bottom-right corner
/// of the work area, `margin` away from its edges: next to the notification
/// area of a taskbar at the bottom. A flyout larger than the work area is
/// aligned with its top-left corner instead of being pushed off screen.
pub fn flyout_origin(work_area: Rect, size: (i32, i32), margin: i32) -> (i32, i32) {
    let x = (work_area.right - margin - size.0).max(work_area.left);
    let y = (work_area.bottom - margin - size.1).max(work_area.top);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK_AREA: Rect = Rect {
        left: 0,
        top: 0,
        right: 3840,
        bottom: 1552,
    };

    #[test]
    fn lengths_scale_and_round() {
        assert_eq!(physical(360.0, 1.0), 360);
        assert_eq!(physical(360.0, 1.5), 540);
        assert_eq!(physical(12.0, 1.25), 15);
        assert_eq!(physical(10.5, 1.0), 11);
    }

    #[test]
    fn flyout_sits_in_the_bottom_right_corner() {
        assert_eq!(flyout_origin(WORK_AREA, (360, 200), 12), (3468, 1340));
    }

    #[test]
    fn work_area_of_a_secondary_monitor_is_respected() {
        let left_of_primary = Rect {
            left: -2560,
            top: 100,
            right: 0,
            bottom: 1500,
        };
        assert_eq!(flyout_origin(left_of_primary, (360, 200), 12), (-372, 1288));
    }

    #[test]
    fn oversized_flyout_stays_on_screen() {
        let small = Rect {
            left: 100,
            top: 50,
            right: 400,
            bottom: 250,
        };
        assert_eq!(flyout_origin(small, (360, 300), 12), (100, 50));
    }
}
