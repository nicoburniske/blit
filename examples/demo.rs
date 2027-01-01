use blit::{
    Animation, Axis, Constraints, Container, Context, Easing, Id, Layout, Motion, Scalar, Sides, Size, Spring, Tween,
    Ui,
};
use blit_widget::{
    interact,
    layout::{Align, Justify, Sizing, absolute, absolute::Anchor, flex},
    scroll_list,
};

/// applies selection changes before building any option's visuals
pub fn select<'a, C: Context, T: Copy + PartialEq, D>(
    mut ui: Ui<'_, C>,
    selected: &mut T,
    options: &'a [(D, T)],
    layout: impl Layout<C>,
    mut render: impl FnMut(Ui<'_, C>, &'a D, bool, interact::press::Response),
) -> bool {
    let mut clicked = false;
    let items = ui.scope();
    for (index, (_, value)) in options.iter().enumerate() {
        let item = ui.resolve(items, index);
        let press = ui.node(item).interact(interact::press());
        if press.clicked {
            *selected = *value;
            clicked = true;
        }
    }
    let mut group = ui.layout(layout);
    for (index, (data, value)) in options.iter().enumerate() {
        let mut ui = group.child().key(items, index).ui();
        let press = ui.interact(interact::press());
        render(ui, data, *selected == *value, press);
    }
    clicked
}

/// named columns of cards that move by drag and drop
pub fn board<C: Context>(
    mut ui: Ui<'_, C>,
    columns: &mut [(&'static str, Vec<u32>)],
    height: C::Scalar,
    gap: C::Scalar,
    mut lane: impl for<'a> FnMut(Ui<'a, C>, &str) -> Container<'a, C, flex::Layout<C::Scalar>>,
    mut card: impl FnMut(Ui<'_, C>, Option<u32>, bool),
) {
    let spring = Spring::new(0.350, 0.15);
    let item = || flex::item().height(height);
    // cards are keyed in the board rather than their column so they keep their state across columns
    let (lanes, tiles) = (ui.scope(), ui.scope());
    let mut board = ui.layout(flex::row().gap(gap).align(Align::Stretch));
    let mut dragged = None;
    for (index, (name, cards)) in columns.iter().enumerate() {
        let ui = board.child().key(lanes, index).item(flex::item().grow()).ui();
        let mut column = lane(ui, name);
        for &id in cards {
            let node_id = column.resolve(tiles, id);
            let response = column.node(node_id).interact(interact::drag());
            if response.active {
                dragged = Some((id, response.position));
            }
            // it stays lifted on the release frame and lands from there the next
            let Some(area) = (response.active || response.released)
                .then(|| column.node(node_id).area())
                .flatten()
            else {
                let mut ui = column.child().key(tiles, id).item(item()).ui();
                ui.motion(Motion::new(spring).position().lift(Id::ROOT));
                card(ui, Some(id), false);
                continue;
            };
            let mut ui = column.child().key(tiles, id).place(
                Id::ROOT,
                absolute::place()
                    .x(area.x + response.delta.x)
                    .y(area.y + response.delta.y),
            );
            // no properties so it follows the pointer exactly and keeps its motion state
            ui.constrain(Constraints::tight(area.size()))
                .parent(Id::ROOT)
                .z_index(1)
                .motion(Motion::new(spring));
            card(ui, Some(id), true);
            // the gap where it lands
            card(column.child().item(item()).ui(), None, false);
        }
    }
    // the dragged card moves to the column under the pointer after the other cards above the pointer
    if let Some((id, pointer)) = dragged
        && let Some(column) = (0..columns.len()).position(|index| {
            let lane = board.resolve(lanes, index);
            board.node(lane).area().is_some_and(|area| area.contains(pointer))
        })
    {
        let row = columns[column]
            .1
            .iter()
            .filter(|&&other| other != id)
            .filter(|&&other| {
                let tile = board.resolve(tiles, other);
                board
                    .node(tile)
                    .area()
                    .is_some_and(|area| area.y.lerp(area.y + area.height, 0.5) < pointer.y)
            })
            .count();
        for (_, cards) in columns.iter_mut() {
            cards.retain(|&other| other != id);
        }
        columns[column].1.insert(row, id);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasLayout {
    #[default]
    Flex,
    Wrap,
    Grid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemSizing {
    #[default]
    Fixed,
    Fit,
    Grow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transition {
    Off,
    #[default]
    Spring,
    Tween,
}

impl Transition {
    pub fn animation(self) -> Animation {
        let duration = 0.25;
        match self {
            Self::Off => Animation::default(),
            Self::Spring => Animation::Spring(Spring::new(duration, 0.2).rest_distance(0.01).rest_speed(0.01)),
            Self::Tween => Animation::Tween(Tween::new(duration, Easing::EASE_IN_OUT)),
        }
    }

    pub fn motion(self) -> Option<Motion> {
        match self {
            Self::Off => None,
            _ => Some(Motion::new(self.animation()).layout()),
        }
    }
}

pub struct ScrollDemo<T> {
    pub axis: Axis,
    pub count: Option<usize>,
    pub transition: Transition,
    pub list: scroll_list::State<T>,
}

impl<T: Default> Default for ScrollDemo<T> {
    fn default() -> Self {
        Self {
            axis: Axis::Vertical,
            count: Some(1_000),
            transition: Transition::default(),
            list: scroll_list::State::default(),
        }
    }
}

impl<T: Scalar> ScrollDemo<T> {
    pub fn far_target(&self) -> (usize, &'static str) {
        match self.count {
            Some(100) => (50, "To 50"),
            Some(1_000) => (500, "To 500"),
            Some(_) => (50_000, "To 50k"),
            None => (500, "To 500"),
        }
    }

    pub fn animation(&self) -> Animation {
        match self.transition {
            Transition::Off => Animation::default(),
            Transition::Spring => Animation::Spring(Spring::new(0.45, 0.0).rest_distance(0.01).rest_speed(0.01)),
            Transition::Tween => Animation::Tween(Tween::new(0.45, Easing::EASE_OUT_EXPO)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasConfig {
    pub layout: CanvasLayout,
    pub axis: Axis,
    pub justify: Justify,
    pub align: Align,
    pub sizing: ItemSizing,
    pub zoom: f32,
    pub gap_steps: u8,
    pub padding_steps: u8,
    pub transition: Transition,
}

impl Default for CanvasConfig {
    fn default() -> Self {
        Self {
            layout: CanvasLayout::Flex,
            axis: Axis::Horizontal,
            justify: Justify::Start,
            align: Align::Center,
            sizing: ItemSizing::Fixed,
            zoom: 1.0,
            gap_steps: 1,
            padding_steps: 1,
            transition: Transition::Spring,
        }
    }
}

impl CanvasConfig {
    pub fn padding<T: Scalar>(self, unit: Size<T>) -> Sides<T> {
        let steps = f32::from(self.padding_steps) * self.zoom;
        Sides::xy(
            T::from_f32(steps * unit.width.to_f32()),
            T::from_f32(steps * unit.height.to_f32()),
        )
    }

    pub fn gap<T: Scalar>(self, axis: Axis, unit: Size<T>) -> T {
        T::from_f32(f32::from(self.gap_steps) * self.zoom * axis.extent(unit).to_f32())
    }

    pub fn item_sizing<T: Scalar>(self, index: usize, unit: Size<T>) -> (Sizing<T>, Sizing<T>, Constraints<T>) {
        let main_steps = 3.0 + (index % 5) as f32;
        let cross_steps = 3.0 + (index % 4) as f32;
        let main_unit = self.axis.extent(unit).to_f32();
        let cross_unit = self.axis.other().extent(unit).to_f32();
        let natural_main = T::from_f32(main_steps * main_unit * self.zoom);
        let natural_cross = T::from_f32(cross_steps * cross_unit * self.zoom);
        let (main, constraints) = match self.sizing {
            ItemSizing::Fixed => (Sizing::Fixed(natural_main), Constraints::new()),
            ItemSizing::Fit => (
                Sizing::Fit,
                Constraints::new()
                    .min_axis(self.axis, T::from_f32(2.0 * main_unit))
                    .max_axis(self.axis, natural_main),
            ),
            ItemSizing::Grow => (
                Sizing::Grow,
                Constraints::new().min_axis(self.axis, T::from_f32(2.0 * main_unit)),
            ),
        };
        let cross = if self.align == Align::Stretch {
            Sizing::Fit
        } else {
            Sizing::Fixed(natural_cross)
        };
        match self.axis {
            Axis::Horizontal => (main, cross, constraints),
            Axis::Vertical => (cross, main, constraints),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemSpec {
    pub label: &'static str,
    pub rows: u32,
    pub columns: u32,
    pub badge: Option<Anchor>,
}

pub const ITEMS: [ItemSpec; 10] = [
    ItemSpec {
        label: "1",
        rows: 2,
        columns: 2,
        badge: Some(Anchor::TopRight),
    },
    ItemSpec {
        label: "2",
        rows: 1,
        columns: 1,
        badge: None,
    },
    ItemSpec {
        label: "3",
        rows: 1,
        columns: 2,
        badge: None,
    },
    ItemSpec {
        label: "4",
        rows: 1,
        columns: 1,
        badge: None,
    },
    ItemSpec {
        label: "5",
        rows: 1,
        columns: 2,
        badge: Some(Anchor::BottomLeft),
    },
    ItemSpec {
        label: "6",
        rows: 2,
        columns: 1,
        badge: None,
    },
    ItemSpec {
        label: "7",
        rows: 1,
        columns: 2,
        badge: None,
    },
    ItemSpec {
        label: "8",
        rows: 2,
        columns: 2,
        badge: None,
    },
    ItemSpec {
        label: "9",
        rows: 1,
        columns: 1,
        badge: None,
    },
    ItemSpec {
        label: "10",
        rows: 1,
        columns: 1,
        badge: Some(Anchor::BottomRight),
    },
];
