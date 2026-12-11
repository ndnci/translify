//! A multi-line editor for the YAML files of a project: line numbers, YAML colouring, marks
//! on lines with problems, undo, indentation that follows the document, and the platform's
//! input methods and clipboard.

use std::collections::HashMap;
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Font, GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Role, ScrollHandle, ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
    fill, point, prelude::*, px, relative, size,
};

use crate::theme::Theme;

actions!(
    editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocumentStart,
        DocumentEnd,
        PageUp,
        PageDown,
        SelectAll,
        Newline,
        Indent,
        Outdent,
        ToggleComment,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        Save
    ]
);

const CONTEXT: &str = "Editor";
const INDENT: &str = "  ";
const GUTTER: f32 = 52.;
const HISTORY: usize = 300;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some(CONTEXT)),
        KeyBinding::new("delete", Delete, Some(CONTEXT)),
        KeyBinding::new("left", Left, Some(CONTEXT)),
        KeyBinding::new("right", Right, Some(CONTEXT)),
        KeyBinding::new("up", Up, Some(CONTEXT)),
        KeyBinding::new("down", Down, Some(CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("shift-up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("shift-down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("home", Home, Some(CONTEXT)),
        KeyBinding::new("end", End, Some(CONTEXT)),
        KeyBinding::new("shift-home", SelectHome, Some(CONTEXT)),
        KeyBinding::new("shift-end", SelectEnd, Some(CONTEXT)),
        KeyBinding::new(primary!("home"), DocumentStart, Some(CONTEXT)),
        KeyBinding::new(primary!("end"), DocumentEnd, Some(CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(CONTEXT)),
        KeyBinding::new("enter", Newline, Some(CONTEXT)),
        KeyBinding::new("tab", Indent, Some(CONTEXT)),
        KeyBinding::new("shift-tab", Outdent, Some(CONTEXT)),
        KeyBinding::new(primary!("/"), ToggleComment, Some(CONTEXT)),
        KeyBinding::new(primary!("a"), SelectAll, Some(CONTEXT)),
        KeyBinding::new(primary!("v"), Paste, Some(CONTEXT)),
        KeyBinding::new(primary!("c"), Copy, Some(CONTEXT)),
        KeyBinding::new(primary!("x"), Cut, Some(CONTEXT)),
        KeyBinding::new(primary!("z"), Undo, Some(CONTEXT)),
        KeyBinding::new(primary!("shift-z"), Redo, Some(CONTEXT)),
        KeyBinding::new(primary!("y"), Redo, Some(CONTEXT)),
        KeyBinding::new(primary!("s"), Save, Some(CONTEXT)),
    ]);
}

/// Emitted whenever the text changes.
pub struct Changed;
/// Emitted on the save shortcut.
pub struct SaveRequested;

/// A line to mark: a problem found by the compiler.
#[derive(Debug, Clone)]
pub struct Mark {
    /// Line index, from 0.
    pub line: usize,
    pub error: bool,
    pub message: String,
}

#[derive(Clone)]
struct Snapshot {
    text: String,
    selected: Range<usize>,
}

pub struct Editor {
    focus: FocusHandle,
    text: String,
    /// Byte offset of the start of every line.
    starts: Vec<usize>,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// The x the cursor keeps while moving up and down.
    goal_x: Option<Pixels>,
    marks: Vec<Mark>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Typing extends the last undo step instead of opening a new one.
    typing: bool,
    selecting: bool,
    scroll: ScrollHandle,
    autoscroll: bool,
    // From the last paint.
    font: Option<Font>,
    font_size: Pixels,
    line_height: Pixels,
    bounds: Option<Bounds<Pixels>>,
    shaped: HashMap<usize, ShapedLine>,
}

impl EventEmitter<Changed> for Editor {}
impl EventEmitter<SaveRequested> for Editor {}

impl Editor {
    pub fn new(text: String, cx: &mut Context<Self>) -> Editor {
        let mut editor = Editor {
            focus: cx.focus_handle().tab_stop(true),
            text: String::new(),
            starts: vec![0],
            selected: 0..0,
            reversed: false,
            marked: None,
            goal_x: None,
            marks: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            selecting: false,
            scroll: ScrollHandle::new(),
            autoscroll: false,
            font: None,
            font_size: px(14.),
            line_height: px(20.),
            bounds: None,
            shaped: HashMap::new(),
        };
        editor.load(text);
        editor
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text without an undo step: the file was read again from disk.
    pub fn load(&mut self, text: String) {
        self.text = text.replace("\r\n", "\n");
        self.reindex();
        let end = self.selected.end.min(self.text.len());
        let end = self.floor(end);
        self.selected = end..end;
        self.reversed = false;
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.typing = false;
    }

    /// The problem on the cursor's line, if there is one.
    pub fn mark_at_cursor(&self) -> Option<&Mark> {
        let line = self.line_of(self.cursor());
        self.marks.iter().filter(|mark| mark.line == line).max_by_key(|mark| mark.error)
    }

    pub fn set_marks(&mut self, marks: Vec<Mark>, cx: &mut Context<Self>) {
        self.marks = marks;
        cx.notify();
    }

    /// Puts the cursor at the start of `line` (from 0) and shows it.
    pub fn go_to_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let line = line.min(self.starts.len() - 1);
        let offset = self.starts[line] + indentation(&self.text[self.line_range(line)]).len();
        self.move_to(offset, cx);
        window.focus(&self.focus, cx);
    }

    fn reindex(&mut self) {
        self.starts = std::iter::once(0).chain(self.text.match_indices('\n').map(|(i, _)| i + 1)).collect();
        self.shaped.clear();
    }

    fn floor(&self, mut offset: usize) -> usize {
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn line_of(&self, offset: usize) -> usize {
        self.starts.partition_point(|start| *start <= offset) - 1
    }

    /// The bytes of line `index`, without its newline.
    fn line_range(&self, index: usize) -> Range<usize> {
        let start = self.starts[index];
        let end = self.starts.get(index + 1).map_or(self.text.len(), |next| next - 1);
        start..end
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn previous(&self, offset: usize) -> usize {
        self.text[..offset].char_indices().next_back().map(|(i, _)| i).unwrap_or(0)
    }

    fn next(&self, offset: usize) -> usize {
        self.text[offset..].char_indices().nth(1).map(|(i, _)| offset + i).unwrap_or(self.text.len())
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        self.goal_x = None;
        self.typing = false;
        self.autoscroll = true;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset
        } else {
            self.selected.end = offset
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        self.typing = false;
        self.autoscroll = true;
        cx.notify();
    }

    fn remember(&mut self) {
        self.undo.push(Snapshot { text: self.text.clone(), selected: self.selected.clone() });
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Replaces `range` with `text`, as one undo step unless it continues typing.
    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let typed = text.chars().count() == 1 && range.is_empty() && !text.contains('\n');
        if !(typed && self.typing) {
            self.remember();
        }
        self.typing = typed;
        self.text.replace_range(range.clone(), text);
        self.reindex();
        let end = range.start + text.len();
        self.selected = end..end;
        self.reversed = false;
        self.marked = None;
        self.goal_x = None;
        self.autoscroll = true;
        cx.emit(Changed);
        cx.notify();
    }

    /// Replaces whole lines `lines` with `text` and selects `selected` afterwards.
    fn edit_lines(&mut self, lines: Range<usize>, text: &str, selected: Range<usize>, cx: &mut Context<Self>) {
        self.remember();
        self.typing = false;
        let start = self.starts[lines.start];
        let end = self.line_range(lines.end - 1).end;
        self.text.replace_range(start..end, text);
        self.reindex();
        self.selected = selected.start.min(self.text.len())..selected.end.min(self.text.len());
        self.reversed = false;
        self.autoscroll = true;
        cx.emit(Changed);
        cx.notify();
    }

    fn selected_lines(&self) -> Range<usize> {
        let first = self.line_of(self.selected.start);
        let mut last = self.line_of(self.selected.end);
        if last > first && self.selected.end == self.starts[last] {
            last -= 1;
        }
        first..last + 1
    }

    fn shape(&mut self, line: usize, window: &mut Window, cx: &App) -> ShapedLine {
        if let Some(shaped) = self.shaped.get(&line) {
            return shaped.clone();
        }
        let theme = cx.global::<Theme>().clone();
        let text = &self.text[self.line_range(line)];
        let font = self.font.clone().unwrap_or_else(|| window.text_style().font());
        let runs = runs(text, &font, &theme);
        let shaped = window.text_system().shape_line(SharedString::from(text.to_owned()), self.font_size, &runs, None);
        self.shaped.insert(line, shaped.clone());
        shaped
    }

    fn x_of(&mut self, offset: usize, window: &mut Window, cx: &App) -> Pixels {
        let line = self.line_of(offset);
        self.shape(line, window, cx).x_for_index(offset - self.starts[line])
    }

    /// The offset on `line` closest to `x`.
    fn offset_at(&mut self, line: usize, x: Pixels, window: &mut Window, cx: &App) -> usize {
        let shaped = self.shape(line, window, cx);
        let range = self.line_range(line);
        self.floor((range.start + shaped.closest_index_for_x(x)).min(range.end))
    }

    fn vertical(&mut self, lines: isize, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor();
        let goal = match self.goal_x {
            Some(x) => x,
            None => self.x_of(cursor, window, cx),
        };
        let line = self.line_of(cursor) as isize + lines;
        let to = if line < 0 {
            0
        } else if line as usize >= self.starts.len() {
            self.text.len()
        } else {
            self.offset_at(line as usize, goal, window, cx)
        };
        if select {
            self.select_to(to, cx)
        } else {
            self.move_to(to, cx)
        }
        self.goal_x = Some(goal);
    }

    fn page(&self) -> isize {
        let height = self.scroll.bounds().size.height;
        ((height / self.line_height).floor() as isize - 2).max(1)
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            let cursor = self.cursor();
            let line = self.line_of(cursor);
            let before = &self.text[self.starts[line]..cursor];
            // In the indentation, one step back removes a whole level.
            let start = if !before.is_empty() && before.chars().all(|c| c == ' ') {
                cursor - (before.len() - 1) % INDENT.len() - 1
            } else {
                self.previous(cursor)
            };
            self.selected = start..cursor;
        }
        if !self.selected.is_empty() {
            self.typing = false;
            self.replace(self.selected.clone(), "", cx);
        }
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            let end = self.next(self.cursor());
            self.selected = self.selected.start..end;
        }
        if !self.selected.is_empty() {
            self.typing = false;
            self.replace(self.selected.clone(), "", cx);
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.previous(self.cursor()) } else { self.selected.start };
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.next(self.cursor()) } else { self.selected.end };
        self.move_to(to, cx);
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, false, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, false, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous(self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next(self.cursor()), cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, window, cx);
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-self.page(), false, window, cx);
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(self.page(), false, window, cx);
    }

    /// The start of the text of the line, or of the line when already there.
    fn home_of(&self) -> usize {
        let cursor = self.cursor();
        let line = self.line_of(cursor);
        let range = self.line_range(line);
        let text_start = range.start + indentation(&self.text[range.clone()]).len();
        if cursor == text_start { range.start } else { text_start }
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.home_of(), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_range(self.line_of(self.cursor())).end, cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.home_of(), cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_range(self.line_of(self.cursor())).end, cx);
    }

    fn document_start(&mut self, _: &DocumentStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn document_end(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.text.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.selected.start;
        let line = self.line_of(cursor);
        let before = &self.text[self.starts[line]..cursor];
        let mut indent = indentation(before).to_owned();
        let trimmed = strip_comment(before).trim_end();
        if trimmed.ends_with(':') {
            indent.push_str(INDENT);
        } else if let Some(item) = trimmed.trim_start().strip_prefix("- ")
            && item.trim_end().ends_with(':')
        {
            // `- name:` opens a mapping inside the list item.
            indent.push_str(INDENT);
            indent.push_str(INDENT);
        }
        self.replace(self.selected.clone(), &format!("\n{indent}"), cx);
    }

    fn indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = self.selected_lines();
        if lines.len() == 1 && !self.selected_whole_line() {
            let column = self.cursor() - self.starts[self.line_of(self.cursor())];
            let spaces = INDENT.len() - column % INDENT.len();
            self.replace(self.selected.clone(), &" ".repeat(spaces), cx);
            return;
        }
        let range = self.starts[lines.start]..self.line_range(lines.end - 1).end;
        let text: Vec<String> = self.text[range.clone()]
            .split('\n')
            .map(|line| if line.is_empty() { String::new() } else { format!("{INDENT}{line}") })
            .collect();
        let text = text.join("\n");
        let selected = range.start..range.start + text.len();
        self.edit_lines(lines, &text, selected, cx);
    }

    fn selected_whole_line(&self) -> bool {
        let line = self.line_of(self.selected.start);
        !self.selected.is_empty() && self.selected == self.line_range(line)
    }

    fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = self.selected_lines();
        let range = self.starts[lines.start]..self.line_range(lines.end - 1).end;
        let text: Vec<&str> = self.text[range.clone()]
            .split('\n')
            .map(|line| {
                let remove = indentation(line).len().min(INDENT.len());
                &line[remove..]
            })
            .collect();
        let text = text.join("\n");
        if text.len() == range.len() {
            return;
        }
        let selected = range.start..range.start + text.len();
        self.edit_lines(lines, &text, selected, cx);
    }

    fn toggle_comment(&mut self, _: &ToggleComment, _: &mut Window, cx: &mut Context<Self>) {
        let lines = self.selected_lines();
        let range = self.starts[lines.start]..self.line_range(lines.end - 1).end;
        let text = toggle_comments(&self.text[range.clone()]);
        let selected = range.start..range.start + text.len();
        self.edit_lines(lines, &text, selected, cx);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.typing = false;
            self.replace(self.selected.clone(), &text.replace("\r\n", "\n"), cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_string()));
            self.typing = false;
            self.replace(self.selected.clone(), "", cx);
        }
    }

    fn restore(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.text = snapshot.text;
        self.reindex();
        self.selected = snapshot.selected;
        self.reversed = false;
        self.typing = false;
        self.autoscroll = true;
        cx.emit(Changed);
        cx.notify();
    }

    fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.undo.pop() {
            self.redo.push(Snapshot { text: self.text.clone(), selected: self.selected.clone() });
            self.restore(snapshot, cx);
        }
    }

    fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.redo.pop() {
            self.undo.push(Snapshot { text: self.text.clone(), selected: self.selected.clone() });
            self.restore(snapshot, cx);
        }
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SaveRequested);
    }

    fn offset_for_point(&mut self, position: Point<Pixels>, window: &mut Window, cx: &App) -> usize {
        let Some(bounds) = self.bounds else { return self.cursor() };
        let y = position.y - bounds.top();
        if y < px(0.) {
            return 0;
        }
        let line = (y / self.line_height).floor() as usize;
        if line >= self.starts.len() {
            return self.text.len();
        }
        self.offset_at(line, position.x - bounds.left() - px(GUTTER), window, cx)
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let offset = self.offset_for_point(event.position, window, cx);
        if event.click_count == 2 {
            let range = word_at(&self.text, offset);
            self.selected = range;
            self.reversed = false;
            cx.notify();
            return;
        }
        if event.click_count >= 3 {
            let line = self.line_of(offset);
            let range = self.line_range(line);
            self.selected = range.start..(range.end + 1).min(self.text.len());
            self.reversed = false;
            cx.notify();
            return;
        }
        self.selecting = true;
        if event.modifiers.shift { self.select_to(offset, cx) } else { self.move_to(offset, cx) }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            let offset = self.offset_for_point(event.position, window, cx);
            self.select_to(offset, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].encode_utf16().count()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut count = 0;
        for (i, c) in self.text.char_indices() {
            if count >= offset {
                return i;
            }
            count += c.len_utf16();
        }
        self.text.len()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.to_utf16(range.start)..self.to_utf16(range.end));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.to_utf16(self.selected.start)..self.to_utf16(self.selected.end), reversed: self.reversed })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.range_from_utf16(&range);
        self.reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.to_utf16(r.start)..self.to_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let range = range.map(|r| self.range_from_utf16(&r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.range_from_utf16(&r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        if self.marked.is_none() {
            self.remember();
        }
        self.text.replace_range(range.clone(), text);
        self.reindex();
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        let start16 = self.to_utf16(range.start);
        let len16 = text.encode_utf16().count();
        self.selected = match new_selected {
            Some(sel) => {
                let a = self.offset_from_utf16(start16 + sel.start.min(len16));
                let b = self.offset_from_utf16(start16 + sel.end.min(len16));
                a..b
            }
            None => range.start + text.len()..range.start + text.len(),
        };
        self.reversed = false;
        cx.emit(Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let line = self.line_of(range.start);
        let top = bounds.top() + self.line_height * line as f32;
        let left = bounds.left() + px(GUTTER);
        let a = self.x_of(range.start, window, cx);
        let b = if self.line_of(range.end) == line { self.x_of(range.end, window, cx) } else { a };
        Some(Bounds::from_corners(point(left + a, top), point(left + b, top + self.line_height)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let offset = self.offset_for_point(p, window, cx);
        Some(self.to_utf16(offset))
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let errors = self.marks.iter().filter(|mark| mark.error).count();
        div()
            .id("editor")
            .role(Role::TextInput)
            .aria_label(SharedString::from(if errors == 0 {
                "Specification".to_owned()
            } else {
                format!("Specification, {errors} problems")
            }))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::document_start))
            .on_action(cx.listener(Self::document_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::save))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .size_full()
            .bg(theme.surface)
            .font_family(crate::assets::CODE_FONT)
            .text_size(px(13.5))
            .line_height(px(21.))
            .text_color(theme.text)
            .child(
                div().id("editor-scroll").size_full().overflow_scroll().track_scroll(&self.scroll).child(TextArea { editor: cx.entity() }),
            )
    }
}

struct TextArea {
    editor: Entity<Editor>,
}

struct Painted {
    lines: Vec<(usize, ShapedLine)>,
    numbers: Vec<(usize, ShapedLine)>,
}

impl Element for TextArea {
    type RequestLayoutState = ();
    type PrepaintState = Painted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let editor = self.editor.read(cx);
        let line_height = window.line_height();
        let lines = editor.starts.len();
        let longest = (0..lines).map(|i| editor.line_range(i).len()).max().unwrap_or(0);
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        // Wide enough for the longest line, so that it scrolls sideways instead of hiding it.
        style.min_size.width = (px(GUTTER) + font_size * 0.62 * longest as f32 + px(40.)).into();
        style.size.height = (line_height * (lines as f32 + 4.)).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Painted {
        let theme = cx.global::<Theme>().clone();
        let style = window.text_style();
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let visible = window.content_mask().bounds;
        let first = (((visible.top() - bounds.top()) / line_height).floor().max(0.)) as usize;
        let last = (((visible.bottom() - bounds.top()) / line_height).ceil().max(0.)) as usize;
        let marks: HashMap<usize, bool> = self.editor.read(cx).marks.iter().fold(HashMap::new(), |mut map, mark| {
            *map.entry(mark.line).or_default() |= mark.error;
            map
        });
        self.editor.update(cx, |editor, _| {
            if editor.font.as_ref() != Some(&font) || editor.font_size != font_size {
                editor.shaped.clear();
            }
            editor.font = Some(font.clone());
            editor.font_size = font_size;
            editor.line_height = line_height;
            editor.bounds = Some(bounds);
        });
        let count = self.editor.read(cx).starts.len();
        let mut lines = Vec::new();
        let mut numbers = Vec::new();
        for line in first..last.min(count) {
            let shaped = self.editor.update(cx, |editor, cx| editor.shape(line, window, cx));
            lines.push((line, shaped));
            let color = match marks.get(&line) {
                Some(true) => theme.danger.fg,
                Some(false) => theme.warning.fg,
                None => theme.text_faint,
            };
            let number = SharedString::from((line + 1).to_string());
            let run =
                TextRun { len: number.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None };
            numbers.push((line, window.text_system().shape_line(number, font_size * 0.9, &[run], None)));
        }
        // Keep the cursor in view after a keyboard move.
        let scroll = self.editor.read(cx).scroll.clone();
        if self.editor.update(cx, |editor, _| std::mem::take(&mut editor.autoscroll)) {
            let editor = self.editor.read(cx);
            let line = editor.line_of(editor.cursor());
            let top = bounds.top() + line_height * line as f32;
            let viewport = scroll.bounds();
            let mut offset = scroll.offset();
            if top < viewport.top() {
                offset.y += viewport.top() - top;
            } else if top + line_height > viewport.bottom() {
                offset.y -= top + line_height - viewport.bottom();
            }
            if offset != scroll.offset() {
                scroll.set_offset(offset);
                window.refresh();
            }
        }
        Painted { lines, numbers }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        painted: &mut Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let theme = cx.global::<Theme>().clone();
        let focus = self.editor.read(cx).focus.clone();
        let focused = focus.is_focused(window);
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let line_height = window.line_height();
        let text_left = bounds.left() + px(GUTTER);
        let (selected, cursor, marks) = {
            let editor = self.editor.read(cx);
            let marks: HashMap<usize, bool> = editor.marks.iter().fold(HashMap::new(), |mut map, mark| {
                *map.entry(mark.line).or_default() |= mark.error;
                map
            });
            (editor.selected.clone(), editor.cursor(), marks)
        };
        let (cursor_line, starts) = {
            let editor = self.editor.read(cx);
            (editor.line_of(cursor), editor.starts.clone())
        };
        let text_len = self.editor.read(cx).text.len();
        for (line, shaped) in &painted.lines {
            let top = bounds.top() + line_height * *line as f32;
            let row = Bounds::new(point(bounds.left(), top), size(bounds.size.width, line_height));
            if let Some(error) = marks.get(line) {
                let tone = if *error { theme.danger } else { theme.warning };
                window.paint_quad(fill(row, tone.bg.opacity(0.55)));
            } else if focused && *line == cursor_line && selected.is_empty() {
                window.paint_quad(fill(row, theme.hover.opacity(0.6)));
            }
            let start = starts[*line];
            let end = starts.get(line + 1).map_or(text_len, |next| next - 1);
            if !selected.is_empty() && selected.start <= end && selected.end > start {
                let a = shaped.x_for_index(selected.start.max(start) - start);
                let b = if selected.end > end { shaped.width + px(6.) } else { shaped.x_for_index(selected.end - start) };
                window.paint_quad(fill(
                    Bounds::from_corners(point(text_left + a, top), point(text_left + b, top + line_height)),
                    theme.selection,
                ));
            }
            let _ = shaped.paint(point(text_left, top), line_height, gpui::TextAlign::Left, None, window, cx);
            if focused && *line == cursor_line && cursor >= start && cursor <= end {
                let x = shaped.x_for_index(cursor - start);
                window.paint_quad(fill(Bounds::new(point(text_left + x, top + px(2.)), size(px(1.5), line_height - px(4.))), theme.text));
            }
        }
        for (line, number) in &painted.numbers {
            let top = bounds.top() + line_height * *line as f32;
            let x = bounds.left() + px(GUTTER - 14.) - number.width;
            let _ = number.paint(point(x, top + px(1.)), line_height, gpui::TextAlign::Left, None, window, cx);
        }
        window.paint_quad(fill(
            Bounds::new(point(bounds.left() + px(GUTTER - 6.), bounds.top()), size(px(1.), bounds.size.height)),
            theme.border,
        ));
    }
}

/// The leading spaces of `line`.
fn indentation(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches(' ').len()]
}

/// `line` without its comment.
fn strip_comment(line: &str) -> &str {
    match comment_start(line) {
        Some(index) => &line[..index],
        None => line,
    }
}

/// Where the comment of a YAML line starts: a `#` at the start or after a space, outside quotes.
fn comment_start(line: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    for (index, c) in line.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if (c == '"' || c == '\'')
                && (previous == ' ' || previous == ':' || previous == '[' || previous == ',' || previous == '{') =>
            {
                quote = Some(c)
            }
            None if c == '#' && previous.is_whitespace() => return Some(index),
            None => {}
        }
        previous = c;
    }
    None
}

/// Comments every line of `text`, or uncomments them when they all are.
fn toggle_comments(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let all = lines.iter().filter(|line| !line.trim().is_empty()).all(|line| line.trim_start().starts_with('#'));
    let column = lines.iter().filter(|line| !line.trim().is_empty()).map(|line| indentation(line).len()).min().unwrap_or(0);
    lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                (*line).to_owned()
            } else if all {
                let indent = indentation(line);
                let rest = &line[indent.len() + 1..];
                format!("{indent}{}", rest.strip_prefix(' ').unwrap_or(rest))
            } else {
                format!("{}# {}", &line[..column], &line[column..])
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The word around `offset`, for a double click.
fn word_at(text: &str, offset: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let start = text[..offset].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(offset, |(i, _)| i);
    let end = text[offset..].char_indices().find(|(_, c)| !is_word(*c)).map_or(text.len(), |(i, _)| offset + i);
    start..end
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Key,
    Comment,
    String,
    Literal,
    Punctuation,
}

/// The tokens of a YAML line, as byte ranges covering it entirely.
pub fn tokens(line: &str) -> Vec<(Range<usize>, Token)> {
    let mut spans: Vec<(Range<usize>, Token)> = Vec::new();
    let code_end = comment_start(line).unwrap_or(line.len());
    let code = &line[..code_end];
    let mut at = indentation(code).len();
    let skip_spaces = |at: usize| at + code[at..].len() - code[at..].trim_start_matches(' ').len();
    while code[at..].starts_with("- ") || &code[at..] == "-" {
        spans.push((at..at + 1, Token::Punctuation));
        at = skip_spaces(at + 1);
    }
    // A key: up to the first `: ` (or a final `:`), outside quotes.
    let rest = &code[at..];
    let key_end = if rest.starts_with('"') || rest.starts_with('\'') {
        let quote = rest.as_bytes()[0] as char;
        rest[1..].find(quote).map(|close| close + 2).filter(|end| rest[*end..].starts_with(':'))
    } else if rest.starts_with(['[', '{']) {
        None
    } else {
        rest.match_indices(':').map(|(i, _)| i).find(|i| rest[i + 1..].is_empty() || rest[i + 1..].starts_with(' '))
    };
    if let Some(end) = key_end {
        spans.push((at..at + end, Token::Key));
        spans.push((at + end..at + end + 1, Token::Punctuation));
        at = skip_spaces(at + end + 1);
    }
    value_tokens(code, at, &mut spans);
    if code_end < line.len() {
        spans.push((code_end..line.len(), Token::Comment));
    }
    // Fill the gaps with plain text.
    let mut all = Vec::new();
    let mut cursor = 0;
    for (range, token) in spans {
        if range.start > cursor {
            all.push((cursor..range.start, Token::Plain));
        }
        if range.end > range.start {
            cursor = range.end;
            all.push((range, token));
        }
    }
    if cursor < line.len() {
        all.push((cursor..line.len(), Token::Plain));
    }
    all
}

fn value_tokens(code: &str, start: usize, spans: &mut Vec<(Range<usize>, Token)>) {
    let value = code[start..].trim_end();
    if value.is_empty() {
        return;
    }
    if value.starts_with(['[', '{']) {
        // A flow collection: brackets and commas, quoted strings and literals inside.
        let mut word_start = None;
        let flush = |from: Option<usize>, to: usize, spans: &mut Vec<(Range<usize>, Token)>| {
            if let Some(from) = from {
                let word = code[from..to].trim();
                if !word.is_empty() {
                    let offset = from + code[from..to].find(word).unwrap_or(0);
                    spans.push((offset..offset + word.len(), scalar_token(word)));
                }
            }
        };
        let mut quote: Option<(char, usize)> = None;
        for (i, c) in code[start..start + value.len()].char_indices() {
            let i = start + i;
            match quote {
                Some((open, from)) if c == open => {
                    spans.push((from..i + 1, Token::String));
                    quote = None;
                }
                Some(_) => {}
                None if c == '"' || c == '\'' => {
                    flush(word_start.take(), i, spans);
                    quote = Some((c, i));
                }
                None if matches!(c, '[' | ']' | '{' | '}' | ',' | ':') => {
                    flush(word_start.take(), i, spans);
                    spans.push((i..i + 1, Token::Punctuation));
                }
                None => {
                    if word_start.is_none() {
                        word_start = Some(i);
                    }
                }
            }
        }
        flush(word_start, start + value.len(), spans);
        return;
    }
    spans.push((start..start + value.len(), scalar_token(value)));
}

fn scalar_token(value: &str) -> Token {
    if value.starts_with('"') || value.starts_with('\'') {
        Token::String
    } else if matches!(value, "true" | "false" | "null" | "~") || value.parse::<f64>().is_ok() {
        Token::Literal
    } else if value.starts_with(['|', '>']) {
        Token::Punctuation
    } else {
        Token::Plain
    }
}

fn token_color(token: Token, theme: &Theme) -> Hsla {
    match token {
        Token::Plain => theme.text,
        Token::Key => theme.info.fg,
        Token::Comment => theme.text_faint,
        Token::String => theme.success.fg,
        Token::Literal => theme.literal.fg,
        Token::Punctuation => theme.text_muted,
    }
}

fn runs(line: &str, font: &Font, theme: &Theme) -> Vec<TextRun> {
    tokens(line)
        .into_iter()
        .map(|(range, token)| {
            let mut font = font.clone();
            if token == Token::Comment {
                font.style = gpui::FontStyle::Italic;
            }
            TextRun {
                len: range.len(),
                font,
                color: token_color(token, theme),
                background_color: None,
                underline: None::<UnderlineStyle>,
                strikethrough: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(line: &str) -> Vec<(&str, Token)> {
        tokens(line).into_iter().map(|(range, token)| (&line[range], token)).filter(|(text, _)| !text.trim().is_empty()).collect()
    }

    #[test]
    fn colours_keys_values_and_comments() {
        assert_eq!(
            kinds("  title: string # the name"),
            vec![("title", Token::Key), (":", Token::Punctuation), ("string", Token::Plain), ("# the name", Token::Comment)]
        );
        assert_eq!(kinds("    default: false"), vec![("default", Token::Key), (":", Token::Punctuation), ("false", Token::Literal)]);
        assert_eq!(
            kinds("  - allow: create"),
            vec![("-", Token::Punctuation), ("allow", Token::Key), (":", Token::Punctuation), ("create", Token::Plain)]
        );
        assert_eq!(
            kinds("  Priority: [low, \"normal\"]"),
            vec![
                ("Priority", Token::Key),
                (":", Token::Punctuation),
                ("[", Token::Punctuation),
                ("low", Token::Plain),
                (",", Token::Punctuation),
                ("\"normal\"", Token::String),
                ("]", Token::Punctuation)
            ]
        );
        assert_eq!(
            kinds("url: http://example.com/#top"),
            vec![("url", Token::Key), (":", Token::Punctuation), ("http://example.com/#top", Token::Plain)]
        );
    }

    #[test]
    fn tokens_cover_the_whole_line() {
        for line in ["", "a", "- x", "key:", "  k: 'v' # c", "{ a: 1 }", "é: ü"] {
            let covered: usize = tokens(line).iter().map(|(range, _)| range.len()).sum();
            assert_eq!(covered, line.len(), "{line:?}");
        }
    }

    #[test]
    fn toggles_comments_on_a_block() {
        let text = "  a: 1\n\n    b: 2";
        let commented = toggle_comments(text);
        assert_eq!(commented, "  # a: 1\n\n  #   b: 2");
        assert_eq!(toggle_comments(&commented), text);
    }

    #[test]
    fn finds_words() {
        let text = "title: not_blank";
        assert_eq!(&text[word_at(text, 9)], "not_blank");
        assert_eq!(&text[word_at(text, 0)], "title");
    }
}
