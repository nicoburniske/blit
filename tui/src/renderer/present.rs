use std::fmt::Write as _;

use blit::PhysicalRect;

use super::{KittyPlacement, TuiRenderer, write_color};
use crate::{
    image::{Image, ImageFit},
    text::TextAttributes,
};

impl TuiRenderer {
    pub fn begin_frame(&mut self) {
        self.clip = self.screen();
        self.clips.clear();
        self.output.clear();
        self.frame_cells.clear();
        self.kitty_placements.clear();
    }

    pub fn paint_image(&mut self, mut area: PhysicalRect, image: &Image) {
        let pixels = image.image.size();
        if area.width <= 0 || area.height <= 0 || pixels.width == 0 || pixels.height == 0 {
            return;
        }
        if image.fit == ImageFit::Contain {
            let aspect = (f64::from(pixels.width) * f64::from(self.cell_size.height))
                / (f64::from(pixels.height) * f64::from(self.cell_size.width));
            let width = ((f64::from(area.height) * aspect).round() as i32).clamp(1, area.width);
            let height = ((f64::from(area.width) / aspect).round() as i32).clamp(1, area.height);
            area = PhysicalRect::new(
                area.x + (area.width - width) / 2,
                area.y + (area.height - height) / 2,
                width,
                height,
            );
        }
        if let Some(clipped) = area.intersection(self.clip) {
            let (x, y, right, bottom) = self.cell_bounds(clipped);
            if right > x && bottom > y {
                let crop = |start: i32, visible: usize, total: i32, extent: u32| {
                    let start = start.max(0) as u64;
                    let from = (start * u64::from(extent) / total as u64) as u32;
                    let to = ((start + visible as u64) * u64::from(extent))
                        .div_ceil(total as u64)
                        .min(u64::from(extent)) as u32;
                    (from.min(extent - 1), to.saturating_sub(from).max(1))
                };
                let (source_x, source_width) = crop(x as i32 - area.x, right - x, area.width, pixels.width);
                let (source_y, source_height) = crop(y as i32 - area.y, bottom - y, area.height, pixels.height);
                self.kitty_placements.push(KittyPlacement {
                    image: image.image.id() as u32,
                    x: x as u16,
                    y: y as u16,
                    width: (right - x) as u16,
                    height: (bottom - y) as u16,
                    source_x,
                    source_y,
                    source_width,
                    source_height,
                });
            }
        }
    }

    #[inline]
    pub fn end_frame(&mut self) {
        for y in 0..self.rows {
            let range = y * self.columns..(y + 1) * self.columns;
            if !self.invalidated && self.cells.row_eq(&self.frame_cells, range.clone()) {
                self.changed[range].fill(false);
                continue;
            }
            for index in range {
                let old_glyph = super::Glyph(self.cells.glyph[index]);
                let new_glyph = super::Glyph(self.frame_cells.glyph[index]);
                self.changed[index] = self.invalidated
                    || !Self::glyphs_equal(&self.text_runs, old_glyph, new_glyph)
                    || self.cells.foreground[index] != self.frame_cells.foreground[index]
                    || self.cells.background[index] != self.frame_cells.background[index]
                    || self.cells.attributes[index] != self.frame_cells.attributes[index];
                let old = old_glyph.run().map(|(run, _)| run);
                let new = new_glyph.run().map(|(run, _)| run);
                if old != new {
                    if let Some(run) = new {
                        self.text_runs.get_mut_index(run as usize).screen_references += 1;
                    }
                    if let Some(run) = old {
                        self.text_runs.get_mut_index(run as usize).screen_references -= 1;
                    }
                }
            }
        }
        self.invalidated = false;
        std::mem::swap(&mut self.cells, &mut self.frame_cells);

        const SYNC_BEGIN: &str = "\x1b[?2026h";
        const SYNC_END: &str = "\x1b[?2026l";
        self.output.push_str(SYNC_BEGIN);

        let mut style = None;
        for y in 0..self.rows {
            let mut x = 0;
            while x < self.columns {
                let index = y * self.columns + x;
                if !self.changed[index] {
                    x += 1;
                    continue;
                }
                uwrite!(self.output, "\x1b[{};{}H", y + 1, x + 1);
                while x < self.columns {
                    let index = y * self.columns + x;
                    if !self.changed[index] {
                        break;
                    }
                    let next_style = (
                        self.cells.foreground[index],
                        self.cells.background[index],
                        self.cells.attributes[index],
                    );
                    if style != Some(next_style) {
                        if let Some((foreground, background, attributes)) = style
                            && attributes == next_style.2
                        {
                            self.output.push_str("\x1b[");
                            let mut separator = false;
                            if foreground != next_style.0 {
                                write_color(&mut self.output, super::Color::from_packed(next_style.0), true);
                                separator = true;
                            }
                            if background != next_style.1 {
                                if separator {
                                    self.output.push(';');
                                }
                                write_color(&mut self.output, super::Color::from_packed(next_style.1), false);
                            }
                        } else {
                            let attributes = TextAttributes(next_style.2);
                            self.output.push_str("\x1b[0");
                            // attribute bits map directly to sgr codes 1 through 9
                            for index in 0..9 {
                                if attributes.0 & 1 << index != 0 {
                                    uwrite!(self.output, ";{}", index + 1);
                                }
                            }
                            self.output.push(';');
                            write_color(&mut self.output, super::Color::from_packed(next_style.0), true);
                            self.output.push(';');
                            write_color(&mut self.output, super::Color::from_packed(next_style.1), false);
                        }
                        self.output.push('m');
                        style = Some(next_style);
                    }
                    Self::push_cell_text(&self.text_runs, super::Glyph(self.cells.glyph[index]), &mut self.output);
                    x += 1;
                }
            }
        }
        if style.is_some() {
            self.output.push_str("\x1b[0m");
        }

        for (index, placement) in self.presented_kitty_placements.iter().enumerate() {
            if self.kitty_placements.get(index) != Some(placement) {
                uwrite!(
                    self.output,
                    "\x1b_Ga=d,d=i,i={},p={},q=2\x1b\\",
                    placement.image,
                    index + 1
                );
            }
        }
        for (index, placement) in self.kitty_placements.iter().enumerate() {
            let image = self
                .images
                .iter_mut()
                .find(|image| image.handle.id() == u64::from(placement.image))
                .expect("invalid terminal image");
            if !image.transmitted {
                let size = image.handle.size();
                let bytes = image.pixels.bytes();
                for (index, chunk) in bytes.chunks(3072).enumerate() {
                    let more = usize::from((index + 1) * 3072 < bytes.len());
                    if index == 0 {
                        let format = match image.format {
                            crate::image::ImageFormat::Rgb8 => 24,
                            crate::image::ImageFormat::Rgba8 => 32,
                        };
                        uwrite!(
                            self.output,
                            "\x1b_Ga=t,f={format},s={},v={},i={},m={more},q=2;",
                            size.width,
                            size.height,
                            placement.image
                        );
                    } else {
                        uwrite!(self.output, "\x1b_Gm={more},q=2;");
                    }
                    encode_base64(chunk, &mut self.output);
                    self.output.push_str("\x1b\\");
                }
                image.transmitted = true;
            }
            if self.presented_kitty_placements.get(index) != Some(placement) {
                uwrite!(
                    self.output,
                    "\x1b[{};{}H\x1b_Ga=p,i={},p={},x={},y={},w={},h={},c={},r={},C=1,z={},q=2\x1b\\",
                    placement.y + 1,
                    placement.x + 1,
                    placement.image,
                    index + 1,
                    placement.source_x,
                    placement.source_y,
                    placement.source_width,
                    placement.source_height,
                    placement.width,
                    placement.height,
                    index + 1,
                );
            }
        }
        let mut image = 0;
        while image < self.images.len() {
            let id = self.images[image].handle.id() as u32;
            if !self.images[image].handle.is_uniquely_owned()
                || self.kitty_placements.iter().any(|placement| placement.image == id)
            {
                image += 1;
                continue;
            }
            if self.images[image].transmitted {
                uwrite!(self.output, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\");
            }
            self.images.swap_remove(image);
        }
        if self.output.len() == SYNC_BEGIN.len() {
            self.output.clear();
        } else {
            self.output.push_str(SYNC_END);
        }
        std::mem::swap(&mut self.presented_kitty_placements, &mut self.kitty_placements);
        self.text_layouts.trim_to_weight();
        self.text_runs.trim_to_weight_if(|_, run| run.screen_references == 0);
    }

    pub fn invalidate(&mut self) {
        self.invalidated = true;
    }
}

fn encode_base64(input: &[u8], output: &mut String) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let encoded = input.len().div_ceil(3) * 4;
    output.reserve(encoded);
    // safety: every written byte is ascii from TABLE or '=' and all `encoded` bytes are initialized
    unsafe {
        let output = output.as_mut_vec();
        let start = output.len();
        let dst = &mut output.spare_capacity_mut()[..encoded];
        let groups = input.chunks_exact(3);
        let remainder = groups.remainder();
        let mut out_groups = dst.chunks_exact_mut(4);
        for (group, out) in groups.zip(&mut out_groups) {
            let bits = (u32::from(group[0]) << 16) | (u32::from(group[1]) << 8) | u32::from(group[2]);
            out.write_copy_of_slice(&[
                TABLE[((bits >> 18) & 0x3f) as usize],
                TABLE[((bits >> 12) & 0x3f) as usize],
                TABLE[((bits >> 6) & 0x3f) as usize],
                TABLE[(bits & 0x3f) as usize],
            ]);
        }
        match remainder {
            [a] => {
                let bits = u32::from(*a) << 16;
                out_groups.next().unwrap().write_copy_of_slice(&[
                    TABLE[((bits >> 18) & 0x3f) as usize],
                    TABLE[((bits >> 12) & 0x3f) as usize],
                    b'=',
                    b'=',
                ]);
            }
            [a, b] => {
                let bits = (u32::from(*a) << 16) | (u32::from(*b) << 8);
                out_groups.next().unwrap().write_copy_of_slice(&[
                    TABLE[((bits >> 18) & 0x3f) as usize],
                    TABLE[((bits >> 12) & 0x3f) as usize],
                    TABLE[((bits >> 6) & 0x3f) as usize],
                    b'=',
                ]);
            }
            _ => {}
        }
        output.set_len(start + encoded);
    }
}
