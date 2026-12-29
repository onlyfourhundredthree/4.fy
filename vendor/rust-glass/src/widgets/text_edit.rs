//! Text fields: one line, several lines, password and search.

use unicode_segmentation::UnicodeSegmentation;

use crate::accessibility::{FieldText, Role};
use crate::animation::Tuning;
use crate::color::Color;
use crate::context::{Cursor, HostCommand, Response, Sense};
use crate::geometry::{Rect, vec2};
use crate::icon::Icon;
use crate::input::{Key, Typed};
use crate::material::{Corner, Glass};
use crate::text::TextStyle;
use crate::ui::{Ui, Widget};

/// Single or multi line text field with undo, selection, clipboard and input
/// method composition.
pub struct TextEdit<'a> {
    text: &'a mut String,
    hint: &'a str,
    icon: Option<Icon>,
    password: bool,
    rows: usize,
    width: Option<f32>,
    clear_button: bool,
    plain: bool,
}

#[derive(Clone, Copy, Default, Debug)]
struct Edit {
    cursor: usize,
    anchor: usize,
    scroll: f32,
    blink: f64,
    /// The word a double click has selected, while the button is held. Dragging adds whole words.
    word: Option<(usize, usize)>,
}

impl Edit {
    fn range(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }
    fn clamp(&mut self, s: &str) {
        let fix = |i: usize| {
            let mut i = i.min(s.len());
            while !s.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        self.cursor = fix(self.cursor);
        self.anchor = fix(self.anchor);
    }
    fn replace(&mut self, s: &mut String, with: &str) {
        let (a, b) = self.range();
        s.replace_range(a..b, with);
        self.cursor = a + with.len();
        self.anchor = self.cursor;
    }
}

/// Kinds of edits. Runs of the same kind undo in one step.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Kind {
    #[default]
    None,
    Insert,
    Delete,
    /// Paste, cut, new line, clear: always a step of its own.
    Other,
}

#[derive(Clone, Debug)]
struct Snap {
    text: String,
    cursor: usize,
    anchor: usize,
}

/// Undo and redo stacks of one field.
#[derive(Clone, Default, Debug)]
struct History {
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    /// Text after the last edit seen here. Anything else was changed by the
    /// app, which starts a new history.
    known: Option<String>,
    kind: Kind,
    at: f64,
    caret: usize,
}

const UNDO_LIMIT: usize = 200;
/// A pause this long starts a new undo step even in a run of typing.
const UNDO_PAUSE: f64 = 1.2;

impl History {
    /// Call before a change, with the state it changes.
    fn record(&mut self, kind: Kind, text: &str, e: &Edit, now: f64) {
        let merge = kind != Kind::Other
            && kind == self.kind
            && now - self.at < UNDO_PAUSE
            && e.cursor == self.caret
            && !self.undo.is_empty();
        if !merge {
            self.undo.push(Snap { text: text.to_string(), cursor: e.cursor, anchor: e.anchor });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.kind = kind;
        self.at = now;
    }

    /// Step back (`redo` false) or forward. Returns true if something changed.
    fn step(&mut self, redo: bool, text: &mut String, e: &mut Edit) -> bool {
        let (from, to) =
            if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some(s) = from.pop() else { return false };
        to.push(Snap { text: std::mem::replace(text, s.text), cursor: e.cursor, anchor: e.anchor });
        e.cursor = s.cursor;
        e.anchor = s.anchor;
        self.kind = Kind::None;
        true
    }
}

fn prev(s: &str, i: usize) -> usize {
    s[..i].grapheme_indices(true).next_back().map_or(0, |g| g.0)
}
fn next(s: &str, i: usize) -> usize {
    s[i..].graphemes(true).next().map_or(s.len(), |g| i + g.len())
}
fn prev_word(s: &str, i: usize) -> usize {
    s[..i].unicode_word_indices().next_back().map_or(0, |w| w.0)
}
fn next_word(s: &str, i: usize) -> usize {
    s[i..].unicode_word_indices().next().map_or(s.len(), |w| i + w.0 + w.1.len())
}

/// The word at byte `i`.
fn word_at(s: &str, i: usize) -> (usize, usize) {
    let start = prev_word(s, next(s, i));
    (start, next_word(s, start))
}

impl<'a> TextEdit<'a> {
    /// Creates a one line field that edits `text`.
    pub fn new(text: &'a mut String) -> Self {
        Self { text, hint: "", icon: None, password: false, rows: 1, width: None, clear_button: false, plain: false }
    }
    /// Shows `hint` while the field is empty.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }
    /// Shows `icon` at the start of the field.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Hides the text behind dots.
    pub fn password(mut self) -> Self {
        self.password = true;
        self
    }
    /// Makes the field `rows` lines high. Fields of more than one row wrap
    /// and accept Enter.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows.max(1);
        self
    }
    /// Sets the width. The default is the width left in the layout.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
    /// Draws no surface of its own, for a field that is part of a larger one.
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }
    /// Magnifier icon and a clear button.
    pub fn search(mut self) -> Self {
        self.icon = Some(Icon::Search);
        self.clear_button = true;
        self
    }
}

impl Widget for TextEdit<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let multi = self.rows > 1;
        let font = ui.ctx.theme.body_size;
        let line = (font * 1.28).ceil();
        let h = if multi { line * self.rows as f32 + 22.0 } else { ui.ctx.theme.control_height };
        let w = self.width.unwrap_or_else(|| ui.available_width().clamp(80.0, 420.0));
        let mut r = ui.allocate_response(vec2(w, h), Sense::Drag);
        let id = r.id;
        ui.focusable(id);
        let mut e: Edit = ui.ctx.get(id);
        let mut hist: History = ui.ctx.take(id.with("undo"));
        if hist.known.as_deref() != Some(self.text.as_str()) {
            // Changed by the app: older steps would undo its change.
            hist = History { known: Some(self.text.clone()), ..Default::default() };
            e.word = None;
        }
        let now = ui.ctx.time;
        if r.hovered {
            ui.ctx.cursor = Cursor::Text;
        }
        let corner = if multi { Corner::Radius(16.0) } else { ui.ctx.theme.control_corner };
        let mut left = 14.0;
        if self.icon.is_some() {
            left += 22.0;
        }
        let show_clear = self.clear_button && !self.text.is_empty();
        let right = if show_clear { 34.0 } else { 14.0 };
        let top = if multi { 11.0 } else { (h - line) * 0.5 };
        let inner = Rect {
            min: r.rect.min + vec2(left, top),
            max: r.rect.max - vec2(right, if multi { 11.0 } else { 0.0 }),
        };
        let mut st = TextStyle::new(font);
        if multi {
            st = st.wrap(inner.width());
        }

        let before = self.text.clone();
        e.clamp(self.text);
        if r.pressed {
            ui.ctx.set_focus(Some(id));
            r.focused = true;
            e.blink = now;
        }
        if let Some(v) = ui.ctx.take_access_text(id).filter(|_| ui.enabled) {
            hist.record(Kind::Other, self.text, &e, now);
            *self.text = v;
            e.cursor = self.text.len();
            e.anchor = e.cursor;
        }
        // While an input method composes, keys belong to it.
        let preedit = if r.focused && !self.password { ui.ctx.input.preedit.clone() } else { None };
        if r.focused {
            for typed in ui.ctx.input.typing() {
                let (k, m) = match typed {
                    Typed::Key(..) if preedit.is_some() => continue,
                    Typed::Key(k, m) => (k, m),
                    Typed::Text(t, pasted) => {
                        let t: String = t.chars().filter(|c| !c.is_control() || (multi && *c == '\n')).collect();
                        if !t.is_empty() {
                            // A single character continues a run of typing; a space ends
                            // the word, so the next one starts a new step.
                            let one = !pasted && t.graphemes(true).count() == 1 && e.cursor == e.anchor;
                            hist.record(if one { Kind::Insert } else { Kind::Other }, self.text, &e, now);
                            e.replace(self.text, &t);
                            hist.caret = e.cursor;
                            if t.chars().all(char::is_whitespace) {
                                hist.kind = Kind::None;
                            }
                            e.blink = now;
                        }
                        continue;
                    }
                };
                e.blink = now;
                // An arrow moves the caret to its own side.
                let k = match k {
                    Key::Left | Key::Right if !self.text.is_ascii() && ui.layout_text(self.text, &st).rtl(e.cursor) => {
                        if k == Key::Left { Key::Right } else { Key::Left }
                    }
                    k => k,
                };
                let word = m.ctrl || m.alt;
                // Only Command on macOS. Elsewhere the key for shortcuts is Control.
                let edge = m.command && !m.ctrl;
                let moved = match k {
                    Key::Left if edge => Some(line_start(self.text, e.cursor, false)),
                    Key::Right if edge => Some(line_end(self.text, e.cursor, false)),
                    Key::Up if edge => Some(0),
                    Key::Down if edge => Some(self.text.len()),
                    Key::Left if !m.shift && e.cursor != e.anchor => Some(e.range().0),
                    Key::Right if !m.shift && e.cursor != e.anchor => Some(e.range().1),
                    Key::Left => {
                        Some(if word { prev_word(self.text, e.cursor) } else { prev(self.text, e.cursor) })
                    }
                    Key::Right => {
                        Some(if word { next_word(self.text, e.cursor) } else { next(self.text, e.cursor) })
                    }
                    Key::Up | Key::Down if multi => {
                        let l = ui.layout_text(self.text, &st);
                        let (x, y, lh) = l.caret(e.cursor);
                        let y = y + lh * if k == Key::Up { -0.5 } else { 1.5 };
                        Some(if y < 0.0 {
                            0
                        } else if y > l.size.y {
                            self.text.len()
                        } else {
                            l.hit(vec2(x, y))
                        })
                    }
                    Key::Home | Key::Up => Some(line_start(self.text, e.cursor, k == Key::Up)),
                    Key::End | Key::Down => Some(line_end(self.text, e.cursor, k == Key::Down)),
                    _ => None,
                };
                if let Some(to) = moved {
                    hist.kind = Kind::None;
                    e.cursor = to;
                    if !m.shift {
                        e.anchor = to;
                    }
                    continue;
                }
                match k {
                    Key::Backspace | Key::Delete => {
                        // Undo brings back the caret, not what it was going to delete.
                        let was = e;
                        if e.cursor == e.anchor {
                            e.anchor = match (k == Key::Backspace, word) {
                                (true, _) if edge => line_start(self.text, e.cursor, false),
                                (true, true) => prev_word(self.text, e.cursor),
                                (true, false) => prev(self.text, e.cursor),
                                (false, true) => next_word(self.text, e.cursor),
                                (false, false) => next(self.text, e.cursor),
                            };
                        }
                        if e.cursor != e.anchor {
                            let kind = if e.range().1 - e.range().0 > 4 { Kind::Other } else { Kind::Delete };
                            hist.record(kind, self.text, &was, now);
                            e.replace(self.text, "");
                            hist.caret = e.cursor;
                        }
                    }
                    Key::Enter if multi => {
                        hist.record(Kind::Other, self.text, &e, now);
                        e.replace(self.text, "\n");
                    }
                    Key::Escape | Key::Enter => {
                        ui.ctx.set_focus(None);
                        r.focused = false;
                        break;
                    }
                    Key::Char('a') if m.command => {
                        e.anchor = 0;
                        e.cursor = self.text.len();
                    }
                    Key::Char('z') if m.command => {
                        hist.step(m.shift, self.text, &mut e);
                    }
                    Key::Char('y') if m.command && !cfg!(target_os = "macos") => {
                        hist.step(true, self.text, &mut e);
                    }
                    Key::Char(c @ ('c' | 'x')) if m.command && !self.password => {
                        let (a, b) = e.range();
                        if a != b {
                            ui.ctx.host_commands.push(HostCommand::Copy(self.text[a..b].to_string()));
                            if c == 'x' {
                                hist.record(Kind::Other, self.text, &e, now);
                                e.replace(self.text, "");
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if before != *self.text {
            e.word = None;
        }

        let shown =
            if self.password { "\u{2022}".repeat(self.text.chars().count()) } else { self.text.clone() };
        // Byte offsets differ between the text and its dots.
        let text_ref: &str = self.text;
        let password = self.password;
        let to_shown = |i: usize| if password { text_ref[..i].chars().count() * 3 } else { i };
        let from_shown = |i: usize| {
            if password { text_ref.char_indices().nth(i / 3).map_or(text_ref.len(), |c| c.0) } else { i }
        };
        let select = ui.ctx.take_access_selection(id).filter(|_| ui.enabled && preedit.is_none());
        if let Some((anchor, cursor)) = select {
            (e.anchor, e.cursor) = (from_shown(anchor), from_shown(cursor));
            e.clamp(text_ref);
            (e.blink, hist.kind) = (now, Kind::None);
        }
        let l = ui.layout_text(&shown, &st);
        if r.held
            && preedit.is_none()
            && let Some(p) = r.pointer
        {
            let q = p - inner.min + if multi { vec2(0.0, e.scroll) } else { vec2(e.scroll, 0.0) };
            let at = from_shown(l.hit(q));
            if r.double_clicked {
                e.word = Some(word_at(text_ref, at));
            } else if r.pressed {
                e.word = None;
                if !ui.ctx.input.modifiers.shift {
                    e.anchor = at;
                }
            }
            (e.anchor, e.cursor) = match e.word {
                Some((start, end)) if at < start => (end, word_at(text_ref, at).0),
                Some((start, end)) if at > end => (start, word_at(text_ref, at).1.max(at)),
                Some(word) => word,
                None => (e.anchor, at),
            };
        }

        // The composition is drawn in place of the selection, underlined.
        let (a, b) = e.range();
        let (sa, sb) = (to_shown(a), to_shown(b));
        let (l, shown, caret, composing) = match &preedit {
            Some(p) => {
                let s = format!("{}{}{}", &shown[..sa], p.text, &shown[sb..]);
                let at = sa + p.cursor.map_or(p.text.len(), |c| c.1.min(p.text.len()));
                (ui.layout_text(&s, &st), s, at, Some((sa, sa + p.text.len())))
            }
            None => (l, shown, to_shown(e.cursor), None),
        };
        let anchor = if composing.is_some() { caret } else { to_shown(e.anchor) };

        // Keep the caret visible.
        let (cx, cy, ch) = l.caret(caret);
        if multi {
            let view = inner.height();
            if cy < e.scroll {
                e.scroll = cy;
            }
            if cy + ch > e.scroll + view {
                e.scroll = cy + ch - view;
            }
            e.scroll = e.scroll.clamp(0.0, (l.size.y - view).max(0.0));
        } else {
            let view = inner.width();
            if cx < e.scroll {
                e.scroll = cx;
            }
            if cx > e.scroll + view {
                e.scroll = cx - view;
            }
            e.scroll = e.scroll.clamp(0.0, (l.size.x - view).max(0.0));
        }
        ui.ctx.set(id, e);
        if before != *self.text || hist.known.is_none() {
            hist.known = Some(self.text.clone());
            // Where the edit ended. After a click elsewhere, typing starts a new step.
            hist.caret = e.cursor;
        }
        ui.ctx.set(id.with("undo"), hist);

        let f = ui.ctx.animate_bool(id.with("f"), r.focused, Tuning::SMOOTH);
        let hov = ui.ctx.animate_bool(id.with("h"), r.hovered, Tuning::SNAP);
        let accent = ui.ctx.theme.accent;
        let mut s = ui.surface;
        if self.plain {
        } else if ui.surface.is_glass() {
            let c = s.fill_color();
            ui.painter().fill(r.rect, corner, c.fade(1.0 + 0.4 * hov));
        } else {
            let mut m = ui.ctx.theme.regular;
            m.blur = m.blur.max(4.0);
            let mut g = Glass::new(r.rect, corner, m);
            s = ui.ctx.prepare_glass(id, &mut g, !multi).surface();
            ui.painter().glass(&g);
        }
        let off = if multi { vec2(0.0, e.scroll) } else { vec2(e.scroll, 0.0) };
        let origin = inner.min - off;
        let caret_on = r.focused && (composing.is_some() || ((now - e.blink) % 1.06) < 0.56);
        if r.focused {
            if r.held {
                // Dragging past the edge scrolls a little every frame.
                ui.ctx.request_repaint();
            } else if composing.is_none() {
                // Wake up for the next blink only.
                let phase = (now - e.blink) % 1.06;
                let next = if phase < 0.56 { 0.56 - phase } else { 1.06 - phase };
                ui.ctx.request_repaint_after(std::time::Duration::from_secs_f64(next.max(0.001)));
            }
            let c = origin + vec2(cx, cy);
            ui.ctx.ime_area = Some(Rect { min: c, max: c + vec2(1.0, ch) });
        }
        let hint = ui.layout_text(self.hint, &st);
        let old_clip = ui.clip;
        ui.clip =
            ui.clip.intersect(Rect { min: inner.min - vec2(2.0, 2.0), max: inner.max + vec2(2.0, 2.0) });
        let text_color = s.text_color();
        let mut p = ui.painter();
        if composing.is_none() && sa != sb && f > 0.01 {
            for (s0, s1, top, height) in l.pieces(sa, sb) {
                let sel = Rect { min: origin + vec2(s0, top), max: origin + vec2(s1, top + height) };
                p.fill(sel, 3.0, accent.alpha(0.30 * f));
            }
        }
        if let Some((c0, c1)) = composing {
            for (s0, s1, top, height) in l.pieces(c0, c1) {
                let y = top + height - 2.0;
                p.line(origin + vec2(s0, y), origin + vec2(s1, y), 1.4, text_color.fade(0.8));
            }
        }
        if shown.is_empty() && composing.is_none() {
            p.text(origin, &hint, s.secondary_color());
        }
        p.text(origin, &l, text_color);
        if caret_on {
            let c = origin + vec2(cx, cy);
            p.fill(Rect { min: c + vec2(-1.0, 1.0), max: c + vec2(1.0, ch - 1.0) }, 1.0, accent);
        }
        ui.clip = old_clip;
        if let Some(i) = self.icon {
            let y = if multi { r.rect.min.y + 11.0 + line * 0.5 } else { r.rect.center().y };
            let c = s.secondary_color();
            ui.painter().icon(vec2(r.rect.min.x + 22.0, y), 16.0, i, c);
        }
        if show_clear {
            let c = vec2(r.rect.max.x - 19.0, r.rect.center().y);
            let cr = Rect::from_center_size(c, vec2(20.0, 20.0));
            let x = ui.interact(id.with("clear"), cr, Sense::Click);
            if let Some(n) = ui.access(x.id, Role::Button, cr) {
                n.label("Clear text");
            }
            if x.clicked {
                let mut hist: History = ui.ctx.take(id.with("undo"));
                hist.record(Kind::Other, self.text, &e, now);
                self.text.clear();
                hist.known = Some(String::new());
                ui.ctx.set(id.with("undo"), hist);
                ui.ctx.set_focus(Some(id));
            }
            if x.hovered {
                ui.ctx.cursor = Cursor::Pointer;
            }
            let (bg, fg) = (s.tertiary_color(), if s.darkness() > 0.5 { Color::BLACK } else { Color::WHITE });
            let mut p = ui.painter();
            p.fill(cr.shrink(1.5), Corner::Capsule, bg);
            p.icon(c, 12.0, Icon::Close, fg);
        }
        if ui.ctx.theme.focus_ring && f > 0.01 {
            ui.painter().stroke(r.rect.expand(2.0), corner, 2.0, accent.alpha(0.55 * f.clamp(0.0, 1.0)));
        }
        let role = if self.password {
            Role::PasswordInput
        } else if multi {
            Role::MultilineTextInput
        } else if self.icon == Some(Icon::Search) {
            Role::SearchInput
        } else {
            Role::TextInput
        };
        if let Some(n) = ui.access(id, role, r.rect) {
            n.text = Some(FieldText::new(&l, &shown, origin, (anchor, caret)));
            n.label(self.hint).value(shown);
        }
        r.changed = before != *self.text;
        r
    }
}

fn line_start(s: &str, i: usize, all: bool) -> usize {
    if all { 0 } else { s[..i].rfind('\n').map_or(0, |p| p + 1) }
}
fn line_end(s: &str, i: usize, all: bool) -> usize {
    if all { s.len() } else { s[i..].find('\n').map_or(s.len(), |p| i + p) }
}

impl Ui<'_> {
    /// Adds a one line text field.
    pub fn text_edit(&mut self, text: &mut String, hint: &str) -> Response {
        self.add(TextEdit::new(text).hint(hint))
    }
    /// Adds a search field with a magnifier icon.
    pub fn search_field(&mut self, text: &mut String, hint: &str) -> Response {
        self.add(TextEdit::new(text).hint(hint).search())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Context;
    use crate::input::{Event, Modifiers};
    use crate::widgets::panel::region;

    /// Runs one frame with a single field.
    fn frame(ctx: &mut Context, text: &mut String, enabled: bool, ev: &[Event]) {
        ctx.begin_frame(vec2(400.0, 100.0), 1.0, ctx.time + 0.1, ev);
        region(ctx, "page", crate::geometry::rect(0.0, 0.0, 400.0, 100.0), |ui| {
            ui.add_enabled(enabled, |ui| ui.add(TextEdit::new(text)));
        });
        ctx.end_frame();
    }

    #[test]
    fn a_disabled_field_takes_no_text() {
        let (mut ctx, mut text) = (Context::new(), String::new());
        let typed = || [Event::Text("x".into())];
        for (enabled, want) in [(true, "x"), (false, "x"), (true, "x")] {
            frame(&mut ctx, &mut text, enabled, &[]);
            if enabled && text.is_empty() {
                frame(&mut ctx, &mut text, enabled, &[Event::Key(Key::Tab)]);
            }
            frame(&mut ctx, &mut text, enabled, &typed());
            assert_eq!(text, want, "enabled: {enabled}");
        }
        // Tab does not reach it either.
        frame(&mut ctx, &mut text, false, &[]);
        frame(&mut ctx, &mut text, false, &[Event::Key(Key::Tab)]);
        frame(&mut ctx, &mut text, true, &typed());
        assert_eq!(text, "x");
    }

    #[test]
    fn moving_the_caret_ends_an_undo_step() {
        let (mut ctx, mut text) = (Context::new(), String::new());
        frame(&mut ctx, &mut text, true, &[]);
        frame(&mut ctx, &mut text, true, &[Event::Key(Key::Tab)]);
        for ev in [Event::Text("a".into()), Event::Text("b".into()), Event::Key(Key::Home), Event::Text("X".into())] {
            frame(&mut ctx, &mut text, true, &[ev]);
        }
        assert_eq!(text, "Xab");
        let command = Modifiers { ctrl: true, command: true, ..Default::default() };
        frame(&mut ctx, &mut text, true, &[Event::Modifiers(command), Event::Key(Key::Char('z'))]);
        assert_eq!(text, "ab");
        frame(&mut ctx, &mut text, true, &[Event::Key(Key::Char('z'))]);
        assert_eq!(text, "", "what was typed in one go goes in one step");
    }

    /// Runs `events` in one frame of a focused field with `start` in it.
    fn at_once(start: &str, events: &[Event]) -> String {
        let (mut ctx, mut text) = typed(&[Event::Text(start.into())]);
        frame(&mut ctx, &mut text, true, events);
        for _ in 0..9 {
            frame(&mut ctx, &mut text, true, &[]);
        }
        text
    }

    #[test]
    fn keys_and_text_of_one_frame_keep_their_order() {
        let text = |t: &str| Event::Text(t.into());
        assert_eq!(at_once("", &[text("abc"), Event::Key(Key::Backspace)]), "ab");
        assert_eq!(at_once("ab", &[Event::Key(Key::Home), text("X"), Event::Key(Key::End), text("Y")]), "XabY");
        assert_eq!(at_once("", &[Event::Paste("abc".into()), Event::Key(Key::Backspace), text("d")]), "abd");
        assert_eq!(at_once("", &[text("a"), Event::Key(Key::Enter), text("b")]), "a", "Enter ends the input");
        let undo = [Event::Modifiers(COMMAND), Event::Key(Key::Char('z'))];
        assert_eq!(at_once("", &[&[text("a"), text("b")][..], &undo].concat()), "", "still one step");
        // An input method that goes straight on with the next syllable.
        let next = Event::Preedit("\u{3131}".into(), None);
        assert_eq!(at_once("", &[Event::Preedit(String::new(), None), text("\u{d55c}"), next]), "\u{d55c}");
    }

    #[test]
    fn arrows_go_their_way_in_hebrew() {
        let hebrew = "\u{5d0}\u{5d1}";
        assert_eq!(at_once(hebrew, &[Event::Key(Key::Right), Event::Text("-".into())]), "\u{5d0}-\u{5d1}");
        assert_eq!(at_once(hebrew, &[Event::Key(Key::Home), Event::Key(Key::Left), Event::Text("-".into())]), "\u{5d0}-\u{5d1}");
    }

    #[test]
    fn a_double_click_keeps_its_word_while_it_is_held() {
        let (mut ctx, mut text) = (Context::new(), String::from("one two three"));
        let x = |ctx: &mut Context, i| {
            let st = TextStyle::new(ctx.theme.body_size);
            14.0 + ctx.text.layout("one two three", &st).caret(i).0
        };
        frame(&mut ctx, &mut text, true, &[]);
        ctx.set_accessibility(true);
        let y = 15.0;
        let (from, to) = (x(&mut ctx, 5), x(&mut ctx, 10));
        let mut run = |ev: &[Event]| {
            frame(&mut ctx, &mut text, true, ev);
            let at = told(&ctx).1;
            let (a, b) = (at.anchor.character_index, at.focus.character_index);
            (a.min(b), a.max(b))
        };
        run(&[Event::PointerMoved(vec2(from, y)), Event::PointerDown]);
        run(&[Event::PointerUp]);
        assert_eq!(run(&[Event::PointerDown]), (4, 7));
        for _ in 0..3 {
            assert_eq!(run(&[]), (4, 7));
        }
        assert_eq!(run(&[Event::PointerMoved(vec2(from + 1.0, y))]), (4, 7), "a hand is never quite still");
        assert_eq!(run(&[Event::PointerMoved(vec2(to, y))]), (4, 13));
        assert_eq!(run(&[Event::PointerMoved(vec2(14.0, y))]), (0, 7));
        assert_eq!(run(&[Event::PointerUp]), (0, 7));
    }

    const COMMAND: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, command: true };

    /// A focused field with `events`, one per frame, behind it.
    fn typed(events: &[Event]) -> (Context, String) {
        let (mut ctx, mut text) = (Context::new(), String::new());
        ctx.set_accessibility(true);
        for ev in [&[][..], &[Event::Key(Key::Tab)]].into_iter().chain(events.chunks(1)) {
            frame(&mut ctx, &mut text, true, ev);
        }
        (ctx, text)
    }

    #[test]
    fn undo_brings_back_the_caret_and_not_a_selection() {
        let undo = [Event::Modifiers(COMMAND), Event::Key(Key::Char('z')), Event::Modifiers(Modifiers::default())];
        for (start, key, want) in [("abc", Key::Backspace, "abcX"), ("abc", Key::Delete, "Xabc")] {
            let mut events = vec![Event::Text(start.into())];
            if key == Key::Delete {
                events.push(Event::Key(Key::Home));
            }
            events.push(Event::Key(key));
            events.extend(undo.clone());
            events.push(Event::Text("X".into()));
            assert_eq!(typed(&events).1, want);
        }
    }

    #[test]
    fn a_pasted_letter_is_a_step_of_its_own() {
        let mut events = vec![Event::Text("a".into()), Event::Paste("b".into()), Event::Text("c".into())];
        assert_eq!(typed(&events).1, "abc");
        events.push(Event::Modifiers(COMMAND));
        for want in ["ab", "a", ""] {
            events.push(Event::Key(Key::Char('z')));
            assert_eq!(typed(&events).1, want);
        }
    }

    #[test]
    fn command_goes_to_the_ends_of_a_line() {
        let mac = |shift| Event::Modifiers(Modifiers { command: true, shift, ..Default::default() });
        let none = Event::Modifiers(Modifiers::default());
        let run = |shift, keys: &[Key]| {
            let mut events = vec![Event::Text("ab cd".into()), mac(shift)];
            events.extend(keys.iter().map(|k| Event::Key(*k)));
            events.extend([none.clone(), Event::Text("X".into())]);
            typed(&events).1
        };
        assert_eq!(run(false, &[Key::Left]), "Xab cd");
        assert_eq!(run(false, &[Key::Left, Key::Right]), "ab cdX");
        assert_eq!(run(true, &[Key::Left]), "X");
        assert_eq!(run(false, &[Key::Backspace]), "X");
    }

    /// Value of the runs of the field, its selection and its id.
    fn told(ctx: &Context) -> (String, accesskit::TextSelection, accesskit::NodeId) {
        let tree = ctx.access_update("");
        let (id, field) = tree.nodes.iter().find(|n| n.1.role() == accesskit::Role::TextInput).unwrap();
        let run = |id| &tree.nodes.iter().find(|n| n.0 == id).unwrap().1;
        let text = field.children().iter().map(|c| run(*c).value().unwrap()).collect();
        for c in field.children() {
            let n = run(*c);
            let bytes: usize = n.character_lengths().iter().map(|n| *n as usize).sum();
            assert_eq!(bytes, n.value().unwrap().len());
            assert_eq!(n.character_positions().unwrap().len(), n.character_lengths().len());
        }
        (text, *field.text_selection().unwrap(), *id)
    }

    #[test]
    fn a_tree_that_did_not_change_is_not_told_again() {
        let (mut ctx, mut text) = typed(&[Event::Text("ab".into())]);
        let before = ctx.access_fingerprint("");
        frame(&mut ctx, &mut text, true, &[]);
        assert_eq!(ctx.access_fingerprint(""), before, "a frame that changed nothing");
        assert_ne!(ctx.access_fingerprint("Fourify"), before, "the title is in the tree");
        frame(&mut ctx, &mut text, true, &[Event::Key(Key::Left)]);
        let moved = ctx.access_fingerprint("");
        assert_ne!(moved, before, "the caret moved");
        frame(&mut ctx, &mut text, true, &[Event::Text("c".into())]);
        assert_ne!(ctx.access_fingerprint(""), moved, "one letter more");
        frame(&mut ctx, &mut text, false, &[]);
        assert_ne!(ctx.access_fingerprint(""), moved, "the field cannot be used");
    }

    #[test]
    fn a_screen_reader_follows_the_caret() {
        let s = "да 👩‍🚀!";
        let shift = Event::Modifiers(Modifiers { shift: true, ..Default::default() });
        let (mut ctx, mut text) = typed(&[Event::Text(s.into())]);
        let (told_text, at, field) = told(&ctx);
        assert_eq!((told_text.as_str(), at.anchor, at.focus.character_index), (s, at.focus, 5));
        frame(&mut ctx, &mut text, true, &[shift, Event::Key(Key::Left), Event::Key(Key::Left)]);
        let at = told(&ctx).1;
        assert_eq!((at.anchor.character_index, at.focus.character_index), (5, 3), "the emoji is one character");

        // And it can move the selection.
        let select = accesskit::TextSelection {
            anchor: accesskit::TextPosition { character_index: 1, ..at.anchor },
            focus: accesskit::TextPosition { character_index: 4, ..at.anchor },
        };
        let request = accesskit::ActionRequest {
            action: accesskit::Action::SetTextSelection,
            target_tree: accesskit::TreeId::ROOT,
            target_node: field,
            data: Some(accesskit::ActionData::SetTextSelection(select)),
        };
        let (id, action) = crate::accessibility::from_accesskit(&request, ctx.access_nodes()).unwrap();
        frame(&mut ctx, &mut text, true, &[Event::Access(id, action)]);
        assert_eq!(told(&ctx).1, select);
        frame(&mut ctx, &mut text, true, &[Event::Text("-".into())]);
        assert_eq!(text, "д-!");
    }

    #[test]
    fn a_long_line_is_told_in_pieces() {
        let s = "word ".repeat(120);
        let (ctx, _) = typed(&[Event::Text(s.clone())]);
        let (text, at, _) = told(&ctx);
        assert_eq!((text, at.focus.character_index), (s, 600 - 2 * 255));
        assert_eq!(told(&typed(&[]).0).0, "", "an empty field has a line for the caret");
    }

    #[test]
    fn grapheme_and_word_steps() {
        let s = "a👩‍🚀b two";
        assert_eq!(next(s, 1), s.find('b').unwrap());
        assert_eq!(prev(s, s.find('b').unwrap()), 1);
        assert_eq!(prev_word(s, s.len()), s.find("two").unwrap());
    }

    #[test]
    fn replace_selection() {
        let mut s = String::from("hello world");
        let mut e = Edit { cursor: 0, anchor: 5, ..Default::default() };
        e.replace(&mut s, "bye");
        assert_eq!(s, "bye world");
        assert_eq!(e.cursor, 3);
    }

    #[test]
    fn clamp_lands_on_char_boundary() {
        let mut e = Edit { cursor: 2, anchor: 99, ..Default::default() };
        e.clamp("é");
        assert_eq!((e.cursor, e.anchor), (2, 2));
        let mut e = Edit { cursor: 1, ..Default::default() };
        e.clamp("é");
        assert_eq!(e.cursor, 0);
    }

    #[test]
    fn typing_runs_undo_in_one_step() {
        let mut h = History::default();
        let mut s = String::new();
        let mut e = Edit::default();
        for (i, c) in "ab".chars().enumerate() {
            h.record(Kind::Insert, &s, &e, i as f64 * 0.1);
            e.replace(&mut s, &c.to_string());
            h.caret = e.cursor;
        }
        // After a pause, typing starts a new step.
        h.record(Kind::Insert, &s, &e, 5.0);
        e.replace(&mut s, "c");
        h.caret = e.cursor;
        assert_eq!(s, "abc");
        assert!(h.step(false, &mut s, &mut e));
        assert_eq!((s.as_str(), e.cursor), ("ab", 2));
        assert!(h.step(false, &mut s, &mut e));
        assert_eq!(s, "");
        assert!(!h.step(false, &mut s, &mut e));
        assert!(h.step(true, &mut s, &mut e));
        assert!(h.step(true, &mut s, &mut e));
        assert_eq!(s, "abc");
    }
}
