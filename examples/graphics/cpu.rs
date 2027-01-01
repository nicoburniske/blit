use super::*;

#[path = "paths.rs"]
mod paths;
#[path = "ribbons.rs"]
mod ribbons;

#[derive(Default)]
pub struct View {
    dock: dock::Dock,
    ribbons: ribbons::View,
    paths: paths::View,
    knot: knot::View,
    tiles: tiles::View,
    blur: bool,
}

impl View {
    pub fn build(&mut self, ui: Ui<'_>) {
        let mut stage = ui.layout(());
        stage.clip_rounded(sz::RADIUS_PANEL);
        stage.insert(Rectangle::new().background(colors::TRACK).radius(sz::RADIUS_PANEL));
        let phase = self.dock.build(
            stage.child().ui(),
            &[
                (ribbons::View::TITLE, 0),
                (paths::View::TITLE, 1),
                (knot::View::TITLE, 2),
                (tiles::View::TITLE, 3),
            ],
            |ui, _| {
                let mut row = ui
                    .layout(flex::row().gap(sz::SM).align(Align::Center))
                    .pad(Sides::new().left(sz::SM));
                row.child()
                    .item(flex::item().width(1.0).height(24.0))
                    .insert(Rectangle::new().background(LinearGradient::new(&colors::RIM).angle(90.0)));
                if button(row.child().ui(), "blur", self.blur) {
                    self.blur = !self.blur;
                }
            },
        );
        match self.dock.selected {
            0 => self.ribbons.build(stage.child().ui(), phase),
            1 => self.paths.build(stage.child().ui(), phase),
            2 => self.knot.build(stage.child().ui(), phase),
            _ => self.tiles.build(stage.child().ui(), phase),
        }
        if self.blur {
            let stage_id = stage.id();
            let mut panel = stage
                .child()
                .place(
                    stage_id,
                    absolute::place()
                        .target_anchor(Anchor::Center)
                        .child_anchor(Anchor::Center),
                )
                .layout(flex::column().justify(Justify::End))
                .pad(sz::LG);
            panel
                .constrain(blit::Constraints::tight(blit::Size::new(220.0, 96.0)))
                .clip_rounded(sz::RADIUS_INNER);
            panel.insert(blit_gui::blur::BackdropBlur::new(5.0));
            panel.insert(
                Rectangle::new()
                    .background(Color::rgba(16, 19, 22, 56))
                    .border(Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0)))
                    .radius(sz::RADIUS_INNER),
            );
            panel
                .child()
                .insert(Text::new("5px blur").style(TextStyle::new().size(sz::SM).color(colors::TEXT)));
        }
        stage.insert(
            Rectangle::new()
                .border(Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0)))
                .radius(sz::RADIUS_PANEL),
        );
    }
}
