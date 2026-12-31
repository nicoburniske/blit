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
//! # use blit::{Context, Fit, Size, Ui};
//! # use blit_widget::{Scroll, scroll};
//! fn scroll_area<'a, C: Context<Scalar = f32>>(ui: Ui<'a, C>, state: &mut scroll::State<f32>) -> Ui<'a, C> {
//!     let mut parts = Scroll::new(state).begin(ui);
//!     if let Some(mut bar) = parts.scrollbar() {
//!         bar.track.fit(Fit::exact(Size::uniform(8.0)));
//!         bar.thumb().insert(());
//!     }
//!     parts.content()
//! }
//! ```

#![no_std]

extern crate alloc;

pub mod interact;
pub mod layout;
pub mod popover;
pub mod resize;
pub mod scroll;
pub mod scroll_list;
pub mod split;
pub mod text_input;

pub use self::{popover::Popover, resize::Resize, scroll::Scroll, scroll_list::ScrollList, split::Split};
