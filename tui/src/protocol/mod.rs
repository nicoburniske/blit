mod parser;

use std::io::{self, Write};

pub use self::parser::Parser;
use crate::color::PaletteSlot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Text(char),
    Paste(char),
    Key(Key),
    Mouse {
        kind: MouseKind,
        modifiers: Modifiers,
        column: i32,
        row: i32,
    },
    Focus(bool),
    Theme(bool),
    Color {
        slot: PaletteSlot,
        rgb: [u8; 3],
    },
    CellSize {
        width: u16,
        height: u16,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub code: KeyCode,
    pub shifted: Option<char>,
    pub modifiers: Modifiers,
    pub kind: KeyKind,
    pub text: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    Character(char),
    Escape,
    Enter,
    Tab,
    Backspace,
    Insert,
    Delete,
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Function(u8),
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub super_key: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Down(MouseButton),
    Up(MouseButton),
    Move,
    Scroll { x: i8, y: i8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    Back,
    Forward,
    Other(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    Press,
    Repeat,
    Release,
}

// disambiguate keys and report repeats, releases and alternate keys
// save and enable focus (1004) and theme (2031) notifications on entry, restore on exit
pub const ENTER: &[u8] =
    b"\x1b[?1049h\x1b[?25l\x1b[?1003h\x1b[?1006h\x1b[?2004h\x1b[>7u\x1b[?1004s\x1b[?2031s\x1b[?1004h\x1b[?2031h";
pub const LEAVE: &[u8] =
    b"\x1b[?2031l\x1b[?1004l\x1b[?2031r\x1b[?1004r\x1b[<u\x1b[?2004l\x1b[?1006l\x1b[?1003l\x1b[?25h\x1b[?1049l";

pub fn query_cell_size(output: &mut impl Write) -> io::Result<()> {
    output.write_all(b"\x1b[16t")
}

pub fn query_colors(output: &mut impl Write) -> io::Result<()> {
    output.write_all(b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\")?;
    for index in 0..=255 {
        write!(output, "\x1b]4;{index};?\x1b\\")?;
    }
    Ok(())
}

pub fn encode_base64(input: &[u8], output: &mut String) {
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

#[cfg(test)]
mod tests;
