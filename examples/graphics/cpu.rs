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
}

impl View {
    pub fn build(&mut self, ui: Ui<'_>) {
        let mut stage = ui.layout(());
        stage.clip();
        stage.insert(Rectangle::new().background(colors::TRACK));
        let phase = self.dock.build(
            stage.child().ui(),
            &[
                (ribbons::View::TITLE, 0),
                (paths::View::TITLE, 1),
                (knot::View::TITLE, 2),
                (tiles::View::TITLE, 3),
            ],
            |ui, selected| {
                if selected == 0 {
                    self.ribbons.controls(ui);
                }
            },
        );
        match self.dock.selected {
            0 => self.ribbons.build(stage.child().ui(), phase),
            1 => self.paths.build(stage.child().ui(), phase),
            2 => self.knot.build(stage.child().ui(), phase),
            _ => self.tiles.build(stage.child().ui(), phase),
        }
        stage.insert(Rectangle::new().border(Border::new(1.0, colors::BORDER)));
    }
}
