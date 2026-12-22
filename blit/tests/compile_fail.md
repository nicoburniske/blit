scratch cannot escape frame construction

```compile_fail
use blit::*;
use std::time::Duration;

fn escape(tree: &mut Tree<()>) {
    let mut escaped = None;
    tree.build(
        &mut (),
        Duration::ZERO,
        input::Input::None,
        |ui: Ui<'_, ()>| escaped = Some(ui.scratch().alloc::<u8>(1)),
    );
}
```

nested frame handles cannot be swapped across trees

```compile_fail
use blit::*;
use std::time::Duration;

fn swap_across_trees(a: &mut Tree<()>, b: &mut Tree<()>) {
    a.build(&mut (), Duration::ZERO, input::Input::None, |ui1| {
        let c1 = ui1.layout(());
        b.build(&mut (), Duration::ZERO, input::Input::None, move |mut ui2| {
            let mut c1 = c1;
            core::mem::swap(&mut *c1, &mut ui2);
        });
    });
}
```
