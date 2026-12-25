//! Shadows and corners.

use super::*;

/// The corners' names in `set_field`, clockwise from the top left.
const CORNERS: [&str; 4] = ["radiusTopLeft", "radiusTopRight", "radiusBottomRight", "radiusBottomLeft"];

impl Engine {
    /// Adds a soft shadow, or one inside the layer's edge.
    pub fn add_shadow(&mut self, id: u32, inner: bool) {
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.shadows.push(Shadow {
                inner,
                x: 0.0,
                y: 4.0,
                blur: 12.0,
                spread: 0.0,
                color: "#000000".to_string(),
                opacity: 0.25,
            });
        }
        self.touch();
    }

    pub fn remove_shadow(&mut self, id: u32, index: usize) {
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            if index < n.shadows.len() {
                n.shadows.remove(index);
            }
        }
        self.touch();
    }

    pub fn set_shadow(&mut self, id: u32, index: usize, shadow: Shadow) {
        self.snapshot_now();
        self.apply_shadow(id, index, shadow);
    }

    /// As `set_shadow`, within `begin_edit` and `commit_edit`.
    pub fn set_shadow_live(&mut self, id: u32, index: usize, shadow: Shadow) {
        self.apply_shadow(id, index, shadow);
        self.touch_doc();
    }

    fn apply_shadow(&mut self, id: u32, index: usize, s: Shadow) {
        let fits = [s.x, s.y, s.blur, s.spread, s.opacity].iter().all(|v| v.is_finite());
        if !fits || s.color.len() > 32 || s.color.contains(['<', '"', ';']) {
            return;
        }
        let slot = find_node_mut(&mut self.nodes, id).and_then(|n| n.shadows.get_mut(index));
        if let Some(slot) = slot {
            *slot = Shadow {
                blur: s.blur.clamp(0.0, MAX_BLUR),
                opacity: s.opacity.clamp(0.0, 1.0),
                ..s
            };
        }
        self.touch();
    }
}

/// Blurs wider than this take long to draw and look no different.
pub(super) const MAX_BLUR: f64 = 500.0;

/// Sets one corner's radius if that is what `field` names.
pub(super) fn set_corner(n: &mut Node, field: &str, value: f64) {
    let Some(i) = CORNERS.iter().position(|c| *c == field) else { return };
    let mut radii = n.corner_radii.unwrap_or([n.corner_radius; 4]);
    radii[i] = value.max(0.0);
    if radii.iter().all(|r| *r == radii[0]) {
        n.corner_radius = radii[0];
        n.corner_radii = None;
    } else {
        n.corner_radii = Some(radii);
    }
}
