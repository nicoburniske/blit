use alloc::vec::Vec;
use core::ops::Range;

use blit::PhysicalRect;

use super::{
    RenderStrategy,
    clip::{ClipId, ClipLine},
    command::{CommandId, Kind, Payload},
    execute,
};
use crate::{
    DamageTracker, Pixel, PixelBuffer, PixelSpan, RenderState,
    raster::{rectangle::BandFill, rounded::CornerCache},
};

pub struct Scanline {
    span_occlusion: bool,
    starts: Vec<(i32, CommandId)>,
    active: Vec<CommandId>,
    ranges: Vec<Range<usize>>,
    plan: Vec<Draw>,
    uncovered: Vec<Range<usize>>,
}

impl Scanline {
    /// controls additional span occlusion which is enabled by default
    pub fn span_occlusion(mut self, enabled: bool) -> Self {
        self.span_occlusion = enabled;
        self
    }
}

impl Default for Scanline {
    fn default() -> Self {
        Self {
            span_occlusion: true,
            starts: Vec::new(),
            active: Vec::new(),
            ranges: Vec::new(),
            plan: Vec::new(),
            uncovered: Vec::new(),
        }
    }
}

impl<B: PixelBuffer> RenderStrategy<B> for Scanline {
    fn render(&mut self, context: &mut RenderState<B>, damage: &impl DamageTracker) {
        let width = context.buffer.width();
        let height = context.buffer.height();
        let screen = PhysicalRect::new(0, 0, width as i32, height as i32);
        let commands = &mut context.raster;
        let list = &context.list;
        let clips = &context.clips;
        let corners = &mut context.corners;
        let images = &mut context.images;
        let text = &mut context.text;
        let buffer = &mut context.buffer;
        self.starts.extend(
            commands
                .range
                .clone()
                .filter(|id| damage.intersects(commands.bounds(*id), commands.clip(*id)))
                .map(|id| (commands.vertical_bounds(id).start, id)),
        );
        self.starts.sort_unstable();
        let mut next = 0;
        let mut line = 0;
        let mut ranges_valid_until = 0;
        while line < height as i32 {
            if line >= ranges_valid_until {
                ranges_valid_until = damage.line_ranges(line, screen, &mut self.ranges);
                if self.ranges.is_empty() {
                    line = ranges_valid_until;
                    continue;
                }
            }

            self.active
                .retain(|command| commands.vertical_bounds(*command).end > line);
            while let Some(&(start, command)) = self.starts.get(next)
                && start <= line
            {
                if commands.vertical_bounds(command).end > line {
                    let position = self.active.binary_search(&command).unwrap_err();
                    self.active.insert(position, command);
                }
                next += 1;
            }
            if self.active.is_empty() {
                line = self.starts.get(next).map_or(ranges_valid_until, |&(start, _)| {
                    start.max(line + 1).min(ranges_valid_until)
                });
                continue;
            }

            // reuse the plan until command bounds or coverage can change
            let mut until = ranges_valid_until;
            if let Some(&(start, _)) = self.starts.get(next) {
                until = until.min(start);
            }

            // plan front to back then draw in painter order
            self.uncovered.clear();
            self.uncovered.extend(self.ranges.iter().cloned());
            let mut zone: Option<(ClipId, Range<i32>, i32)> = None;
            for &command in self.active.iter().rev() {
                if self.uncovered.is_empty() {
                    break;
                }
                let id = commands.clip(command);
                let Some(bounds) = clips.bounds(id, commands.bounds(command)) else {
                    continue;
                };
                let bounds = bounds.x..bounds.x + bounds.width;
                let first_gap = self.uncovered.partition_point(|gap| gap.end as i32 <= bounds.start);
                if first_gap == self.uncovered.len() || self.uncovered[first_gap].start as i32 >= bounds.end {
                    continue;
                }
                // corners only move one way within a zone so its first and last rows bound the opaque span
                // neighbors usually share a clip so the last resolved zone is reused
                zone.take_if(|(last, ..)| *last != id);
                let (_, opaque, clip_until) = zone.get_or_insert_with(|| {
                    let clip = clips.line(id, line, corners);
                    let last = clips.line(id, clip.until.saturating_sub(1).max(line), corners);
                    let opaque = if clip.range.is_empty() || last.range.is_empty() {
                        0..0
                    } else {
                        clip.opaque.start.max(last.opaque.start)..clip.opaque.end.min(last.opaque.end)
                    };
                    (id, opaque, clip.until)
                });
                until = until.min(*clip_until);
                for gap in &self.uncovered[first_gap..] {
                    if gap.start as i32 >= bounds.end {
                        break;
                    }
                    let range = (gap.start as i32).max(bounds.start)..(gap.end as i32).min(bounds.end);
                    // spans reaching past the opaque span resolve clip coverage per row
                    let clip = if opaque.start <= range.start && range.end <= opaque.end {
                        0
                    } else {
                        id
                    };
                    self.plan.push(Draw {
                        command,
                        range,
                        row: Row::Clip(clip),
                    });
                }
                until = until.min(commands.vertical_bounds(command).end);
                if !self.span_occlusion {
                    continue;
                }
                let (span, span_until) = commands.opaque_span(command, line, until, list, clips, corners, images, text);
                until = until.min(span_until);
                let start = span.start.max(opaque.start).max(0) as usize;
                let end = span.end.min(opaque.end).max(0) as usize;
                if start >= end {
                    continue;
                }
                let first = self.uncovered.partition_point(|gap| gap.end <= start);
                let last = self.uncovered.partition_point(|gap| gap.start < end);
                if first < last {
                    let head = self.uncovered[first].start..start;
                    let tail = end..self.uncovered[last - 1].end;
                    self.uncovered.drain(first..last);
                    if !tail.is_empty() {
                        self.uncovered.insert(first, tail);
                    }
                    if !head.is_empty() {
                        self.uncovered.insert(first, head);
                    }
                }
            }

            // rectangles clear of corners resolve to band wide fills in place
            for draw in &mut self.plan {
                if let Row::Clip(0) = draw.row
                    && commands.metadata[draw.command as usize].kind == Kind::Rectangle
                    && let Payload::Rectangle(rectangle) =
                        commands.prepare(draw.command, list, clips, corners, images, text)
                    && let Some(fill) = rectangle.band_fill(line..until, draw.range.clone())
                {
                    draw.row = Row::Fill(fill);
                }
            }
            let mut draw_line = |corners: &mut CornerCache,
                                 command,
                                 line,
                                 range: Range<i32>,
                                 coverage,
                                 row: PixelSpan<'_, B::Pixel>| {
                let span = PhysicalRect::new(range.start, line, range.end - range.start, 1);
                execute::draw_line(
                    commands, list, clips, corners, command, line, span, coverage, images, text, row,
                );
            };
            for line in line..until {
                // a row fits in cache so whole spans draw in painter order
                // draws sharing a clip sit next to each other so the last resolved clip row is reused
                let mut shared: Option<(ClipId, ClipLine)> = None;
                for draw in self.plan.iter().rev() {
                    let (command, x) = (draw.command, draw.range.start);
                    let pixels = buffer.write_line(line as usize, x as usize..draw.range.end as usize);
                    match draw.row {
                        Row::Fill(BandFill::Solid(color)) => B::Pixel::blend_slice(pixels, color),
                        Row::Fill(BandFill::Bordered {
                            border,
                            fill,
                            left,
                            right,
                        }) => {
                            B::Pixel::blend_slice(&mut pixels[..left], border);
                            B::Pixel::blend_slice(&mut pixels[left..right], fill);
                            B::Pixel::blend_slice(&mut pixels[right..], border);
                        }
                        Row::Clip(0) => {
                            draw_line(corners, command, line, draw.range.clone(), 255, PixelSpan { x, pixels })
                        }
                        Row::Clip(clip) => {
                            shared.take_if(|(id, _)| *id != clip);
                            let (_, clip) = shared.get_or_insert_with(|| (clip, clips.line(clip, line, corners)));
                            let (full, left, right) = clip.spans(draw.range.clone());
                            if !full.is_empty() {
                                draw_line(
                                    corners,
                                    command,
                                    line,
                                    full,
                                    255,
                                    PixelSpan {
                                        x,
                                        pixels: &mut *pixels,
                                    },
                                );
                            }
                            for col in left.chain(right) {
                                let coverage = clip.coverage(col, clips, corners);
                                if coverage != 0 {
                                    draw_line(
                                        corners,
                                        command,
                                        line,
                                        col..col + 1,
                                        coverage,
                                        PixelSpan {
                                            x,
                                            pixels: &mut *pixels,
                                        },
                                    );
                                }
                            }
                        }
                    }
                }
            }
            self.plan.clear();
            line = until;
        }
        self.starts.clear();
        self.active.clear();
        self.ranges.clear();
    }
}

struct Draw {
    command: CommandId,
    range: Range<i32>,
    row: Row,
}

/// how a planned span draws each row of its band
enum Row {
    /// band wide solid or bordered fill
    Fill(BandFill),
    /// draws through a clip resolved per row where zero means fully inside
    Clip(ClipId),
}
