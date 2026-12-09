use super::*;

pub struct Dock {
    pub selected: usize,
    pub phase: f32,
    pub running: bool,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            selected: 0,
            phase: 0.0,
            running: true,
        }
    }
}

impl Dock {
    pub fn build(&mut self, mut ui: Ui<'_>, tabs: &[(&str, usize)], controls: impl FnOnce(Ui<'_>, usize)) {
        if self.running {
            self.phase = ui.animate_loop(Tween::new(24.0, Easing::LINEAR));
        }
        let target = ui.parent_id();
        let mut shell = ui
            .place(
                target,
                absolute::place()
                    .target_anchor(Anchor::Bottom)
                    .child_anchor(Anchor::Bottom)
                    .y(-sz::LG),
            )
            .layout(());
        shell
            .z_index(1)
            .motion(blit::Motion::new(Tween::new(0.220, Easing::EASE_IN_OUT)).size());
        shell.insert(
            blit_gui::shadow::Shadow::new(Color::rgba(0, 0, 0, 88))
                .radius(BorderRadius::all(16.0))
                .offset(blit::LogicalPoint::new(0.0, 3.0))
                .blur(12.0),
        );
        let mut toolbar = shell.child().layout(flex::row().align(Align::Center)).pad(sz::XS);
        toolbar.clip_rounded(16.0);
        toolbar.interact(interact::press());
        toolbar.insert(
            Rectangle::new()
                .background(LinearGradient::new(&colors::BUTTON).angle(90.0))
                .border(Border::gradient(1.0, LinearGradient::new(&colors::RIM).angle(90.0)))
                .radius(BorderRadius::all(16.0)),
        );
        {
            let mut row = toolbar.child().layout(flex::row().gap(sz::SM).align(Align::Center));
            {
                let mut button = row.child().item(flex::item().width(40.0).height(40.0)).ui();
                let press = button.interact(interact::press());
                if press.clicked {
                    self.running = !self.running;
                }
                let stops = if self.running {
                    [
                        GradientStop::new(0.0, Color::rgb(218, 76, 87)),
                        GradientStop::new(0.5, Color::rgb(183, 43, 61)),
                        GradientStop::new(1.0, Color::rgb(125, 28, 51)),
                    ]
                } else {
                    [
                        GradientStop::new(0.0, Color::rgb(37, 151, 99)),
                        GradientStop::new(0.5, Color::rgb(20, 118, 78)),
                        GradientStop::new(1.0, Color::rgb(13, 77, 64)),
                    ]
                };
                button.insert(
                    Rectangle::new()
                        .background(LinearGradient::new(&stops).angle(if press.active { 225.0 } else { 45.0 }))
                        .border(Border::solid(
                            1.0,
                            if press.hovered { Color::WHITE } else { stops[0].color },
                        ))
                        .radius(BorderRadius::all(10.0)),
                );
                let running = self.running;
                let pressed = press.active;
                button.paint(move |cx, area| {
                    let x = area.x + area.width * 0.5;
                    let y = area.y + area.height * 0.5 + f32::from(pressed);
                    let context = cx.context_mut();
                    if running {
                        for offset in [-7.0, 1.0] {
                            Rectangle::new()
                                .background(Color::WHITE)
                                .radius(BorderRadius::all(1.5))
                                .paint(LogicalRect::new(x + offset, y - 8.0, 6.0, 16.0), context);
                        }
                    } else {
                        let vertices = [
                            MeshVertex::new(x - 5.0, y - 8.0, Color::WHITE),
                            MeshVertex::new(x + 8.0, y, Color::WHITE),
                            MeshVertex::new(x - 5.0, y + 8.0, Color::WHITE),
                        ];
                        Mesh {
                            vertices: &vertices,
                            indices: &[0, 1, 2],
                        }
                        .paint(area, context);
                    }
                });
            }
            row.child()
                .item(flex::item().width(1.0).height(24.0))
                .insert(Rectangle::new().background(LinearGradient::new(&colors::RIM).angle(90.0)));
            select(
                row.child().ui(),
                &mut self.selected,
                tabs,
                flex::row().gap(sz::XXS),
                draw_button,
            );
        }
        controls(toolbar.child().ui(), self.selected);
    }
}
