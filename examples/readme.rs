use blit::{KeyboardEvent, Sides};
use blit_tui::{
    Ui,
    color::Color,
    interact,
    layout::{Align, center, flex},
    text::{Text, TextAttributes},
    widgets::block::{Block, Border},
};

fn main() -> std::io::Result<()> {
    // state is plain data that you own
    let mut count = 0;

    // runs every frame and rebuilds the whole ui
    blit_tui::run(|mut ui| {
        // interactions return their response immediately
        let quit = ui.interact(interact::keyboard(|input| match input {
            KeyboardEvent::Text("q") => Some(()),
            _ => None,
        }));
        if quit.is_some() {
            ui.context_mut().quit = true;
        }

        // layouts arrange children, pad insets them
        let mut root = ui.layout(center::new());
        let mut card = root.child().layout(flex::column().gap(1).align(Align::Center)).pad(1);

        // insert draws content on the node itself
        card.insert(Block::new().border(Border::new(Color::BLUE)));
        card.child()
            .insert(Text::new("hello from blit!").attributes(TextAttributes::BOLD));

        // a container borrows its parent until it goes out of scope
        {
            let mut row = card.child().layout(flex::row().gap(2).align(Align::Center));
            if button(row.child().ui(), "-") {
                count -= 1;
            }
            row.child().insert(Text::new(format_args!("{count}")));
            if button(row.child().ui(), "+") {
                count += 1;
            }
        }

        card.child()
            .insert(Text::new("press q to quit").color(Color::DARK_GRAY));
    })
}

// a component is a function that takes a Ui
fn button(mut ui: Ui<'_>, label: &str) -> bool {
    let press = ui.interact(interact::press());
    let color = if press.hovered { Color::LIGHT_BLUE } else { Color::BLUE };

    let mut button = ui.layout(flex::row()).pad(Sides::x(1));
    button.insert(Block::new().background(color));
    button.child().insert(Text::new(label).color(Color::BLACK));
    press.clicked
}
