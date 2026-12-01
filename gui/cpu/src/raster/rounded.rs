use alloc::{boxed::Box, vec::Vec};
use core::mem::size_of;

use blit::PhysicalRect;
use blit_gui::style::BorderRadius;
use blit_util::cache::{DeferredCache, Scale};

use crate::math;

const MAX_CACHED_RADIUS: u16 = 128;
const DEFAULT_CACHE_BYTES: usize = 8 * 1024;
const UNCACHED: u8 = u8::MAX;

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub struct Radii {
    pub top_left: u16,
    pub top_right: u16,
    pub bottom_right: u16,
    pub bottom_left: u16,
}

impl Radii {
    #[inline]
    pub fn new(radius: BorderRadius, scale_factor: f32, width: i32, height: i32) -> Self {
        let limit = width.max(height).max(0) as f32;
        let top_left = math::roundf(radius.top_left * scale_factor).max(0.0).min(limit);
        let top_right = math::roundf(radius.top_right * scale_factor).max(0.0).min(limit);
        let bottom_right = math::roundf(radius.bottom_right * scale_factor).max(0.0).min(limit);
        let bottom_left = math::roundf(radius.bottom_left * scale_factor).max(0.0).min(limit);
        let scale = 1.0f32
            .min(width.max(0) as f32 / (top_left + top_right).max(1.0))
            .min(width.max(0) as f32 / (bottom_left + bottom_right).max(1.0))
            .min(height.max(0) as f32 / (top_left + bottom_left).max(1.0))
            .min(height.max(0) as f32 / (top_right + bottom_right).max(1.0));
        Self {
            top_left: math::roundf(top_left * scale).min(u16::MAX as f32) as u16,
            top_right: math::roundf(top_right * scale).min(u16::MAX as f32) as u16,
            bottom_right: math::roundf(bottom_right * scale).min(u16::MAX as f32) as u16,
            bottom_left: math::roundf(bottom_left * scale).min(u16::MAX as f32) as u16,
        }
    }

    #[inline]
    pub fn inset(self, amount: i32) -> Self {
        let sub = |r: u16| (i32::from(r).saturating_sub(amount)).clamp(0, i32::from(u16::MAX)) as u16;
        Self {
            top_left: sub(self.top_left),
            top_right: sub(self.top_right),
            bottom_right: sub(self.bottom_right),
            bottom_left: sub(self.bottom_left),
        }
    }

    #[inline]
    pub fn is_zero(self) -> bool {
        self.top_left == 0 && self.top_right == 0 && self.bottom_right == 0 && self.bottom_left == 0
    }
}

#[derive(Clone, Copy)]
pub struct CornerIndices([u8; 4]);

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
        let mut lookup = |radius: u16| {
            if radius == 0 || radius > MAX_CACHED_RADIUS {
                return UNCACHED;
            }
            let (_, index) = self.masks.get_or_insert(radius, |r| (r, CornerMask::new(r)));
            u8::try_from(index).ok().filter(|&i| i != UNCACHED).unwrap_or(UNCACHED)
        };
        if radii.top_left == radii.top_right
            && radii.top_left == radii.bottom_right
            && radii.top_left == radii.bottom_left
        {
            return CornerIndices([lookup(radii.top_left); 4]);
        }
        CornerIndices([
            lookup(radii.top_left),
            lookup(radii.top_right),
            lookup(radii.bottom_right),
            lookup(radii.bottom_left),
        ])
    }

    pub fn finish_frame(&mut self) {
        self.masks.trim_to_weight();
    }

    #[inline]
    fn row(&self, index: u8, row: usize) -> CornerSpan<'_> {
        let mask = self.masks.get_index(index as usize);
        let entry = mask.rows[row];
        let start = usize::from(entry.offset);
        let len = usize::from(entry.full - entry.visible);
        CornerSpan::Cached {
            visible: entry.visible,
            full: entry.full,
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
            area.y.saturating_add(i32::from(radii.top_left)),
            area.y.saturating_add(i32::from(radii.top_right)),
            end.saturating_sub(i32::from(radii.bottom_left)),
            end.saturating_sub(i32::from(radii.bottom_right)),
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
        #[cold]
        #[inline(never)]
        fn analytic(radius: i32, y: i32) -> CornerSpan<'static> {
            let (first, second) = corner_bounds(radius as f32, y as f32);
            CornerSpan::Analytic {
                radius: radius as u16,
                y,
                visible: math::floorf(first).max(0.0) as u16,
                full: math::ceilf(second).max(0.0) as u16,
            }
        }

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
            analytic(radius, y)
        };
        let left = side(i32::from(radii.top_left), i32::from(radii.bottom_left), 0, 3);
        let right = if radii.top_right == radii.top_left && radii.bottom_right == radii.bottom_left {
            left
        } else {
            side(i32::from(radii.top_right), i32::from(radii.bottom_right), 1, 2)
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
        #[cold]
        #[inline(never)]
        fn overlap_analytic(lr: u16, ly: i32, rr: u16, ry: i32, x: i32, right_x: i32) -> u8 {
            let left = Corner::new(i32::from(lr), ly);
            let right = Corner::new(i32::from(rr), ry);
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
                (CornerSpan::Analytic { radius: lr, y: ly, .. }, CornerSpan::Analytic { radius: rr, y: ry, .. }) => {
                    overlap_analytic(lr, ly, rr, ry, x, right_x)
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
        visible: u16,
        full: u16,
        alphas: &'a [u8],
    },
    Analytic {
        radius: u16,
        y: i32,
        visible: u16,
        full: u16,
    },
}

impl CornerSpan<'_> {
    #[inline]
    fn visible(&self) -> i32 {
        match *self {
            Self::Flat => 0,
            Self::Cached { visible, .. } | Self::Analytic { visible, .. } => i32::from(visible),
        }
    }

    #[inline]
    fn full(&self) -> i32 {
        match *self {
            Self::Flat => 0,
            Self::Cached { full, .. } | Self::Analytic { full, .. } => i32::from(full),
        }
    }

    #[inline]
    fn coverage(&self, x: i32) -> u8 {
        #[cold]
        #[inline(never)]
        fn analytic(radius: u16, y: i32, x: i32) -> u8 {
            (Corner::new(i32::from(radius), y).coverage(x) * (255.0 / 8.0) + 0.5) as u8
        }

        match *self {
            Self::Flat => 255,
            Self::Cached { visible, full, alphas } => {
                let visible = i32::from(visible);
                let full = i32::from(full);
                if x < visible {
                    0
                } else if x < full {
                    alphas[(x - visible) as usize]
                } else {
                    255
                }
            }
            Self::Analytic { radius, y, .. } => analytic(radius, y, x),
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
        let (start, end) = corner_bounds(radius, y);
        Self {
            radius,
            row: radius - (y + 0.5).abs() - 0.5,
            start,
            end,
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
fn corner_bounds(radius: f32, y: f32) -> (f32, f32) {
    let [first, second] = [y, y + 1.0].map(|y| radius - math::sqrtf((radius * radius - y * y).max(0.0)));
    (first.min(second), first.max(second))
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
