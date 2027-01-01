use blit::{Axis, Container, Context, LayoutCx, Scalar, Scope, Size, Ui};

use crate::interact;

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct State<T> {
        new(),
        #[into]
        width: Option<T> = None,
        #[into]
        height: Option<T> = None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Right,
    Bottom,
    Corner,
}

/// grip node handle and interaction state
#[must_use]
pub struct Grip<'a, C: Context> {
    pub ui: Ui<'a, C>,
    pub edge: Edge,
    pub hovered: bool,
    /// pressed or being dragged
    pub active: bool,
}

#[derive(Clone, Copy)]
struct GripState {
    edge: Edge,
    hovered: bool,
    active: bool,
}

blit::builder! {
    pub struct Resize<'a, T: Scalar> {
        new(state: &'a mut State<T>),
        grip_size: Size<T> = Size::uniform(T::from_f32(1.0)),
    }
}

impl<T: Scalar> Resize<'_, T> {
    pub fn begin<C>(self, mut ui: Ui<'_, C>) -> Parts<'_, C>
    where
        C: Context<Scalar = T>,
    {
        let state = self.state;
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
        let (right, right_delta) = grip_input(1, Edge::Right);
        let (bottom, bottom_delta) = grip_input(2, Edge::Bottom);
        let (corner, corner_delta) = grip_input(3, Edge::Corner);
        if let Some(area) = ui.area() {
            let dx = right_delta.x + corner_delta.x;
            if dx != T::ZERO {
                state.width = Some(area.width + dx);
            }
            let dy = bottom_delta.y + corner_delta.y;
            if dy != T::ZERO {
                state.height = Some(area.height + dy);
            }
        }
        let shell = ui.layout(Layout {
            size: Size::new(state.width, state.height),
            grip_size: self.grip_size.max(Size::ZERO),
        });
        Parts {
            shell,
            scope,
            grips: [right, bottom, corner],
            next: 0,
        }
    }
}

#[must_use]
pub struct Parts<'a, C: Context> {
    shell: Container<'a, C, Layout<C::Scalar>>,
    scope: Scope,
    grips: [GripState; 3],
    next: u8,
}

impl<'a, C: Context> Parts<'a, C> {
    pub fn next_grip(&mut self) -> Option<Grip<'_, C>> {
        let index = self.next as usize;
        let &(item, key) = [(Item::Right, 1u8), (Item::Bottom, 2), (Item::Corner, 3)].get(index)?;
        self.next += 1;
        let grip = self.grips[index];
        let mut ui = self.shell.child().key(self.scope, key).item(item).ui();
        ui.clip();
        Some(Grip {
            ui,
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
    size: Size<Option<T>>,
    grip_size: Size<T>,
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Layout<C> for Layout<T> {
    type Item = Item;

    fn measure(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> blit::Intrinsic<T> {
        let content = cx
            .children()
            .find(|&child| matches!(*cx.item(child), Item::Content))
            .map_or(blit::Intrinsic::ZERO, |child| cx.intrinsic(child, axis));
        let min = content.min.max(axis.extent(self.grip_size));
        let natural = axis.extent(self.size).unwrap_or(content.natural).max(min);
        blit::Intrinsic::new(min, natural)
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: T) {
        let grip = axis.extent(self.grip_size).min(extent);
        for child in cx.children() {
            let (assigned, offset, z_index) = match (*cx.item(child), axis) {
                (Item::Content, _) => (extent, T::ZERO, 0),
                (Item::Right, Axis::Horizontal) | (Item::Bottom, Axis::Vertical) => (grip, extent - grip, 1),
                (Item::Right, Axis::Vertical) | (Item::Bottom, Axis::Horizontal) => {
                    ((extent - grip - grip).max(T::ZERO), grip, 1)
                }
                (Item::Corner, _) => (grip, extent - grip, 2),
            };
            cx.set_extent(child, assigned);
            cx.set_offset(child, offset);
            cx.set_child_z_index(child, z_index);
        }
    }
}
