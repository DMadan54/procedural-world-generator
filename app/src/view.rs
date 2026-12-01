//! Zoom and pan for the map. One transform places the whole map image on
//! screen, larger than the panel when zoomed in; the map, tooltips, clicks
//! and every debug overlay are all laid out in that one rectangle, so they
//! stay aligned at any zoom. The panel clips whatever falls outside it.

use eframe::egui::{Pos2, Rect, Vec2};

pub const MIN_ZOOM: f32 = 1.0;
pub const MAX_ZOOM: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapView {
    /// 1 shows the whole map fitted to the panel.
    pub zoom: f32,
    /// The map point at the panel's centre, as fractions of its width and
    /// height.
    pub centre: [f32; 2],
}

impl Default for MapView {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            centre: [0.5, 0.5],
        }
    }
}

impl MapView {
    /// Where the whole map image lies on screen.
    pub fn map_rect(&self, panel: Rect, image: Vec2) -> Rect {
        let fit = (panel.width() / image.x).min(panel.height() / image.y);
        let size = image * fit * self.zoom;
        let min = panel.center() - Vec2::new(self.centre[0] * size.x, self.centre[1] * size.y);
        Rect::from_min_size(min, size)
    }

    /// Zooms by `factor`, keeping the map point under `pointer` where it is.
    pub fn zoom_about(&mut self, panel: Rect, image: Vec2, factor: f32, pointer: Pos2) {
        let before = self.map_rect(panel, image);
        let at = [
            (pointer.x - before.min.x) / before.width(),
            (pointer.y - before.min.y) / before.height(),
        ];
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let after = self.map_rect(panel, image);
        // Shift the centre so `at` lands back under the pointer.
        let moved = [
            after.min.x + at[0] * after.width() - pointer.x,
            after.min.y + at[1] * after.height() - pointer.y,
        ];
        self.centre[0] += moved[0] / after.width();
        self.centre[1] += moved[1] / after.height();
        self.clamp(panel, image);
    }

    /// Moves the map by `delta` screen points (as a drag does).
    pub fn pan(&mut self, panel: Rect, image: Vec2, delta: Vec2) {
        let rect = self.map_rect(panel, image);
        self.centre[0] -= delta.x / rect.width();
        self.centre[1] -= delta.y / rect.height();
        self.clamp(panel, image);
    }

    /// Keeps the map covering the panel where it is larger than it, and
    /// centred where it is smaller, so it can't be lost off screen.
    pub fn clamp(&mut self, panel: Rect, image: Vec2) {
        let rect = self.map_rect(panel, image);
        for (axis, (size, view)) in [
            (rect.width(), panel.width()),
            (rect.height(), panel.height()),
        ]
        .into_iter()
        .enumerate()
        {
            self.centre[axis] = if size <= view {
                0.5
            } else {
                let half = view / 2.0 / size;
                self.centre[axis].clamp(half, 1.0 - half)
            };
        }
    }

    /// Screen pixels per map cell for a world `width` cells wide.
    pub fn pixels_per_cell(&self, panel: Rect, image: Vec2, width: usize) -> f32 {
        self.map_rect(panel, image).width() / width.max(1) as f32
    }
}

/// Canvas pixels per cell to render at: enough for the map's size on
/// screen (in physical pixels), between 2 and `max`.
pub fn render_scale(screen_pixels_per_cell: f32, max: usize) -> usize {
    (screen_pixels_per_cell.ceil() as usize).clamp(2, max.max(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(800.0, 600.0))
    }

    const IMAGE: Vec2 = Vec2::new(1024.0, 1024.0);

    #[test]
    fn fit_shows_the_whole_map_centred() {
        let rect = MapView::default().map_rect(panel(), IMAGE);
        assert_eq!(rect.size(), Vec2::new(600.0, 600.0));
        assert_eq!(rect.center(), panel().center());
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut view = MapView::default();
        let pointer = Pos2::new(500.0, 300.0);
        let rect = view.map_rect(panel(), IMAGE);
        let at = (pointer - rect.min) / rect.width();
        view.zoom_about(panel(), IMAGE, 3.0, pointer);
        let rect = view.map_rect(panel(), IMAGE);
        let now = (pointer - rect.min) / rect.width();
        assert!((at - now).length() < 1e-4, "{at:?} vs {now:?}");
        assert_eq!(view.zoom, 3.0);
    }

    #[test]
    fn zoom_and_pan_stay_in_bounds() {
        let mut view = MapView::default();
        view.zoom_about(panel(), IMAGE, 1000.0, panel().center());
        assert_eq!(view.zoom, MAX_ZOOM);
        view.zoom_about(panel(), IMAGE, 0.0001, panel().center());
        assert_eq!(view.zoom, MIN_ZOOM);
        view.zoom = 4.0;
        view.pan(panel(), IMAGE, Vec2::new(1e6, 1e6));
        let rect = view.map_rect(panel(), IMAGE);
        assert!(rect.min.x <= panel().min.x + 1e-3 && rect.min.y <= panel().min.y + 1e-3);
        assert!(rect.contains_rect(panel().shrink(0.01)));
    }

    #[test]
    fn render_scale_follows_the_screen_within_caps() {
        assert_eq!(render_scale(0.8, 6), 2);
        assert_eq!(render_scale(2.4, 6), 3);
        assert_eq!(render_scale(9.0, 6), 6);
        assert_eq!(render_scale(9.0, 4), 4);
    }
}
