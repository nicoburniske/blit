//! float math from std when linked, otherwise libm

/// exact truncating division by 255 for values in 0..=65025
#[inline]
pub const fn div_255(value: u32) -> u8 {
    ((value + 1 + (value >> 8)) >> 8) as u8
}

/// exact rounded division by 255 for values in 0..=65025
#[inline]
pub const fn div_255_round(value: u32) -> u8 {
    let value = value + 128;
    ((value + (value >> 8)) >> 8) as u8
}

/// exact truncating `(a * b) / 255`
#[inline]
pub const fn mul_255(a: u8, b: u8) -> u8 {
    div_255(a as u32 * b as u32)
}

/// exact rounded `(a * b + 127) / 255`
#[inline]
pub const fn mul_255_round(a: u8, b: u8) -> u8 {
    div_255_round(a as u32 * b as u32)
}

#[cfg(not(feature = "std"))]
pub use libm::{atan2f, ceil, ceilf, floorf, round, roundf, sincosf, sqrtf};

#[cfg(feature = "std")]
pub use self::std_math::*;

#[cfg(feature = "std")]
mod std_math {
    pub fn roundf(value: f32) -> f32 {
        value.round()
    }

    pub fn round(value: f64) -> f64 {
        value.round()
    }

    pub fn floorf(value: f32) -> f32 {
        value.floor()
    }

    pub fn ceilf(value: f32) -> f32 {
        value.ceil()
    }

    pub fn ceil(value: f64) -> f64 {
        value.ceil()
    }

    pub fn sqrtf(value: f32) -> f32 {
        value.sqrt()
    }

    pub fn sincosf(value: f32) -> (f32, f32) {
        value.sin_cos()
    }

    pub fn atan2f(y: f32, x: f32) -> f32 {
        y.atan2(x)
    }
}
