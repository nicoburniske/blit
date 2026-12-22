use core::ops::{BitOr, RangeFull};

use crate::*;

/// keyboard and text input routed through [`Ui::keyboard`]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardEvent<'a> {
    Key(KeyInput),
    Text(&'a str),
    Paste(&'a str),
}

/// routing tier for [`Ui::keyboard`]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRoute {
    /// only when this node itself is focused
    Focused,
    /// focused node and its ancestors up to the nearest moved ancestor, child before parent
    Bubble,
    /// fallback when nothing else matched
    Global,
}

/// matches keyboard and text events for [`Ui::keyboard`]
pub trait KeyMatch: Copy + 'static {
    fn matches(&self, event: KeyboardEvent<'_>) -> bool;
}

/// a key press with required modifiers, built with `Modifiers | Key`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: input::Key,
    pub modifiers: input::Modifiers,
}

impl BitOr<input::Key> for input::Modifiers {
    type Output = Shortcut;

    fn bitor(self, key: input::Key) -> Shortcut {
        Shortcut { key, modifiers: self }
    }
}

impl KeyMatch for input::Key {
    fn matches(&self, event: KeyboardEvent<'_>) -> bool {
        matches!(
            event,
            KeyboardEvent::Key(key) if key.pressed && key.key == *self && key.modifiers == input::Modifiers::NONE
        )
    }
}

impl KeyMatch for Shortcut {
    fn matches(&self, event: KeyboardEvent<'_>) -> bool {
        matches!(
            event,
            KeyboardEvent::Key(key) if key.pressed && key.key == self.key && key.modifiers == self.modifiers
        )
    }
}

impl KeyMatch for &'static str {
    fn matches(&self, event: KeyboardEvent<'_>) -> bool {
        event == KeyboardEvent::Text(self)
    }
}

impl<const N: usize, M: KeyMatch> KeyMatch for [M; N] {
    fn matches(&self, event: KeyboardEvent<'_>) -> bool {
        self.iter().any(|matcher| matcher.matches(event))
    }
}

impl KeyMatch for RangeFull {
    fn matches(&self, _: KeyboardEvent<'_>) -> bool {
        true
    }
}

impl<F: Fn(KeyboardEvent<'_>) -> bool + Copy + 'static> KeyMatch for F {
    fn matches(&self, event: KeyboardEvent<'_>) -> bool {
        self(event)
    }
}

//
// internals
//

#[derive(Default)]
pub struct KeyRouter {
    slots: Vec<KeySlot>,
    matchers: Bump,
    winner: Option<Call>,
}

impl KeyRouter {
    pub fn register<'a, T, M: KeyMatch>(
        &mut self,
        id: Id,
        location: &'static Location<'static>,
        route: KeyRoute,
        matcher: M,
        input: &'a Input<T>,
    ) -> Option<KeyboardEvent<'a>> {
        fn check<M: KeyMatch>(matchers: &Bump, offset: u32, event: KeyboardEvent<'_>) -> bool {
            // safety: offset identifies a live matcher pushed into this bump
            unsafe { matchers.get::<M>(Offset::new(offset)) }.matches(event)
        }

        let mut call = Call::new(id, location);
        for slot in &self.slots {
            if slot.call == call {
                call.repeat += 1;
            }
        }
        let offset = self.matchers.push(matcher).byte();
        self.slots.push(KeySlot {
            call,
            route,
            check: check::<M>,
            offset,
        });
        if self.winner != Some(call) {
            return None;
        }
        keyboard_event(input)
    }

    pub fn begin<T>(
        &mut self,
        input: &Input<T>,
        focused: Option<Id>,
        nodes: &[StoredNode],
        slots: &Slots,
        paint_order: &[NodeId],
    ) {
        self.winner = None;
        if let Some(event) = keyboard_event(input) {
            let focused = focused.and_then(|id| slots.node(id)).map(|node| node.index() as u32);
            let floor = focused.map_or(0, |node| interact::floor(nodes, node));
            let mut best: Option<((u8, u32), Call)> = None;
            for slot in &self.slots {
                let Some(node) = slots.node(slot.call.owner) else {
                    continue;
                };
                let Some(stored) = nodes.get(node.index()) else {
                    continue;
                };
                let index = node.index() as u32;
                let priority = match slot.route {
                    KeyRoute::Focused if focused == Some(index) => (0u8, u32::MAX - index),
                    KeyRoute::Bubble
                        if focused.is_some_and(|target| {
                            floor <= index && index <= target && target <= stored.subtree_end
                        }) =>
                    {
                        (0u8, u32::MAX - index)
                    }
                    KeyRoute::Global => {
                        let rank = if paint_order.is_empty() {
                            index
                        } else {
                            paint_order[..nodes.len()]
                                .iter()
                                .position(|&id| id == node)
                                .map_or(index, |rank| rank as u32)
                        };
                        (1u8, u32::MAX - rank)
                    }
                    _ => continue,
                };
                if best.is_none_or(|(best_priority, _)| priority < best_priority)
                    && (slot.check)(&self.matchers, slot.offset, event)
                {
                    best = Some((priority, slot.call));
                }
            }
            self.winner = best.map(|(_, call)| call);
        }
        self.slots.clear();
        self.matchers.clear();
    }
}

fn keyboard_event<T>(input: &Input<T>) -> Option<KeyboardEvent<'_>> {
    match input {
        Input::Key(key) => Some(KeyboardEvent::Key(*key)),
        Input::Text(text) => Some(KeyboardEvent::Text(text.as_str())),
        Input::Paste(text) => Some(KeyboardEvent::Paste(text.as_str())),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct KeySlot {
    call: Call,
    route: KeyRoute,
    check: fn(&Bump, u32, KeyboardEvent<'_>) -> bool,
    offset: u32,
}
