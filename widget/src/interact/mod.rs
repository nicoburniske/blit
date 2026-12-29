pub mod drag;
pub mod fling;
pub mod focus;
pub mod hover;
pub mod long_press;
pub mod press;
pub mod scroll;

use blit::{ContactSource, input::MouseButton};

blit::flags! {
    /// contacts that can trigger an interaction
    pub Trigger(u8) {
        TOUCH = 1 << 0,
        LEFT = 1 << 1,
        RIGHT = 1 << 2,
        MIDDLE = 1 << 3,
        PRIMARY = Self::TOUCH.0 | Self::LEFT.0,
    }
}

impl Trigger {
    pub const fn matches(self, source: ContactSource) -> bool {
        match source {
            ContactSource::Touch(_) => self.contains(Self::TOUCH),
            ContactSource::Mouse(MouseButton::Primary) => self.contains(Self::LEFT),
            ContactSource::Mouse(MouseButton::Secondary) => self.contains(Self::RIGHT),
            ContactSource::Mouse(MouseButton::Middle) => self.contains(Self::MIDDLE),
            ContactSource::Mouse(_) => false,
        }
    }
}

pub fn hover() -> hover::Interact {
    hover::Interact
}

pub fn press() -> press::Interact {
    press::Interact::new()
}

pub fn drag() -> drag::Interact {
    drag::Interact::new()
}

pub fn fling() -> fling::Interact {
    fling::Interact::new()
}

pub fn focus() -> focus::Interact {
    focus::Interact
}

pub fn long_press() -> long_press::Interact {
    long_press::Interact::new()
}

pub fn scroll() -> scroll::Interact {
    scroll::Interact::new()
}
