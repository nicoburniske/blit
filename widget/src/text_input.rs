use alloc::{collections::VecDeque, string::String, vec::Vec};
use core::time::Duration;

use blit::{KeyboardEvent, Scalar, input::Key};
use unicode_segmentation::UnicodeSegmentation;

const DEFAULT_MAX_UNDOS: usize = 100;
const UNDO_GROUP_WINDOW: Duration = Duration::from_secs(1);

/// an editing action independent of its keyboard binding
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Insert,
    DeleteBackward,
    DeleteForward,
    MoveLeft {
        extend: bool,
    },
    MoveRight {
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
    pub offset_x: T,
    pub max_undos: usize,
    undos: VecDeque<Change>,
    redos: Vec<Change>,
    last_edit: Option<LastEdit>,
}

impl<T: Default> Default for State<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Default> State<T> {
    pub fn new() -> Self {
        Self {
            cursor: 0,
            anchor: 0,
            offset_x: T::default(),
            max_undos: DEFAULT_MAX_UNDOS,
            undos: VecDeque::new(),
            redos: Vec::new(),
            last_edit: None,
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
}

impl<T: Scalar> State<T> {
    pub fn update(&mut self, value: &mut String, edit: Option<Edit>, text: &str, now: Duration) -> Response {
        self.cursor = boundary(value, self.cursor);
        self.anchor = boundary(value, self.anchor);
        self.offset_x = self.offset_x.max(T::ZERO);
        let mut response = Response::default();
        match edit {
            Some(Edit::Insert) if text.chars().any(|character| !character.is_control()) => {
                let single_char = text.chars().count() == 1;
                let (sel_start, sel_end) = self.selection();
                let had_selection = sel_start != sel_end;
                let prev_cursor = self.cursor;
                let prev_anchor = self.anchor;
                let removed = if had_selection {
                    String::from(&value[sel_start..sel_end])
                } else {
                    String::new()
                };
                if had_selection {
                    value.replace_range(sel_start..sel_end, "");
                    self.cursor = sel_start;
                }
                let before = value.len();
                if text.chars().any(char::is_control) {
                    let mut cursor = self.cursor;
                    for character in text.chars().filter(|character| !character.is_control()) {
                        value.insert(cursor, character);
                        cursor += character.len_utf8();
                    }
                } else {
                    value.insert_str(self.cursor, text);
                }
                let inserted = value.len() - before;
                let end = self.cursor + inserted;
                self.cursor = value
                    .grapheme_indices(true)
                    .map(|(offset, _)| offset)
                    .find(|boundary| *boundary >= end)
                    .unwrap_or(value.len());
                self.anchor = self.cursor;
                let can_merge = single_char && !had_selection && self.can_merge(now, EditKind::Insert, prev_cursor);
                if can_merge && let Some(last) = self.undos.back_mut() {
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
                response.changed = true;
            }
            Some(Edit::SelectAll) => {
                self.anchor = 0;
                self.cursor = value.len();
            }
            Some(Edit::DeleteBackward) => {
                let (sel_start, sel_end) = self.selection();
                let (start, end, has_selection) = if sel_start != sel_end {
                    (sel_start, sel_end, true)
                } else if self.cursor != 0 {
                    (previous_boundary(value, self.cursor), self.cursor, false)
                } else {
                    return response;
                };
                let prev_cursor = self.cursor;
                let prev_anchor = self.anchor;
                let can_merge = !has_selection && self.can_merge(now, EditKind::DeleteBackward, prev_cursor);
                if can_merge && let Some(last) = self.undos.back_mut() {
                    last.start = start;
                    last.removed.insert_str(0, &value[start..end]);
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
                    kind: EditKind::DeleteBackward,
                    cursor: self.cursor,
                });
                response.changed = true;
            }
            Some(Edit::DeleteForward) => {
                let (sel_start, sel_end) = self.selection();
                let (start, end, has_selection) = if sel_start != sel_end {
                    (sel_start, sel_end, true)
                } else if self.cursor != value.len() {
                    (self.cursor, next_boundary(value, self.cursor), false)
                } else {
                    return response;
                };
                let prev_cursor = self.cursor;
                let prev_anchor = self.anchor;
                let can_merge = !has_selection && self.can_merge(now, EditKind::DeleteForward, prev_cursor);
                if can_merge && let Some(last) = self.undos.back_mut() {
                    last.removed.push_str(&value[start..end]);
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
                    kind: EditKind::DeleteForward,
                    cursor: self.cursor,
                });
                response.changed = true;
            }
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
            Some(Edit::MoveToStart { extend }) => self.move_to(value, 0, extend),
            Some(Edit::MoveToEnd { extend }) => self.move_to(value, value.len(), extend),
            Some(Edit::Submit) => response.submitted = true,
            _ => {}
        }
        response
    }

    pub fn move_to(&mut self, value: &str, offset: usize, extend: bool) {
        self.cursor = boundary(value, offset);
        if !extend {
            self.anchor = self.cursor;
        }
    }
}

/// default text editing bindings
///
/// macos uses command and arrow keys or control a and e for start and end.
/// other platforms use home and end. shift extends the selection.
/// up and down move to the start and end on all platforms.
///
/// custom keymaps can fall back to this function for events they do not override.
/// returning `None` lets an event bubble and [`Edit::Ignore`] consumes it.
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

impl<T: Scalar> State<T> {
    fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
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
            state.update(&mut value, Some(Edit::Insert), ch, Duration::from_millis(i as u64 * 100));
        }
        state.update(&mut value, Some(Edit::Insert), "!", Duration::from_secs(2));
        assert_eq!(value, "hello!");

        // coalesced backspaces undo together
        state.update(&mut value, Some(Edit::DeleteBackward), "", Duration::from_secs(3));
        state.update(&mut value, Some(Edit::DeleteBackward), "", Duration::from_millis(3100));
        assert_eq!(value, "hell");

        assert!(state.update(&mut value, Some(Edit::Undo), "", Duration::from_secs(4)).changed);
        assert_eq!(value, "hello!");
        assert!(state.update(&mut value, Some(Edit::Undo), "", Duration::from_secs(4)).changed);
        assert_eq!(value, "hello");
        assert!(state.update(&mut value, Some(Edit::Undo), "", Duration::from_secs(4)).changed);
        assert_eq!(value, "");
        assert!(!state.update(&mut value, Some(Edit::Undo), "", Duration::from_secs(4)).changed);

        assert!(state.update(&mut value, Some(Edit::Redo), "", Duration::from_secs(4)).changed);
        assert_eq!(value, "hello");
        assert!(state.update(&mut value, Some(Edit::Redo), "", Duration::from_secs(4)).changed);
        assert_eq!(value, "hello!");

        // new edit clears redo stack
        state.update(&mut value, Some(Edit::Insert), "?", Duration::from_secs(6));
        assert_eq!(value, "hello!?");
        assert!(!state.update(&mut value, Some(Edit::Redo), "", Duration::from_secs(6)).changed);

        // max_undos = 0 disables history
        let mut disabled = State::<f32>::new().max_undos(0);
        let mut secret = String::new();
        disabled.update(&mut secret, Some(Edit::Insert), "a", Duration::ZERO);
        assert!(!disabled.update(&mut secret, Some(Edit::Undo), "", Duration::ZERO).changed);
    }
}
