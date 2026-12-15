//! unstyled widgets, layouts, and interactions for [`blit`] (`no_std` with `alloc`)
//!
//! # backend agnostic
//!
//! everything here works on any backend that runs [`blit`], whether pixels or terminal cells.
//! widgets own layout, state, and input, never drawing, so you style every node they hand back
//!
//! # no closures
//!
//! multi part widgets return a transient handle from `begin` instead of taking child closures.
//! closures fight Rust's borrow checker in immediate mode, forcing split borrows across sibling
//! slots, breaking normal control flow, and monomorphizing a type per call site. handles keep
//! control flow flat and let themed components return [`blit::Ui`] directly:
//!
//! ```
//! # use blit::{Fit, Size, Ui};
//! # use blit_widget::{Context, scroll::{Scroll, ScrollState}};
//! fn scroll_area<'a, C: Context<Scalar = f32>>(ui: Ui<'a, C>, state: &mut ScrollState<f32>) -> Ui<'a, C> {
//!     let mut parts = Scroll::new(state).begin(ui);
//!     let mut bar = parts.scrollbar();
//!     bar.track.fit(Fit::exact(Size::uniform(8.0)));
//!     bar.thumb().insert(());
//!     parts.content()
//! }
//! ```

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod interact;
pub mod layout;
pub mod popover;
pub mod resize;
pub mod scroll;
pub mod split;
pub mod text_input;

/// how a backend tunes the built-in widgets
pub trait Context: blit::Context {
    /// movement in frame coordinates before a touch becomes a drag
    const SLOP: Self::Scalar;
    /// movement in frame coordinates before a mouse press becomes a drag
    const MOUSE_SLOP: Self::Scalar;
}

pub trait Clipboard {
    fn copy(&mut self, text: &str);
    fn request_paste(&mut self);
    fn paste(&self) -> Option<&str>;
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use blit::{
        FrameInfo, Point, Size, Tree, Ui,
        input::{Input, Modifiers, MouseButton, TouchPhase},
    };

    pub struct TestContext;

    impl blit::Context for TestContext {
        type Scalar = f32;
    }

    impl crate::Context for TestContext {
        const SLOP: f32 = 6.0;
        const MOUSE_SLOP: f32 = 2.0;
    }

    /// builds and lays out one 200 by 200 frame
    pub fn step<O>(tree: &mut Tree<TestContext>, input: Input<f32>, build: impl FnOnce(Ui<'_, TestContext>) -> O) -> O {
        let output = tree.build(
            &mut TestContext,
            FrameInfo::new(Size::uniform(200.0)),
            Duration::ZERO,
            input,
            build,
        );
        tree.layout(&mut TestContext);
        output
    }

    /// a touch with an id, otherwise the primary mouse button
    pub fn pointer(id: Option<u64>, phase: TouchPhase, x: f32, y: f32) -> Input<f32> {
        let position = Point::new(x, y);
        match (id, phase) {
            (Some(id), phase) => Input::Touch { id, position, phase },
            (None, TouchPhase::Down) => Input::MouseDown {
                position,
                button: MouseButton::Primary,
                modifiers: Modifiers::NONE,
            },
            (None, TouchPhase::Move) => Input::MouseMove {
                position,
                modifiers: Modifiers::NONE,
            },
            (None, TouchPhase::Up) => Input::MouseUp {
                position,
                button: MouseButton::Primary,
                modifiers: Modifiers::NONE,
                leave: false,
            },
            (None, TouchPhase::Cancel) => Input::Cancel,
        }
    }
}
