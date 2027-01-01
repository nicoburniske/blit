use std::{hint::black_box, time::Duration};

use blit::{Constraints, Size, Tree, Ui, input::Input};
use blit_widget::layout::{Sizing, flex};

#[global_allocator]
static ALLOC: divan::AllocProfiler = divan::AllocProfiler::system();

fn main() {
    divan::main()
}

#[divan::bench(args = ["fit", "grow", "capped"])]
fn flex_layout(bencher: divan::Bencher, sizing: &str) {
    let mut tree = Tree::new(Size::new(16000.0, 32.0));
    tree.build(&mut (), Duration::ZERO, Input::None, |ui: Ui<'_, ()>| {
        let mut root = ui.layout(flex::row());
        for index in 0..1000 {
            let width = match sizing {
                "fit" => Sizing::Fit,
                "grow" | "capped" => Sizing::Grow,
                _ => unreachable!(),
            };
            let mut child = root.child().item(flex::item().width(width)).ui();
            if sizing == "capped" {
                child.constrain(Constraints::new().max_width(8.0 + (index % 3) as f32 * 8.0));
            }
            child.intrinsic(Size::new(8.0, 2.0));
        }
    });
    for _ in 0..4 {
        tree.layout(&mut ());
    }
    bencher.bench_local(|| {
        tree.layout(&mut ());
        black_box(&tree);
    });
}
