use std::time::Duration;

use blit::{
    Point, Size, Slop, Tree, Ui,
    input::{
        Input, Modifiers, MouseButton,
        TouchPhase::{self, Cancel, Down, Move, Up},
    },
};

mod interactions;
mod layouts;
mod popover;
mod scroll;
mod scroll_list;

fn new_tree() -> Tree<()> {
    let mut tree = Tree::new(Size::uniform(200.0));
    tree.set_slop(Slop::new().touch(6.0).mouse(2.0));
    tree
}

fn step<O>(tree: &mut Tree<()>, time: Duration, input: Input<f32>, mut build: impl FnMut(Ui<'_, ()>) -> O) -> O {
    let mut output = None;
    tree.build(&mut (), time, input, |ui| output = Some(build(ui)));
    tree.layout(&mut ());
    output.unwrap()
}

fn pointer(id: Option<u64>, phase: TouchPhase, x: f32, y: f32) -> Input<f32> {
    let position = Point::new(x, y);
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
