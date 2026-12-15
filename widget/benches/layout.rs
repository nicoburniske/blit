use std::{hint::black_box, time::Duration};

use blit::{Fit, FrameInfo, Size, Tree, Ui, input::Input};
use blit_widget::layout::{Sizing, flex};

#[global_allocator]
static ALLOC: divan::AllocProfiler = divan::AllocProfiler::system();

fn main() {
    divan::main()
}

#[divan::bench(args = ["fit", "grow", "capped"])]
fn flex_layout(bencher: divan::Bencher, sizing: &str) {
    let mut tree = Tree::default();
    tree.build(
        &mut (),
        FrameInfo::new(Size::new(16000.0, 32.0)),
        Duration::ZERO,
        Input::None,
        |ui: Ui<'_, ()>| {
            let mut root = ui.layout(flex::row());
            for index in 0..1000 {
                let width = match sizing {
                    "fit" => Sizing::fit(),
                    "grow" => Sizing::grow(),
                    "capped" => Sizing::Grow {
                        min: 0.0,
                        max: 8.0 + (index % 3) as f32 * 8.0,
                    },
                    _ => unreachable!(),
                };
                root.child()
                    .item(flex::item().width(width))
                    .ui()
                    .fit(Fit::exact(Size::new(8.0, 2.0)));
            }
        },
    );
    for _ in 0..4 {
        tree.layout(&mut ());
    }
    bencher.bench_local(|| {
        tree.layout(&mut ());
        black_box(&tree);
    });
}
