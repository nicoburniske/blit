use alloc::{vec, vec::Vec};
use core::ops::Range;

use blit::ScratchBuffer;
use blit_gui::color::Color;
use fearless_simd::{Level, Simd, dispatch, f32x8, i32x8, prelude::*, u8x16, u8x32, u16x8, u16x16, u32x8};

use crate::math;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PremultipliedRgbaColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl PremultipliedRgbaColor {
    pub fn over(self, background: Self) -> Self {
        let inverse = 255 - self.alpha as u16;
        let channel = |front: u8, back: u8| front + (back as u16 * inverse / 255) as u8;
        Self {
            red: channel(self.red, background.red),
            green: channel(self.green, background.green),
            blue: channel(self.blue, background.blue),
            alpha: channel(self.alpha, background.alpha),
        }
    }

    pub fn new(color: Color, coverage: u8) -> Self {
        let alpha = color.alpha as u16 * coverage as u16 / 255;
        Self {
            alpha: alpha as u8,
            red: (color.red as u16 * alpha / 255) as u8,
            green: (color.green as u16 * alpha / 255) as u8,
            blue: (color.blue as u16 * alpha / 255) as u8,
        }
    }

    pub fn with_opacity(color: Color, opacity: f32) -> Self {
        Self::new(color, math::roundf(opacity.clamp(0.0, 1.0) * 255.0) as u8)
    }

    pub fn coverage(self, coverage: u32) -> Self {
        if coverage == 255 {
            return self;
        }
        Self {
            alpha: (self.alpha as u32 * coverage / 255) as u8,
            red: (self.red as u32 * coverage / 255) as u8,
            green: (self.green as u32 * coverage / 255) as u8,
            blue: (self.blue as u32 * coverage / 255) as u8,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Rgb8Pixel {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// pixel formats and raster kernels for the cpu renderer
///
/// if you want to make blit_cpu go faster, you should probably specialize this
/// implement it for your own pixel type and override whichever kernels you need
/// the rest use scalar defaults
///
/// [`PackedPixel`] uses [`fearless_simd`] and is a pretty good default
/// you can probably do better for specific hardware
/// it supports more targets than `portable_simd` and doesn't require nightly
pub trait Pixel: Copy + 'static {
    /// composites `color`, skipping transparent colors and replacing opaque pixels
    #[inline(always)]
    fn blend(&mut self, color: PremultipliedRgbaColor) {
        match color.alpha {
            0 => {}
            255 => *self = Self::from_rgb(color.red, color.green, color.blue),
            _ => self.blend_translucent(color),
        }
    }

    /// composites `color`; `blend` only calls this when alpha is in `1..=254`
    fn blend_translucent(&mut self, color: PremultipliedRgbaColor);

    fn from_rgb(red: u8, green: u8, blue: u8) -> Self;

    /// constructs a pixel from premultiplied channels
    fn from_rgba(color: PremultipliedRgbaColor) -> Self {
        let mut pixel = Self::background();
        pixel.blend(color);
        pixel
    }

    /// reads premultiplied channels including alpha for transparent formats
    fn to_rgba(self) -> PremultipliedRgbaColor;

    fn background() -> Self {
        Self::from_rgb(0, 0, 0)
    }

    /// blurs channel arrays in place with reusable scratch storage
    /// skips the blur when pixels do not form complete rows
    fn blur<const N: usize>(pixels: &mut [[u8; N]], width: usize, radius: u32, scratch: &ScratchBuffer) {
        if radius == 0 || width == 0 || pixels.is_empty() || N == 0 || !pixels.len().is_multiple_of(width) {
            return;
        }
        let height = pixels.len() / width;
        let radius = radius.min(Self::MAX_BLUR_RADIUS) as usize;
        let mut stack = scratch.alloc::<[i32; N]>(radius * 2 + 1);
        stack.resize(radius * 2 + 1, [0; N]);
        for row in 0..height {
            line(pixels, row * width, 1, width, radius, &mut stack);
        }
        for column in 0..width {
            line(pixels, column, width, height, radius, &mut stack);
        }

        fn line<const N: usize>(
            pixels: &mut [[u8; N]],
            start: usize,
            step: usize,
            length: usize,
            radius: usize,
            stack: &mut [[i32; N]],
        ) {
            let div = stack.len();
            let scale = 1.0 / ((radius + 1) * (radius + 1)) as f32;
            let first = pixels[start].map(i32::from);
            let mut sum = [0; N];
            let mut sum_in = [0; N];
            let mut sum_out = [0; N];
            for (i, slot) in stack.iter_mut().take(radius + 1).enumerate() {
                *slot = first;
                for channel in 0..N {
                    sum[channel] += first[channel] * (i as i32 + 1);
                    sum_out[channel] += first[channel];
                }
            }
            for i in 1..=radius {
                let source = pixels[start + i.min(length - 1) * step].map(i32::from);
                stack[i + radius] = source;
                for channel in 0..N {
                    sum[channel] += source[channel] * (radius + 1 - i) as i32;
                    sum_in[channel] += source[channel];
                }
            }
            let mut source = radius.min(length - 1);
            let mut position = radius;
            for output in 0..length {
                pixels[start + output * step] = sum.map(|value| math::roundf(value as f32 * scale) as u8);
                let leaving = (position + div - radius) % div;
                source = (source + 1).min(length - 1);
                let input = pixels[start + source * step].map(i32::from);
                for channel in 0..N {
                    sum[channel] -= sum_out[channel];
                    sum_out[channel] -= stack[leaving][channel];
                }
                stack[leaving] = input;
                for channel in 0..N {
                    sum_in[channel] += input[channel];
                    sum[channel] += sum_in[channel];
                }
                position = (position + 1) % div;
                for channel in 0..N {
                    sum_out[channel] += stack[position][channel];
                    sum_in[channel] -= stack[position][channel];
                }
            }
        }
    }

    /// writes an rgb ramp using nearest rounding
    fn write_rgb_ramp(pixels: &mut [Self], color: [f32; 3], step: [f32; 3]) {
        write_rgb_ramp_scalar(pixels, color, step);
    }

    /// composites a premultiplied rgba ramp using nearest rounding and span coverage
    fn blend_rgba_ramp(pixels: &mut [Self], color: [f32; 4], step: [f32; 4], coverage: u8) {
        blend_rgba_ramp_scalar(pixels, color, step, coverage);
    }

    /// writes a 12.20 fixed point opaque rgb ramp with a four pixel rounding pattern
    /// rounding values are fixed point fractions in 0..1
    fn write_ramp(pixels: &mut [Self], color: [i32; 3], step: [i32; 3], rounding: [i32; 4]) {
        write_ramp_scalar(pixels, color, step, rounding);
    }

    fn blend_ramp(pixels: &mut [Self], color: [i32; 4], step: [i32; 4], rounding: [i32; 4], coverage: u8) {
        blend_ramp_scalar(pixels, color, step, rounding, coverage);
    }

    fn blend_slice(pixels: &mut [Self], color: PremultipliedRgbaColor) {
        match color.alpha {
            0 => {}
            255 => pixels.fill(Self::from_rgb(color.red, color.green, color.blue)),
            _ => pixels.iter_mut().for_each(|pixel| pixel.blend(color)),
        }
    }

    fn blend_alpha_slice(pixels: &mut [Self], color: Color, alpha: &[u8]) {
        if color.alpha == 0 {
            return;
        }
        for (pixel, alpha) in pixels.iter_mut().zip(alpha) {
            pixel.blend(PremultipliedRgbaColor::new(color, *alpha));
        }
    }

    fn blend_colorized_rgba_slice(pixels: &mut [Self], color: Color, source: &[u8], opacity: u8) {
        blend_colorized_rgba_scalar(pixels, color, source, opacity);
    }

    /// composites a solid color through an alpha mask using fixed point precision
    /// a single mask byte applies to the entire span
    fn blend_mask_slice(pixels: &mut [Self], color: Color, mask: &[u8], coverage: u8, rounding: [u32; 4]) {
        blend_mask_scalar(pixels, color, mask, coverage, rounding);
    }

    fn blend_texture_slice_rgb(pixels: &mut [Self], source: &[Rgb8Pixel]) {
        for (pixel, source) in pixels.iter_mut().zip(source) {
            *pixel = Self::from_rgb(source.red, source.green, source.blue);
        }
    }

    fn blend_texture_slice_luma(pixels: &mut [Self], source: &[u8]) {
        for (pixel, &luma) in pixels.iter_mut().zip(source) {
            *pixel = Self::from_rgb(luma, luma, luma);
        }
    }

    fn blend_texture_slice_rgba(pixels: &mut [Self], source: &[PremultipliedRgbaColor], opacity: u8) {
        for (pixel, source) in pixels.iter_mut().zip(source) {
            pixel.blend(if opacity == 255 {
                *source
            } else {
                source.coverage(opacity as u32)
            });
        }
    }

    /// copies premultiplied texture pixels whose alpha is known to be opaque
    fn copy_texture_slice_rgba(pixels: &mut [Self], source: &[PremultipliedRgbaColor]) {
        for (pixel, source) in pixels.iter_mut().zip(source) {
            *pixel = Self::from_rgb(source.red, source.green, source.blue);
        }
    }

    fn blend_texture_slice_alpha(pixels: &mut [Self], color: Color, alpha: &[u8]) {
        Self::blend_alpha_slice(pixels, color, alpha);
    }

    // weighted byte sums must fit the blur accumulator
    const MAX_BLUR_RADIUS: u32 = 2900;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct PackedPixel<const RED: u8, const GREEN: u8, const BLUE: u8, const ALPHA: u32>(u32);

pub type Xrgb8888 = PackedPixel<16, 8, 0, 0>;
pub type Argb8888 = PackedPixel<16, 8, 0, 0xff00_0000>;
pub type Rgba8888 = PackedPixel<24, 16, 8, 0x0000_00ff>;

impl<const RED: u8, const GREEN: u8, const BLUE: u8, const ALPHA: u32> PackedPixel<RED, GREEN, BLUE, ALPHA> {
    const USED: Self = {
        assert!(matches!(RED, 0 | 8 | 16 | 24));
        assert!(matches!(GREEN, 0 | 8 | 16 | 24));
        assert!(matches!(BLUE, 0 | 8 | 16 | 24));
        assert!(matches!(ALPHA, 0 | 0xff | 0xff00 | 0xff_0000 | 0xff00_0000));
        let used = 0xff_u32 << RED | 0xff_u32 << GREEN | 0xff_u32 << BLUE | ALPHA;
        assert!(used.count_ones() == 24 + ALPHA.count_ones());
        Self(used)
    };

    #[inline(always)]
    fn splat_u16<S: Simd>(self, simd: S) -> u16x16<S> {
        let bytes = self.0.to_ne_bytes().map(u16::from);
        u16x16::simd_from(simd, core::array::from_fn(|i| bytes[i & 3]))
    }

    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl<const RED: u8, const GREEN: u8, const BLUE: u8, const ALPHA: u32> Pixel for PackedPixel<RED, GREEN, BLUE, ALPHA> {
    fn blur<const N: usize>(pixels: &mut [[u8; N]], width: usize, radius: u32, scratch: &ScratchBuffer) {
        if radius == 0 || width == 0 || pixels.is_empty() || N == 0 || !pixels.len().is_multiple_of(width) {
            return;
        }
        let height = pixels.len() / width;
        let radius = radius.min(Self::MAX_BLUR_RADIUS) as usize;
        let mut stack = scratch.alloc::<[i32; 8]>(radius * 2 + 1);
        stack.resize(radius * 2 + 1, [0; 8]);
        dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
            pass::<_, N, true>(simd, pixels, width, height, radius, &mut stack);
            pass::<_, N, false>(simd, pixels, width, height, radius, &mut stack);
        });

        #[inline(always)]
        fn pass<S: Simd, const N: usize, const HORIZONTAL: bool>(
            simd: S,
            pixels: &mut [[u8; N]],
            width: usize,
            height: usize,
            radius: usize,
            stack: &mut [[i32; 8]],
        ) {
            let (length, lines, pixel_stride, line_stride) = if HORIZONTAL {
                (width, height, 1, width)
            } else {
                (height, width, width, 1)
            };
            let div = stack.len();
            let scale = 1.0 / ((radius + 1) * (radius + 1)) as f32;
            for channel in (0..N).step_by(8) {
                let channels = if N <= 8 { N } else { (N - channel).min(8) };
                let batch = 8 / channels;
                for line in (0..lines).step_by(batch) {
                    let first = load::<N, HORIZONTAL>(pixels, width, height, line, channel, 0);
                    let first_vector = i32x8::simd_from(simd, first);
                    let mut sum = i32x8::splat(simd, 0);
                    let mut sum_in = i32x8::splat(simd, 0);
                    let mut sum_out = i32x8::splat(simd, 0);

                    for (i, slot) in stack.iter_mut().take(radius + 1).enumerate() {
                        *slot = first;
                        sum += first_vector * (i as i32 + 1);
                        sum_out += first_vector;
                    }
                    for i in 1..=radius {
                        let source = load::<N, HORIZONTAL>(pixels, width, height, line, channel, i.min(length - 1));
                        stack[i + radius] = source;
                        let source = i32x8::simd_from(simd, source);
                        sum += source * (radius + 1 - i) as i32;
                        sum_in += source;
                    }

                    let mut source = radius.min(length - 1);
                    let mut position = radius;
                    for output in 0..length {
                        let blurred = (sum.to_float::<f32x8<S>>() * scale).round().to_int::<i32x8<S>>();
                        let blurred = <[i32; 8]>::from(blurred).map(|value| value as u8);
                        for offset in 0..batch {
                            if line + offset >= lines {
                                break;
                            }
                            let target = &mut pixels[(line + offset) * line_stride + output * pixel_stride];
                            target[channel..channel + channels]
                                .copy_from_slice(&blurred[offset * channels..(offset + 1) * channels]);
                        }

                        sum -= sum_out;
                        let mut leaving = position + div - radius;
                        if leaving >= div {
                            leaving -= div;
                        }
                        sum_out -= i32x8::simd_from(simd, stack[leaving]);
                        source = (source + 1).min(length - 1);
                        let input = load::<N, HORIZONTAL>(pixels, width, height, line, channel, source);
                        stack[leaving] = input;
                        sum_in += i32x8::simd_from(simd, input);
                        sum += sum_in;
                        position += 1;
                        if position >= div {
                            position = 0;
                        }
                        let entering = i32x8::simd_from(simd, stack[position]);
                        sum_out += entering;
                        sum_in -= entering;
                    }
                }
            }

            #[inline(always)]
            fn load<const N: usize, const HORIZONTAL: bool>(
                pixels: &[[u8; N]],
                width: usize,
                height: usize,
                line: usize,
                channel: usize,
                position: usize,
            ) -> [i32; 8] {
                let channels = if N <= 8 { N } else { (N - channel).min(8) };
                let (lines, pixel_stride, line_stride) = if HORIZONTAL {
                    (height, 1, width)
                } else {
                    (width, width, 1)
                };
                let mut values = [0; 8];
                for (lane, value) in values.iter_mut().enumerate() {
                    let index = (line + lane / channels).min(lines - 1) * line_stride + position * pixel_stride;
                    *value = pixels[index][channel + lane % channels] as i32;
                }
                values
            }
        }
    }

    fn blend_translucent(&mut self, color: PremultipliedRgbaColor) {
        let inverse = 255 - color.alpha as u32;
        let red = ((self.0 >> RED) & 0xff) * inverse / 255 + color.red as u32;
        let green = ((self.0 >> GREEN) & 0xff) * inverse / 255 + color.green as u32;
        let blue = ((self.0 >> BLUE) & 0xff) * inverse / 255 + color.blue as u32;
        let alpha = if ALPHA == 0 {
            0
        } else {
            let shift = ALPHA.trailing_zeros();
            ((((self.0 & ALPHA) >> shift) * inverse / 255 + color.alpha as u32) << shift) & ALPHA
        };
        self.0 = red << RED | green << GREEN | blue << BLUE | alpha;
    }

    fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self((red as u32) << RED | (green as u32) << GREEN | (blue as u32) << BLUE | ALPHA)
    }

    fn from_rgba(color: PremultipliedRgbaColor) -> Self {
        let alpha = if ALPHA == 0 {
            0
        } else {
            (color.alpha as u32) << ALPHA.trailing_zeros()
        };
        Self((color.red as u32) << RED | (color.green as u32) << GREEN | (color.blue as u32) << BLUE | alpha)
    }

    fn to_rgba(self) -> PremultipliedRgbaColor {
        PremultipliedRgbaColor {
            red: (self.0 >> RED) as u8,
            green: (self.0 >> GREEN) as u8,
            blue: (self.0 >> BLUE) as u8,
            alpha: if ALPHA == 0 {
                255
            } else {
                ((self.0 & ALPHA) >> ALPHA.trailing_zeros()) as u8
            },
        }
    }

    fn background() -> Self {
        Self(0)
    }

    fn write_rgb_ramp(pixels: &mut [Self], color: [f32; 3], step: [f32; 3]) {
        if pixels.len() < 8 {
            write_rgb_ramp_scalar(pixels, color, step);
            return;
        }
        let fixed = |value: f32| math::roundf(value * (1 << 20) as f32) as i32;
        Self::write_ramp(pixels, color.map(fixed), step.map(fixed), [1 << 19; 4]);
    }

    #[inline(always)]
    fn blend_rgba_ramp(pixels: &mut [Self], color: [f32; 4], step: [f32; 4], coverage: u8) {
        if coverage == 0 {
            return;
        }
        if pixels.len() < 8 {
            blend_rgba_ramp_scalar(pixels, color, step, coverage);
            return;
        }
        let (chunks, tail) = pixels.as_chunks_mut::<8>();
        dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
            let lanes = f32x8::simd_from(simd, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
            let mut colors = core::array::from_fn::<_, 4, _>(|i| lanes * step[i] + color[i]);
            let increments = step.map(|step| f32x8::splat(simd, step * 8.0));
            let zero = f32x8::splat(simd, 0.0);
            let maximum = f32x8::splat(simd, 255.0);
            for pixels in chunks.iter_mut() {
                let channel = |i: usize| {
                    let value = (colors[i].max(zero).min(maximum) + 0.5).to_int::<i32x8<_>>().bitcast::<u32x8<_>>();
                    if coverage == 255 { value } else { divide_by_255(value * u32::from(coverage)) }
                };
                let alpha = channel(3);
                let red = channel(0);
                let green = channel(1);
                let blue = channel(2);
                blend(pixels, alpha, red, green, blue);
                for i in 0..4 {
                    colors[i] += increments[i];
                }
            }
        });
        let color = core::array::from_fn(|i| color[i] + step[i] * (chunks.len() * 8) as f32);
        blend_rgba_ramp_scalar(tail, color, step, coverage);
    }

    fn write_ramp(pixels: &mut [Self], color: [i32; 3], step: [i32; 3], rounding: [i32; 4]) {
        if pixels.len() < 8 {
            write_ramp_scalar(pixels, color, step, rounding);
            return;
        }
        if step == [0; 3] {
            let color = color.map(|value| value.clamp(0, 255 << 20));
            let pattern = core::array::from_fn::<_, 4, _>(|i| {
                let channel = |j: usize| ((color[j] + rounding[i]) >> 20) as u8;
                Self::from_rgb(channel(0), channel(1), channel(2))
            });
            let (chunks, tail) = pixels.as_chunks_mut::<4>();
            chunks.fill(pattern);
            tail.copy_from_slice(&pattern[..tail.len()]);
            return;
        }
        let (chunks, tail) = pixels.as_chunks_mut::<8>();
        dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
            let lanes = i32x8::simd_from(simd, [0, 1, 2, 3, 4, 5, 6, 7]);
            let rounding = i32x8::simd_from(simd, core::array::from_fn(|i| rounding[i & 3]));
            let mut colors = core::array::from_fn::<_, 3, _>(|i| lanes * step[i] + color[i] + rounding);
            let increments = step.map(|step| i32x8::splat(simd, step.wrapping_mul(8)));
            let zero = i32x8::splat(simd, 0);
            let maximum = i32x8::splat(simd, 255 << 20);
            for pixels in chunks.iter_mut() {
                let channel = |i: usize| (colors[i].max(zero).min(maximum) >> 20).bitcast::<u32x8<_>>();
                let packed = channel(0) << RED as u32 | channel(1) << GREEN as u32 | channel(2) << BLUE as u32 | ALPHA;
                *pixels = <[u32; 8]>::from(packed).map(Self);
                for i in 0..3 {
                    colors[i] += increments[i];
                }
            }
        });
        let color = core::array::from_fn(|i| color[i].wrapping_add(step[i].wrapping_mul((chunks.len() * 8) as i32)));
        write_ramp_scalar(tail, color, step, rounding);
    }

    #[inline(always)]
    fn blend_ramp(pixels: &mut [Self], color: [i32; 4], step: [i32; 4], rounding: [i32; 4], coverage: u8) {
        if pixels.len() < 8 {
            blend_ramp_scalar(pixels, color, step, rounding, coverage);
            return;
        }
        let (chunks, tail) = pixels.as_chunks_mut::<8>();
        dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
            let lanes = i32x8::simd_from(simd, [0, 1, 2, 3, 4, 5, 6, 7]);
            let dither = i32x8::simd_from(simd, core::array::from_fn(|i| rounding[i & 3]));
            let half = i32x8::splat(simd, 1 << 19);
            let mut colors = [
                lanes * step[0] + color[0] + dither,
                lanes * step[1] + color[1] + dither,
                lanes * step[2] + color[2] + dither,
                lanes * step[3] + color[3] + half,
            ];
            let increments = step.map(|step| i32x8::splat(simd, step.wrapping_mul(8)));
            let zero = i32x8::splat(simd, 0);
            let maximum = i32x8::splat(simd, 255 << 20);
            for pixels in chunks.iter_mut() {
                let mut alpha = (colors[3].max(zero).min(maximum) >> 20).bitcast::<u32x8<_>>();
                let max_rgb = (alpha << 20).bitcast::<i32x8<_>>();
                let mut red = (colors[0].max(zero).min(max_rgb) >> 20).bitcast::<u32x8<_>>();
                let mut green = (colors[1].max(zero).min(max_rgb) >> 20).bitcast::<u32x8<_>>();
                let mut blue = (colors[2].max(zero).min(max_rgb) >> 20).bitcast::<u32x8<_>>();
                if coverage != 255 {
                    let coverage = u32x8::splat(simd, u32::from(coverage));
                    alpha = divide_by_255(alpha * coverage);
                    red = divide_by_255(red * coverage);
                    green = divide_by_255(green * coverage);
                    blue = divide_by_255(blue * coverage);
                }
                blend(pixels, alpha, red, green, blue);
                for i in 0..4 {
                    colors[i] += increments[i];
                }
            }
        });
        let color = core::array::from_fn(|i| color[i].wrapping_add(step[i].wrapping_mul((chunks.len() * 8) as i32)));
        blend_ramp_scalar(tail, color, step, rounding, coverage);
    }

    #[inline(always)]
    fn blend_slice(pixels: &mut [Self], color: PremultipliedRgbaColor) {
        match color.alpha {
            0 => return,
            255 => {
                pixels.fill(Self::from_rgb(color.red, color.green, color.blue));
                return;
            }
            _ => {}
        }

        let (chunks, tail) = pixels.as_chunks_mut::<8>();
        if !chunks.is_empty() {
            let packed = Self::from_rgba(color);
            dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
                let source = packed.splat_u16(simd);
                let alpha = u16x16::splat(simd, u16::from(color.alpha));
                for pixels in chunks.iter_mut() {
                    blend_bytes(pixels, (source, source), (alpha, alpha));
                }
            });
        }
        for pixel in tail {
            pixel.blend_translucent(color);
        }
    }

    fn blend_alpha_slice(pixels: &mut [Self], color: Color, alpha: &[u8]) {
        if color.alpha == 0 {
            return;
        }
        let len = pixels.len().min(alpha.len());
        let (pixel_chunks, pixel_tail) = pixels[..len].as_chunks_mut::<8>();
        let (alpha_chunks, alpha_tail) = alpha[..len].as_chunks::<8>();
        if !pixel_chunks.is_empty() {
            let opaque = Self::from_rgb(color.red, color.green, color.blue);
            dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
                let color_lanes = opaque.splat_u16(simd);
                for (pixels, alpha) in pixel_chunks.iter_mut().zip(alpha_chunks) {
                    let bits = u64::from_ne_bytes(*alpha);
                    if bits == 0 {
                        continue;
                    }
                    if color.alpha == 255 && bits == u64::MAX {
                        *pixels = [opaque; 8];
                        continue;
                    }
                    let mut lanes = [0u8; 16];
                    lanes[..8].copy_from_slice(alpha);
                    let mut a16 = simd.widen_u8x16(u8x16::simd_from(simd, lanes)).0;
                    if color.alpha != 255 {
                        a16 = divide_by_255_u16(a16 * u16::from(color.alpha));
                    }
                    let alpha = broadcast_alpha(a16);
                    let source = (
                        divide_by_255_u16x16(alpha.0 * color_lanes),
                        divide_by_255_u16x16(alpha.1 * color_lanes),
                    );
                    blend_bytes(pixels, source, alpha);
                }
            });
        }
        for (pixel, alpha) in pixel_tail.iter_mut().zip(alpha_tail) {
            pixel.blend(PremultipliedRgbaColor::new(color, *alpha));
        }
    }

    fn blend_colorized_rgba_slice(pixels: &mut [Self], color: Color, source: &[u8], opacity: u8) {
        if color.alpha == 0 || opacity == 0 {
            return;
        }
        let len = pixels.len().min(source.len() / 4);
        let (pixel_chunks, pixel_tail) = pixels[..len].as_chunks_mut::<8>();
        let (source_chunks, source_tail) = source[..len * 4].as_chunks::<32>();
        if !pixel_chunks.is_empty() {
            let opaque = Self::from_rgb(color.red, color.green, color.blue);
            dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
                let color_lanes = opaque.splat_u16(simd);
                for (pixels, source) in pixel_chunks.iter_mut().zip(source_chunks) {
                    let raw: u32x8<_> = u8x32::simd_from(simd, *source).bitcast();
                    let (a_lo, a_hi) = simd.split_u32x8((raw >> RGBA_SHIFTS[3]) & 0xff);
                    let mut a16 = simd.narrow_u32x4(a_lo, a_hi);
                    if opacity != 255 {
                        a16 = divide_by_255_u16(a16 * u16::from(opacity));
                    }
                    if color.alpha != 255 {
                        a16 = divide_by_255_u16(a16 * u16::from(color.alpha));
                    }
                    let alpha = broadcast_alpha(a16);
                    let source = (
                        divide_by_255_u16x16(alpha.0 * color_lanes),
                        divide_by_255_u16x16(alpha.1 * color_lanes),
                    );
                    blend_bytes(pixels, source, alpha);
                }
            });
        }
        blend_colorized_rgba_scalar(pixel_tail, color, source_tail, opacity);
    }

    fn blend_mask_slice(pixels: &mut [Self], color: Color, mask: &[u8], coverage: u8, rounding: [u32; 4]) {
        if mask.is_empty() || color.alpha == 0 || coverage == 0 {
            return;
        }
        let solid = mask.len() == 1;
        let len = if solid {
            pixels.len()
        } else {
            pixels.len().min(mask.len())
        };
        let (chunks, tail) = pixels[..len].as_chunks_mut::<8>();
        let opacity = (u32::from(color.alpha) * u32::from(coverage) * 65536 + 32512) / 65025;
        dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
            let rounding = u32x8::simd_from(simd, core::array::from_fn(|i| rounding[i & 3]));
            let constant_alpha = u32x8::splat(simd, (u32::from(mask[0]) * opacity + 127) / 255);
            for (index, pixels) in chunks.iter_mut().enumerate() {
                let alpha = if solid {
                    constant_alpha
                } else {
                    let mask = u32x8::simd_from(simd, core::array::from_fn(|i| u32::from(mask[index * 8 + i])));
                    let alpha = mask * opacity + 128;
                    let alpha = alpha + (alpha >> 8);
                    (alpha + (alpha >> 16)) >> 8
                };
                let inverse = u32x8::splat(simd, 65536) - alpha;
                let destination = u32x8::simd_from(simd, (*pixels).map(|pixel| pixel.0));
                let channel = |shift: u32, source: u32| {
                    let value = ((destination >> shift) & 255) * inverse + alpha * source + rounding;
                    (value >> 16) << shift
                };
                let mut output = channel(RED as u32, color.red as u32)
                    | channel(GREEN as u32, color.green as u32)
                    | channel(BLUE as u32, color.blue as u32);
                if ALPHA != 0 {
                    let shift = ALPHA.trailing_zeros();
                    let value = ((destination & ALPHA) >> shift) * inverse + alpha * 255 + rounding;
                    output |= (value >> 16) << shift;
                }
                *pixels = <[u32; 8]>::from(output).map(Self);
            }
        });
        let mask = if solid { mask } else { &mask[chunks.len() * 8..] };
        blend_mask_scalar(tail, color, mask, coverage, rounding);
    }

    fn blend_texture_slice_rgba(pixels: &mut [Self], source: &[PremultipliedRgbaColor], opacity: u8) {
        if opacity == 0 {
            return;
        }
        let len = pixels.len().min(source.len());
        let (pixel_chunks, pixel_tail) = pixels[..len].as_chunks_mut::<8>();
        let (source_chunks, source_tail) = source[..len].as_chunks::<8>();
        if !pixel_chunks.is_empty() {
            dispatch!(Level::try_detect().unwrap_or_else(Level::baseline), simd => {
                for (pixels, source) in pixel_chunks.iter_mut().zip(source_chunks) {
                    // safety: PremultipliedRgbaColor is repr(C) of four u8 channels
                    let raw: u32x8<_> = u8x32::simd_from(
                        simd,
                        unsafe { *(source as *const [PremultipliedRgbaColor; 8] as *const [u8; 32]) },
                    )
                    .bitcast();
                    let alpha = (raw >> RGBA_SHIFTS[3]) & 0xff;
                    let (a_lo, a_hi) = simd.split_u32x8(alpha);
                    let mut a16 = simd.narrow_u32x4(a_lo, a_hi);
                    let mut packed = ((raw >> RGBA_SHIFTS[0]) & 0xff) << RED as u32
                        | ((raw >> RGBA_SHIFTS[1]) & 0xff) << GREEN as u32
                        | ((raw >> RGBA_SHIFTS[2]) & 0xff) << BLUE as u32;
                    if ALPHA != 0 {
                        packed |= alpha << ALPHA.trailing_zeros();
                    }
                    let (mut src_lo, mut src_hi) = simd.widen_u8x32(packed.bitcast());
                    if opacity != 255 {
                        let op = u16x16::splat(simd, u16::from(opacity));
                        src_lo = divide_by_255_u16x16(src_lo * op);
                        src_hi = divide_by_255_u16x16(src_hi * op);
                        a16 = divide_by_255_u16(a16 * u16::from(opacity));
                    }
                    blend_bytes(pixels, (src_lo, src_hi), broadcast_alpha(a16));
                }
            });
        }
        for (pixel, source) in pixel_tail.iter_mut().zip(source_tail) {
            pixel.blend(if opacity == 255 {
                *source
            } else {
                source.coverage(opacity as u32)
            });
        }
    }
}

#[inline(never)]
fn blend_colorized_rgba_scalar<P: Pixel>(pixels: &mut [P], color: Color, source: &[u8], opacity: u8) {
    for (pixel, source) in pixels.iter_mut().zip(source.chunks_exact(4)) {
        let alpha = (u16::from(source[3]) * u16::from(opacity) / 255) as u8;
        pixel.blend(PremultipliedRgbaColor::new(color, alpha));
    }
}

#[inline(always)]
fn blend_mask_scalar<P: Pixel>(pixels: &mut [P], color: Color, mask: &[u8], coverage: u8, rounding: [u32; 4]) {
    if mask.is_empty() || color.alpha == 0 || coverage == 0 {
        return;
    }
    let solid = mask.len() == 1;
    let len = if solid {
        pixels.len()
    } else {
        pixels.len().min(mask.len())
    };
    let opacity = (u32::from(color.alpha) * u32::from(coverage) * 65536 + 32512) / 65025;
    for (index, pixel) in pixels[..len].iter_mut().enumerate() {
        let alpha = (u32::from(mask[if solid { 0 } else { index }]) * opacity + 127) / 255;
        let destination = pixel.to_rgba();
        let blend = |source: u8, destination: u8| {
            ((u32::from(source) * alpha + u32::from(destination) * (65536 - alpha) + rounding[index & 3]) >> 16) as u8
        };
        *pixel = P::from_rgba(PremultipliedRgbaColor {
            red: blend(color.red, destination.red),
            green: blend(color.green, destination.green),
            blue: blend(color.blue, destination.blue),
            alpha: blend(255, destination.alpha),
        });
    }
}

const RGBA_SHIFTS: [u32; 4] = if cfg!(target_endian = "little") {
    [0, 8, 16, 24]
} else {
    [24, 16, 8, 0]
};

#[inline(always)]
fn blend_bytes<S: Simd, const RED: u8, const GREEN: u8, const BLUE: u8, const ALPHA: u32>(
    pixels: &mut [PackedPixel<RED, GREEN, BLUE, ALPHA>; 8],
    source: (u16x16<S>, u16x16<S>),
    alpha: (u16x16<S>, u16x16<S>),
) {
    let simd = alpha.0.simd;
    let used = PackedPixel::<RED, GREEN, BLUE, ALPHA>::USED.splat_u16(simd);
    let full = u16x16::splat(simd, 255);
    // safety: PackedPixel is transparent over u32 with no padding
    let bytes = unsafe { &mut *(pixels as *mut [PackedPixel<RED, GREEN, BLUE, ALPHA>; 8] as *mut [u8; 32]) };
    let (lo, hi) = simd.widen_u8x32(u8x32::simd_from(simd, *bytes));
    let lo = divide_by_255_u16x16(lo * ((full - alpha.0) & used)) + source.0;
    let hi = divide_by_255_u16x16(hi * ((full - alpha.1) & used)) + source.1;
    *bytes = simd.narrow_u16x16(lo, hi).into();
}

#[inline(always)]
fn divide_by_255<S: Simd>(value: u32x8<S>) -> u32x8<S> {
    (value + 1 + (value >> 8)) >> 8
}

#[inline(always)]
fn divide_by_255_u16<S: Simd>(value: u16x8<S>) -> u16x8<S> {
    (value + 1 + (value >> 8)) >> 8
}

#[inline(always)]
fn divide_by_255_u16x16<S: Simd>(value: u16x16<S>) -> u16x16<S> {
    (value + 1 + (value >> 8)) >> 8
}

#[inline(always)]
fn broadcast_alpha<S: Simd>(alpha: u16x8<S>) -> (u16x16<S>, u16x16<S>) {
    let simd = alpha.simd;
    let lo = simd.zip_low_u16x8(alpha, alpha);
    let hi = simd.zip_high_u16x8(alpha, alpha);
    (
        simd.combine_u16x8(simd.zip_low_u16x8(lo, lo), simd.zip_high_u16x8(lo, lo)),
        simd.combine_u16x8(simd.zip_low_u16x8(hi, hi), simd.zip_high_u16x8(hi, hi)),
    )
}

#[inline(always)]
fn write_rgb_ramp_scalar<P: Pixel>(pixels: &mut [P], color: [f32; 3], step: [f32; 3]) {
    let fixed = |value: f32| math::roundf(value * (1 << 20) as f32) as i32;
    let step = step.map(fixed);
    let mut color = color.map(fixed);
    for pixel in pixels.iter_mut() {
        let channel = |index: usize| ((color[index] + (1 << 19)) >> 20).clamp(0, 255) as u8;
        *pixel = P::from_rgb(channel(0), channel(1), channel(2));
        for channel in 0..3 {
            color[channel] = color[channel].wrapping_add(step[channel]);
        }
    }
}

#[inline(always)]
fn blend_rgba_ramp_scalar<P: Pixel>(pixels: &mut [P], mut color: [f32; 4], step: [f32; 4], coverage: u8) {
    if coverage == 0 {
        return;
    }
    if step[3] == 0.0 {
        let alpha = (color[3] + 0.5) as u8;
        let covered_alpha = u32::from(alpha) * u32::from(coverage) / 255;
        if covered_alpha == 0 {
            return;
        }
        if covered_alpha < 255 {
            for pixel in pixels {
                pixel.blend_translucent(
                    PremultipliedRgbaColor {
                        red: (color[0] + 0.5) as u8,
                        green: (color[1] + 0.5) as u8,
                        blue: (color[2] + 0.5) as u8,
                        alpha,
                    }
                    .coverage(u32::from(coverage)),
                );
                for i in 0..3 {
                    color[i] += step[i];
                }
            }
            return;
        }
    }
    for pixel in pixels {
        let channel = |i: usize| (color[i] + 0.5) as u8;
        let sample = PremultipliedRgbaColor {
            red: channel(0),
            green: channel(1),
            blue: channel(2),
            alpha: channel(3),
        }
        .coverage(u32::from(coverage));
        pixel.blend(sample);
        for i in 0..4 {
            color[i] += step[i];
        }
    }
}

#[inline(always)]
fn write_ramp_scalar<P: Pixel>(pixels: &mut [P], mut color: [i32; 3], step: [i32; 3], rounding: [i32; 4]) {
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let channel = |index: usize| ((color[index].clamp(0, 255 << 20) + rounding[i & 3]) >> 20) as u8;
        *pixel = P::from_rgb(channel(0), channel(1), channel(2));
        for channel in 0..3 {
            color[channel] = color[channel].wrapping_add(step[channel]);
        }
    }
}

#[inline(always)]
fn blend_ramp_scalar<P: Pixel>(
    pixels: &mut [P],
    mut color: [i32; 4],
    step: [i32; 4],
    rounding: [i32; 4],
    coverage: u8,
) {
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let alpha = ((color[3].clamp(0, 255 << 20) + (1 << 19)) >> 20) as u8;
        let max_rgb = i32::from(alpha) << 20;
        let channel = |index: usize| ((color[index].clamp(0, max_rgb) + rounding[i & 3]) >> 20) as u8;
        let sample = PremultipliedRgbaColor {
            red: channel(0),
            green: channel(1),
            blue: channel(2),
            alpha,
        };
        pixel.blend(if coverage == 255 {
            sample
        } else {
            sample.coverage(u32::from(coverage))
        });
        for channel in 0..4 {
            color[channel] = color[channel].wrapping_add(step[channel]);
        }
    }
}

pub const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

#[inline]
pub fn interpolate_gradient(
    amount: f32,
    first: PremultipliedRgbaColor,
    second: PremultipliedRgbaColor,
    x: i32,
    y: i32,
) -> PremultipliedRgbaColor {
    let threshold = BAYER[((y & 3) * 4 + (x & 3)) as usize] as i32 * 4096 + 2048;
    let amount = (amount * 65536.0 + 0.5) as i32;
    let alpha = (((first.alpha as i32) << 16) + (second.alpha as i32 - first.alpha as i32) * amount + 32768) >> 16;
    let channel =
        |a: u8, b: u8| ((((a as i32) << 16) + (b as i32 - a as i32) * amount + threshold) >> 16).min(alpha) as u8;
    PremultipliedRgbaColor {
        alpha: alpha as u8,
        red: channel(first.red, second.red),
        green: channel(first.green, second.green),
        blue: channel(first.blue, second.blue),
    }
}

#[inline(always)]
fn blend<S: Simd, const RED: u8, const GREEN: u8, const BLUE: u8, const ALPHA: u32>(
    pixels: &mut [PackedPixel<RED, GREEN, BLUE, ALPHA>; 8],
    alpha: u32x8<S>,
    red: u32x8<S>,
    green: u32x8<S>,
    blue: u32x8<S>,
) {
    let simd = alpha.simd;
    let mut packed = red << RED as u32 | green << GREEN as u32 | blue << BLUE as u32;
    if ALPHA != 0 {
        packed |= alpha << ALPHA.trailing_zeros();
    }
    let (a_lo, a_hi) = simd.split_u32x8(alpha);
    blend_bytes(
        pixels,
        simd.widen_u8x32(packed.bitcast()),
        broadcast_alpha(simd.narrow_u32x4(a_lo, a_hi)),
    );
}

/// a borrowed scanline span whose first pixel is at the absolute x coordinate
pub struct PixelSpan<'a, P> {
    pub x: i32,
    pub pixels: &'a mut [P],
}

pub trait PixelBuffer {
    type Pixel: Pixel;

    fn x_offset(&self) -> usize {
        0
    }

    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn line_mut(&mut self, line: usize) -> &mut [Self::Pixel];

    fn read_line(&mut self, line: usize, range: Range<usize>) -> &[Self::Pixel] {
        &self.line_mut(line)[range]
    }

    fn write_line(&mut self, line: usize, range: Range<usize>) -> &mut [Self::Pixel] {
        &mut self.line_mut(line)[range]
    }
}

pub struct VecBuffer<P> {
    pixels: Vec<P>,
    width: usize,
    height: usize,
}

impl<P: Pixel> VecBuffer<P> {
    pub fn new(width: usize, height: usize) -> Self {
        let Some(len) = width
            .checked_mul(height)
            .filter(|_| width <= i32::MAX as usize && height <= i32::MAX as usize)
        else {
            return Self {
                pixels: Vec::new(),
                width: 0,
                height: 0,
            };
        };
        Self {
            pixels: vec![P::background(); len],
            width,
            height,
        }
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        if self.width == width && self.height == height {
            return;
        }
        let Some(len) = width
            .checked_mul(height)
            .filter(|_| width <= i32::MAX as usize && height <= i32::MAX as usize)
        else {
            return;
        };
        self.pixels.clear();
        self.pixels.resize(len, P::background());
        self.width = width;
        self.height = height;
    }

    pub fn pixels(&self) -> &[P] {
        &self.pixels
    }

    pub fn pixels_mut(&mut self) -> &mut [P] {
        &mut self.pixels
    }
}

impl<P: Pixel> PixelBuffer for VecBuffer<P> {
    type Pixel = P;

    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn line_mut(&mut self, line: usize) -> &mut [P] {
        let start = line * self.width;
        &mut self.pixels[start..start + self.width]
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn packed_formats_place_channels_and_default_to_transparent() {
        assert_eq!(Xrgb8888::from_rgb(0x12, 0x34, 0x56).raw(), 0x0012_3456);
        assert_eq!(Argb8888::from_rgb(0x12, 0x34, 0x56).raw(), 0xff12_3456);
        assert_eq!(Rgba8888::from_rgb(0x12, 0x34, 0x56).raw(), 0x1234_56ff);
        assert_eq!(Argb8888::default().raw(), 0);
        assert_eq!(Rgba8888::default().raw(), 0);
        assert_eq!(Argb8888::background().raw(), 0);
        assert_eq!(Rgba8888::background().raw(), 0);
        let color = PremultipliedRgbaColor {
            red: 40,
            green: 20,
            blue: 10,
            alpha: 80,
        };
        assert_eq!(Argb8888::from_rgba(color).to_rgba(), color);
        assert_eq!(Rgba8888::from_rgba(color).to_rgba(), color);
        assert_eq!(Xrgb8888::from_rgba(color).to_rgba().alpha, 255);
    }

    #[test]
    fn alpha_formats_composite_translucent_pixels() {
        let color = PremultipliedRgbaColor {
            red: 100,
            green: 50,
            blue: 25,
            alpha: 128,
        };
        let mut argb = Argb8888::default();
        argb.blend(color);
        assert_eq!(argb.raw(), 0x8064_3219);
        argb.blend(color);
        assert_eq!(argb.raw(), 0xbf95_4a25);

        let mut rgba = Rgba8888::default();
        rgba.blend(color);
        assert_eq!(rgba.raw(), 0x6432_1980);
        rgba.blend(color);
        assert_eq!(rgba.raw(), 0x954a_25bf);
    }

    #[test]
    fn colorized_rgba_matches_scalar_for_tails_opacity_and_pixel_formats() {
        fn check<P: Pixel + core::fmt::Debug + PartialEq>() {
            let original: [P; 19] = core::array::from_fn(|i| {
                P::from_rgba(PremultipliedRgbaColor::new(Color::rgba(120, 80, 40, 180), i as u8 * 13))
            });
            let source: [u8; 79] = core::array::from_fn(|i| {
                if i % 4 == 3 {
                    [0, 1, 32, 64, 96, 127, 128, 160, 224, 254, 255][i / 4 % 11]
                } else {
                    (i as u8).wrapping_mul(17)
                }
            });
            for len in [0, 1, 7, 8, 9, 15, 16, 19] {
                for source_len in [0, 3, 4, 7, 31, 32, 35, 76, 79] {
                    for opacity in [0, 1, 127, 254, 255] {
                        for alpha in [0, 1, 177, 255] {
                            let color = Color::rgba(230, 35, 120, alpha);
                            let mut actual = original;
                            let mut expected = original;
                            P::blend_colorized_rgba_slice(&mut actual[..len], color, &source[..source_len], opacity);
                            for (pixel, source) in expected[..len].iter_mut().zip(source[..source_len].chunks_exact(4))
                            {
                                let alpha = (u16::from(source[3]) * u16::from(opacity) / 255) as u8;
                                pixel.blend(PremultipliedRgbaColor::new(color, alpha));
                            }
                            assert_eq!(actual, expected);
                        }
                    }
                }
            }
            let mut actual = [original[7]; 1031];
            let mut expected = actual;
            let source = [93; 4127];
            let color = Color::rgba(230, 35, 120, 177);
            P::blend_colorized_rgba_slice(&mut actual, color, &source, 177);
            for pixel in &mut expected {
                pixel.blend(PremultipliedRgbaColor::new(color, 64));
            }
            assert_eq!(actual, expected);
        }
        check::<Xrgb8888>();
        check::<Argb8888>();
        check::<Rgba8888>();
    }

    #[test]
    fn mask_spans_match_scalar_for_constant_masks_tails_and_pixel_formats() {
        fn check<P: Pixel + core::fmt::Debug + PartialEq>() {
            let original: [P; 19] = core::array::from_fn(|i| {
                P::from_rgba(PremultipliedRgbaColor::new(Color::rgba(120, 80, 40, 180), i as u8 * 13))
            });
            let mask: [u8; 19] = core::array::from_fn(|i| i as u8 * 13);
            for alpha in [0, 1, 88, 255] {
                for coverage in [0, 127, 255] {
                    for mask in [&mask[..], &[0][..], &[128][..], &[255][..]] {
                        let color = Color::rgba(230, 35, 120, alpha);
                        let rounding = [2048, 34816, 10240, 43008];
                        let mut actual = original;
                        let mut expected = original;
                        P::blend_mask_slice(&mut actual, color, mask, coverage, rounding);
                        blend_mask_scalar(&mut expected, color, mask, coverage, rounding);
                        assert_eq!(actual, expected);
                    }
                }
            }
        }
        check::<Xrgb8888>();
        check::<Argb8888>();
        check::<Rgba8888>();
    }

    #[test]
    fn rgba_ramps_match_scalar_for_coverage_tails_and_formats() {
        fn check<P: Pixel + core::fmt::Debug + PartialEq>() {
            let original: [P; 1031] = core::array::from_fn(|index| {
                P::from_rgba(PremultipliedRgbaColor::new(Color::rgba(120, 80, 40, 180), index as u8))
            });
            for (color, step) in [
                ([0.0; 4], [0.0; 4]),
                ([20.0, 40.0, 60.0, 128.0], [0.0; 4]),
                ([15.25, 43.5, 81.75, 128.0], [0.03125, 0.015625, -0.03125, 0.0]),
                ([10.0, 25.0, 40.0, 64.0], [0.03125, 0.0625, 0.125, 0.125]),
                ([80.0, 40.0, 20.0, 128.0], [-0.0625, -0.03125, -0.015625, -0.0625]),
                ([10.0, 35.0, 100.0, 255.0], [0.125, 0.0, -0.0625, 0.0]),
            ] {
                for len in [0, 1, 7, 8, 9, 31, 1031] {
                    for coverage in [0, 1, 127, 255] {
                        let mut actual = original;
                        let mut expected = original;
                        P::blend_rgba_ramp(&mut actual[..len], color, step, coverage);
                        for (index, pixel) in expected[..len].iter_mut().enumerate() {
                            let channel = |i: usize| (color[i] + step[i] * index as f32 + 0.5) as u8;
                            pixel.blend(
                                PremultipliedRgbaColor {
                                    red: channel(0),
                                    green: channel(1),
                                    blue: channel(2),
                                    alpha: channel(3),
                                }
                                .coverage(u32::from(coverage)),
                            );
                        }
                        assert_eq!(
                            actual, expected,
                            "length {len}, coverage {coverage}, color {color:?}, step {step:?}"
                        );
                    }
                }
            }
        }
        check::<Xrgb8888>();
        check::<Argb8888>();
        check::<Rgba8888>();
    }

    #[test]
    fn simd_blending_matches_scalar_blending_for_each_format() {
        fn check<P: Pixel + core::fmt::Debug + PartialEq>() {
            let mut actual: [P; 11] = core::array::from_fn(|index| {
                let mut pixel = P::background();
                pixel.blend(PremultipliedRgbaColor::new(
                    Color::rgba(index as u8 * 17, 220 - index as u8 * 11, index as u8 * 7, 181),
                    index as u8 * 23,
                ));
                pixel
            });
            let mut expected = actual;
            let alpha = [0, 1, 32, 64, 96, 127, 128, 160, 224, 254, 255];
            let color = Color::rgba(190, 80, 230, 177);

            P::blend_alpha_slice(&mut actual, color, &alpha);
            for (pixel, alpha) in expected.iter_mut().zip(alpha) {
                pixel.blend(PremultipliedRgbaColor::new(color, alpha));
            }
            assert_eq!(actual, expected);

            let color = PremultipliedRgbaColor::new(Color::rgba(20, 210, 70, 143), 255);
            P::blend_slice(&mut actual, color);
            for pixel in &mut expected {
                pixel.blend(color);
            }
            assert_eq!(actual, expected);

            let source: [PremultipliedRgbaColor; 11] = core::array::from_fn(|index| {
                PremultipliedRgbaColor::new(
                    Color::rgba(230 - index as u8 * 13, index as u8 * 19, 40 + index as u8 * 7, 220),
                    20 + index as u8 * 21,
                )
            });
            P::blend_texture_slice_rgba(&mut actual, &source, 173);
            for (pixel, source) in expected.iter_mut().zip(source) {
                pixel.blend(source.coverage(173));
            }
            assert_eq!(actual, expected);

            let mut color = [12.25, 240.75, -0.2];
            let step = [4.125, -3.75, 1.0];
            P::write_rgb_ramp(&mut actual, color, step);
            for pixel in &mut expected {
                *pixel = P::from_rgb((color[0] + 0.5) as u8, (color[1] + 0.5) as u8, (color[2] + 0.5) as u8);
                for channel in 0..3 {
                    color[channel] += step[channel];
                }
            }
            assert_eq!(actual, expected);
        }

        check::<Xrgb8888>();
        check::<Argb8888>();
        check::<Rgba8888>();
    }
}
