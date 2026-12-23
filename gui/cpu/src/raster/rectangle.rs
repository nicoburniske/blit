use core::ops::Range;

use blit::{LogicalRect, Paint, PhysicalRect, Scale2};
use blit_gui::{
    damage::DamageTracker,
    rectangle::{FrameRectangle, Rectangle},
    style::{ConicGradient, Fill, LinearGradient},
};

use super::{
    fill::{Gradients, PreparedFill},
    rounded::{CornerCache, CornerIndices, Radii, RoundedLine},
};
use crate::{
    Pixel, PixelBuffer, PixelSpan, PremultipliedRgbaColor, RenderStrategy, Renderer, math,
    render::DrawContext,
    strategy::command::{Coverage, Kind},
};

impl<B, S, D> Paint<FrameRectangle, f32> for Renderer<B, S, D>
where
    B: PixelBuffer,
    S: RenderStrategy<B>,
    D: DamageTracker,
{
    fn paint(&mut self, area: LogicalRect, value: &FrameRectangle) {
        self.record(area).push(*value, draw_rectangle::<B::Pixel>);
    }
}

fn draw_rectangle<P: Pixel>(input: &FrameRectangle, cx: &mut DrawContext<'_, P>) {
    let scale = cx.scale;
    let target = &mut *cx.commands;
    let rectangle = input.view(cx.list);
    let geometry = cx.area.to_physical(Scale2::uniform(scale));
    let Some(bounds) = geometry.intersection(cx.bounds) else {
        return;
    };
    if rectangle.opacity <= 0.0 || rectangle.opacity.is_nan() {
        return;
    }
    let opaque = match rectangle.background {
        Fill::Solid(color) => PremultipliedRgbaColor::with_opacity(color, rectangle.opacity).alpha == 255,
        Fill::LinearGradient(LinearGradient { stops, .. }) | Fill::ConicGradient(ConicGradient { stops, .. }) => {
            !stops.is_empty()
                && stops
                    .iter()
                    .all(|stop| PremultipliedRgbaColor::with_opacity(stop.color, rectangle.opacity).alpha == 255)
        }
    };
    let coverage = if !opaque {
        Coverage::None
    } else if rectangle.radius == Default::default() {
        Coverage::Full
    } else {
        Coverage::Rounded
    };
    if cx.clip == 0
        && coverage == Coverage::Full
        && let Some(previous) = target.metadata.last()
        && previous.clip == 0
        && previous.bounds == bounds
    {
        if previous.kind == Kind::Custom {
            target.custom.pop();
        }
        target.metadata.pop();
    }
    target
        .push_builtin(bounds, cx.clip, Kind::Rectangle, cx.offset, true)
        .coverage = coverage;
}

pub enum BandFill {
    Solid(PremultipliedRgbaColor),
    Bordered {
        border: PremultipliedRgbaColor,
        fill: PremultipliedRgbaColor,
        left: usize,
        right: usize,
    },
}

#[derive(Clone, Copy)]
pub struct Prepared {
    pub geometry: PhysicalRect,
    pub background: PreparedFill,
    border: PreparedFill,
    pub radii: Radii,
    inner_radii: Radii,
    outer_corners: CornerIndices,
    inner_corners: CornerIndices,
    pub border_width: i32,
    border_composite: bool,
}

impl Prepared {
    #[inline]
    pub fn new(
        area: LogicalRect,
        rectangle: &Rectangle<'_>,
        scale: f32,
        gradients: &mut Gradients,
        corners: &mut CornerCache,
    ) -> Option<Self> {
        let geometry = area.to_physical(Scale2::uniform(scale));
        if geometry.width <= 0 || geometry.height <= 0 || rectangle.opacity <= 0.0 {
            return None;
        }
        let transparent = PreparedFill::Solid(PremultipliedRgbaColor::default());
        let background = PreparedFill::new(
            rectangle.background,
            geometry,
            rectangle.opacity,
            PremultipliedRgbaColor::default(),
            gradients,
        );
        let mut border_width = math::roundf(rectangle.border.width * scale).max(0.0) as i32;
        let border = if border_width > 0 {
            let background = if let PreparedFill::Solid(color) = background {
                color
            } else {
                PremultipliedRgbaColor::default()
            };
            PreparedFill::new(
                rectangle.border.fill,
                geometry,
                rectangle.opacity,
                background,
                gradients,
            )
        } else {
            transparent
        };
        if matches!(border, PreparedFill::Solid(color) if color.alpha == 0) {
            border_width = 0;
        }
        if border_width == 0 && matches!(background, PreparedFill::Solid(color) if color.alpha == 0) {
            return None;
        }
        let radii = Radii::new(rectangle.radius, scale, geometry.width, geometry.height);
        let outer_corners = corners.resolve(radii);
        let (inner_radii, inner_corners) = if border_width > 0 && !radii.is_zero() {
            let radii = radii.inset(border_width);
            (radii, corners.resolve(radii))
        } else {
            (Radii::default(), CornerIndices::default())
        };
        let border_composite =
            border_width > 0 && !matches!(background, PreparedFill::Solid(_)) && !border.is_opaque(gradients);
        Some(Self {
            geometry,
            background,
            border,
            radii,
            inner_radii,
            outer_corners,
            inner_corners,
            border_width,
            border_composite,
        })
    }

    #[inline]
    fn inner(&self) -> PhysicalRect {
        PhysicalRect {
            x: self.geometry.x.saturating_add(self.border_width),
            y: self.geometry.y.saturating_add(self.border_width),
            width: (self.geometry.width - self.border_width.saturating_mul(2)).max(0),
            height: (self.geometry.height - self.border_width.saturating_mul(2)).max(0),
        }
    }

    /// opaque range shared by rows within one corner zone
    pub fn opaque_span(&self, rows: Range<i32>, corners: &CornerCache) -> Range<i32> {
        // corners only move one way within a zone so its first and last rows bound the span
        let span = |line| {
            RoundedLine::new_cached(self.geometry, self.radii, self.outer_corners, corners, line)
                .map_or(0..0, |row| row.full_start()..row.full_end())
        };
        let first = span(rows.start);
        let last = if rows.end - 1 > rows.start {
            span(rows.end - 1)
        } else {
            first.clone()
        };
        first.start.max(last.start)..first.end.min(last.end)
    }

    /// solid or bordered row fill shared by all rows clear of corners
    pub fn band_fill(&self, rows: Range<i32>, range: Range<i32>) -> Option<BandFill> {
        let PreparedFill::Solid(background) = self.background else {
            return None;
        };
        let top = self.geometry.y + i32::from(self.radii.top_left.max(self.radii.top_right));
        let bottom =
            self.geometry.y + self.geometry.height - i32::from(self.radii.bottom_left.max(self.radii.bottom_right));
        if rows.start < top || rows.end > bottom {
            return None;
        }
        if self.border_width == 0 {
            return Some(BandFill::Solid(background));
        }
        let PreparedFill::Solid(border) = self.border else {
            return None;
        };
        let inner = self.inner();
        if rows.end <= inner.y || rows.start >= inner.y + inner.height {
            return Some(BandFill::Solid(border));
        }
        if rows.start < inner.y || rows.end > inner.y + inner.height {
            return None;
        }
        let len = range.end - range.start;
        let left = (inner.x - range.start).clamp(0, len);
        let right = (inner.x + inner.width - range.start).clamp(left, len);
        if left == 0 && right == len {
            Some(BandFill::Solid(background))
        } else if left == right {
            Some(BandFill::Solid(border))
        } else {
            Some(BandFill::Bordered {
                border,
                fill: background,
                left: left as usize,
                right: right as usize,
            })
        }
    }

    pub fn draw_line<P: Pixel>(
        &self,
        gradients: &Gradients,
        corners: &CornerCache,
        line: i32,
        clip: PhysicalRect,
        coverage: u8,
        row: PixelSpan<'_, P>,
    ) {
        let start = clip.x.max(row.x).max(self.geometry.x);
        let end = (clip.x + clip.width)
            .min(row.x + row.pixels.len() as i32)
            .min(self.geometry.x + self.geometry.width);
        if start >= end || line < self.geometry.y || line >= self.geometry.y + self.geometry.height {
            return;
        }
        let draw_border = |x: i32, pixels: &mut [P]| {
            if !self.border_composite {
                self.border.draw_span(gradients, x, line, coverage, pixels);
            } else {
                for (index, pixel) in pixels.iter_mut().enumerate() {
                    let x = x + index as i32;
                    pixel.blend(
                        self.border
                            .sample(gradients, x, line)
                            .over(self.background.sample(gradients, x, line))
                            .coverage(coverage as u32),
                    );
                }
            }
        };
        let top = line - self.geometry.y;
        let bottom = self.geometry.height - top - 1;
        if self.radii.is_zero()
            || (top >= i32::from(self.radii.top_left.max(self.radii.top_right))
                && bottom >= i32::from(self.radii.bottom_left.max(self.radii.bottom_right)))
        {
            let pixels = &mut row.pixels[(start - row.x) as usize..(end - row.x) as usize];
            if self.border_width == 0 {
                self.background.draw_span(gradients, start, line, coverage, pixels);
            } else {
                let inner = self.inner();
                if line < inner.y || line >= inner.y + inner.height {
                    draw_border(start, pixels);
                } else {
                    let left = (inner.x - start).clamp(0, end - start) as usize;
                    let right = (inner.x + inner.width - start).clamp(left as i32, end - start) as usize;
                    draw_border(start, &mut pixels[..left]);
                    self.background
                        .draw_span(gradients, start + left as i32, line, coverage, &mut pixels[left..right]);
                    draw_border(start + right as i32, &mut pixels[right..]);
                }
            }
            return;
        }
        let Some(outer) = RoundedLine::new_cached(self.geometry, self.radii, self.outer_corners, corners, line) else {
            return;
        };
        if self.border_width == 0 {
            let left = outer.visible_start().max(start);
            let right = outer.visible_end().min(end);
            if left >= right {
                return;
            }
            let full_start = outer.full_start().clamp(left, right);
            let full_end = outer.full_end().clamp(full_start, right);
            for x in (left..full_start).chain(full_end..right) {
                let alpha = outer.coverage(x);
                let effective = if coverage == 255 {
                    alpha
                } else {
                    math::mul_255_round(alpha, coverage)
                };
                row.pixels[(x - row.x) as usize]
                    .blend(self.background.sample(gradients, x, line).coverage(effective as u32));
            }
            if full_start < full_end {
                let pixels = &mut row.pixels[(full_start - row.x) as usize..(full_end - row.x) as usize];
                self.background.draw_span(gradients, full_start, line, coverage, pixels);
            }
            return;
        }
        let inner = RoundedLine::new_cached(self.inner(), self.inner_radii, self.inner_corners, corners, line);
        let mut draw = |left: i32, right: i32, full_start: i32, full_end: i32| {
            let left = left.max(start);
            let right = right.min(end);
            if left >= right {
                return;
            }
            let full_start = full_start.clamp(left, right);
            let full_end = full_end.clamp(full_start, right);
            let channel = |a: u8, b: u8, border_coverage: u32, inside: u32| {
                math::div_255_round(a as u32 * border_coverage + b as u32 * inside)
            };
            for x in (left..full_start).chain(full_end..right) {
                let background = self.background.sample(gradients, x, line);
                let mut border = self.border.sample(gradients, x, line);
                if self.border_composite {
                    border = border.over(background);
                }
                let outside = outer.coverage(x) as u32;
                let inside = inner.as_ref().map_or(0, |inner| inner.coverage(x)) as u32;
                let border_coverage = outside.saturating_sub(inside);
                let color = PremultipliedRgbaColor {
                    red: channel(border.red, background.red, border_coverage, inside),
                    green: channel(border.green, background.green, border_coverage, inside),
                    blue: channel(border.blue, background.blue, border_coverage, inside),
                    alpha: channel(border.alpha, background.alpha, border_coverage, inside),
                };
                // skip multiplying by clip coverage when fully inside the clip
                let color = if coverage == 255 {
                    color
                } else {
                    color.coverage(coverage as u32)
                };
                row.pixels[(x - row.x) as usize].blend(color);
            }
            if full_start < full_end {
                let pixels = &mut row.pixels[(full_start - row.x) as usize..(full_end - row.x) as usize];
                draw_border(full_start, pixels);
            }
        };
        if let Some(inner) = inner {
            let split = inner.full_start().min(inner.full_end());
            draw(outer.visible_start(), split, outer.full_start(), inner.visible_start());
            draw(
                split.max(inner.full_end()),
                outer.visible_end(),
                inner.visible_end(),
                outer.full_end(),
            );
            let left = inner.full_start().max(start);
            let right = inner.full_end().min(end);
            if left < right {
                self.background.draw_span(
                    gradients,
                    left,
                    line,
                    coverage,
                    &mut row.pixels[(left - row.x) as usize..(right - row.x) as usize],
                );
            }
        } else {
            draw(
                outer.visible_start(),
                outer.visible_end(),
                outer.full_start(),
                outer.full_end(),
            );
        }
    }
}
