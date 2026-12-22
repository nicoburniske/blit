use blit::{Animation, Axis, Container, Context, Rect, Scalar, Scope, Ui};

use super::{
    CONTENT, Goal, Request, ScrollItem, ScrollLayout, ScrollState, TRACK, ThumbPlace, ThumbProgress, animate, update,
};

blit::builder! {
    /// use for arbitrary content such as forms and small collections
    /// builds all content every frame
    pub struct Scroll<'a, T: Scalar> {
        new(state: &'a mut ScrollState<T>),
        axis: Axis = Axis::Vertical,
        #[into]
        animation: Animation = Animation::default(),
        scroll_speed: f32 = 1.0,
        inertia_friction: f32 = 2.5,
        minimum_thumb_extent: T = T::from_f32(1.0),
        /// scrollbars cover the content instead of taking space beside it
        floating: bool = false,
    }
}

impl<T: Scalar> Scroll<'_, T> {
    pub fn begin<C>(self, mut ui: Ui<'_, C>) -> ScrollParts<'_, C>
    where
        C: Context<Scalar = T>,
    {
        let Self {
            state,
            axis,
            animation,
            scroll_speed,
            inertia_friction,
            minimum_thumb_extent,
            floating,
        } = self;
        let parts = ui.scope();
        let content_id = ui.resolve(parts, CONTENT);
        let (thumb_active, viewport_known) = update(state, &mut ui, parts, axis, scroll_speed, inertia_friction);
        if !viewport_known {
            ui.discard_frame();
        }
        // a focus change reveals the focused node wherever it is
        if ui.focus_moved()
            && let Some(focused) = ui.focus_within()
        {
            let content = ui.node(content_id).area();
            if let Some(content) = content
                && let Some(node) = ui.node(focused).area()
            {
                state.scroll_to(reveal_offset(state, axis, content, node));
            }
        }
        match state.request.target {
            Goal::Node(target) => {
                let revealed = ui.node(content_id).area().zip(ui.node(target).area());
                match revealed {
                    Some((content, node)) => {
                        state.request.target = Goal::Offset(reveal_offset(state, axis, content, node));
                        animate(state, &mut ui, animation, viewport_known);
                    }
                    None if core::mem::replace(&mut state.request.missed, true) => state.request = Request::default(),
                    None => ui.discard_frame(),
                }
            }
            _ => animate(state, &mut ui, animation, viewport_known),
        }
        let offset = state.offset;
        let maximum = state.maximum_offset();
        // from the previous layout so the thumb trails content changes by a frame
        let progress = (maximum > T::ZERO).then(|| ThumbProgress {
            position: offset.clamp(T::ZERO, maximum).to_f32() / maximum.to_f32(),
            visible_fraction: state.viewport_extent.to_f32() / state.content_extent.to_f32(),
        });
        ui.clip();
        let viewport = ui.layout(ScrollLayout {
            axis,
            offset,
            viewport_extent: state.viewport_extent,
            floating,
        });
        ScrollParts {
            viewport,
            parts,
            axis,
            minimum: minimum_thumb_extent,
            floating,
            thumb_active,
            progress,
        }
    }
}

#[must_use]
pub struct ScrollParts<'ui, C: Context> {
    viewport: Container<'ui, C, ScrollLayout<C::Scalar>>,
    parts: Scope,
    axis: Axis,
    minimum: C::Scalar,
    floating: bool,
    thumb_active: bool,
    progress: Option<ThumbProgress>,
}

impl<'ui, C: Context> ScrollParts<'ui, C> {
    /// builds the scrollbar while the content overflows the viewport
    pub fn scrollbar(&mut self) -> Option<super::ScrollBar<'_, C>> {
        let progress = self.progress?;
        let mut track = self
            .viewport
            .child()
            .key(self.parts, TRACK)
            .item(ScrollItem::Track)
            .ui();
        if self.floating {
            track.z_index(1);
        }
        Some(super::ScrollBar {
            track,
            active: self.thumb_active,
            parts: self.parts,
            place: ThumbPlace {
                axis: self.axis,
                minimum: self.minimum,
                progress,
            },
        })
    }

    pub fn content(self) -> Ui<'ui, C> {
        self.viewport
            .into_child()
            .key(self.parts, CONTENT)
            .item(ScrollItem::Content)
            .ui()
    }
}

/// the offset that moves the least to bring `node` into view, from previous layout areas
fn reveal_offset<T: Scalar>(state: &ScrollState<T>, axis: Axis, content: Rect<T>, node: Rect<T>) -> T {
    let start = match axis {
        Axis::Horizontal => node.x - content.x,
        Axis::Vertical => node.y - content.y,
    };
    let end = start.endpoint(axis.extent(node.size()));
    state.offset.clamp((end - state.viewport_extent).min(start), start)
}
