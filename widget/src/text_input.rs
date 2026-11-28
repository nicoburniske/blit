use alloc::{collections::VecDeque, string::String, vec::Vec};
use core::time::Duration;

use blit::{
    Axis, KeyboardEvent, Point, Rect, Scalar, Sides, Ui,
    input::{Input, Key, MouseButton, TouchPhase},
};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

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
    DeleteWordBackward,
    DeleteWordForward,
    MoveLeft {
        extend: bool,
    },
    MoveRight {
        extend: bool,
    },
    MoveWordLeft {
        extend: bool,
    },
    MoveWordRight {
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

/// the edited text with its selection, scroll offset, and undo history
#[derive(Clone, Debug, PartialEq)]
pub struct State<T> {
    pub cursor: usize,
    pub anchor: usize,
    pub offset: Point<T>,
    pub preferred_x: Option<T>,
    pub max_undos: usize,
    value: String,
    undos: VecDeque<Change>,
    redos: Vec<Change>,
    last_edit: Option<LastEdit>,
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
            value: String::new(),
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

    pub fn value(&self) -> &str {
        &self.value
    }

    /// replaces the text and clears the undo history it no longer matches
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.clear_history();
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
///
/// `text_run` registers the edited text once and the queries reuse it, so the returned run also suits painting
pub fn drive<C: Context, R: Copy>(
    ui: &mut Ui<'_, C>,
    state: &mut State<C::Scalar>,
    multiline: bool,
    keymap: Option<fn(KeyboardEvent<'_>) -> Option<Edit>>,
    padding: Sides<C::Scalar>,
    text_run: impl FnOnce(&mut C, &str) -> R,
    mut offset_at: impl FnMut(&mut C, R, Rect<C::Scalar>, Point<C::Scalar>, Point<C::Scalar>) -> usize,
    mut caret_rect: impl FnMut(&mut C, R, Rect<C::Scalar>, Point<C::Scalar>, usize) -> Option<Rect<C::Scalar>>,
) -> (Response, R) {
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
    let before = (state.cursor, state.anchor);
    let mut response = state.update(if focused { editing } else { None }, input_text, multiline, ui.time());
    response.focused = focused;
    let run = text_run(ui.context_mut(), &state.value);
    if let Some(area) = ui.area().map(|area| area.inset(padding)) {
        let one = C::Scalar::from_f32(1.0);
        // visual lines only exist in the layout so these moves query it instead of scanning the text
        if focused
            && let Some(
                edit @ (Edit::MoveUp { extend }
                | Edit::MoveDown { extend }
                | Edit::MoveToLineStart { extend }
                | Edit::MoveToLineEnd { extend }),
            ) = editing
            && let Some(caret) = caret_rect(ui.context_mut(), run, area, state.offset, state.cursor)
        {
            let left = area.x - state.offset.x - one;
            let below = caret.y + caret.height.max(one);
            let offset = match edit {
                Edit::MoveToLineStart { .. } => {
                    offset_at(ui.context_mut(), run, area, state.offset, Point::new(left, caret.y))
                }
                // a line ends one grapheme before the next line starts
                Edit::MoveToLineEnd { .. } => {
                    let next = offset_at(ui.context_mut(), run, area, state.offset, Point::new(left, below));
                    if caret_rect(ui.context_mut(), run, area, state.offset, next).is_some_and(|next| next.y != caret.y)
                    {
                        previous_boundary(&state.value, next)
                    } else {
                        state.value.len()
                    }
                }
                _ => {
                    let up = matches!(edit, Edit::MoveUp { .. });
                    let target_x = *state.preferred_x.get_or_insert(caret.x + state.offset.x) - state.offset.x;
                    let target_y = if up { caret.y - one } else { below };
                    let offset = offset_at(
                        ui.context_mut(),
                        run,
                        area,
                        state.offset,
                        Point::new(target_x, target_y),
                    );
                    if caret_rect(ui.context_mut(), run, area, state.offset, offset)
                        .is_some_and(|next| next.y == caret.y)
                    {
                        if up { 0 } else { state.value.len() }
                    } else {
                        offset
                    }
                }
            };
            state.move_to(offset, extend);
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
            let offset = offset_at(ui.context_mut(), run, area, state.offset, position);
            state.move_to(offset, extend);
            state.preferred_x = None;
        }
        let moved = (state.cursor, state.anchor) != before;
        if focused
            && (response.changed || moved)
            && let Some(caret) = caret_rect(ui.context_mut(), run, area, state.offset, state.cursor)
        {
            if multiline {
                if caret.y < area.y {
                    state.offset.y = (state.offset.y - area.y + caret.y).max(C::Scalar::ZERO);
                } else if caret.y + caret.height > area.y + area.height {
                    state.offset.y = state.offset.y + caret.y + caret.height - area.y - area.height;
                }
            } else {
                let caret_width = caret.width.max(one);
                if caret.x < area.x {
                    state.offset.x = (state.offset.x - area.x + caret.x).max(C::Scalar::ZERO);
                } else if caret.x + caret_width > area.x + area.width {
                    state.offset.x = state.offset.x + caret.x + caret_width - area.x - area.width;
                }
            }
        }
        // the end caret bounds scrolling so shrinking text or a growing area never leaves empty space
        let end = caret_rect(ui.context_mut(), run, area, state.offset, state.value.len());
        if multiline {
            let max_offset_y = end.map_or(C::Scalar::ZERO, |end| {
                (end.y + end.height + state.offset.y - area.y - area.height).max(C::Scalar::ZERO)
            });
            if max_offset_y > C::Scalar::ZERO {
                let scroll = ui.interact(interact::scroll().axis(Axis::Vertical));
                if scroll.delta.y != 0.0 {
                    state.offset.y = state.offset.y - C::Scalar::from_f32(scroll.delta.y);
                }
            }
            state.offset.y = state.offset.y.clamp(C::Scalar::ZERO, max_offset_y);
        } else {
            let max_offset_x = end.map_or(C::Scalar::ZERO, |end| {
                (end.x + end.width.max(one) + state.offset.x - area.x - area.width).max(C::Scalar::ZERO)
            });
            state.offset.x = state.offset.x.clamp(C::Scalar::ZERO, max_offset_x);
        }
    } else if focused && (response.changed || (state.cursor, state.anchor) != before) {
        ui.request_frame();
    }
    (response, run)
}

impl<T: Scalar> State<T> {
    /// applies an edit that needs no layout
    /// vertical and visual line moves are left to [`drive`]
    pub fn update(&mut self, edit: Option<Edit>, text: &str, multiline: bool, now: Duration) -> Response {
        self.cursor = self.value.floor_char_boundary(self.cursor);
        self.anchor = self.value.floor_char_boundary(self.anchor);
        self.offset = Point::new(self.offset.x.max(T::ZERO), self.offset.y.max(T::ZERO));
        if edit.is_some_and(|edit| !matches!(edit, Edit::MoveUp { .. } | Edit::MoveDown { .. })) {
            self.preferred_x = None;
        }
        let mut response = Response::default();
        match edit {
            Some(Edit::Insert) => response.changed = self.insert_text(text, multiline, now),
            Some(Edit::InsertNewline) => response.changed = self.insert_text("\n", multiline, now),
            Some(Edit::SelectAll) => {
                self.anchor = 0;
                self.cursor = self.value.len();
                self.last_edit = None;
            }
            Some(Edit::DeleteBackward) => response.changed = self.delete(EditKind::DeleteBackward, false, now),
            Some(Edit::DeleteForward) => response.changed = self.delete(EditKind::DeleteForward, false, now),
            Some(Edit::DeleteWordBackward) => response.changed = self.delete(EditKind::DeleteBackward, true, now),
            Some(Edit::DeleteWordForward) => response.changed = self.delete(EditKind::DeleteForward, true, now),
            Some(Edit::Undo) => {
                if let Some(change) = self.undos.pop_back() {
                    let inverse = self.apply_change(change);
                    self.redos.push(inverse);
                    self.last_edit = None;
                    response.changed = true;
                }
            }
            Some(Edit::Redo) => {
                if let Some(change) = self.redos.pop() {
                    let inverse = self.apply_change(change);
                    self.push_undo_entry(inverse);
                    self.last_edit = None;
                    response.changed = true;
                }
            }
            Some(Edit::MoveLeft { extend }) => {
                let (start, end) = self.selection();
                let cursor = if !extend && start != end {
                    start
                } else {
                    previous_boundary(&self.value, self.cursor)
                };
                self.move_to(cursor, extend);
            }
            Some(Edit::MoveRight { extend }) => {
                let (start, end) = self.selection();
                let cursor = if !extend && start != end {
                    end
                } else {
                    next_boundary(&self.value, self.cursor)
                };
                self.move_to(cursor, extend);
            }
            Some(Edit::MoveWordLeft { extend }) => self.move_to(previous_word(&self.value, self.cursor), extend),
            Some(Edit::MoveWordRight { extend }) => self.move_to(next_word(&self.value, self.cursor), extend),
            Some(Edit::MoveToStart { extend }) => self.move_to(0, extend),
            Some(Edit::MoveToEnd { extend }) => self.move_to(self.value.len(), extend),
            Some(Edit::Submit) => response.submitted = true,
            _ => {}
        }
        response
    }

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.cursor = boundary(&self.value, offset);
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
            let word = if macos {
                key.modifiers.alt()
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
                Key::Backspace if word => Edit::DeleteWordBackward,
                Key::Delete if word => Edit::DeleteWordForward,
                Key::ArrowLeft if word => Edit::MoveWordLeft { extend },
                Key::ArrowRight if word => Edit::MoveWordRight { extend },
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
        KeyboardEvent::Text(text)
            if text
                .chars()
                .any(|character| !character.is_control() || character == '\n') =>
        {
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

    fn delete(&mut self, kind: EditKind, word: bool, now: Duration) -> bool {
        let (sel_start, sel_end) = self.selection();
        let (start, end, has_selection) = if sel_start != sel_end {
            (sel_start, sel_end, true)
        } else if kind == EditKind::DeleteBackward && self.cursor != 0 {
            let start = if word {
                previous_word(&self.value, self.cursor)
            } else {
                previous_boundary(&self.value, self.cursor)
            };
            (start, self.cursor, false)
        } else if kind == EditKind::DeleteForward && self.cursor != self.value.len() {
            let end = if word {
                next_word(&self.value, self.cursor)
            } else {
                next_boundary(&self.value, self.cursor)
            };
            (self.cursor, end, false)
        } else {
            return false;
        };
        let (prev_cursor, prev_anchor) = (self.cursor, self.anchor);
        let merge = !has_selection && !word;
        if merge
            && self.can_merge(now, kind, prev_cursor)
            && let Some(last) = self.undos.back_mut()
        {
            if kind == EditKind::DeleteBackward {
                last.start = start;
                last.removed.insert_str(0, &self.value[start..end]);
            } else {
                last.removed.push_str(&self.value[start..end]);
            }
            self.redos.clear();
        } else {
            self.push_undo(Change {
                start,
                inserted: 0,
                removed: String::from(&self.value[start..end]),
                cursor: prev_cursor,
                anchor: prev_anchor,
            });
        }
        self.value.replace_range(start..end, "");
        self.cursor = start;
        self.anchor = start;
        self.last_edit = merge.then_some(LastEdit {
            time: now,
            kind,
            cursor: self.cursor,
        });
        true
    }

    fn insert_text(&mut self, text: &str, multiline: bool, now: Duration) -> bool {
        let allowed = |character: char| !character.is_control() || (multiline && character == '\n');
        let mut chunks = text
            .split(|character| !allowed(character))
            .filter(|chunk| !chunk.is_empty());
        let Some(first) = chunks.next() else {
            return false;
        };
        let single_char = text.chars().count() == 1 && text != "\n";
        let (sel_start, sel_end) = self.selection();
        let had_selection = sel_start != sel_end;
        let (prev_cursor, prev_anchor) = (self.cursor, self.anchor);
        let removed = if had_selection {
            String::from(&self.value[sel_start..sel_end])
        } else {
            String::new()
        };
        if had_selection {
            self.value.replace_range(sel_start..sel_end, "");
            self.cursor = sel_start;
        }
        let mut cursor = self.cursor;
        for chunk in core::iter::once(first).chain(chunks) {
            self.value.insert_str(cursor, chunk);
            cursor += chunk.len();
        }
        let inserted = cursor - self.cursor;
        // text joining a following grapheme leaves the caret after the whole cluster
        let floor = boundary(&self.value, cursor);
        self.cursor = if floor == cursor {
            cursor
        } else {
            next_boundary(&self.value, floor)
        };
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

    /// history only records edits to the owned value so every change applies exactly
    fn apply_change(&mut self, change: Change) -> Change {
        let end = change.start + change.inserted;
        let inverse = Change {
            start: change.start,
            inserted: change.removed.len(),
            removed: String::from(&self.value[change.start..end]),
            cursor: self.cursor,
            anchor: self.anchor,
        };
        self.value.replace_range(change.start..end, &change.removed);
        self.cursor = change.cursor;
        self.anchor = change.anchor;
        inverse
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

fn previous_word(value: &str, offset: usize) -> usize {
    value[..offset]
        .split_word_bound_indices()
        .rev()
        .find(|(_, segment)| !segment.chars().all(char::is_whitespace))
        .map_or(0, |(start, _)| start)
}

fn next_word(value: &str, offset: usize) -> usize {
    value[offset..]
        .split_word_bound_indices()
        .find(|(_, segment)| !segment.chars().all(char::is_whitespace))
        .map_or(value.len(), |(start, segment)| offset + start + segment.len())
}

/// snaps down to a grapheme boundary by inspecting only the surrounding clusters
fn boundary(value: &str, offset: usize) -> usize {
    let offset = value.floor_char_boundary(offset);
    // the whole string is one chunk so the cursor never asks for more context
    let mut graphemes = GraphemeCursor::new(offset, value.len(), true);
    if graphemes.is_boundary(value, 0) == Ok(true) {
        offset
    } else {
        graphemes.prev_boundary(value, 0).ok().flatten().unwrap_or(0)
    }
}
