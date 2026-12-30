//! Accessibility tree for screen readers and other assistive technology.
//!
//! Widgets describe themselves with [`Ui::access`](crate::Ui::access) while
//! they are drawn. Nothing is collected until a screen reader asks for the
//! tree, so an app without one pays nothing. The window host passes the tree
//! to the platform through AccessKit and turns requests from the screen
//! reader into [`Event::Access`](crate::input::Event::Access) input.

use std::collections::HashSet;

use unicode_segmentation::UnicodeSegmentation;

use crate::context::{Id, Order};
use crate::geometry::{Rect, Vec2, vec2};
use crate::text::TextLayout;

/// What kind of element a node is. Screen readers announce it with the label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Something to press.
    Button,
    /// A link to another place.
    Link,
    /// A box that is checked or not.
    CheckBox,
    /// An on and off switch.
    Switch,
    /// One choice of a group.
    RadioButton,
    /// A value picked along a track.
    Slider,
    /// A number changed in steps.
    SpinButton,
    /// A one line text field.
    TextInput,
    /// A text field of several lines.
    MultilineTextInput,
    /// A text field whose content is hidden.
    PasswordInput,
    /// A search field.
    SearchInput,
    /// Text.
    Label,
    /// A title of a page or section.
    Heading,
    /// One tab, segment or navigation entry.
    Tab,
    /// A group of tabs.
    TabList,
    /// An entry of a menu.
    MenuItem,
    /// A button that opens a list of options.
    ComboBox,
    /// Progress of a task.
    ProgressIndicator,
    /// A value within a known range, such as a gauge.
    Meter,
    /// A picture.
    Image,
    /// A color swatch that opens a picker.
    ColorWell,
    /// An area that scrolls.
    ScrollView,
    /// A list of items.
    List,
    /// One item of a list.
    ListItem,
    /// Elements that belong together.
    Group,
}

impl Role {
    /// Returns `true` for roles that react to a click.
    pub fn clickable(self) -> bool {
        matches!(
            self,
            Role::Button
                | Role::Link
                | Role::CheckBox
                | Role::Switch
                | Role::RadioButton
                | Role::Tab
                | Role::MenuItem
                | Role::ComboBox
                | Role::ColorWell
        )
    }
    fn text_input(self) -> bool {
        matches!(self, Role::TextInput | Role::MultilineTextInput | Role::PasswordInput | Role::SearchInput)
    }
}

/// The number of a slider, stepper or progress indicator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numeric {
    /// Current value.
    pub value: f64,
    /// Smallest value.
    pub min: f64,
    /// Largest value.
    pub max: f64,
    /// Step between values, if it moves in steps.
    pub step: Option<f64>,
}

/// One element as assistive technology sees it.
#[derive(Clone, Debug)]
pub struct Node {
    /// The id of the widget. Requests from the screen reader carry it.
    pub id: Id,
    /// What kind of element it is.
    pub role: Role,
    /// Bounds in points.
    pub rect: Rect,
    /// The name read out first.
    pub label: String,
    /// Text content or a value, read out after the label.
    pub value: Option<String>,
    /// The number of a slider or stepper.
    pub numeric: Option<Numeric>,
    /// Whether a checkbox or switch is on.
    pub toggled: Option<bool>,
    /// Whether a tab, segment or menu item is selected.
    pub selected: Option<bool>,
    /// Whether a menu or section is open.
    pub expanded: Option<bool>,
    /// The element cannot be used right now.
    pub disabled: bool,
    /// Set when the node was registered with [`Context::focusable`](crate::Context::focusable).
    pub focusable: bool,
    /// Lines and selection of a text field.
    pub(crate) text: Option<FieldText>,
    pub(crate) layer: usize,
}

/// What a text field shows, for screen readers that follow the caret.
#[derive(Clone, Debug)]
pub(crate) struct FieldText {
    runs: Vec<Run>,
    /// Bytes of the value. The caret is at the second one.
    selection: (usize, usize),
}

/// A line of a field, or a piece of a long one.
#[derive(Clone, Debug)]
struct Run {
    /// Where it starts in the value, in bytes.
    start: usize,
    text: String,
    rect: Rect,
    /// The line started in the run before.
    joined: bool,
    /// Bytes in each character, which is what one press of an arrow key goes over.
    lengths: Vec<u8>,
    /// Characters that start a word.
    words: Vec<u8>,
    /// Where each character begins and its width, from the edge of the run the text starts at.
    xs: Vec<f32>,
    widths: Vec<f32>,
    /// Read from right to left.
    rtl: bool,
}

/// AccessKit counts the characters before a word in a byte.
const RUN: usize = 255;

impl FieldText {
    /// Describes `value` laid out as `l` with its top left corner at `origin`.
    pub fn new(l: &TextLayout, value: &str, origin: Vec2, selection: (usize, usize)) -> Self {
        let mut runs = Vec::new();
        for (i, line) in l.lines.iter().enumerate() {
            // Up to the next line, so a line break and the space at a wrap are part of it.
            let end = l.lines.get(i + 1).map_or(value.len(), |n| n.start);
            let text = value.get(line.start..end).unwrap_or_default();
            let words: HashSet<usize> = text.unicode_word_indices().map(|w| line.start + w.0).collect();
            let mut chars: Vec<&str> = Vec::new();
            for g in text.graphemes(true) {
                // The length has to fit a byte too.
                if g.len() <= u8::MAX as usize {
                    chars.push(g);
                } else {
                    chars.extend(g.split("").filter(|c| !c.is_empty()));
                }
            }
            // Left and right edge of each character and whether it reads from right to left.
            let mut places: Vec<(f32, f32, bool)> = Vec::with_capacity(chars.len());
            let (mut at, mut cell, mut last) = (line.start, 0, (0.0, 0.0, line.rtl));
            for c in &chars {
                while line.cells.get(cell).is_some_and(|x| x.end <= at) {
                    cell += 1;
                }
                let end = |(left, right, rtl)| if rtl { left } else { right };
                last = match line.cells.get(cell) {
                    Some(x) if (x.start..x.end).contains(&at) => {
                        // Letters that are shaped together share what they take.
                        let part = |i: usize| (i.min(x.end) - x.start) as f32 / (x.end - x.start) as f32;
                        let (from, to, w) = (part(at), part(at + c.len()), x.right - x.left);
                        if x.rtl {
                            (x.right - w * to, x.right - w * from, true)
                        } else {
                            (x.left + w * from, x.left + w * to, false)
                        }
                    }
                    // A line break, or the space at a wrap.
                    _ => (end(last), end(last), last.2),
                };
                places.push(last);
                at += c.len();
            }
            let (mut at, mut from) = (line.start, 0);
            loop {
                let rtl = places.get(from).map_or(line.rtl, |p| p.2);
                let n = places[from..].iter().take(RUN).take_while(|p| p.2 == rtl).count();
                let (chars, spots) = (&chars[from..from + n], &places[from..from + n]);
                let left = spots.iter().map(|p| p.0).reduce(f32::min).unwrap_or_default();
                let right = spots.iter().map(|p| p.1).reduce(f32::max).unwrap_or_default();
                let mut run = Run {
                    start: at,
                    text: chars.concat(),
                    rect: Rect {
                        min: origin + vec2(left, line.top),
                        max: origin + vec2(right, line.top + line.height),
                    },
                    joined: from > 0,
                    lengths: chars.iter().map(|c| c.len() as u8).collect(),
                    words: Vec::new(),
                    xs: spots.iter().map(|p| if rtl { right - p.1 } else { p.0 - left }).collect(),
                    widths: spots.iter().map(|p| p.1 - p.0).collect(),
                    rtl,
                };
                for (n, c) in chars.iter().enumerate() {
                    if words.contains(&at) {
                        run.words.push(n as u8);
                    }
                    at += c.len();
                }
                runs.push(run);
                from += n;
                if from >= places.len() {
                    break;
                }
            }
        }
        Self { runs, selection }
    }

    fn id(field: Id, run: usize) -> accesskit::NodeId {
        accesskit::NodeId(field.with(("run", run)).0)
    }

    /// Where byte `at` of the value is.
    fn position(&self, field: Id, at: usize) -> accesskit::TextPosition {
        let last = self.runs.len().saturating_sub(1);
        // The end of a run is the start of the next one.
        let i = self.runs.iter().position(|r| at < r.start + r.text.len()).unwrap_or(last);
        let run = &self.runs[i];
        let mut end = run.start;
        let character_index = run
            .lengths
            .iter()
            .take_while(|n| {
                end += **n as usize;
                end <= at
            })
            .count();
        accesskit::TextPosition { node: Self::id(field, i), character_index }
    }

    /// The byte of the value at a position.
    fn offset(&self, field: Id, p: accesskit::TextPosition) -> Option<usize> {
        let (_, run) = self.runs.iter().enumerate().find(|(i, _)| Self::id(field, *i) == p.node)?;
        Some(run.start + run.lengths.iter().take(p.character_index).map(|n| *n as usize).sum::<usize>())
    }

    /// Hangs the lines and the selection below the node of the field.
    fn describe(&self, field: Id, node: &mut accesskit::Node, out: &mut Vec<(accesskit::NodeId, accesskit::Node)>) {
        node.set_children((0..self.runs.len()).map(|i| Self::id(field, i)).collect::<Vec<_>>());
        node.set_text_selection(accesskit::TextSelection {
            anchor: self.position(field, self.selection.0),
            focus: self.position(field, self.selection.1),
        });
        for (i, r) in self.runs.iter().enumerate() {
            let mut n = accesskit::Node::new(accesskit::Role::TextRun);
            n.set_bounds(bounds(r.rect));
            n.set_value(r.text.as_str());
            n.set_text_direction(if r.rtl {
                accesskit::TextDirection::RightToLeft
            } else {
                accesskit::TextDirection::LeftToRight
            });
            n.set_character_lengths(r.lengths.clone());
            n.set_word_starts(r.words.clone());
            n.set_character_positions(r.xs.clone());
            n.set_character_widths(r.widths.clone());
            if r.joined {
                n.set_previous_on_line(Self::id(field, i - 1));
            }
            if self.runs.get(i + 1).is_some_and(|r| r.joined) {
                n.set_next_on_line(Self::id(field, i + 1));
            }
            out.push((Self::id(field, i), n));
        }
    }
}

fn bounds(r: Rect) -> accesskit::Rect {
    accesskit::Rect { x0: r.min.x as f64, y0: r.min.y as f64, x1: r.max.x as f64, y1: r.max.y as f64 }
}

impl Node {
    /// Creates a node without a label.
    pub fn new(id: Id, role: Role, rect: Rect) -> Self {
        Self {
            id,
            role,
            rect,
            label: String::new(),
            value: None,
            numeric: None,
            toggled: None,
            selected: None,
            expanded: None,
            disabled: false,
            focusable: false,
            text: None,
            layer: 0,
        }
    }
    /// Sets the label.
    pub fn label(&mut self, label: impl Into<String>) -> &mut Self {
        self.label = label.into();
        self
    }
    /// Sets the value read after the label.
    pub fn value(&mut self, value: impl Into<String>) -> &mut Self {
        self.value = Some(value.into());
        self
    }
    /// Sets the number of a slider, stepper or progress indicator.
    pub fn numeric(&mut self, value: f64, min: f64, max: f64, step: Option<f64>) -> &mut Self {
        self.numeric = Some(Numeric { value, min, max, step });
        self
    }
    /// Sets whether a checkbox or switch is on.
    pub fn toggled(&mut self, on: bool) -> &mut Self {
        self.toggled = Some(on);
        self
    }
    /// Sets whether the element is selected.
    pub fn selected(&mut self, on: bool) -> &mut Self {
        self.selected = Some(on);
        self
    }
    /// Sets whether the element is open.
    pub fn expanded(&mut self, on: bool) -> &mut Self {
        self.expanded = Some(on);
        self
    }
}

/// A request from assistive technology. Arrives as
/// [`Event::Access`](crate::input::Event::Access) and is applied by the widget
/// it targets.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Press the element.
    Click,
    /// Give the element keyboard focus.
    Focus,
    /// Take keyboard focus away from the element.
    Blur,
    /// One step up. Delivered to the focused widget as the right arrow key.
    Increment,
    /// One step down. Delivered as the left arrow key.
    Decrement,
    /// Replace the whole text of a field.
    SetValue(String),
    /// Set the value of a slider or stepper.
    SetNumber(f64),
    /// Insert text at the caret, replacing the selection.
    ReplaceSelection(String),
    /// Select a part of the value of a field, in bytes, and leave the caret
    /// at the second one.
    Select(usize, usize),
}

/// Collected nodes and pending requests of one window.
#[derive(Default)]
pub(crate) struct Access {
    pub on: bool,
    pub nodes: Vec<Node>,
    pub requests: Vec<(Id, Action)>,
}

/// Window title, kept as the label of the root node.
pub(crate) const ROOT: Id = Id(0x9e37_79b9_7f4a_7c15);

pub(crate) struct LayerInfo {
    pub index: usize,
    pub id: Id,
    pub order: Order,
}

/// A number for what [`tree`] makes of the same arguments. A frame whose number is that of the
/// tree sent before has nothing new for AccessKit, which would otherwise compare every node of it
/// with the last. All of each node counts, so that a field added to it is not forgotten here.
pub(crate) fn fingerprint(nodes: &[Node], layers: &[LayerInfo], focus: Option<Id>, ppp: f32, screen: Rect, title: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    fn rect(h: &mut DefaultHasher, r: Rect) {
        [r.min.x, r.min.y, r.max.x, r.max.y].map(f32::to_bits).hash(h)
    }
    let mut h = DefaultHasher::new();
    nodes.len().hash(&mut h);
    for n in nodes {
        let Node { id, role, rect: r, label, value, numeric, toggled, selected, expanded, disabled, focusable, text, layer } = n;
        (id, role, label, value, toggled, selected, expanded, disabled, focusable, layer).hash(&mut h);
        rect(&mut h, *r);
        numeric.map(|Numeric { value, min, max, step }| (value.to_bits(), min.to_bits(), max.to_bits(), step.map(f64::to_bits))).hash(&mut h);
        text.as_ref().map(|t| t.selection).hash(&mut h);
        for run in text.iter().flat_map(|t| &t.runs) {
            let Run { start, text, rect: r, joined, lengths, words, xs, widths, rtl } = run;
            (start, text, joined, lengths, words, rtl).hash(&mut h);
            rect(&mut h, *r);
            for v in [xs, widths] {
                v.len().hash(&mut h);
                v.iter().for_each(|x| x.to_bits().hash(&mut h));
            }
        }
        text.as_ref().map(|t| t.runs.len()).hash(&mut h);
    }
    layers.len().hash(&mut h);
    for l in layers {
        (l.index, l.id, l.order).hash(&mut h);
    }
    (focus, ppp.to_bits(), title).hash(&mut h);
    rect(&mut h, screen);
    h.finish()
}

/// Turn the nodes of a frame into a full AccessKit tree.
pub(crate) fn tree(
    nodes: &[Node],
    layers: &[LayerInfo],
    focus: Option<Id>,
    ppp: f32,
    screen: Rect,
    title: &str,
) -> accesskit::TreeUpdate {
    use accesskit::{Action as A, Affine, Node as N, NodeId, Role as AR, Toggled, TreeInfo, TreeUpdate};
    let mut out: Vec<(NodeId, N)> = Vec::with_capacity(nodes.len() + layers.len() + 1);
    let mut seen = HashSet::new();
    seen.insert(ROOT);
    let mut root_children = Vec::new();
    let mut focus_found = None;
    for l in layers {
        let mut children = Vec::new();
        let mut area = Rect::NOTHING;
        for n in nodes.iter().filter(|n| n.layer == l.index) {
            // A widget drawn twice in one frame keeps its first node.
            if !seen.insert(n.id) {
                continue;
            }
            children.push(NodeId(n.id.0));
            area = area.union(n.rect);
            if focus == Some(n.id) {
                focus_found = Some(n.id);
            }
            let mut a = N::new(match n.role {
                Role::Button => AR::Button,
                Role::Link => AR::Link,
                Role::CheckBox => AR::CheckBox,
                Role::Switch => AR::Switch,
                Role::RadioButton => AR::RadioButton,
                Role::Slider => AR::Slider,
                Role::SpinButton => AR::SpinButton,
                Role::TextInput => AR::TextInput,
                Role::MultilineTextInput => AR::MultilineTextInput,
                Role::PasswordInput => AR::PasswordInput,
                Role::SearchInput => AR::SearchInput,
                Role::Label => AR::Label,
                Role::Heading => AR::Heading,
                Role::Tab => AR::Tab,
                Role::TabList => AR::TabList,
                Role::MenuItem => AR::MenuItem,
                Role::ComboBox => AR::ComboBox,
                Role::ProgressIndicator => AR::ProgressIndicator,
                Role::Meter => AR::Meter,
                Role::Image => AR::Image,
                Role::ColorWell => AR::ColorWell,
                Role::ScrollView => AR::ScrollView,
                Role::List => AR::List,
                Role::ListItem => AR::ListItem,
                Role::Group => AR::Group,
            });
            a.set_bounds(bounds(n.rect));
            match (&n.value, n.role) {
                // Static text is read from its value.
                (None, Role::Label) => a.set_value(n.label.as_str()),
                (v, _) => {
                    if !n.label.is_empty() {
                        a.set_label(n.label.as_str());
                    }
                    if let Some(v) = v {
                        a.set_value(v.as_str());
                    }
                }
            }
            if let Some(v) = n.numeric {
                a.set_numeric_value(v.value);
                a.set_min_numeric_value(v.min);
                a.set_max_numeric_value(v.max);
                if let Some(s) = v.step {
                    a.set_numeric_value_step(s);
                }
            }
            if let Some(t) = n.toggled {
                a.set_toggled(if t { Toggled::True } else { Toggled::False });
            }
            if let Some(s) = n.selected {
                a.set_selected(s);
            }
            if let Some(e) = n.expanded {
                a.set_expanded(e);
            }
            if n.disabled {
                a.set_disabled();
            } else {
                if n.role.clickable() {
                    a.add_action(A::Click);
                }
                if n.focusable {
                    a.add_action(A::Focus);
                }
                if n.numeric.is_some() && matches!(n.role, Role::Slider | Role::SpinButton) {
                    a.add_action(A::Increment);
                    a.add_action(A::Decrement);
                    a.add_action(A::SetValue);
                }
                if n.role.text_input() {
                    a.add_action(A::SetValue);
                    a.add_action(A::ReplaceSelectedText);
                    a.add_action(A::SetTextSelection);
                }
            }
            if let Some(t) = &n.text {
                t.describe(n.id, &mut a, &mut out);
            }
            out.push((NodeId(n.id.0), a));
        }
        if children.is_empty() {
            continue;
        }
        let group_id = l.id.with("access");
        let mut g = N::new(match l.order {
            Order::Window => AR::Window,
            Order::Modal => AR::Dialog,
            Order::Toast => AR::Alert,
            Order::Tooltip => AR::Tooltip,
            _ => AR::Group,
        });
        g.set_bounds(bounds(area));
        g.set_children(children);
        root_children.push(NodeId(group_id.0));
        out.push((NodeId(group_id.0), g));
    }
    let mut root = N::new(AR::Window);
    root.set_label(title);
    root.set_bounds(bounds(screen));
    root.set_transform(Affine::scale(ppp as f64));
    root.set_children(root_children);
    out.push((NodeId(ROOT.0), root));
    let mut info = TreeInfo::new(NodeId(ROOT.0));
    info.toolkit_name = Some("rust-glass".into());
    info.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
    TreeUpdate {
        nodes: out,
        tree: Some(info),
        tree_id: accesskit::TreeId::ROOT,
        focus: NodeId(focus_found.unwrap_or(ROOT).0),
    }
}

/// Translate a request from AccessKit about one of `nodes`. Returns `None`
/// for actions no widget handles.
pub(crate) fn from_accesskit(req: &accesskit::ActionRequest, nodes: &[Node]) -> Option<(Id, Action)> {
    use accesskit::{Action as A, ActionData as D};
    let id = Id(req.target_node.0);
    let action = match (req.action, &req.data) {
        (A::Click | A::Expand | A::Collapse, _) => Action::Click,
        (A::Focus, _) => Action::Focus,
        (A::Blur, _) => Action::Blur,
        (A::Increment, _) => Action::Increment,
        (A::Decrement, _) => Action::Decrement,
        (A::SetValue, Some(D::Value(v))) => Action::SetValue(v.to_string()),
        (A::SetValue, Some(D::NumericValue(v))) => Action::SetNumber(*v),
        (A::ReplaceSelectedText, Some(D::Value(v))) => Action::ReplaceSelection(v.to_string()),
        (A::SetTextSelection, Some(D::SetTextSelection(s))) => {
            let text = nodes.iter().find(|n| n.id == id)?.text.as_ref()?;
            Action::Select(text.offset(id, s.anchor)?, text.offset(id, s.focus)?)
        }
        _ => return None,
    };
    Some((id, action))
}
