use alloc::boxed::Box;
use core::ops::Range;

use blit::{PhysicalRect, Rect};
use blit_gui::{
    color::Color,
    image::{Image, ImageData, ImageFormat, ImageId, ImagePatch, ImageSampling, ImageTiling},
};

use crate::{Pixel, PremultipliedRgbaColor, Rgb8Pixel, math};

const FIXED_SHIFT: u32 = 16;
const FIXED_ONE: u64 = 1 << FIXED_SHIFT;

/// horizontal alpha spans for one image row; ends are exclusive
#[derive(Clone, Copy)]
pub struct AlphaRow {
    pub visible_start: u16,
    pub visible_end: u16,
    pub opaque_start: u16,
    pub opaque_end: u16,
}

#[derive(Default)]
pub struct AlphaRows(pub Box<[u16]>);

impl AlphaRows {
    pub fn get(&self, format: ImageFormat, index: usize) -> Option<AlphaRow> {
        let stride = match format {
            ImageFormat::Rgba8Premultiplied => 4,
            ImageFormat::Alpha8(_) => 2,
            _ => return None,
        };
        let start = index.checked_mul(stride)?;
        let row = self.0.get(start..start + stride)?;
        Some(AlphaRow {
            visible_start: row[0],
            visible_end: row[1],
            opaque_start: if stride == 4 { row[2] } else { 0 },
            opaque_end: if stride == 4 { row[3] } else { 0 },
        })
    }
}

#[derive(Clone, Copy)]
pub struct Prepared {
    pub image: ImageId,
    display: PhysicalRect,
    source: Rect<u32>,
    colorize: Option<Color>,
    pub opacity: u8,
    sampling: ImageSampling,
    flags: u8,
    step_x: u64,
    step_y: u64,
    scale_x: f32,
    scale_y: f32,
}

impl Prepared {
    pub fn new(request: &Image, patch: ImagePatch, scale_factor: f32) -> Option<Self> {
        let ImagePatch {
            source,
            display,
            bounds,
            horizontal_tiling,
            vertical_tiling,
        } = patch;
        if source.width == 0
            || source.height == 0
            || display.width <= 0
            || display.height <= 0
            || bounds.width <= 0
            || bounds.height <= 0
            || request.opacity <= 0.0
        {
            return None;
        }
        let (step_x, scale_x, wrap_x) = axis(source.width, display.width, horizontal_tiling, scale_factor);
        let (step_y, scale_y, wrap_y) = axis(source.height, display.height, vertical_tiling, scale_factor);
        Some(Self {
            image: request.image.id(),
            display,
            source,
            colorize: request.colorize,
            opacity: math::roundf(request.opacity.clamp(0.0, 1.0) * 255.0) as u8,
            sampling: request.sampling,
            flags: (u8::from(wrap_x) * flag::WRAP_X) | (u8::from(wrap_y) * flag::WRAP_Y),
            step_x,
            step_y,
            scale_x,
            scale_y,
        })
    }

    pub fn opaque_span(
        &self,
        line: i32,
        limit: i32,
        bounds: PhysicalRect,
        texture: &ImageData,
        alpha_rows: &AlphaRows,
    ) -> Option<(Range<i32>, i32)> {
        let texture_y = texture.texture_rect.y as usize;
        let row = self.source_y(line).checked_sub(texture_y)?;
        let AlphaRow {
            opaque_start,
            opaque_end,
            ..
        } = alpha_rows.get(texture.format, row)?;
        let start = i64::from(self.display.x) + i64::from(texture.texture_rect.x) + i64::from(opaque_start)
            - i64::from(self.source.x);
        let end = i64::from(self.display.x) + i64::from(texture.texture_rect.x) + i64::from(opaque_end)
            - i64::from(self.source.x);
        let start = start.max(i64::from(bounds.x));
        let end = end.min(i64::from(bounds.x.saturating_add(bounds.width)));
        let rows = if texture.format == ImageFormat::Rgba8Premultiplied
            && self.source.height == self.display.height as u32
            && self.flags & flag::WRAP_Y == 0
        {
            let max_rows = limit
                .min(self.display.y.saturating_add(self.display.height))
                .saturating_sub(line)
                .max(1) as usize;
            alpha_rows.0[row * 4..]
                .chunks_exact(4)
                .take(max_rows)
                .take_while(|next| next[2] == opaque_start && next[3] == opaque_end)
                .count() as i32
        } else {
            1
        };
        let span = if start < end { start as i32..end as i32 } else { 0..0 };
        Some((span, line.saturating_add(rows.max(1))))
    }

    pub fn draw_line<P: Pixel>(
        &self,
        row: &mut [P],
        texture: &ImageData,
        alpha_rows: &AlphaRows,
        clip: PhysicalRect,
        screen_x: i32,
        y: i32,
    ) {
        let pixels = texture.pixels.bytes();
        if self.sampling == ImageSampling::Nearest {
            self.draw_nearest(row, pixels, texture, clip, screen_x, y, alpha_rows)
        } else {
            self.draw_bilinear(row, pixels, texture, clip, screen_x, y)
        }
    }

    fn draw_nearest<P: Pixel>(
        &self,
        row: &mut [P],
        pixels: &[u8],
        texture: &ImageData,
        clipped: PhysicalRect,
        screen_x: i32,
        y: i32,
        alpha_rows: &AlphaRows,
    ) {
        let source_y = self.source_y(y);
        let texture_x = texture.texture_rect.x as usize;
        let texture_y = texture.texture_rect.y as usize;
        if source_y < texture_y || source_y >= texture_y + texture.texture_rect.height as usize {
            return;
        }
        let source_row = (source_y - texture_y) * texture.stride_bytes;
        let texture_right = texture_x + texture.texture_rect.width as usize;
        if let Some(color) = self.colorize
            && !matches!(texture.format, ImageFormat::Alpha8(_))
        {
            if self.step_x == FIXED_ONE
                && self.flags & flag::WRAP_X == 0
                && matches!(texture.format, ImageFormat::Rgba8 | ImageFormat::Rgba8Premultiplied)
            {
                let source_x = self.source.x as usize + (self.source_fixed_x(clipped.x) >> FIXED_SHIFT) as usize;
                let skipped = texture_x.saturating_sub(source_x).min(clipped.width as usize);
                let source_x = source_x + skipped;
                let len = (clipped.width as usize - skipped).min(texture_right.saturating_sub(source_x));
                if len != 0 {
                    let source = source_row + (source_x - texture_x) * 4;
                    let start = (clipped.x - screen_x) as usize + skipped;
                    P::blend_colorized_rgba_slice(
                        &mut row[start..start + len],
                        color,
                        &pixels[source..source + len * 4],
                        self.opacity,
                    );
                }
                return;
            }
            self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                destination.blend(self.source_pixel(texture, pixels, source_x, source_y));
            });
            return;
        }
        if let ImageFormat::Alpha8(color) = texture.format
            && self.source.width == 1
        {
            let source_x = self.source.x as usize;
            if source_x < texture_x || source_x >= texture_right {
                return;
            }
            let source = source_row + source_x - texture_x;
            let (color, opacity) = self.alpha_color(color);
            let alpha = math::mul_255(pixels[source], opacity);
            let start = (clipped.x - screen_x) as usize;
            P::blend_slice(
                &mut row[start..start + clipped.width as usize],
                PremultipliedRgbaColor::new(color, alpha),
            );
            return;
        }
        if self.step_x == FIXED_ONE
            && self.draw_spans(
                row,
                pixels,
                texture,
                clipped,
                screen_x,
                source_y,
                alpha_rows.get(texture.format, source_y - texture_y),
            )
        {
            return;
        }
        // safety: source_y is inside the validated texture rect, and each branch checks source_x
        match texture.format {
            ImageFormat::Rgb8 if self.opacity == 255 => {
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + (source_x - texture_x) * 3;
                        let source = unsafe { pixels.get_unchecked(source..source + 3) };
                        *destination = P::from_rgb(source[0], source[1], source[2]);
                    }
                });
            }
            ImageFormat::Rgb8 => {
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + (source_x - texture_x) * 3;
                        let source = unsafe { pixels.get_unchecked(source..source + 3) };
                        destination.blend(PremultipliedRgbaColor::new(
                            Color::rgb(source[0], source[1], source[2]),
                            self.opacity,
                        ));
                    }
                });
            }
            ImageFormat::Luma8 if self.opacity == 255 => {
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + source_x - texture_x;
                        let luma = unsafe { *pixels.get_unchecked(source) };
                        *destination = P::from_rgb(luma, luma, luma);
                    }
                });
            }
            ImageFormat::Luma8 => {
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + source_x - texture_x;
                        let luma = unsafe { *pixels.get_unchecked(source) };
                        destination.blend(PremultipliedRgbaColor::new(Color::rgb(luma, luma, luma), self.opacity));
                    }
                });
            }
            ImageFormat::Rgba8 => {
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + (source_x - texture_x) * 4;
                        let source = unsafe { pixels.get_unchecked(source..source + 4) };
                        let alpha = math::mul_255(source[3], self.opacity);
                        destination.blend(PremultipliedRgbaColor {
                            red: math::mul_255(source[0], alpha),
                            green: math::mul_255(source[1], alpha),
                            blue: math::mul_255(source[2], alpha),
                            alpha,
                        });
                    }
                });
            }
            ImageFormat::Rgba8Premultiplied if self.opacity == 255 => {
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + (source_x - texture_x) * 4;
                        let source = unsafe { pixels.get_unchecked(source..source + 4) };
                        destination.blend(PremultipliedRgbaColor {
                            red: source[0],
                            green: source[1],
                            blue: source[2],
                            alpha: source[3],
                        });
                    }
                });
            }
            ImageFormat::Rgba8Premultiplied => {
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + (source_x - texture_x) * 4;
                        let source = unsafe { pixels.get_unchecked(source..source + 4) };
                        destination.blend(PremultipliedRgbaColor {
                            red: math::mul_255(source[0], self.opacity),
                            green: math::mul_255(source[1], self.opacity),
                            blue: math::mul_255(source[2], self.opacity),
                            alpha: math::mul_255(source[3], self.opacity),
                        });
                    }
                });
            }
            ImageFormat::Alpha8(color) => {
                let (color, opacity) = self.alpha_color(color);
                self.for_each_nearest_x(row, clipped, screen_x, |destination, source_x| {
                    if source_x >= texture_x && source_x < texture_right {
                        let source = source_row + source_x - texture_x;
                        destination.blend(PremultipliedRgbaColor::new(
                            color,
                            math::mul_255(pixels[source], opacity),
                        ));
                    }
                });
            }
        }
    }

    fn draw_spans<P: Pixel>(
        &self,
        row: &mut [P],
        pixels: &[u8],
        texture: &ImageData,
        clipped: PhysicalRect,
        screen_x: i32,
        source_y: usize,
        alpha_row: Option<AlphaRow>,
    ) -> bool {
        if !matches!(
            texture.format,
            ImageFormat::Rgb8 | ImageFormat::Luma8 | ImageFormat::Rgba8Premultiplied | ImageFormat::Alpha8(_)
        ) || matches!(texture.format, ImageFormat::Rgb8 | ImageFormat::Luma8) && self.opacity != 255
        {
            return false;
        }
        let texture_x = texture.texture_rect.x as usize;
        let texture_y = texture.texture_rect.y as usize;
        let texture_right = texture_x + texture.texture_rect.width as usize;
        let source_row = (source_y - texture_y) * texture.stride_bytes;
        let mut destination_x = clipped.x;
        let destination_end = clipped.x + clipped.width;
        let mut source = self.source_fixed_x(destination_x);
        while destination_x < destination_end {
            let source_x = self.source.x as usize + (source >> FIXED_SHIFT) as usize;
            let source_end = (self.source.x + self.source.width) as usize;
            let len = ((destination_end - destination_x) as usize).min(source_end - source_x);
            if source_x < texture_x || source_x + len > texture_right {
                return false;
            }
            let destination = (destination_x - screen_x) as usize;
            let destination = &mut row[destination..destination + len];
            let source_offset = source_row + (source_x - texture_x) * texture.format.bytes_per_pixel();
            match texture.format {
                ImageFormat::Rgb8 => {
                    let bytes = &pixels[source_offset..source_offset + len * 3];
                    let (_, source, _) = unsafe { bytes.align_to::<Rgb8Pixel>() };
                    P::blend_texture_slice_rgb(destination, source);
                }
                ImageFormat::Luma8 => {
                    P::blend_texture_slice_luma(destination, &pixels[source_offset..][..len]);
                }
                ImageFormat::Rgba8Premultiplied => {
                    let bytes = &pixels[source_offset..source_offset + len * 4];
                    let (_, source, _) = unsafe { bytes.align_to::<PremultipliedRgbaColor>() };
                    if let Some(AlphaRow {
                        visible_start,
                        visible_end,
                        opaque_start,
                        opaque_end,
                        ..
                    }) = alpha_row
                    {
                        let visible_start = (texture_x + visible_start as usize).saturating_sub(source_x).min(len);
                        let visible_end = (texture_x + visible_end as usize).saturating_sub(source_x).min(len);
                        let (opaque_start, opaque_end) = if self.opacity == 255 {
                            (
                                (texture_x + opaque_start as usize)
                                    .saturating_sub(source_x)
                                    .clamp(visible_start, visible_end),
                                (texture_x + opaque_end as usize)
                                    .saturating_sub(source_x)
                                    .clamp(visible_start, visible_end),
                            )
                        } else {
                            (visible_start, visible_start)
                        };
                        if visible_start < opaque_start {
                            P::blend_texture_slice_rgba(
                                &mut destination[visible_start..opaque_start],
                                &source[visible_start..opaque_start],
                                self.opacity,
                            );
                        }
                        if opaque_start < opaque_end {
                            P::copy_texture_slice_rgba(
                                &mut destination[opaque_start..opaque_end],
                                &source[opaque_start..opaque_end],
                            );
                        }
                        if opaque_end < visible_end {
                            P::blend_texture_slice_rgba(
                                &mut destination[opaque_end..visible_end],
                                &source[opaque_end..visible_end],
                                self.opacity,
                            );
                        }
                    } else {
                        P::blend_texture_slice_rgba(destination, source, self.opacity);
                    }
                }
                ImageFormat::Alpha8(color) => {
                    let alpha = &pixels[source_offset..source_offset + len];
                    let (color, opacity) = self.alpha_color(color);
                    let color = Color::rgba(color.red, color.green, color.blue, math::mul_255(color.alpha, opacity));
                    let (visible_start, visible_end) = alpha_row.map_or((0, len), |row| {
                        (
                            (texture_x + row.visible_start as usize)
                                .saturating_sub(source_x)
                                .min(len),
                            (texture_x + row.visible_end as usize).saturating_sub(source_x).min(len),
                        )
                    });
                    if visible_start < visible_end {
                        P::blend_texture_slice_alpha(
                            &mut destination[visible_start..visible_end],
                            color,
                            &alpha[visible_start..visible_end],
                        );
                    }
                }
                _ => unreachable!(),
            }
            destination_x += len as i32;
            source += (len as u64) << FIXED_SHIFT;
            let source_span = (self.source.width as u64) << FIXED_SHIFT;
            if self.flags & flag::WRAP_X != 0 && source >= source_span {
                source -= source_span;
            }
        }
        true
    }

    #[inline]
    fn for_each_nearest_x<P: Pixel>(
        &self,
        row: &mut [P],
        clipped: PhysicalRect,
        screen_x: i32,
        mut process: impl FnMut(&mut P, usize),
    ) {
        let start = (clipped.x - screen_x) as usize;
        let pixels = &mut row[start..start + clipped.width as usize];
        let mut source = self.source_fixed_x(clipped.x);
        let source_span = (self.source.width as u64) << FIXED_SHIFT;
        let (step_x, wrap_limit) = if self.flags & flag::WRAP_X != 0 {
            (self.step_x % source_span, source_span)
        } else {
            (self.step_x, u64::MAX)
        };
        for pixel in pixels {
            let source_x = self.source.x as usize + (source >> FIXED_SHIFT) as usize;
            process(pixel, source_x);
            source += step_x;
            if source >= wrap_limit {
                source -= source_span;
            }
        }
    }

    fn draw_bilinear<P: Pixel>(
        &self,
        row: &mut [P],
        pixels: &[u8],
        texture: &ImageData,
        clipped: PhysicalRect,
        screen_x: i32,
        y: i32,
    ) {
        let height = self.source.height as f32;
        let raw_y = ((y - self.display.y) as f32 + 0.5) * self.scale_y - 0.5;
        let source_y = if self.flags & flag::WRAP_Y != 0 {
            let wrapped = raw_y % height;
            let wrapped = if wrapped < 0.0 { wrapped + height } else { wrapped };
            if wrapped >= height { 0.0 } else { wrapped }
        } else {
            raw_y.clamp(0.0, height - 1.0)
        };
        let top = source_y as usize;
        let bottom = if top + 1 < self.source.height as usize {
            top + 1
        } else if self.flags & flag::WRAP_Y != 0 {
            0
        } else {
            top
        };
        let wy = ((source_y - top as f32) * 256.0 + 0.5) as u32;
        let inv_wy = 256 - wy;
        let top_y = self.source.y as usize + top;
        let bottom_y = self.source.y as usize + bottom;

        let width = self.source.width as f32;
        let max_x = width - 1.0;
        let wrap_x = self.flags & flag::WRAP_X != 0;
        let mut cursor_x = ((clipped.x - self.display.x) as f32 + 0.5) * self.scale_x - 0.5;
        let step_x = if wrap_x {
            cursor_x %= width;
            if cursor_x < 0.0 {
                cursor_x += width;
            }
            if cursor_x >= width {
                cursor_x = 0.0;
            }
            self.scale_x % width
        } else {
            self.scale_x
        };

        let start = (clipped.x - screen_x) as usize;
        for pixel in &mut row[start..start + clipped.width as usize] {
            let source_x = if wrap_x { cursor_x } else { cursor_x.clamp(0.0, max_x) };
            let left = source_x as usize;
            let right = if left + 1 < self.source.width as usize {
                left + 1
            } else if wrap_x {
                0
            } else {
                left
            };
            let wx = ((source_x - left as f32) * 256.0 + 0.5) as u32;
            let inv_wx = 256 - wx;
            let left_x = self.source.x as usize + left;
            let right_x = self.source.x as usize + right;
            let top_left = self.source_pixel(texture, pixels, left_x, top_y);
            let top_right = self.source_pixel(texture, pixels, right_x, top_y);
            let bottom_left = self.source_pixel(texture, pixels, left_x, bottom_y);
            let bottom_right = self.source_pixel(texture, pixels, right_x, bottom_y);
            let w00 = inv_wx * inv_wy;
            let w10 = wx * inv_wy;
            let w01 = inv_wx * wy;
            let w11 = wx * wy;
            let interpolate = |a: u8, b: u8, c: u8, d: u8| {
                ((a as u32 * w00 + b as u32 * w10 + c as u32 * w01 + d as u32 * w11 + 32768) >> 16) as u8
            };
            pixel.blend(PremultipliedRgbaColor {
                red: interpolate(top_left.red, top_right.red, bottom_left.red, bottom_right.red),
                green: interpolate(top_left.green, top_right.green, bottom_left.green, bottom_right.green),
                blue: interpolate(top_left.blue, top_right.blue, bottom_left.blue, bottom_right.blue),
                alpha: interpolate(top_left.alpha, top_right.alpha, bottom_left.alpha, bottom_right.alpha),
            });
            cursor_x += step_x;
            if wrap_x && cursor_x >= width {
                cursor_x -= width;
            }
        }
    }

    fn source_y(&self, y: i32) -> usize {
        let source = source_offset(
            (i64::from(y) - i64::from(self.display.y)) as u64,
            self.step_y,
            self.source.height,
            self.flags & flag::WRAP_Y != 0,
        );
        self.source.y as usize + (source >> FIXED_SHIFT).min(self.source.height as u64 - 1) as usize
    }

    fn source_fixed_x(&self, x: i32) -> u64 {
        source_offset(
            (i64::from(x) - i64::from(self.display.x)) as u64,
            self.step_x,
            self.source.width,
            self.flags & flag::WRAP_X != 0,
        )
    }

    fn alpha_color(&self, color: Color) -> (Color, u8) {
        self.colorize.map_or((color, self.opacity), |replacement| {
            (replacement, math::mul_255(self.opacity, color.alpha))
        })
    }

    fn source_pixel(&self, texture: &ImageData, pixels: &[u8], x: usize, y: usize) -> PremultipliedRgbaColor {
        let texture_x = texture.texture_rect.x as usize;
        let texture_y = texture.texture_rect.y as usize;
        if x < texture_x
            || y < texture_y
            || x >= texture_x + texture.texture_rect.width as usize
            || y >= texture_y + texture.texture_rect.height as usize
        {
            return PremultipliedRgbaColor::default();
        }
        let offset = (y - texture_y) * texture.stride_bytes + (x - texture_x) * texture.format.bytes_per_pixel();
        let pixel = match texture.format {
            ImageFormat::Rgba8Premultiplied if self.opacity == 255 => PremultipliedRgbaColor {
                red: pixels[offset],
                green: pixels[offset + 1],
                blue: pixels[offset + 2],
                alpha: pixels[offset + 3],
            },
            ImageFormat::Rgba8Premultiplied => PremultipliedRgbaColor {
                red: math::mul_255(pixels[offset], self.opacity),
                green: math::mul_255(pixels[offset + 1], self.opacity),
                blue: math::mul_255(pixels[offset + 2], self.opacity),
                alpha: math::mul_255(pixels[offset + 3], self.opacity),
            },
            ImageFormat::Rgb8 => PremultipliedRgbaColor::new(
                Color::rgb(pixels[offset], pixels[offset + 1], pixels[offset + 2]),
                self.opacity,
            ),
            ImageFormat::Luma8 if self.opacity == 255 => PremultipliedRgbaColor {
                red: pixels[offset],
                green: pixels[offset],
                blue: pixels[offset],
                alpha: 255,
            },
            ImageFormat::Luma8 => {
                PremultipliedRgbaColor::new(Color::rgb(pixels[offset], pixels[offset], pixels[offset]), self.opacity)
            }
            ImageFormat::Rgba8 => PremultipliedRgbaColor::new(
                Color::rgba(
                    pixels[offset],
                    pixels[offset + 1],
                    pixels[offset + 2],
                    pixels[offset + 3],
                ),
                self.opacity,
            ),
            ImageFormat::Alpha8(color) => {
                PremultipliedRgbaColor::new(color, math::mul_255(pixels[offset], self.opacity))
            }
        };
        self.colorize
            .map_or(pixel, |color| PremultipliedRgbaColor::new(color, pixel.alpha))
    }
}

#[inline]
fn source_offset(offset: u64, step: u64, extent: u32, wrap: bool) -> u64 {
    if !wrap {
        return offset * step;
    }
    let period = u64::from(extent) << FIXED_SHIFT;
    offset.checked_mul(step).map_or_else(
        || ((u128::from(offset) * u128::from(step)) % u128::from(period)) as u64,
        |source| source % period,
    )
}

fn axis(source: u32, target: i32, tiling: ImageTiling, scale_factor: f32) -> (u64, f32, bool) {
    match tiling {
        ImageTiling::None => (
            ((source as u64) << FIXED_SHIFT) / target as u64,
            source as f32 / target as f32,
            false,
        ),
        ImageTiling::Repeat => {
            let tile = math::round(f64::from(source) * f64::from(scale_factor)).max(1.0) as u64;
            (
                ((source as u64) << FIXED_SHIFT) / tile,
                source as f32 / tile as f32,
                true,
            )
        }
        ImageTiling::Round => {
            let native = (f64::from(source) * f64::from(scale_factor)).max(1.0);
            let count = math::round(f64::from(target) / native).max(1.0) as u64;
            (
                (((u128::from(source) * u128::from(count)) << FIXED_SHIFT) / target as u128) as u64,
                source as f32 * count as f32 / target as f32,
                true,
            )
        }
    }
}

mod flag {
    pub const WRAP_X: u8 = 1;
    pub const WRAP_Y: u8 = 2;
}
