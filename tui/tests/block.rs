use std::time::Duration;

use blit::{Constraints, Size, input::Input};
use blit_tui::{
    Ui,
    color::Color,
    text::Text,
    widgets::{
        Block, Shadow,
        block::{Border, BorderStyle, Title, TitlePosition},
    },
};
use blit_widget::layout::flex;

#[test]
fn block_and_shadow_paint_into_cells() {
    let (mut platform, mut tree) = super::setup(20, 5);
    platform.renderer.begin_frame();
    tree.build(
        &mut platform,
        Duration::ZERO,
        Input::None,
        |ui: Ui<'_>| {
            let mut root = ui.layout(flex::column());
            root.insert(Text::new(
                "xxxxxxxxxxxxxxxxxxxx\nxxxxxxxxxxxxxxxxxxxx\nxxxxxxxxxxxxxxxxxxxx\nxxxxxxxxxxxxxxxxxxxx\nxxxxxxxxxxxxxxxxxxxx",
            ));
            root.child().ui().constrain(Constraints::tight(Size::new(20, 4))).insert(
                Block::new()
                    .background(Color::WHITE)
                    .border(Border::new(Color::GREEN).style(BorderStyle::Double))
                    .shadow(Shadow::new(Color::BLACK))
                    .title(Title::new("title").position(TitlePosition::TopCenter))
                    .title(Title::new(format_args!("{}", "status")).position(TitlePosition::BottomRight)),
            );
        },
    );
    tree.layout(&mut platform);
    tree.paint(
        &mut platform,
        |platform, area, _| platform.renderer.push_clip(area),
        |platform| platform.renderer.pop_clip(),
    );
    platform.renderer.end_frame();

    assert_eq!(
        platform.renderer.plain_text(),
        "╔══════title═══════╗\n║                  ║\n║                  ║\n╚════════════status╝\nx\n"
    );
}
