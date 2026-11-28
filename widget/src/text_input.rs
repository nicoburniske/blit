use alloc::{collections::VecDeque, string::String, vec::Vec};
use core::time::Duration;

use blit::{
    Axis, KeyboardEvent, Point, Rect, Scalar, Sides, Ui,
    input::{Input, Key, MouseButton, TouchPhase},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{Context, interact};

const DEFAULT_MAX_UNDOS: usize = 100;
const UNDO_GROUP_WINDOW: Duration = Duration::from_secs(1);

/// an editing action independent of its keyboard binding
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Insert,
    InsertNewline,
    DeleteBackward,
    DeleteForward,
    MoveLeft {
        extend: bool,
    },
    MoveRight {
        extend: bool,
    },
    MoveUp {
        extend: bool,
    },
    MoveDown {
        extend: bool,
    },
    MoveToLineStart {
        extend: bool,
    },
    MoveToLineEnd {
        extend: bool,
    },
    MoveToStart {
        extend: bool,
    },
    MoveToEnd {
        extend: bool,
    },
    SelectAll,
    Undo,
    Redo,
    Submit,
    /// releases the widget's keyboard focus
    Blur,
    /// consumes the event without editing
    Ignore,
}

#[derive(Clone, Debug, PartialEq)]
pub struct State<T> {
    pub cursor: usize,
    pub anchor: usize,
    pub offset: Point<T>,
    pub preferred_x: Option<T>,
    pub max_undos: usize,
    undos: VecDeque<Change>,
    redos: Vec<Change>,
    last_edit: Option<LastEdit>,
    last_len: usize,
}

impl<T: Scalar> Default for State<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Scalar> State<T> {
    pub fn new() -> Self {
        Self {
            cursor: 0,
            anchor: 0,
            offset: Point::ZERO,
            preferred_x: None,
            max_undos: DEFAULT_MAX_UNDOS,
            undos: VecDeque::new(),
            redos: Vec::new(),
            last_edit: None,
            last_len: 0,
        }
    }

    pub fn max_undos(mut self, max_undos: usize) -> Self {
        self.max_undos = max_undos;
        while self.undos.len() > max_undos {
            self.undos.pop_front();
        }
        self
    }

    pub fn clear_history(&mut self) {
        self.undos.clear();
        self.redos.clear();
        self.last_edit = None;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    start: usize,
    inserted: usize,
    removed: String,
    cursor: usize,
    anchor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LastEdit {
    time: Duration,
    kind: EditKind,
    cursor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Insert,
    DeleteBackward,
    DeleteForward,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Response {
    pub changed: bool,
    pub submitted: bool,
    pub focused: bool,
}

/// drives text input interactions, scrolling, and line navigation against backend text queries
pub fn drive<C: Context>(
    ui: &mut Ui<'_, C>,
    state: &mut State<C::Scalar>,
    value: &mut String,
    multiline: bool,
    keymap: Option<fn(KeyboardEvent<'_>) -> Option<Edit>>,
    padding: Sides<C::Scalar>,
    mut offset_at: impl FnMut(&mut C, &str, Rect<C::Scalar>, Point<C::Scalar>, Point<C::Scalar>) -> usize,
    mut caret_rect: impl FnMut(&mut C, &str, Rect<C::Scalar>, Point<C::Scalar>, usize) -> Option<Rect<C::Scalar>>,
) -> Response {
    let keymap = keymap.unwrap_or(if multiline { multiline_keymap } else { default_keymap });
    let press = ui.interact(interact::press());
    let focus = ui.interact(interact::focus());
    let drag = ui.interact(if multiline {
        interact::drag()
    } else {
        interact::drag().axis(Axis::Horizontal)
    });
    let editing = ui.interact(interact::keyboard(keymap).require_focus(true));
    let mut focused = focus;
    if focused && editing == Some(Edit::Blur) {
        ui.clear_focus();
        focused = false;
    }
    let input_text = match ui.input() {
        Input::Text(text) => text.as_str(),
        _ => "",
    };
    let mut response = state.update(value, if focused { editing } else { None }, input_text, multiline, ui.time());
    response.focused = focused;
    let moved = press.activated
        || drag.active
        || drag.released
        || matches!(
            editing,
            Some(
                Edit::MoveLeft { .. }
                    | Edit::MoveRight { .. }
                    | Edit::MoveUp { .. }
                    | Edit::MoveDown { .. }
                    | Edit::MoveToLineStart { .. }
                    | Edit::MoveToLineEnd { .. }
                    | Edit::MoveToStart { .. }
                    | Edit::MoveToEnd { .. }
                    | Edit::SelectAll
            )
        );
    if let Some(area) = ui.area().map(|area| area.inset(padding)) {
        if focused
            && let Some(Edit::MoveUp { extend } | Edit::MoveDown { extend }) = editing
            && let Some(caret) = caret_rect(ui.context_mut(), value, area, state.offset, state.cursor)
        {
            let up = matches!(editing, Some(Edit::MoveUp { .. }));
            let target_x = *state.preferred_x.get_or_insert(caret.x + state.offset.x) - state.offset.x;
            let one = C::Scalar::from_f32(1.0);
            let target_y = if up {
                caret.y - one
            } else {
                caret.y + caret.height.max(one)
            };
            let mut offset = offset_at(ui.context_mut(), value, area, state.offset, Point::new(target_x, target_y));
            if let Some(next_caret) = caret_rect(ui.context_mut(), value, area, state.offset, offset)
                && next_caret.y == caret.y
            {
                offset = if up { 0 } else { value.len() };
            }
            state.move_to(value, offset, extend);
        }
        let pointer = if drag.active || drag.released {
            Some((drag.position, true))
        } else if press.activated {
            match ui.input() {
                Input::MouseDown {
                    position,
                    button: MouseButton::Primary,
                    modifiers,
                } => Some((*position, modifiers.shift())),
                Input::Touch {
                    position,
                    phase: TouchPhase::Down,
                    ..
                } => Some((*position, false)),
                _ => None,
            }
        } else {
            None
        };
        if let Some((position, extend)) = pointer {
            let offset = offset_at(ui.context_mut(), value, area, state.offset, position);
            state.move_to(value, offset, extend);
            state.preferred_x = None;
        }
        if focused
            && (response.changed || moved)
            && let Some(caret) = caret_rect(ui.context_mut(), value, area, state.offset, state.cursor)
        {
            if multiline {
                if caret.y < area.y {
                    state.offset.y = (state.offset.y - area.y + caret.y).max(C::Scalar::ZERO);
                } else if caret.y + caret.height > area.y + area.height {
                    state.offset.y = state.offset.y + caret.y + caret.height - area.y - area.height;
                }
            } else {
                let caret_width = caret.width.max(C::Scalar::from_f32(1.0));
                if caret.x < area.x {
                    state.offset.x = (state.offset.x - area.x + caret.x).max(C::Scalar::ZERO);
                } else if caret.x + caret_width > area.x + area.width {
                    state.offset.x = state.offset.x + caret.x + caret_width - area.x - area.width;
                }
            }
        }
        if multiline {
            let max_offset_y = caret_rect(ui.context_mut(), value, area, state.offset, value.len())
                .map_or(C::Scalar::ZERO, |end| {
                    (end.y + end.height + state.offset.y - area.y - area.height).max(C::Scalar::ZERO)
                });
            if max_offset_y > C::Scalar::ZERO {
                let scroll = ui.interact(interact::scroll().axis(Axis::Vertical));
                if scroll.delta.y != 0.0 {
                    state.offset.y = state.offset.y - C::Scalar::from_f32(scroll.delta.y);
                }
            }
            state.offset.y = state.offset.y.clamp(C::Scalar::ZERO, max_offset_y);
        }
    } else if focused && (response.changed || moved) {
        ui.request_frame();
    }
    response
}

impl<T: Scalar> State<T> {
    pub fn update(
        &mut self,
        value: &mut String,
        edit: Option<Edit>,
        text: &str,
        multiline: bool,
        now: Duration,
    ) -> Response {
        self.cursor = value.floor_char_boundary(self.cursor);
        self.anchor = value.floor_char_boundary(self.anchor);
        self.offset = Point::new(self.offset.x.max(T::ZERO), self.offset.y.max(T::ZERO));
        if (!self.undos.is_empty() || !self.redos.is_empty()) && value.len() != self.last_len {
            self.clear_history();
        }
        if edit.is_some_and(|edit| !matches!(edit, Edit::MoveUp { .. } | Edit::MoveDown { .. })) {
            self.preferred_x = None;
        }
        let mut response = Response::default();
        match edit {
            Some(Edit::Insert) => response.changed = self.insert_text(value, text, multiline, now),
            Some(Edit::InsertNewline) => response.changed = self.insert_text(value, "\n", multiline, now),
            Some(Edit::SelectAll) => {
                self.anchor = 0;
                self.cursor = value.len();
                self.last_edit = None;
            }
            Some(Edit::DeleteBackward) => response.changed = self.delete(value, EditKind::DeleteBackward, now),
            Some(Edit::DeleteForward) => response.changed = self.delete(value, EditKind::DeleteForward, now),
            Some(Edit::Undo) => {
                if let Some(change) = self.undos.pop_back() {
                    if let Some(inverse) = self.apply_change(value, change) {
                        self.redos.push(inverse);
                        self.last_edit = None;
                        response.changed = true;
                    } else {
                        self.clear_history();
                    }
                }
            }
            Some(Edit::Redo) => {
                if let Some(change) = self.redos.pop() {
                    if let Some(inverse) = self.apply_change(value, change) {
                        self.push_undo_entry(inverse);
                        self.last_edit = None;
                        response.changed = true;
                    } else {
                        self.clear_history();
                    }
                }
            }
            Some(Edit::MoveLeft { extend }) => {
                let (start, end) = self.selection();
                let cursor = if !extend && start != end {
                    start
                } else {
                    previous_boundary(value, self.cursor)
                };
                self.move_to(value, cursor, extend);
            }
            Some(Edit::MoveRight { extend }) => {
                let (start, end) = self.selection();
                let cursor = if !extend && start != end {
                    end
                } else {
                    next_boundary(value, self.cursor)
                };
                self.move_to(value, cursor, extend);
            }
            Some(Edit::MoveToLineStart { extend }) => {
                let start = value[..self.cursor].rfind('\n').map_or(0, |index| index + 1);
                self.move_to(value, start, extend);
            }
            Some(Edit::MoveToLineEnd { extend }) => {
                let end = value[self.cursor..]
                    .find('\n')
                    .map_or(value.len(), |offset| self.cursor + offset);
                self.move_to(value, end, extend);
            }
            Some(Edit::MoveToStart { extend }) => self.move_to(value, 0, extend),
            Some(Edit::MoveToEnd { extend }) => self.move_to(value, value.len(), extend),
            Some(Edit::Submit) => response.submitted = true,
            _ => {}
        }
        if response.changed {
            self.last_len = value.len();
        }
        response
    }

    pub fn move_to(&mut self, value: &str, offset: usize, extend: bool) {
        self.cursor = boundary(value, offset);
        if !extend {
            self.anchor = self.cursor;
        }
        self.last_edit = None;
    }
}

/// default single line text editing bindings
pub fn default_keymap(event: KeyboardEvent<'_>) -> Option<Edit> {
    match event {
        KeyboardEvent::Text(text) if text.chars().any(|character| !character.is_control()) => Some(Edit::Insert),
        KeyboardEvent::Key(key) if key.pressed => {
            let extend = key.modifiers.shift();
            let macos = cfg!(target_os = "macos");
            let shortcut = if macos {
                key.modifiers.super_key()
            } else {
                key.modifiers.control()
            };
            Some(match key.key {
                Key::Character('a' | 'A') if shortcut => Edit::SelectAll,
                Key::Character('z' | 'Z') if shortcut && extend => Edit::Redo,
                Key::Character('z' | 'Z') if shortcut => Edit::Undo,
                Key::Character('y' | 'Y') if !macos && shortcut => Edit::Redo,
                Key::ArrowLeft if macos && shortcut => Edit::MoveToStart { extend },
                Key::ArrowRight if macos && shortcut => Edit::MoveToEnd { extend },
                Key::Character('a' | 'A') if macos && key.modifiers.control() => Edit::MoveToStart { extend },
                Key::Character('e' | 'E') if macos && key.modifiers.control() => Edit::MoveToEnd { extend },
                Key::Backspace => Edit::DeleteBackward,
                Key::Delete => Edit::DeleteForward,
                Key::ArrowLeft => Edit::MoveLeft { extend },
                Key::ArrowRight => Edit::MoveRight { extend },
                Key::ArrowUp => Edit::MoveToStart { extend },
                Key::ArrowDown => Edit::MoveToEnd { extend },
                Key::Home if !macos => Edit::MoveToStart { extend },
                Key::End if !macos => Edit::MoveToEnd { extend },
                Key::Enter if !key.repeat => Edit::Submit,
                Key::Enter => Edit::Ignore,
                Key::Escape => Edit::Blur,
                _ => return None,
            })
        }
        _ => None,
    }
}

/// default multiline text editing bindings
pub fn multiline_keymap(event: KeyboardEvent<'_>) -> Option<Edit> {
    match event {
        KeyboardEvent::Text(text) if text.chars().any(|character| !character.is_control() || character == '\n') => {
            Some(Edit::Insert)
        }
        KeyboardEvent::Key(key) if key.pressed => {
            let extend = key.modifiers.shift();
            let macos = cfg!(target_os = "macos");
            let shortcut = if macos {
                key.modifiers.super_key()
            } else {
                key.modifiers.control()
            };
            match key.key {
                Key::Enter if shortcut && !key.repeat => Some(Edit::Submit),
                Key::Enter if shortcut => Some(Edit::Ignore),
                Key::Enter => Some(Edit::InsertNewline),
                Key::ArrowUp if macos && shortcut => Some(Edit::MoveToStart { extend }),
                Key::ArrowDown if macos && shortcut => Some(Edit::MoveToEnd { extend }),
                Key::ArrowUp => Some(Edit::MoveUp { extend }),
                Key::ArrowDown => Some(Edit::MoveDown { extend }),
                Key::ArrowLeft if macos && shortcut => Some(Edit::MoveToLineStart { extend }),
                Key::ArrowRight if macos && shortcut => Some(Edit::MoveToLineEnd { extend }),
                Key::Character('a' | 'A') if macos && key.modifiers.control() => Some(Edit::MoveToLineStart { extend }),
                Key::Character('e' | 'E') if macos && key.modifiers.control() => Some(Edit::MoveToLineEnd { extend }),
                Key::Home if !macos && shortcut => Some(Edit::MoveToStart { extend }),
                Key::End if !macos && shortcut => Some(Edit::MoveToEnd { extend }),
                Key::Home if !macos => Some(Edit::MoveToLineStart { extend }),
                Key::End if !macos => Some(Edit::MoveToLineEnd { extend }),
                _ => default_keymap(event),
            }
        }
        _ => None,
    }
}

impl<T: Scalar> State<T> {
    fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    fn delete(&mut self, value: &mut String, kind: EditKind, now: Duration) -> bool {
        let (sel_start, sel_end) = self.selection();
        let (start, end, has_selection) = if sel_start != sel_end {
            (sel_start, sel_end, true)
        } else if kind == EditKind::DeleteBackward && self.cursor != 0 {
            (previous_boundary(value, self.cursor), self.cursor, false)
        } else if kind == EditKind::DeleteForward && self.cursor != value.len() {
            (self.cursor, next_boundary(value, self.cursor), false)
        } else {
            return false;
        };
        let (prev_cursor, prev_anchor) = (self.cursor, self.anchor);
        if !has_selection && self.can_merge(now, kind, prev_cursor) && let Some(last) = self.undos.back_mut() {
            if kind == EditKind::DeleteBackward {
                last.start = start;
                last.removed.insert_str(0, &value[start..end]);
            } else {
                last.removed.push_str(&value[start..end]);
            }
            self.redos.clear();
        } else {
            self.push_undo(Change {
                start,
                inserted: 0,
                removed: String::from(&value[start..end]),
                cursor: prev_cursor,
                anchor: prev_anchor,
            });
        }
        value.replace_range(start..end, "");
        self.cursor = start;
        self.anchor = start;
        self.last_edit = (!has_selection).then_some(LastEdit {
            time: now,
            kind,
            cursor: self.cursor,
        });
        true
    }

    fn insert_text(&mut self, value: &mut String, text: &str, multiline: bool, now: Duration) -> bool {
        let allowed = |character: char| !character.is_control() || (multiline && character == '\n');
        let mut chunks = text.split(|character| !allowed(character)).filter(|chunk| !chunk.is_empty());
        let Some(first) = chunks.next() else {
            return false;
        };
        let single_char = text.chars().count() == 1 && text != "\n";
        let (sel_start, sel_end) = self.selection();
        let had_selection = sel_start != sel_end;
        let (prev_cursor, prev_anchor) = (self.cursor, self.anchor);
        let removed = if had_selection {
            String::from(&value[sel_start..sel_end])
        } else {
            String::new()
        };
        if had_selection {
            value.replace_range(sel_start..sel_end, "");
            self.cursor = sel_start;
        }
        let mut cursor = self.cursor;
        for chunk in core::iter::once(first).chain(chunks) {
            value.insert_str(cursor, chunk);
            cursor += chunk.len();
        }
        let inserted = cursor - self.cursor;
        self.cursor = value
            .grapheme_indices(true)
            .map(|(offset, _)| offset)
            .find(|boundary| *boundary >= cursor)
            .unwrap_or(value.len());
        self.anchor = self.cursor;
        if single_char
            && !had_selection
            && self.can_merge(now, EditKind::Insert, prev_cursor)
            && let Some(last) = self.undos.back_mut()
        {
            last.inserted += inserted;
            self.redos.clear();
        } else {
            self.push_undo(Change {
                start: sel_start,
                inserted,
                removed,
                cursor: prev_cursor,
                anchor: prev_anchor,
            });
        }
        self.last_edit = single_char.then_some(LastEdit {
            time: now,
            kind: EditKind::Insert,
            cursor: self.cursor,
        });
        true
    }

    fn can_merge(&self, now: Duration, kind: EditKind, cursor: usize) -> bool {
        self.max_undos > 0
            && self.last_edit.is_some_and(|last| {
                last.kind == kind && last.cursor == cursor && now.saturating_sub(last.time) < UNDO_GROUP_WINDOW
            })
    }

    fn push_undo(&mut self, change: Change) {
        self.push_undo_entry(change);
        self.redos.clear();
    }

    fn push_undo_entry(&mut self, change: Change) {
        if self.max_undos == 0 {
            return;
        }
        while self.undos.len() >= self.max_undos {
            self.undos.pop_front();
        }
        self.undos.push_back(change);
    }

    fn apply_change(&mut self, value: &mut String, change: Change) -> Option<Change> {
        let end = change.start.checked_add(change.inserted)?;
        if end > value.len() || !value.is_char_boundary(change.start) || !value.is_char_boundary(end) {
            return None;
        }
        let inverse = Change {
            start: change.start,
            inserted: change.removed.len(),
            removed: String::from(&value[change.start..end]),
            cursor: self.cursor,
            anchor: self.anchor,
        };
        value.replace_range(change.start..end, &change.removed);
        self.cursor = boundary(value, change.cursor);
        self.anchor = boundary(value, change.anchor);
        Some(inverse)
    }
}

fn previous_boundary(value: &str, offset: usize) -> usize {
    value[..offset]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(start, _)| start)
}

fn next_boundary(value: &str, offset: usize) -> usize {
    offset + value[offset..].graphemes(true).next().map_or(0, str::len)
}

fn boundary(value: &str, offset: usize) -> usize {
    if offset >= value.len() {
        return value.len();
    }
    value
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .take_while(|boundary| *boundary <= offset)
        .last()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_group_typing_deletes_and_split_on_pause() {
        let mut state = State::<f32>::new();
        let mut value = String::new();
        for (i, ch) in ["h", "e", "l", "l", "o"].into_iter().enumerate() {
            state.update(
                &mut value,
                Some(Edit::Insert),
                ch,
                false,
                Duration::from_millis(i as u64 * 100),
            );
        }
        state.update(&mut value, Some(Edit::Insert), "!", false, Duration::from_secs(2));
        assert_eq!(value, "hello!");

        state.update(&mut value, Some(Edit::DeleteBackward), "", false, Duration::from_secs(3));
        state.update(
            &mut value,
            Some(Edit::DeleteBackward),
            "",
            false,
            Duration::from_millis(3100),
        );
        assert_eq!(value, "hell");

        assert!(state.update(&mut value, Some(Edit::Undo), "", false, Duration::from_secs(4)).changed);
        assert_eq!(value, "hello!");
        assert!(state.update(&mut value, Some(Edit::Undo), "", false, Duration::from_secs(4)).changed);
        assert_eq!(value, "hello");
        assert!(state.update(&mut value, Some(Edit::Undo), "", false, Duration::from_secs(4)).changed);
        assert_eq!(value, "");
        assert!(!state.update(&mut value, Some(Edit::Undo), "", false, Duration::from_secs(4)).changed);

        assert!(state.update(&mut value, Some(Edit::Redo), "", false, Duration::from_secs(4)).changed);
        assert_eq!(value, "hello");
        assert!(state.update(&mut value, Some(Edit::Redo), "", false, Duration::from_secs(4)).changed);
        assert_eq!(value, "hello!");

        state.update(&mut value, Some(Edit::Insert), "?", false, Duration::from_secs(6));
        assert_eq!(value, "hello!?");
        assert!(!state.update(&mut value, Some(Edit::Redo), "", false, Duration::from_secs(6)).changed);

        let mut disabled = State::<f32>::new().max_undos(0);
        let mut secret = String::new();
        disabled.update(&mut secret, Some(Edit::Insert), "a", false, Duration::ZERO);
        assert!(!disabled.update(&mut secret, Some(Edit::Undo), "", false, Duration::ZERO).changed);

        // external mutation invalidates stale history
        value.replace_range(.., "external");
        assert!(!state.update(&mut value, Some(Edit::Undo), "", false, Duration::from_secs(7)).changed);
        assert_eq!(value, "external");
    }

    #[test]
    fn multiline_newlines_and_line_navigation() {
        let mut state = State::<f32>::new();
        let mut value = String::new();
        state.update(&mut value, Some(Edit::Insert), "ab", true, Duration::ZERO);
        state.update(&mut value, Some(Edit::InsertNewline), "", true, Duration::ZERO);
        state.update(&mut value, Some(Edit::Insert), "cd", true, Duration::ZERO);
        assert_eq!(value, "ab\ncd");
        state.update(
            &mut value,
            Some(Edit::MoveToLineStart { extend: false }),
            "",
            true,
            Duration::ZERO,
        );
        assert_eq!(state.cursor, 3);
        state.update(
            &mut value,
            Some(Edit::MoveToLineEnd { extend: true }),
            "",
            true,
            Duration::ZERO,
        );
        assert_eq!((state.anchor, state.cursor), (3, 5));

        assert!(state.update(&mut value, Some(Edit::Undo), "", true, Duration::from_secs(2)).changed);
        assert_eq!(value, "ab\n");
        assert!(state.update(&mut value, Some(Edit::Undo), "", true, Duration::from_secs(2)).changed);
        assert_eq!(value, "ab");
        assert!(state.update(&mut value, Some(Edit::Redo), "", true, Duration::from_secs(2)).changed);
        assert_eq!(value, "ab\n");
    }
}
