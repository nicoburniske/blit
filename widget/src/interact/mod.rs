pub mod drag;
pub mod focus;
pub mod hover;
pub mod long_press;
pub mod press;
pub mod scroll;

pub fn hover() -> hover::Interact {
    hover::Interact
}

pub fn press() -> press::Interact {
    press::Interact
}

pub fn drag() -> drag::Interact {
    drag::Interact::new()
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
