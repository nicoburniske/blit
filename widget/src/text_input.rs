use alloc::{collections::VecDeque, string::String, vec::Vec};
use core::time::Duration;

use blit::{
    Axis, Context, KeyRoute, KeyboardEvent, Point, Rect, Scalar, Sides, Ui,
    input::{Input, Key, Modifiers, MouseButton, TouchPhase},
};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use crate::{Clipboard, interact};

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
    Copy,
    Cut,
    Paste,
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
    /// keeps a cursor at a soft wrap on the line it ends until the next edit
    pub upstream: bool,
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
            upstream: false,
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

    pub fn selected_text(&self) -> &str {
        let cursor = self.value.floor_char_boundary(self.cursor);
        let anchor = self.value.floor_char_boundary(self.anchor);
        &self.value[cursor.min(anchor)..cursor.max(anchor)]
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
/// the queries reuse the run `text_run` registers, which is returned for painting
pub fn drive<C: Context<Platform: Clipboard>, R: Copy>(
    ui: &mut Ui<'_, C>,
    state: &mut State<C::Scalar>,
    multiline: bool,
    keymap: fn(KeyboardEvent<'_>, bool) -> Option<Edit>,
    padding: Sides<C::Scalar>,
    text_run: impl FnOnce(&mut C::Platform, &str) -> R,
    mut offset_at: impl FnMut(&mut C::Platform, R, Rect<C::Scalar>, Point<C::Scalar>, Point<C::Scalar>) -> usize,
    mut caret_rect: impl FnMut(&mut C::Platform, R, Rect<C::Scalar>, Point<C::Scalar>, usize, bool) -> Rect<C::Scalar>,
) -> (Response, R) {
    let press = ui.interact(interact::press());
    let focus = ui.interact(interact::focus());
    let drag = ui.interact(if multiline {
        interact::drag()
    } else {
        interact::drag().axis(Axis::Horizontal)
    });
    let event = ui.keyboard(KeyRoute::Focused, move |event: KeyboardEvent<'_>| {
        keymap(event, multiline).is_some()
    });
    let editing = event.and_then(|event| keymap(event, multiline));
    let mut focused = focus;
    if focused && editing == Some(Edit::Blur) {
        ui.clear_focus();
        focused = false;
    }
    if focused {
        match editing {
            Some(Edit::Copy | Edit::Cut) => {
                let selected = state.selected_text();
                if !selected.is_empty() {
                    ui.context_mut().platform_mut().copy(selected);
                }
            }
            Some(Edit::Paste) if !matches!(event, Some(KeyboardEvent::Paste(_))) => {
                ui.context_mut().platform_mut().request_paste();
            }
            _ => {}
        }
    }
    let input_text = match event {
        Some(KeyboardEvent::Text(text)) => text,
        _ => "",
    };
    // line moves start from the caret as drawn before the edit clears upstream
    let (before, upstream) = ((state.cursor, state.anchor), state.upstream);
    let mut response = state.update(if focused { editing } else { None }, input_text, multiline, ui.time());
    if focused
        && editing == Some(Edit::Paste)
        && let Some(KeyboardEvent::Paste(text)) = event
    {
        response.changed |= state.paste(text, multiline, ui.time());
    }
    response.focused = focused;
    let run = text_run(ui.context_mut().platform_mut(), &state.value);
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
        {
            let platform = ui.context_mut().platform_mut();
            let caret = caret_rect(platform, run, area, state.offset, state.cursor, upstream);
            let left = area.x - state.offset.x - one;
            let below = caret.y + caret.height.max(one);
            let offset = match edit {
                Edit::MoveToLineStart { .. } => offset_at(platform, run, area, state.offset, Point::new(left, caret.y)),
                // a soft wrap ends a line at the next line's start, a hard break or trimmed space a grapheme before it
                Edit::MoveToLineEnd { .. } => {
                    let next = offset_at(platform, run, area, state.offset, Point::new(left, below));
                    if caret_rect(platform, run, area, state.offset, next, false).y == caret.y {
                        state.value.len()
                    } else if caret_rect(platform, run, area, state.offset, next, true).y == caret.y {
                        state.upstream = true;
                        next
                    } else {
                        previous_boundary(&state.value, next)
                    }
                }
                _ => {
                    let up = matches!(edit, Edit::MoveUp { .. });
                    let target_x = *state.preferred_x.get_or_insert(caret.x + state.offset.x) - state.offset.x;
                    let target_y = if up { caret.y - one } else { below };
                    let offset = offset_at(platform, run, area, state.offset, Point::new(target_x, target_y));
                    if caret_rect(platform, run, area, state.offset, offset, false).y == caret.y {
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
                } => Some((*position, modifiers.contains(Modifiers::SHIFT))),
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
            let offset = offset_at(ui.context_mut().platform_mut(), run, area, state.offset, position);
            state.move_to(offset, extend);
            state.preferred_x = None;
            state.upstream = false;
        }
        let moved = (state.cursor, state.anchor) != before;
        if focused && (response.changed || moved) {
            let caret = caret_rect(
                ui.context_mut().platform_mut(),
                run,
                area,
                state.offset,
                state.cursor,
                state.upstream,
            );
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
        let end = caret_rect(
            ui.context_mut().platform_mut(),
            run,
            area,
            state.offset,
            state.value.len(),
            false,
        );
        if multiline {
            let max_offset_y = (end.y + end.height + state.offset.y - area.y - area.height).max(C::Scalar::ZERO);
            if max_offset_y > C::Scalar::ZERO {
                let scroll = ui.interact(interact::scroll().axis(Axis::Vertical));
                if scroll.delta.y != 0.0 {
                    state.offset.y = state.offset.y - C::Scalar::from_f32(scroll.delta.y);
                }
            }
            state.offset.y = state.offset.y.clamp(C::Scalar::ZERO, max_offset_y);
        } else {
            let max_offset_x = (end.x + end.width.max(one) + state.offset.x - area.x - area.width).max(C::Scalar::ZERO);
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
        self.upstream &= edit.is_none();
        let mut response = Response::default();
        match edit {
            Some(Edit::Insert) => response.changed = self.insert_text(text, multiline, true, now),
            Some(Edit::InsertNewline) => response.changed = self.insert_text("\n", multiline, true, now),
            Some(Edit::SelectAll) => {
                self.anchor = 0;
                self.cursor = self.value.len();
                self.last_edit = None;
            }
            Some(Edit::Cut) if self.cursor != self.anchor => {
                response.changed = self.delete(EditKind::DeleteBackward, false, now);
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

    pub fn paste(&mut self, text: &str, multiline: bool, now: Duration) -> bool {
        self.cursor = self.value.floor_char_boundary(self.cursor);
        self.anchor = self.value.floor_char_boundary(self.anchor);
        self.offset = Point::new(self.offset.x.max(T::ZERO), self.offset.y.max(T::ZERO));
        self.preferred_x = None;
        self.upstream = false;
        self.insert_text(text, multiline, false, now)
    }

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.cursor = boundary(&self.value, offset);
        if !extend {
            self.anchor = self.cursor;
        }
        self.last_edit = None;
    }
}

/// default text editing bindings
///
/// multiline inputs insert newlines on enter and move by visual lines
pub fn default_keymap(event: KeyboardEvent<'_>, multiline: bool) -> Option<Edit> {
    match event {
        KeyboardEvent::Text(text)
            if text
                .chars()
                .any(|character| !character.is_control() || (multiline && character == '\n')) =>
        {
            Some(Edit::Insert)
        }
        KeyboardEvent::Paste(_) => Some(Edit::Paste),
        KeyboardEvent::Key(key) if key.pressed => {
            let extend = key.modifiers.contains(Modifiers::SHIFT);
            let macos = cfg!(target_os = "macos");
            let shortcut = key
                .modifiers
                .contains(if macos { Modifiers::SUPER } else { Modifiers::CONTROL });
            let word = key
                .modifiers
                .contains(if macos { Modifiers::ALT } else { Modifiers::CONTROL });
            let control = key.modifiers.contains(Modifiers::CONTROL);
            Some(match key.key {
                Key::Character('a' | 'A') if shortcut => Edit::SelectAll,
                Key::Character('c' | 'C') if shortcut => Edit::Copy,
                Key::Character('x' | 'X') if shortcut => Edit::Cut,
                Key::Character('v' | 'V') if shortcut => Edit::Paste,
                Key::Character('z' | 'Z') if shortcut && extend => Edit::Redo,
                Key::Character('z' | 'Z') if shortcut => Edit::Undo,
                Key::Character('y' | 'Y') if !macos && shortcut => Edit::Redo,
                Key::ArrowLeft if macos && shortcut && multiline => Edit::MoveToLineStart { extend },
                Key::ArrowRight if macos && shortcut && multiline => Edit::MoveToLineEnd { extend },
                Key::ArrowLeft if macos && shortcut => Edit::MoveToStart { extend },
                Key::ArrowRight if macos && shortcut => Edit::MoveToEnd { extend },
                Key::Character('a' | 'A') if macos && multiline && control => Edit::MoveToLineStart { extend },
                Key::Character('e' | 'E') if macos && multiline && control => Edit::MoveToLineEnd { extend },
                Key::Character('a' | 'A') if macos && control => Edit::MoveToStart { extend },
                Key::Character('e' | 'E') if macos && control => Edit::MoveToEnd { extend },
                Key::Backspace if word => Edit::DeleteWordBackward,
                Key::Delete if word => Edit::DeleteWordForward,
                Key::ArrowLeft if word => Edit::MoveWordLeft { extend },
                Key::ArrowRight if word => Edit::MoveWordRight { extend },
                Key::Backspace => Edit::DeleteBackward,
                Key::Delete => Edit::DeleteForward,
                Key::ArrowLeft => Edit::MoveLeft { extend },
                Key::ArrowRight => Edit::MoveRight { extend },
                Key::ArrowUp if multiline && !(macos && shortcut) => Edit::MoveUp { extend },
                Key::ArrowDown if multiline && !(macos && shortcut) => Edit::MoveDown { extend },
                Key::ArrowUp => Edit::MoveToStart { extend },
                Key::ArrowDown => Edit::MoveToEnd { extend },
                Key::Home if !macos && multiline && !shortcut => Edit::MoveToLineStart { extend },
                Key::End if !macos && multiline && !shortcut => Edit::MoveToLineEnd { extend },
                Key::Home if !macos => Edit::MoveToStart { extend },
                Key::End if !macos => Edit::MoveToEnd { extend },
                Key::Enter if multiline && !shortcut => Edit::InsertNewline,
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

    fn insert_text(&mut self, text: &str, multiline: bool, merge: bool, now: Duration) -> bool {
        if !text
            .chars()
            .any(|character| !character.is_control() || (multiline && matches!(character, '\n' | '\r')))
        {
            return false;
        }
        let single_char = merge && text.chars().count() == 1 && !matches!(text, "\n" | "\r");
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
        let mut prev_cr = false;
        for chunk in text.split_inclusive(char::is_control) {
            let trimmed = chunk.trim_end_matches(char::is_control);
            if !trimmed.is_empty() {
                self.value.insert_str(cursor, trimmed);
                cursor += trimmed.len();
            }
            if multiline && let Some(control) = chunk.chars().next_back().filter(|c| c.is_control()) {
                if control == '\r' || (control == '\n' && !prev_cr) {
                    self.value.insert(cursor, '\n');
                    cursor += 1;
                }
                prev_cr = control == '\r';
            } else {
                prev_cr = false;
            }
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
        self.last_edit = (single_char && self.cursor == cursor).then_some(LastEdit {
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
