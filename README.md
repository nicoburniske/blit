# blit

blit is an experimental immediate-mode ui toolkit for rust.

the core is ~5k lines of `no_std`, zero-dependency rust with a fast, composable api for layout, interaction and animation.

https://github.com/user-attachments/assets/0350260c-592f-4337-b541-9762faf7a96d

## try it

terminal:

```sh
nix develop --command cargo run --example tui-demo
```

desktop + CPU:

```sh
nix develop --command cargo run --release --example desktop-demo
```

desktop + GPU:

```sh
nix develop --command cargo run -p blit-demo --no-default-features --features wgpu --release --example desktop-demo
```

## example

each frame, blit:

- builds widgets into a tree of nodes
- solves layouts and assigns final rectangles
- paints each node (usually recording draw commands) with its resolved area

```rust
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
```

## install

tui:

```sh
cargo add blit-ui blit-tui
```

desktop (pick `cpu` or `wgpu`):

```sh
cargo add blit-ui blit-gui blit-gui-widget blit-text-parley
cargo add blit-desktop --features cpu
```

`blit-ui` exposes its library as `blit`, so import it with `use blit::...`.

## crates

- `blit-ui`: the core
- `blit-widget`: layouts, widgets and interactions
- `blit-tui`: runs blit in a terminal
- `blit-desktop`: runs blit in a native window (macos + wayland)

for custom backends:

- `blit-gui`: 2d drawing commands
- `blit-cpu` and `blit-wgpu`: renderers for `blit-gui`
- `blit-text-parley`: text layout with parley
- `blit-gui-widget`: widgets that need `blit-gui`, like text input

## acknowledgments

blit wouldn't exist without:

- [clay](https://github.com/nicbarker/clay) by nic barker, the biggest inspiration
- [dear imgui](https://github.com/ocornut/imgui) by omar cornut
- [egui](https://github.com/emilk/egui) by emil ernerfeldt
- [hashless imgui](https://www.youtube.com/watch?v=h4GQfQmNi_4) by anton mikhailov

thank you
