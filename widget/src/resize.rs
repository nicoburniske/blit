use blit::{Axis, Container, LayoutCx, Scalar, Scope, Size, Ui};

use crate::{Context, interact};

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ResizeState<T> {
        new(),
        #[into]
        size: Option<Size<T>> = None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEdge {
    Right,
    Bottom,
    Corner,
}

/// grip node handle and interaction state
#[must_use]
pub struct ResizeGrip<'a, C: Context> {
    pub ui: Ui<'a, C>,
    pub edge: ResizeEdge,
    pub hovered: bool,
    /// pressed or being dragged
    pub active: bool,
}

#[derive(Clone, Copy)]
struct GripState {
    edge: ResizeEdge,
    hovered: bool,
    active: bool,
}

blit::builder! {
    pub struct Resize<'a, T: Scalar> {
        new(state: &'a mut ResizeState<T>),
        grip_size: Size<T> = Size::uniform(T::from_f32(1.0)),
    }
}

impl<T: Scalar> Resize<'_, T> {
    pub fn begin<'a, C>(self, mut ui: Ui<'a, C>) -> ResizeParts<'a, C>
    where
        C: Context<Scalar = T>,
    {
        let state = self.state;
        let previous = ui.area();
        let scope = ui.scope();
        let mut grip_input = |key: u8, edge| {
            let id = ui.resolve(scope, key);
            let mut part = ui.node(id);
            let (press, drag) = (part.interact(interact::press()), part.interact(interact::drag()));
            let grip = GripState {
                edge,
                hovered: press.hovered,
                active: press.active || drag.active,
            };
            (grip, drag.delta)
        };
        let (right, right_delta) = grip_input(1, ResizeEdge::Right);
        let (bottom, bottom_delta) = grip_input(2, ResizeEdge::Bottom);
        let (corner, corner_delta) = grip_input(3, ResizeEdge::Corner);
        let delta = Size::new(right_delta.x + corner_delta.x, bottom_delta.y + corner_delta.y);
        if delta != Size::ZERO {
            let base = previous.map(|area| area.size()).or(state.size).unwrap_or(Size::ZERO);
            let next = base + delta;
            state.size = Some(Size::new(next.width.max(T::ZERO), next.height.max(T::ZERO)));
        }
        let shell = ui.layout(Layout {
            size: state.size,
            grip_size: self.grip_size,
        });
        ResizeParts {
            shell,
            scope,
            grips: [right, bottom, corner],
            next: 0,
        }
    }
}

#[must_use]
pub struct ResizeParts<'a, C: Context> {
    shell: Container<'a, C, Layout<C::Scalar>>,
    scope: Scope,
    grips: [GripState; 3],
    next: u8,
}

impl<'a, C: Context> ResizeParts<'a, C> {
    pub fn next_grip(&mut self) -> Option<ResizeGrip<'_, C>> {
        let index = self.next as usize;
        let &(item, key) = [(Item::Right, 1u8), (Item::Bottom, 2), (Item::Corner, 3)].get(index)?;
        self.next += 1;
        let grip = self.grips[index];
        Some(ResizeGrip {
            ui: self.shell.child().key(self.scope, key).item(item).ui(),
            edge: grip.edge,
            hovered: grip.hovered,
            active: grip.active,
        })
    }

    pub fn content(self) -> Ui<'a, C> {
        self.shell.into_child().item(Item::Content).ui()
    }
}

#[derive(Clone, Copy, Default)]
enum Item {
    #[default]
    Content,
    Right,
    Bottom,
    Corner,
}

#[derive(Clone, Copy)]
struct Layout<T> {
    size: Option<Size<T>>,
    grip_size: Size<T>,
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Layout<C> for Layout<T> {
    type Item = Item;

    fn fit(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> blit::Fit<T> {
        if let Some(size) = self.size {
            return blit::Fit::exact(axis.extent(size).max(T::ZERO));
        }
        cx.children()
            .find(|&child| matches!(*cx.item(child), Item::Content))
            .map_or(blit::Fit::ZERO, |child| cx.fit(child, axis))
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: T) {
        let grip = axis.extent(self.grip_size).max(T::ZERO).min(extent);
        for child in cx.children() {
            let (assigned, offset, z_index) = match (*cx.item(child), axis) {
                (Item::Content, _) => (extent, T::ZERO, 0),
                (Item::Right, Axis::Horizontal) | (Item::Bottom, Axis::Vertical) => (grip, extent - grip, 1),
                (Item::Right, Axis::Vertical) | (Item::Bottom, Axis::Horizontal) => (extent, T::ZERO, 1),
                (Item::Corner, _) => (grip, extent - grip, 2),
            };
            cx.set_extent(child, assigned);
            cx.set_offset(child, offset);
            cx.set_child_z_index(child, z_index);
        }
    }
}
