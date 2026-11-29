use alloc::{boxed::Box, vec::Vec};
use core::mem::size_of;

use blit::PhysicalRect;
use blit_gui::style::BorderRadius;
use blit_util::cache::{DeferredCache, Scale};

use crate::math;

const MAX_CACHED_RADIUS: i32 = 128;
const DEFAULT_CACHE_BYTES: usize = 8 * 1024;
const UNCACHED: u32 = u32::MAX;

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub struct Radii {
    pub top_left: i32,
    pub top_right: i32,
    pub bottom_right: i32,
    pub bottom_left: i32,
}

impl Radii {
    #[inline]
    pub fn new(radius: BorderRadius, scale_factor: f32, width: i32, height: i32) -> Self {
        let mut radii = Self {
            top_left: math::roundf(radius.top_left * scale_factor).max(0.0) as i32,
            top_right: math::roundf(radius.top_right * scale_factor).max(0.0) as i32,
            bottom_right: math::roundf(radius.bottom_right * scale_factor).max(0.0) as i32,
            bottom_left: math::roundf(radius.bottom_left * scale_factor).max(0.0) as i32,
        };
        let scale = 1.0f32
            .min(width as f32 / (radii.top_left + radii.top_right).max(1) as f32)
            .min(width as f32 / (radii.bottom_left + radii.bottom_right).max(1) as f32)
            .min(height as f32 / (radii.top_left + radii.bottom_left).max(1) as f32)
            .min(height as f32 / (radii.top_right + radii.bottom_right).max(1) as f32);
        radii.top_left = math::roundf(radii.top_left as f32 * scale) as i32;
        radii.top_right = math::roundf(radii.top_right as f32 * scale) as i32;
        radii.bottom_right = math::roundf(radii.bottom_right as f32 * scale) as i32;
        radii.bottom_left = math::roundf(radii.bottom_left as f32 * scale) as i32;
        radii
    }

    #[inline]
    pub fn is_zero(self) -> bool {
        self.top_left == 0 && self.top_right == 0 && self.bottom_right == 0 && self.bottom_left == 0
    }
}

#[derive(Clone, Copy)]
pub struct CornerIndices([u32; 4]);

impl Default for CornerIndices {
    fn default() -> Self {
        Self([UNCACHED; 4])
    }
}

pub struct CornerCache {
    masks: DeferredCache<u16, CornerMask, CornerScale>,
}

impl Default for CornerCache {
    fn default() -> Self {
        Self {
            masks: DeferredCache::new(CornerScale, DEFAULT_CACHE_BYTES),
        }
    }
}

impl CornerCache {
    pub fn resolve(&mut self, radii: Radii) -> CornerIndices {
        CornerIndices(
            [radii.top_left, radii.top_right, radii.bottom_right, radii.bottom_left].map(|radius| {
                if radius <= 0 || radius > MAX_CACHED_RADIUS {
                    return UNCACHED;
                }
                let (_, index) = self.masks.get_or_insert(radius as u16, |r| (r, CornerMask::new(r)));
                index as u32
            }),
        )
    }

    pub fn finish_frame(&mut self) {
        self.masks.trim_to_weight();
    }

    #[inline]
    fn row(&self, index: u32, row: usize) -> CornerSpan<'_> {
        let mask = self.masks.get_index(index as usize);
        let entry = mask.rows[row];
        let start = usize::from(entry.offset);
        let len = usize::from(entry.full - entry.visible);
        CornerSpan::Cached {
            visible: i32::from(entry.visible),
            full: i32::from(entry.full),
            alphas: &mask.alphas[start..start + len],
        }
    }
}

#[derive(Clone, Copy)]
pub struct RoundedLine<'a> {
    x: i32,
    width: i32,
    left: CornerSpan<'a>,
    right: CornerSpan<'a>,
}

impl<'a> RoundedLine<'a> {
    /// first row where a corner starts or ends so each side only narrows or widens before it
    pub fn zone_until(area: PhysicalRect, radii: Radii, line: i32) -> i32 {
        let end = area.y.saturating_add(area.height);
        let mut next = i32::MAX;
        for row in [
            area.y,
            area.y.saturating_add(radii.top_left),
            area.y.saturating_add(radii.top_right),
            end.saturating_sub(radii.bottom_left),
            end.saturating_sub(radii.bottom_right),
            end,
        ] {
            if row > line {
                next = next.min(row);
            }
        }
        next
    }

    #[inline]
    pub fn new(area: PhysicalRect, radii: Radii, line: i32) -> Option<RoundedLine<'static>> {
        RoundedLine::build(area, radii, None, line)
    }

    #[inline]
    pub fn new_cached(
        area: PhysicalRect,
        radii: Radii,
        indices: CornerIndices,
        corners: &'a CornerCache,
        line: i32,
    ) -> Option<Self> {
        Self::build(area, radii, Some((indices, corners)), line)
    }

    #[inline]
    fn build(
        area: PhysicalRect,
        radii: Radii,
        cached: Option<(CornerIndices, &'a CornerCache)>,
        line: i32,
    ) -> Option<Self> {
        let top = line - area.y;
        if area.width <= 0 || area.height <= 0 || top < 0 || top >= area.height {
            return None;
        }
        let bottom = area.height - top - 1;
        let side = |top_r: i32, bottom_r: i32, top_slot: usize, bottom_slot: usize| {
            let (radius, row, y, slot) = if top < top_r {
                (top_r, top, top - top_r, top_slot)
            } else if bottom < bottom_r {
                (bottom_r, bottom, bottom_r - bottom - 1, bottom_slot)
            } else {
                return CornerSpan::Flat;
            };
            if let Some((indices, corners)) = cached
                && indices.0[slot] != UNCACHED
            {
                return corners.row(indices.0[slot], row as usize);
            }
            CornerSpan::Analytic(Corner::new(radius, y))
        };
        let left = side(radii.top_left, radii.bottom_left, 0, 3);
        let right = if radii.top_right == radii.top_left && radii.bottom_right == radii.bottom_left {
            left
        } else {
            side(radii.top_right, radii.bottom_right, 1, 2)
        };
        Some(Self {
            x: area.x,
            width: area.width,
            left,
            right,
        })
    }

    #[inline]
    pub fn visible_start(&self) -> i32 {
        self.x.saturating_add(self.left.visible())
    }

    #[inline]
    pub fn visible_end(&self) -> i32 {
        self.x.saturating_add(self.width.saturating_sub(self.right.visible()))
    }

    #[inline]
    pub fn full_start(&self) -> i32 {
        self.x.saturating_add(self.left.full())
    }

    #[inline]
    pub fn full_end(&self) -> i32 {
        self.x.saturating_add(self.width.saturating_sub(self.right.full()))
    }

    #[inline]
    pub fn coverage(&self, x: i32) -> u8 {
        let x = x - self.x;
        if x < 0 || x >= self.width {
            return 0;
        }
        let right_x = self.width - x - 1;
        if x < self.left.visible() || right_x < self.right.visible() {
            return 0;
        }
        match (x < self.left.full(), right_x < self.right.full()) {
            (false, false) => 255,
            (true, false) => self.left.coverage(x),
            (false, true) => self.right.coverage(right_x),
            (true, true) => match (self.left, self.right) {
                (CornerSpan::Analytic(left), CornerSpan::Analytic(right)) => {
                    let left_x = (x + 1) as f32;
                    let right_x = (right_x + 1) as f32;
                    let coverage: f32 = left
                        .edges
                        .iter()
                        .zip(&right.edges)
                        .map(|(l, r)| ((left_x - l).clamp(0.0, 1.0) + (right_x - r).clamp(0.0, 1.0) - 1.0).max(0.0))
                        .sum();
                    (coverage * (255.0 / 8.0) + 0.5) as u8
                }
                _ => (u16::from(self.left.coverage(x)) + u16::from(self.right.coverage(right_x))).saturating_sub(255)
                    as u8,
            },
        }
    }
}

#[derive(Clone, Copy)]
enum CornerSpan<'a> {
    Flat,
    Cached {
        visible: i32,
        full: i32,
        alphas: &'a [u8],
    },
    Analytic(Corner),
}

impl CornerSpan<'_> {
    #[inline]
    fn visible(&self) -> i32 {
        match *self {
            Self::Flat => 0,
            Self::Cached { visible, .. } => visible,
            Self::Analytic(corner) => math::floorf(corner.start) as i32,
        }
    }

    #[inline]
    fn full(&self) -> i32 {
        match *self {
            Self::Flat => 0,
            Self::Cached { full, .. } => full,
            Self::Analytic(corner) => math::ceilf(corner.end) as i32,
        }
    }

    #[inline]
    fn coverage(&self, x: i32) -> u8 {
        match *self {
            Self::Flat => 255,
            Self::Cached { visible, full, alphas } => {
                if x < visible {
                    0
                } else if x < full {
                    alphas[(x - visible) as usize]
                } else {
                    255
                }
            }
            Self::Analytic(corner) => (corner.coverage(x) * (255.0 / 8.0) + 0.5) as u8,
        }
    }
}

#[derive(Clone, Copy)]
struct CornerRow {
    visible: u16,
    full: u16,
    offset: u16,
}

struct CornerMask {
    rows: Box<[CornerRow]>,
    alphas: Box<[u8]>,
}

impl CornerMask {
    fn new(radius: u16) -> Self {
        let r = i32::from(radius);
        let mut rows = Vec::with_capacity(usize::from(radius));
        let mut alphas = Vec::with_capacity(usize::from(radius) * 2);
        for row in 0..r {
            let corner = Corner::new(r, row - r);
            let visible = math::floorf(corner.start).max(0.0) as u16;
            let full = math::ceilf(corner.end).max(f32::from(visible)) as u16;
            let offset = alphas.len() as u16;
            for x in visible..full {
                alphas.push((corner.coverage(i32::from(x)) * (255.0 / 8.0) + 0.5) as u8);
            }
            rows.push(CornerRow { visible, full, offset });
        }
        Self {
            rows: rows.into_boxed_slice(),
            alphas: alphas.into_boxed_slice(),
        }
    }
}

struct CornerScale;

impl Scale<u16, CornerMask> for CornerScale {
    fn weight(&self, _: &u16, mask: &CornerMask) -> usize {
        mask.rows.len() * size_of::<CornerRow>() + mask.alphas.len()
    }
}

#[derive(Clone, Copy, Default)]
struct Corner {
    radius: f32,
    row: f32,
    start: f32,
    end: f32,
    edges: [f32; 8],
}

impl Corner {
    #[inline]
    fn new(radius: i32, y: i32) -> Self {
        let radius = radius as f32;
        let y = y as f32;
        let [first, second] = [y, y + 1.0].map(|y| radius - math::sqrtf((radius * radius - y * y).max(0.0)));
        Self {
            radius,
            row: radius - (y + 0.5).abs() - 0.5,
            start: first.min(second),
            end: first.max(second),
            edges: outer_edges(radius, y),
        }
    }

    #[inline]
    fn coverage(&self, x: i32) -> f32 {
        let x = x as f32;
        let (x, edges) = if x > self.row {
            (self.row, outer_edges(self.radius, x - self.radius))
        } else {
            (x, self.edges)
        };
        edges.iter().map(|edge| (x + 1.0 - edge).clamp(0.0, 1.0)).sum()
    }
}

#[inline]
fn outer_edges(radius: f32, y: f32) -> [f32; 8] {
    let mut edges = [0.0625, 0.1875, 0.3125, 0.4375, 0.5625, 0.6875, 0.8125, 0.9375];
    for edge in &mut edges {
        let y = y + *edge;
        *edge = radius - math::sqrtf((radius * radius - y * y).max(0.0));
    }
    edges
}

#[cfg(test)]
mod tests {
    use blit::PhysicalRect;
    use blit_gui::style::BorderRadius;

    use super::{CornerCache, Radii, RoundedLine};

    #[test]
    fn rounded_line_matches_diagonal_symmetry_and_cached_mask() {
        let area = PhysicalRect {
            x: 0,
            y: 0,
            width: 48,
            height: 48,
        };
        let mut cache = CornerCache::default();
        for radius in [8, 12, 20] {
            let radii = Radii::new(BorderRadius::all(radius as f32), 1.0, area.width, area.height);
            let indices = cache.resolve(radii);
            for y in 0..area.height {
                let analytic = RoundedLine::new(area, radii, y).unwrap();
                let cached = RoundedLine::new_cached(area, radii, indices, &cache, y).unwrap();
                assert_eq!(cached.visible_start(), analytic.visible_start());
                assert_eq!(cached.full_start(), analytic.full_start());
                assert_eq!(cached.visible_end(), analytic.visible_end());
                assert_eq!(cached.full_end(), analytic.full_end());
                for x in 0..area.width {
                    assert_eq!(cached.coverage(x), analytic.coverage(x));
                }
            }
        }
    }
}
