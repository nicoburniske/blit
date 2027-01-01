use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    time::Duration,
};

use blit::{
    Animation, Axis, CaptureCx, Constraints, Contact, ContactId, ContactSource, Context, Corners, Easing, Id, Interact,
    InteractCx, Intrinsic, Layout, LayoutCx, Motion,
    Phase::{Cancelled, Ended, Held, Started},
    Place, PlaceCx, Point, Rect, Scope, Size, Spring, Tree, Tween,
    input::{
        Input, Modifiers, MouseButton, ScrollPhase, TouchPhase,
        TouchPhase::{Cancel, Down, Move, Up},
    },
};

mod animation;
mod bump;
mod interact;
mod tree;

type Ui<'a> = blit::Ui<'a, TestContext>;

struct TestContext {
    commands: Vec<Command>,
    prepared: usize,
    duplicates: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command {
    Paint(char, Rect<f32>),
    PushClip(Rect<f32>),
    PopClip,
}

use Command::{Paint, PopClip, PushClip};

impl Context for TestContext {
    type Scalar = f32;
    type Platform = Self;

    fn platform(&self) -> &Self {
        self
    }

    fn platform_mut(&mut self) -> &mut Self {
        self
    }

    fn duplicate_key(&mut self, _: Scope, _: u64, location: &'static std::panic::Location<'static>) {
        self.duplicates.push(location.line());
    }
}

/// reports up to two contacts this widget may use, capturing those its predicate accepts
#[derive(Clone, Copy)]
struct Watch(fn(&Contact<f32>) -> bool);

const WATCH: Watch = Watch(|_| false);
const CAPTURE: Watch = Watch(|_| true);

#[derive(Clone, Copy, Debug, PartialEq)]
struct SeenContact {
    id: ContactId,
    source: ContactSource,
    phase: blit::Phase,
    delta: Point<f32>,
}

impl Interact<f32> for Watch {
    type State = ();
    /// each contact with whether this interaction captured it
    type Response = [Option<(SeenContact, bool)>; 2];

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, f32>) -> Self::Response {
        let mut seen = [None; 2];
        for (seen, contact) in seen.iter_mut().zip(cx.contacts()) {
            *seen = Some((
                SeenContact {
                    id: contact.id,
                    source: contact.source,
                    phase: contact.phase,
                    delta: contact.delta,
                },
                contact.owned,
            ));
        }
        seen
    }

    fn capture(&self, _: &mut (), cx: &mut CaptureCx<'_, f32>) {
        for contact in cx.contacts() {
            if (self.0)(&contact) {
                cx.capture(contact.id);
            }
        }
    }
}

fn tree(size: Size<f32>) -> (Tree<TestContext>, TestContext) {
    (
        Tree::new(size),
        TestContext {
            commands: Vec::new(),
            prepared: 0,
            duplicates: Vec::new(),
        },
    )
}

fn render<O>(tree: &mut Tree<TestContext>, context: &mut TestContext, build: impl FnMut(Ui<'_>) -> O) -> O {
    render_inputs(tree, context, Duration::ZERO, [Input::None], build)
}

fn render_inputs<O>(
    tree: &mut Tree<TestContext>,
    context: &mut TestContext,
    time: Duration,
    inputs: impl IntoIterator<Item = Input<f32>>,
    mut build: impl FnMut(Ui<'_>) -> O,
) -> O {
    context.commands.clear();
    let mut inputs = inputs.into_iter();
    let mut input = inputs.next().unwrap_or(Input::None);
    let output = loop {
        let mut output = None;
        tree.build(context, time, input, |ui| output = Some(build(ui)));
        tree.layout(context);
        match inputs.next() {
            Some(next) => input = next,
            None => break output.unwrap(),
        }
    };
    tree.paint(
        context,
        |cx, area, _| cx.commands.push(PushClip(area)),
        |cx| cx.commands.push(PopClip),
    );
    output
}

struct Fill(char, Size<f32>);

impl blit::Content<TestContext> for Fill {
    fn insert(self, ui: &mut Ui<'_>) {
        ui.intrinsic(self.1);
        ui.paint(move |cx, area| {
            cx.context_mut().commands.push(Command::Paint(self.0, area));
        });
    }
}

struct Overlay;

impl Layout<TestContext> for Overlay {
    type Item = ();

    fn measure(&self, cx: &mut LayoutCx<'_, TestContext>, axis: Axis) -> Intrinsic<f32> {
        let mut extent = Intrinsic::ZERO;
        for child in cx.children() {
            extent = extent.max(cx.intrinsic(child, axis));
        }
        extent
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, TestContext>, axis: Axis, extent: f32) {
        for child in cx.children() {
            let child_extent = cx.set_extent(child, cx.intrinsic(child, axis).natural.min(extent));
            cx.set_offset(child, (extent - child_extent) / 2.0);
        }
    }
}

struct Column;

impl Layout<TestContext> for Column {
    type Item = f32;

    fn measure(&self, cx: &mut LayoutCx<'_, TestContext, f32>, axis: Axis) -> Intrinsic<f32> {
        let mut extent = Intrinsic::ZERO;
        for child in cx.children() {
            let child_intrinsic = cx.intrinsic(child, axis);
            match axis {
                Axis::Horizontal => extent = extent.max(child_intrinsic),
                Axis::Vertical => {
                    let gap = *cx.item(child);
                    extent.min += gap + child_intrinsic.min;
                    extent.natural += gap + child_intrinsic.natural;
                }
            }
        }
        extent
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, TestContext, f32>, axis: Axis, extent: f32) {
        let mut y = 0.0;
        for child in cx.children() {
            let child_extent = cx.set_extent(child, cx.intrinsic(child, axis).natural.min(extent));
            match axis {
                Axis::Horizontal => cx.set_offset(child, 0.0),
                Axis::Vertical => {
                    y += *cx.item(child);
                    cx.set_offset(child, y);
                    y += child_extent;
                }
            }
        }
    }
}

struct Fixed(Size<f32>);

impl Layout<TestContext> for Fixed {
    type Item = ();

    fn measure(&self, _cx: &mut LayoutCx<'_, TestContext>, axis: Axis) -> Intrinsic<f32> {
        Intrinsic::exact(axis.extent(self.0))
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, TestContext>, axis: Axis, extent: f32) {
        for child in cx.children() {
            cx.set_extent(child, cx.intrinsic(child, axis).natural.min(extent));
            cx.set_offset(child, 0.0);
        }
    }
}

/// positions from the target size under unbounded constraints
struct At(fn(Size<f32>) -> Point<f32>);

impl Place<TestContext> for At {
    fn place(&self, cx: &mut PlaceCx<'_, TestContext>, target: Rect<f32>) -> Point<f32> {
        cx.layout(Constraints::new());
        let offset = (self.0)(target.size());
        Point::new(target.x + offset.x, target.y + offset.y)
    }
}

/// fills the visual parent
struct Full(fn(Size<f32>) -> Point<f32>);

impl Place<TestContext> for Full {
    fn place(&self, cx: &mut PlaceCx<'_, TestContext>, target: Rect<f32>) -> Point<f32> {
        cx.layout(Constraints::tight(cx.parent().size()));
        let offset = (self.0)(target.size());
        Point::new(target.x + offset.x, target.y + offset.y)
    }
}

struct Rects;

impl Layout<TestContext> for Rects {
    type Item = Rect<f32>;

    fn measure(&self, _: &mut LayoutCx<'_, TestContext, Rect<f32>>, _: Axis) -> Intrinsic<f32> {
        Intrinsic::ZERO
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, TestContext, Rect<f32>>, axis: Axis, _: f32) {
        for child in cx.children() {
            let rect = *cx.item(child);
            cx.set_extent(child, axis.extent(rect.size()));
            cx.set_offset(
                child,
                match axis {
                    Axis::Horizontal => rect.x,
                    Axis::Vertical => rect.y,
                },
            );
        }
    }
}

struct Content(&'static str, Size<f32>);

impl blit::Content<TestContext> for Content {
    fn insert(self, ui: &mut Ui<'_>) {
        for glyph in self.0.chars() {
            ui.context_mut().prepared += 1;
            ui.insert(Fill(glyph, self.1));
        }
    }
}

struct Probe {
    result: Rc<Cell<ProbeResult>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ProbeResult {
    paints: usize,
    drops: usize,
    area: Rect<f32>,
}

impl Layout<TestContext> for Probe {
    type Item = ();
    fn measure(&self, _: &mut LayoutCx<'_, TestContext>, _: Axis) -> Intrinsic<f32> {
        Intrinsic::ZERO
    }
    fn distribute(&self, _: &mut LayoutCx<'_, TestContext>, _: Axis, _: f32) {}
}

impl blit::Content<TestContext> for Probe {
    fn insert(self, ui: &mut Ui<'_>) {
        ui.intrinsic(Size::uniform(1.0));
        ui.paint(move |cx, area| {
            let mut result = self.result.get();
            result.paints += 1;
            result.area = area;
            self.result.set(result);
            cx.context_mut().commands.push(Command::Paint('P', area));
        });
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let mut result = self.result.get();
        result.drops += 1;
        self.result.set(result);
    }
}

struct Temporary;

impl Layout<TestContext> for Temporary {
    type Item = ();
    fn measure(&self, cx: &mut LayoutCx<'_, TestContext>, axis: Axis) -> Intrinsic<f32> {
        cx.context_mut().prepared += 1;
        let marker = cx.context().prepared;
        let mut scratch = cx.scratch().alloc(1);
        scratch.push(marker);
        let size = ().measure(cx, axis);
        assert_eq!(scratch[0], marker);
        size
    }
    fn distribute(&self, cx: &mut LayoutCx<'_, TestContext>, axis: Axis, extent: f32) {
        ().distribute(cx, axis, extent);
    }
}

struct SharedItems(usize);

impl Layout<TestContext> for SharedItems {
    type Item = Rc<()>;
    fn measure(&self, cx: &mut LayoutCx<'_, TestContext, Rc<()>>, _: Axis) -> Intrinsic<f32> {
        assert_eq!(cx.children().count(), self.0);
        let first = Rc::as_ptr(cx.item(cx.children().next().unwrap()));
        for child in cx.children() {
            assert_eq!(Rc::as_ptr(cx.item(child)), first);
        }
        Intrinsic::ZERO
    }
    fn distribute(&self, cx: &mut LayoutCx<'_, TestContext, Rc<()>>, axis: Axis, extent: f32) {
        for child in cx.children() {
            cx.set_extent(child, cx.intrinsic(child, axis).natural.min(extent));
            cx.set_offset(child, 0.0);
        }
    }
}

fn pointer(id: Option<u64>, phase: TouchPhase, position: [f32; 2]) -> Input<f32> {
    let position = Point::new(position[0], position[1]);
    match (id, phase) {
        (Some(id), phase) => Input::Touch { id, position, phase },
        (None, Down) => Input::MouseDown {
            position,
            button: MouseButton::Primary,
            modifiers: Modifiers::NONE,
        },
        (None, Move) => Input::MouseMove {
            position,
            modifiers: Modifiers::NONE,
        },
        (None, Up) => Input::MouseUp {
            position,
            button: MouseButton::Primary,
            modifiers: Modifiers::NONE,
            leave: false,
        },
        (None, Cancel) => Input::Cancel,
    }
}
