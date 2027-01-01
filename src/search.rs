use crate::theme::{GREEN, INK, MUTED, SUNKEN};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementInputHandler,
    EntityInputHandler, FocusHandle, Focusable, KeyBinding, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, SharedString, TextAlign, UTF16Selection, Window, WrappedLine,
    actions, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use std::ops::Range;

actions!(
    search,
    [
        SelectAll,
        CopySelection,
        CutSelection,
        Paste,
        Backspace,
        Delete,
        Left,
        Right,
        ExtendLeft,
        ExtendRight,
        Home,
        End,
        Up,
        Down,
        NewLine
    ]
);

pub fn install(cx: &mut App) {
    let context = Some("DocumentSearch");
    cx.bind_keys([
        KeyBinding::new("secondary-a", SelectAll, context),
        KeyBinding::new("secondary-c", CopySelection, context),
        KeyBinding::new("secondary-x", CutSelection, context),
        KeyBinding::new("secondary-v", Paste, context),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", ExtendLeft, context),
        KeyBinding::new("shift-right", ExtendRight, context),
        KeyBinding::new("secondary-left", Home, context),
        KeyBinding::new("secondary-right", End, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("up", Up, Some("DocumentText")),
        KeyBinding::new("down", Down, Some("DocumentText")),
        KeyBinding::new("enter", NewLine, Some("DocumentText")),
    ]);
}

#[derive(Default)]
struct Buffer {
    text: String,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
}

fn byte_offset(text: &str, units: usize) -> usize {
    let mut count = 0;
    for (offset, ch) in text.char_indices() {
        if count >= units {
            return offset;
        }
        count += ch.len_utf16();
    }
    text.len()
}

impl Buffer {
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        byte_offset(&self.text, range.start)..byte_offset(&self.text, range.end)
    }

    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        self.text[..range.start].encode_utf16().count()
            ..self.text[..range.end].encode_utf16().count()
    }

    fn replace(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let target = range
            .map(|r| self.bytes(r))
            .or(self.marked.take())
            .unwrap_or_else(|| self.selection());
        let from = target.start;
        self.text.replace_range(target, text);
        self.caret = from + text.len();
        self.anchor = self.caret;
        from..self.caret
    }

    fn compose(&mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>) {
        let inserted = self.replace(range, text);
        // macOS reports the selection relative to the new composition, in UTF-16 units.
        if let Some(selected) = selected {
            self.anchor = inserted.start + byte_offset(text, selected.start);
            self.caret = inserted.start + byte_offset(text, selected.end);
        }
        self.marked = (!inserted.is_empty()).then_some(inserted);
    }

    fn step(&mut self, forward: bool, extend: bool) {
        let selection = self.selection();
        self.caret = if !extend && !selection.is_empty() {
            if forward {
                selection.end
            } else {
                selection.start
            }
        } else if forward {
            self.caret
                + self.text[self.caret..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8)
        } else {
            self.caret
                - self.text[..self.caret]
                    .chars()
                    .next_back()
                    .map_or(0, char::len_utf8)
        };
        if !extend {
            self.anchor = self.caret;
        }
    }
}

const ROW: Pixels = px(20.);

/// The text as it was last drawn. Each line starts at a byte offset.
struct Layout {
    text: SharedString,
    origin: Point<Pixels>,
    lines: Vec<(usize, WrappedLine)>,
}

impl Layout {
    fn rows(line: &WrappedLine) -> usize {
        line.wrap_boundaries().len() + 1
    }

    /// The top left corner of the caret before a byte.
    fn position(&self, index: usize) -> Point<Pixels> {
        let mut top = self.origin.y;
        for (start, line) in &self.lines {
            if index <= start + line.len() {
                let at = line.position_for_index(index.saturating_sub(*start), ROW);
                let at = at.unwrap_or_default();
                return point(self.origin.x + at.x, top + at.y);
            }
            top += ROW * Self::rows(line) as f32;
        }
        self.origin
    }

    fn index(&self, at: Point<Pixels>) -> usize {
        let mut top = self.origin.y;
        for (start, line) in &self.lines {
            let height = ROW * Self::rows(line) as f32;
            if at.y < top + height {
                let at = point(at.x - self.origin.x, (at.y - top).max(px(0.)));
                let (Ok(index) | Err(index)) = line.closest_index_for_position(at, ROW);
                return start + index;
            }
            top += height;
        }
        self.text.len()
    }

    /// Boxes over a range, one for each row.
    fn boxes(&self, range: Range<usize>, right: Pixels) -> Vec<Bounds<Pixels>> {
        let (from, to) = (self.position(range.start), self.position(range.end));
        let mut out = Vec::new();
        let mut y = from.y;
        while y <= to.y {
            let left = if y == from.y { from.x } else { self.origin.x };
            let right = if y == to.y { to.x } else { right };
            out.push(Bounds::from_corners(point(left, y), point(right, y + ROW)));
            y += ROW;
        }
        out
    }
}

pub struct SearchInput {
    focus: FocusHandle,
    placeholder: &'static str,
    buffer: Buffer,
    /// Wraps and takes line breaks.
    multiline: bool,
    rows: usize,
    layout: Option<Layout>,
}

impl SearchInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::line("文書内を検索", cx)
    }

    pub fn line(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            placeholder,
            buffer: Buffer::default(),
            multiline: false,
            rows: 1,
            layout: None,
        }
    }

    pub fn area(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            multiline: true,
            ..Self::line(placeholder, cx)
        }
    }

    pub fn translation(text: String, cx: &mut Context<Self>) -> Self {
        let mut input = Self::line("訳文を入力", cx);
        input.set(text, cx);
        input
    }

    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
        self.buffer = Buffer {
            anchor: text.len(),
            caret: text.len(),
            text,
            marked: None,
        };
        cx.notify();
    }

    fn accept(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.multiline {
            text
        } else {
            text.replace('\n', " ")
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer = Buffer::default();
        cx.notify();
    }
    pub fn composing(&self) -> bool {
        self.buffer.marked.is_some()
    }
    pub fn query(&self) -> &str {
        &self.buffer.text
    }

    fn copy(&self, cx: &mut App) {
        let selected = &self.buffer.text[self.buffer.selection()];
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn erase(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.buffer.selection().is_empty() {
            self.buffer.step(forward, true);
        }
        self.buffer.replace(None, "");
        cx.notify();
    }

    fn position(&mut self, at: Point<Pixels>, extend: bool, cx: &mut Context<Self>) {
        if let Some(layout) = &self.layout
            && layout.text.as_ref() == self.query()
        {
            self.buffer.caret = layout.index(at);
            if !extend {
                self.buffer.anchor = self.buffer.caret;
            }
            cx.notify();
        }
    }

    fn move_row(&mut self, rows: f32, cx: &mut Context<Self>) {
        if let Some(layout) = &self.layout {
            let at = layout.position(self.buffer.caret);
            self.position(point(at.x, at.y + ROW * (rows + 0.5)), false, cx);
        }
    }
}

impl Focusable for SearchInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for SearchInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.buffer.bytes(range);
        *actual = Some(self.buffer.utf16(bytes.clone()));
        Some(self.buffer.text[bytes].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.utf16(self.buffer.selection()),
            reversed: self.buffer.caret < self.buffer.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer.marked.clone().map(|r| self.buffer.utf16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.accept(text);
        self.buffer.replace(range, &text);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.accept(text);
        self.buffer.compose(range, &text, selected);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let boxes = layout.boxes(self.buffer.bytes(range), bounds.right());
        boxes.into_iter().next()
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        if layout.text.as_ref() != self.query() {
            return None;
        }
        Some(self.buffer.utf16(0..layout.index(point)).end)
    }
}

impl Render for SearchInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = cx.entity();
        let focused = self.focus.is_focused(window);
        div()
            .key_context(if self.multiline {
                "DocumentSearch DocumentText"
            } else {
                "DocumentSearch"
            })
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if focused { GREEN } else { SUNKEN }))
            .bg(rgb(if focused { 0xffffff } else { SUNKEN }))
            .on_action(cx.listener(|s, _: &SelectAll, _, cx| {
                s.buffer.anchor = 0;
                s.buffer.caret = s.query().len();
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &CopySelection, _, cx| s.copy(cx)))
            .on_action(cx.listener(|s, _: &CutSelection, _, cx| {
                if !s.buffer.selection().is_empty() {
                    s.copy(cx);
                    s.erase(false, cx);
                }
            }))
            .on_action(cx.listener(|s, _: &Paste, _, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    let text = s.accept(&text);
                    s.buffer.replace(None, &text);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &Backspace, _, cx| s.erase(false, cx)))
            .on_action(cx.listener(|s, _: &Delete, _, cx| s.erase(true, cx)))
            .on_action(cx.listener(|s, _: &Left, _, cx| {
                s.buffer.step(false, false);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &Right, _, cx| {
                s.buffer.step(true, false);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &ExtendLeft, _, cx| {
                s.buffer.step(false, true);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &ExtendRight, _, cx| {
                s.buffer.step(true, true);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &Home, _, cx| {
                s.buffer.caret = 0;
                s.buffer.anchor = 0;
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &End, _, cx| {
                s.buffer.caret = s.query().len();
                s.buffer.anchor = s.buffer.caret;
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &Up, _, cx| s.move_row(-1., cx)))
            .on_action(cx.listener(|s, _: &Down, _, cx| s.move_row(1., cx)))
            .on_action(cx.listener(|s, _: &NewLine, _, cx| {
                if !s.composing() {
                    s.buffer.replace(None, "\n");
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, event: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus);
                    s.position(event.position, event.modifiers.shift, cx);
                }),
            )
            .on_mouse_move(cx.listener(|s, event: &MouseMoveEvent, w, cx| {
                if event.dragging() && s.focus.is_focused(w) {
                    s.position(event.position, true, cx);
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let field = input.read(cx);
                        window.handle_input(
                            &field.focus,
                            ElementInputHandler::new(bounds, input.clone()),
                            cx,
                        );
                        let empty = field.query().is_empty();
                        let text: SharedString = if empty {
                            field.placeholder.into()
                        } else {
                            field.query().to_owned().into()
                        };
                        let mut run = window.text_style().to_run(text.len());
                        run.color = rgb(if empty { MUTED } else { INK }).into();
                        let wrap = field.multiline.then_some(bounds.size.width);
                        let system = window.text_system().clone();
                        let shaped = system
                            .shape_text(text.clone(), px(14.), &[run], wrap, None)
                            .unwrap_or_default();
                        let mut lines = Vec::new();
                        let mut start = 0;
                        for line in shaped {
                            let len = line.len();
                            lines.push((start, line));
                            start += len + 1;
                        }
                        let rows = lines.iter().map(|(_, line)| Layout::rows(line)).sum();
                        let mut layout = Layout {
                            text,
                            origin: bounds.origin,
                            lines,
                        };
                        if !field.multiline {
                            let caret = layout.position(field.buffer.caret).x;
                            let over = caret - bounds.right() + px(2.);
                            layout.origin.x -= over.max(px(0.));
                        }
                        let selected = field.buffer.selection();
                        let marked = field.buffer.marked.clone();
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            if focused {
                                if selected.is_empty() {
                                    let caret = layout.position(selected.start);
                                    let caret = Bounds::new(caret, size(px(1.5), ROW));
                                    window.paint_quad(fill(caret, rgb(GREEN)));
                                } else {
                                    for area in layout.boxes(selected, bounds.right()) {
                                        window.paint_quad(fill(area, rgb(0xcfe9df)));
                                    }
                                }
                                for area in marked
                                    .into_iter()
                                    .flat_map(|range| layout.boxes(range, bounds.right()))
                                {
                                    let top = point(area.left(), area.bottom() - px(1.));
                                    let line = Bounds::from_corners(top, area.bottom_right());
                                    window.paint_quad(fill(line, rgb(GREEN)));
                                }
                            }
                            let mut origin = layout.origin;
                            for (_, line) in &layout.lines {
                                let align = TextAlign::Left;
                                let _ = line.paint(origin, ROW, align, None, window, cx);
                                origin.y += ROW * Layout::rows(line) as f32;
                            }
                        });
                        input.update(cx, |s, cx| {
                            s.layout = Some(layout);
                            if s.multiline && s.rows != rows {
                                s.rows = rows;
                                cx.notify();
                            }
                        });
                    },
                )
                .w_full()
                .h(ROW * self.rows as f32),
            )
    }
}

#[test]
fn compose_after_supplementary_character() {
    let mut b = Buffer::default();
    b.replace(None, "𠮷田");
    b.compose(None, "けいやく", Some(4..4));
    b.compose(None, "契約", Some(0..2));
    assert_eq!(b.utf16(b.selection()), 3..5);
    b.replace(None, "契約書");
    assert_eq!(b.text, "𠮷田契約書");
    assert!(b.marked.is_none());
}

#[test]
fn a_line_break_is_replaced_without_losing_text() {
    let mut b = Buffer::default();
    b.replace(None, "甲\n乙");
    b.step(false, true);
    b.replace(None, "丙");
    assert_eq!((b.text.as_str(), b.caret), ("甲\n丙", 7));
}
