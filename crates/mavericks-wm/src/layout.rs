use mavericks_design::DesignTokens;

/// Axis-aligned rectangle in logical compositor coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogicalRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl LogicalRect {
    /// Creates a new logical rectangle.
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width: width.max(0),
            height: height.max(0),
        }
    }
}

/// Pure floating window placement, clamping, and exclusive-zone policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloatingPolicy {
    pub output_size: (i32, i32),
    pub top_exclusive: i32,
    pub bottom_exclusive: i32,
    pub min_window_size: (i32, i32),
    pub cascade_step: i32,
    next_cascade_index: i32,
}

impl Default for FloatingPolicy {
    fn default() -> Self {
        let tokens = DesignTokens::dark();
        Self::new((1280, 800), tokens.panel.height)
    }
}

impl FloatingPolicy {
    /// Builds a floating policy for a given output size and top exclusive zone height.
    pub fn new(output_size: (i32, i32), top_exclusive: i32) -> Self {
        Self {
            output_size: (output_size.0.max(320), output_size.1.max(240)),
            top_exclusive: top_exclusive.max(0),
            bottom_exclusive: 0,
            min_window_size: (240, 160),
            cascade_step: 28,
            next_cascade_index: 0,
        }
    }

    /// Updates output dimensions after resize or hotplug.
    pub fn set_output_size(&mut self, width: i32, height: i32) {
        self.output_size = (width.max(320), height.max(240));
    }

    /// Updates top and bottom exclusive zones reserved by `wlr-layer-shell` panels.
    pub fn set_exclusive_zones(&mut self, top: i32, bottom: i32) {
        self.top_exclusive = top.max(0);
        self.bottom_exclusive = bottom.max(0);
    }

    /// Returns the usable logical work area outside exclusive panel zones.
    pub fn usable_area(&self) -> LogicalRect {
        let usable_height =
            (self.output_size.1 - self.top_exclusive - self.bottom_exclusive).max(160);
        LogicalRect::new(0, self.top_exclusive, self.output_size.0, usable_height)
    }

    /// Clamps requested window dimensions to `[min_window_size, usable_area]`.
    pub fn clamp_size(&self, size: (i32, i32)) -> (i32, i32) {
        let usable = self.usable_area();
        let max_w = usable.width.max(self.min_window_size.0);
        let max_h = usable.height.max(self.min_window_size.1);
        (
            size.0.clamp(self.min_window_size.0, max_w),
            size.1.clamp(self.min_window_size.1, max_h),
        )
    }

    /// Clamps a window origin so it remains visible under the top panel and on screen.
    pub fn clamp_position(&self, pos: (i32, i32), size: (i32, i32)) -> (i32, i32) {
        let usable = self.usable_area();
        let clamped_w = size.0.max(self.min_window_size.0);
        let max_x = (usable.x + usable.width - 96).max(usable.x);
        let min_x = usable.x - clamped_w + 96;
        let max_y = (usable.y + usable.height - 48).max(usable.y);

        (
            pos.0.clamp(min_x.min(usable.x), max_x),
            pos.1.clamp(usable.y, max_y),
        )
    }

    /// Computes initial centered + cascaded floating coordinates for a newly mapped window.
    pub fn next_initial_position(&mut self, window_size: (i32, i32)) -> (i32, i32) {
        let usable = self.usable_area();
        let size = (window_size.0.max(1), window_size.1.max(1));

        let center_x = usable.x + ((usable.width - size.0) / 2).max(0);
        let center_y = usable.y + ((usable.height - size.1) / 2).max(0);

        let slot = self.next_cascade_index % 6;
        self.next_cascade_index = self.next_cascade_index.wrapping_add(1);
        let offset = (slot - 2) * self.cascade_step;

        let raw_x = center_x + offset;
        let raw_y = center_y + offset;
        let max_x = (usable.x + usable.width - size.0).max(usable.x);
        let max_y = (usable.y + usable.height - size.1).max(usable.y);

        (raw_x.clamp(usable.x, max_x), raw_y.clamp(usable.y, max_y))
    }
}

#[cfg(test)]
mod tests {
    use super::FloatingPolicy;

    #[test]
    fn usable_area_respects_panel_exclusive_zone() {
        let mut policy = FloatingPolicy::new((1920, 1080), 38);
        policy.set_exclusive_zones(38, 0);
        let usable = policy.usable_area();
        assert_eq!(usable.y, 38);
        assert_eq!(usable.height, 1042);
    }

    #[test]
    fn initial_placement_cascades_inside_usable_bounds() {
        let mut policy = FloatingPolicy::new((1280, 800), 38);
        let first = policy.next_initial_position((640, 480));
        let second = policy.next_initial_position((640, 480));
        assert_ne!(first, second);
        assert!(first.1 >= 38);
        assert!(second.1 >= 38);
        assert!(second.0 + 640 <= 1280);
        assert!(second.1 + 480 <= 800);
    }

    #[test]
    fn clamp_size_and_position_keep_window_under_panel() {
        let policy = FloatingPolicy::new((1280, 800), 38);
        assert_eq!(policy.clamp_size((40, 40)), (240, 160));
        assert_eq!(policy.clamp_size((4000, 3000)), (1280, 762));
        let clamped_pos = policy.clamp_position((200, 0), (500, 400));
        assert_eq!(clamped_pos.1, 38);
    }
}
