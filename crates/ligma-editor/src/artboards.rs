//! Frames in the sizes people design for.

use super::*;

#[derive(Serialize)]
pub struct FrameSize {
    pub group: &'static str,
    pub name: &'static str,
    pub w: f64,
    pub h: f64,
}

macro_rules! sizes {
    ($($group:literal { $($name:literal $w:literal x $h:literal)* })*) => {
        &[$($(FrameSize { group: $group, name: $name, w: $w as f64, h: $h as f64 }),*),*]
    };
}

/// Screens in points; paper at 72 points per inch, where a unit is a point.
pub const FRAME_SIZES: &[FrameSize] = sizes! {
    "Phone" {
        "iPhone 17" 402 x 874
        "iPhone 17 Pro Max" 440 x 956
        "Android compact" 412 x 917
    }
    "Tablet" {
        "iPad mini" 744 x 1133
        "iPad Pro 11\"" 834 x 1194
        "Android expanded" 1280 x 800
    }
    "Desktop" {
        "Desktop" 1440 x 1024
        "MacBook Air" 1280 x 832
        "Full HD" 1920 x 1080
    }
    "Social" {
        "Square post" 1080 x 1080
        "Portrait post" 1080 x 1350
        "Story" 1080 x 1920
        "Link preview" 1200 x 630
        "Video thumbnail" 1280 x 720
    }
    "Paper" {
        "A3" 842 x 1191
        "A4" 595 x 842
        "A5" 420 x 595
        "A6" 298 x 420
        "Letter" 612 x 792
        "Business card" 252 x 144
    }
    "Icon" {
        "App icon" 1024 x 1024
        "Icon 32" 32 x 32
        "Icon 24" 24 x 24
        "Icon 16" 16 x 16
    }
};

/// Room between frames placed next to each other.
pub(super) const FRAME_GAP: f64 = 40.0;

impl Engine {
    /// Adds a frame in the middle of the view, or beside the last frame if
    /// that spot is taken, and brings it into view.
    pub fn add_frame(&mut self, name: &str, w: f64, h: f64, vw: f64, vh: f64) -> u32 {
        self.snapshot_now();
        let (cx, cy) = self.to_world(vw / 2.0, vh / 2.0);
        let (mut x, mut y) = ((cx - w / 2.0).round(), (cy - h / 2.0).round());
        let overlaps = |x: f64, y: f64| {
            self.nodes.iter().map(Node::world_aabb).any(|b| b.0 < x + w && x < b.2 && b.1 < y + h && y < b.3)
        };
        if overlaps(x, y) {
            let edge = self.nodes.iter().map(|n| n.world_aabb().2).fold(f64::MIN, f64::max);
            x = (edge + FRAME_GAP).round();
            let last = self.nodes.iter().rev().find(|n| n.kind == NodeKind::Frame);
            y = last.map_or(y, |n| n.y);
        }
        let id = self.add_node(NodeKind::Frame, x, y, w, h);
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.name = name.to_string();
        }
        self.tool = Tool::Select;
        self.selection = vec![id];
        let (sx, sy) = (x * self.zoom + self.pan_x, y * self.zoom + self.pan_y);
        let seen = sx >= 0.0 && sy >= 0.0 && sx + w * self.zoom <= vw && sy + h * self.zoom <= vh;
        if !seen {
            self.zoom_to_selection(vw, vh);
        }
        self.touch();
        id
    }

    /// Gives a frame another size. What is in it stays where it is.
    pub fn set_frame_size(&mut self, id: u32, w: f64, h: f64) {
        self.together(|e| {
            e.set_field(id, "w", w);
            e.set_field(id, "h", h);
        });
    }
}
