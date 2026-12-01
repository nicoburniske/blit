use alloc::vec::Vec;
use core::ops::Range;

use blit::{LogicalRect, PhysicalRect, Scale2};
use blit_gui::style::BorderRadius;

use crate::{
    math,
    raster::rounded::{CornerCache, CornerIndices, Radii, RoundedLine},
};

pub type ClipId = u32;

#[derive(Default)]
pub struct ClipStack {
    pub nodes: Vec<ClipNode>,
}

pub struct ClipNode {
    pub bounds: PhysicalRect,
    pub rectangular: bool,
    parent: ClipId,
    area: PhysicalRect,
    radii: Radii,
}

pub struct ClipLine {
    pub range: Range<i32>,
    pub opaque: Range<i32>,
    /// first row of the next corner zone
    pub until: i32,
    id: ClipId,
    y: i32,
    corners: CornerIndices,
    // where every ancestor is opaque so edges only need this clip
    parents: Range<i32>,
}

impl ClipStack {
    pub fn push_node(&mut self, parent: ClipId, area: LogicalRect, radius: BorderRadius, scale_factor: f32) {
        let area = area.to_physical(Scale2::uniform(scale_factor));
        let radii = Radii::new(radius, scale_factor, area.width, area.height);
        let (bounds, rectangular) = if parent == 0 {
            (area, radii.is_zero())
        } else {
            let parent = &self.nodes[parent as usize - 1];
            (
                area.intersection(parent.bounds).unwrap_or_default(),
                radii.is_zero() && parent.rectangular,
            )
        };
        self.nodes.push(ClipNode {
            bounds,
            rectangular,
            parent,
            area,
            radii,
        });
    }

    #[inline]
    pub fn bounds(&self, id: ClipId, area: PhysicalRect) -> Option<PhysicalRect> {
        if id == 0 {
            Some(area)
        } else {
            area.intersection(self.nodes[id as usize - 1].bounds)
        }
    }

    pub fn line(&self, id: ClipId, y: i32, corners: &mut CornerCache) -> ClipLine {
        let mut line = ClipLine {
            range: i32::MIN..i32::MAX,
            opaque: i32::MIN..i32::MAX,
            until: i32::MAX,
            id,
            y,
            corners: CornerIndices::default(),
            parents: i32::MIN..i32::MAX,
        };
        let mut id = id;
        while id != 0 {
            let node = &self.nodes[id as usize - 1];
            // rectangular nodes already store the intersection of every ancestor
            if node.rectangular {
                let end = node.bounds.y.saturating_add(node.bounds.height);
                if node.bounds.width <= 0 || node.bounds.height <= 0 || y >= end {
                    line.range = 0..0;
                } else if y < node.bounds.y {
                    line.until = line.until.min(node.bounds.y);
                    line.range = 0..0;
                } else {
                    let right = node.bounds.x.saturating_add(node.bounds.width);
                    line.until = line.until.min(end);
                    line.range = line.range.start.max(node.bounds.x)..line.range.end.min(right);
                    line.opaque = line.opaque.start.max(node.bounds.x)..line.opaque.end.min(right);
                    if id != line.id {
                        line.parents = line.parents.start.max(node.bounds.x)..line.parents.end.min(right);
                    }
                }
                break;
            }
            line.until = line.until.min(RoundedLine::zone_until(node.area, node.radii, y));
            let indices = corners.resolve(node.radii);
            let Some(rounded) = RoundedLine::new_cached(node.area, node.radii, indices, corners, y) else {
                line.range = 0..0;
                break;
            };
            if id == line.id {
                line.corners = indices;
            } else {
                line.parents.start = line.parents.start.max(rounded.full_start());
                line.parents.end = line.parents.end.min(rounded.full_end());
            }
            line.range.start = line.range.start.max(rounded.visible_start());
            line.range.end = line.range.end.min(rounded.visible_end());
            line.opaque.start = line.opaque.start.max(rounded.full_start());
            line.opaque.end = line.opaque.end.min(rounded.full_end());
            if line.range.is_empty() {
                break;
            }
            id = node.parent;
        }
        line
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
    }
}

impl ClipLine {
    pub fn spans(&self, range: Range<i32>) -> (Range<i32>, Range<i32>, Range<i32>) {
        let start = range.start.max(self.range.start);
        let end = range.end.min(self.range.end);
        if start >= end {
            return (0..0, 0..0, 0..0);
        }
        let full_start = self.opaque.start.clamp(start, end);
        let full_end = self.opaque.end.clamp(full_start, end);
        (full_start..full_end, start..full_start, full_end..end)
    }

    pub fn coverage(&self, x: i32, stack: &ClipStack, corners: &mut CornerCache) -> u8 {
        if self.parents.contains(&x) {
            let node = &stack.nodes[self.id as usize - 1];
            return RoundedLine::new_cached(node.area, node.radii, self.corners, corners, self.y)
                .map_or(0, |rounded| rounded.coverage(x));
        }
        // overlapping rounded edges resolve through every ancestor
        let mut id = self.id;
        let mut coverage = 255u8;
        while id != 0 {
            let node = &stack.nodes[id as usize - 1];
            let indices = if id == self.id {
                self.corners
            } else {
                corners.resolve(node.radii)
            };
            let rounded = RoundedLine::new_cached(node.area, node.radii, indices, corners, self.y);
            coverage = math::mul_255_round(coverage, rounded.map_or(0, |rounded| rounded.coverage(x)));
            id = node.parent;
        }
        coverage
    }
}
