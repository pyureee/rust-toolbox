//! Stable physical-pixel anchors. Automatic growth never selects another display
//! or replaces the user's anchor with a temporary expanded window position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
impl Rect {
    pub fn right(self) -> i32 {
        self.x + self.width
    }
    pub fn bottom(self) -> i32 {
        self.y + self.height
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    rect: Rect,
    pub work: Rect,
    right: bool,
    bottom: bool,
}
impl Anchor {
    pub fn new(mut rect: Rect, work: Rect, snap: i32) -> Self {
        rect.width = rect.width.clamp(1, work.width.max(1));
        rect.height = rect.height.clamp(1, work.height.max(1));
        rect.x = rect.x.clamp(work.x, work.right() - rect.width);
        rect.y = rect.y.clamp(work.y, work.bottom() - rect.height);
        if snap > 0 {
            let left = (rect.x - work.x).abs();
            let right = (work.right() - rect.right()).abs();
            if left.min(right) <= snap {
                rect.x = if left < right {
                    work.x
                } else {
                    work.right() - rect.width
                };
            }
            let top = (rect.y - work.y).abs();
            let bottom = (work.bottom() - rect.bottom()).abs();
            if top.min(bottom) <= snap {
                rect.y = if top < bottom {
                    work.y
                } else {
                    work.bottom() - rect.height
                };
            }
        }
        Self {
            rect,
            work,
            right: rect.right() == work.right(),
            bottom: rect.bottom() == work.bottom(),
        }
    }
    pub fn fit(self, width: i32, height: i32) -> Rect {
        let width = width.clamp(1, self.work.width.max(1));
        let height = height.clamp(1, self.work.height.max(1));
        let x = if self.right {
            self.work.right() - width
        } else {
            self.rect.x
        };
        let y = if self.bottom {
            self.work.bottom() - height
        } else {
            self.rect.y
        };
        Rect {
            x: x.clamp(self.work.x, self.work.right() - width),
            y: y.clamp(self.work.y, self.work.bottom() - height),
            width,
            height,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }
    #[test]
    fn repeated_hover_and_combat_growth_keep_the_same_monitor_and_do_not_creep() {
        let work = rect(0, 0, 2560, 1400);
        let original = rect(2286, 476, 282, 114);
        let anchor = Anchor::new(original, work, 48);
        let idle = anchor.fit(282, 114);
        for _ in 0..100 {
            for (w, h) in [(282, 114), (610, 156), (530, 270), (94, 71), (282, 114)] {
                let placed = anchor.fit(w, h);
                assert!(placed.x >= work.x && placed.right() <= work.right());
                assert!(placed.y >= work.y && placed.bottom() <= work.bottom());
            }
            assert_eq!(anchor.fit(282, 114), idle);
        }
    }
    #[test]
    fn growth_contains_the_old_hit_area_even_without_snapping() {
        let work = rect(0, 0, 1920, 1040);
        let anchor = Anchor::new(rect(1620, 960, 235, 60), work, 0);
        let old = anchor.fit(235, 60);
        let expanded = anchor.fit(600, 300);
        assert!(expanded.x <= old.x && expanded.right() >= old.right());
        assert!(expanded.y <= old.y && expanded.bottom() >= old.bottom());
        assert_eq!(anchor.fit(235, 60), old);
    }
    #[test]
    fn negative_and_mixed_dpi_monitor_coordinates_and_oversize_windows_stay_contained() {
        for work in [rect(-3840, -200, 3840, 2110), rect(2560, 180, 1920, 1040)] {
            for dpi in [1., 1.25, 1.5, 2.] {
                let anchor = Anchor::new(
                    rect(work.right() - 50, work.bottom() - 20, 282, 114),
                    work,
                    48,
                );
                let fit = anchor.fit((610. * dpi) as i32, (300. * dpi) as i32);
                assert!(fit.x >= work.x && fit.right() <= work.right());
                assert!(fit.y >= work.y && fit.bottom() <= work.bottom());
                assert_eq!(anchor.fit(10000, 10000), work);
            }
        }
    }
}
