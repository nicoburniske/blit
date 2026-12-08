use blit::KeyboardEvent;
use blit_tui::{
    color::Color,
    interact,
    layout::{Justify, flex},
    text::{HorizontalAlign, Text, TextAttributes, TextOptions},
    widgets::block::{Block, Border},
};

fn main() -> std::io::Result<()> {
    blit_tui::run(|ui| {
        let mut root = ui.layout(flex::column().gap(1)).pad(1);

        let quit = {
            let mut header = root.child().layout(flex::row().justify(Justify::SpaceBetween)).pad(1);
            header.insert(Block::new().border(Border::new(Color::BLUE)));
            header
                .child()
                .insert(Text::new("hello from blit!").attributes(TextAttributes::BOLD));

            let mut button = header.child().item(flex::item().width(8).height(1)).ui();
            let press = button.interact(interact::press());
            button.insert(Block::new().background(Color::BLUE));
            button.insert(Text::new("quit").options(TextOptions::new().horizontal_align(HorizontalAlign::Center)));
            press.clicked
        };
        let quit_key = root.interact(interact::keyboard(|input| match input {
            KeyboardEvent::Text("q") => Some(()),
            _ => None,
        }));
        if quit || quit_key.is_some() {
            root.context_mut().quit = true;
        }
    })
}
