scratch cannot escape frame construction

```compile_fail
use blit::*;
use std::time::Duration;

fn escape(tree: &mut Tree<()>) {
    let scratch = tree.build(
        &mut (),
        FrameInfo::new(Size::uniform(1.0)),
        Duration::ZERO,
        input::Input::None,
        |ui: Ui<'_, ()>| ui.scratch().alloc::<u8>(1),
    );
}
```

nested frame handles cannot be swapped across trees

```compile_fail
use blit::*;
use std::time::Duration;

fn swap_across_trees(a: &mut Tree<()>, b: &mut Tree<()>) {
    let info = FrameInfo::new(Size::uniform(1.0));
    a.build(&mut (), info, Duration::ZERO, input::Input::None, |ui1| {
        let c1 = ui1.layout(());
        b.build(&mut (), info, Duration::ZERO, input::Input::None, move |mut ui2| {
            let mut c1 = c1;
            core::mem::swap(&mut *c1, &mut ui2);
        });
    });
}
```
