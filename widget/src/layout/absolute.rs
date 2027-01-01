use blit::{Axis, Constraints, Context, PlaceCx, Point, Rect, Scalar, Size};

pub fn place<T: Scalar>() -> Place<T> {
    Place::new()
}

blit::builder! {
    /// positions with x and y offsets from anchors on the target
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Place<T: Scalar> {
        new(),
        target_anchor: Anchor = Anchor::TopLeft,
        child_anchor: Anchor = Anchor::TopLeft,
        x: T = T::ZERO,
        y: T = T::ZERO,
        width: Sizing = Sizing::Fit,
        height: Sizing = Sizing::Fit,
        /// mirrors an axis that overflows the screen
        flip: bool = false,
        /// shifts into the screen after flipping
        clamp: bool = false,
    }
}

/// sizing for an out of flow node on one axis
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sizing {
    /// shrink to content, capped at the visual parent
    #[default]
    Fit,
    /// fraction of the visual parent
    Parent(f32),
    /// fraction of the target
    Target(f32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Place<C> for Place<T> {
    fn place(&self, cx: &mut PlaceCx<'_, C>, target: Rect<T>) -> Point<T> {
        let scale = |extent: T, fraction: f32| {
            assert!(fraction.is_finite() && fraction >= 0.0);
            T::from_f32(extent.to_f32() * fraction)
        };
        let range = |sizing: Sizing, parent: T, target: T| match sizing {
            Sizing::Fit => (T::ZERO, parent),
            Sizing::Parent(fraction) => {
                let size = scale(parent, fraction);
                (size, size)
            }
            Sizing::Target(fraction) => {
                let size = scale(target, fraction);
                (size, size)
            }
        };
        let parent = cx.parent().size();
        let width = range(self.width, parent.width, target.width);
        let height = range(self.height, parent.height, target.height);
        let size = cx.layout(Constraints {
            min: Size::new(width.0, height.0),
            max: Size::new(width.1, height.1),
        });
        let anchor = |anchor| match anchor {
            Anchor::TopLeft => Point::new(0.0, 0.0),
            Anchor::Top => Point::new(0.5, 0.0),
            Anchor::TopRight => Point::new(1.0, 0.0),
            Anchor::Left => Point::new(0.0, 0.5),
            Anchor::Center => Point::new(0.5, 0.5),
            Anchor::Right => Point::new(1.0, 0.5),
            Anchor::BottomLeft => Point::new(0.0, 1.0),
            Anchor::Bottom => Point::new(0.5, 1.0),
            Anchor::BottomRight => Point::new(1.0, 1.0),
        };
        let target_anchor = anchor(self.target_anchor);
        let child_anchor = anchor(self.child_anchor);
        let screen = cx.screen();
        let axis = |axis: Axis, offset: T, target_anchor: f32, child_anchor: f32| {
            let (start, screen_start) = match axis {
                Axis::Horizontal => (target.x, screen.x),
                Axis::Vertical => (target.y, screen.y),
            };
            let extent = axis.extent(target.size());
            let screen_end = screen_start.endpoint(axis.extent(screen.size()));
            let position = |size: T, target_anchor: f32, child_anchor: f32, offset: T| {
                let from = if target_anchor == 1.0 { extent } else { T::ZERO }
                    - if child_anchor == 1.0 { size } else { T::ZERO };
                let to = if target_anchor == 0.0 { T::ZERO } else { extent }
                    - if child_anchor == 0.0 { T::ZERO } else { size };
                start + from.lerp(to, 0.5) + offset
            };
            let size = axis.extent(size);
            let overflows = |target_anchor, child_anchor, offset| {
                let position = position(size, target_anchor, child_anchor, offset);
                position < screen_start || position.endpoint(size) > screen_end
            };
            let mut result = position(size, target_anchor, child_anchor, offset);
            if self.flip
                && overflows(target_anchor, child_anchor, offset)
                && !overflows(1.0 - target_anchor, 1.0 - child_anchor, T::ZERO - offset)
            {
                result = position(size, 1.0 - target_anchor, 1.0 - child_anchor, T::ZERO - offset);
            }
            if self.clamp {
                result = result.min(screen_end - size).max(screen_start);
            }
            result
        };
        Point::new(
            axis(Axis::Horizontal, self.x, target_anchor.x, child_anchor.x),
            axis(Axis::Vertical, self.y, target_anchor.y, child_anchor.y),
        )
    }
}
