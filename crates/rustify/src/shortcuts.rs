//! Shortcuts in the window, and how the listener changes them in the settings.
use super::*;
use rust_glass::input::{Input, Modifiers};
use std::collections::BTreeMap;

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Play,
    Previous,
    Next,
    SeekBack,
    SeekAhead,
    Louder,
    Quieter,
    Mute,
    Shuffle,
    Repeat,
    Lyrics,
    Queue,
    Search,
    Back,
    Forward,
    FullScreen,
    MiniPlayer,
    Larger,
    Smaller,
    UsualSize,
}
/// Every action with its name and its usual keys.
const ACTIONS: [(Action, &str, &str); 20] = [
    (Action::Play, "Play or pause", "Space"),
    (Action::Previous, "Previous track", "Ctrl+Left"),
    (Action::Next, "Next track", "Ctrl+Right"),
    (Action::SeekBack, "5 seconds back", "Shift+Left"),
    (Action::SeekAhead, "5 seconds ahead", "Shift+Right"),
    (Action::Louder, "Volume up", "Ctrl+Up"),
    (Action::Quieter, "Volume down", "Ctrl+Down"),
    (Action::Mute, "Mute", "M"),
    (Action::Shuffle, "Shuffle", "Ctrl+S"),
    (Action::Repeat, "Repeat", "Ctrl+R"),
    (Action::Lyrics, "Lyrics", "L"),
    (Action::Queue, "Queue", "Q"),
    (Action::Search, "Search", "Ctrl+K"),
    (Action::Back, "Back", "Alt+Left"),
    (Action::Forward, "Forward", "Alt+Right"),
    (Action::FullScreen, "Full screen", "F11"),
    (Action::MiniPlayer, "Mini player", "Ctrl+Shift+M"),
    (Action::Larger, "Zoom in", "Ctrl++"),
    (Action::Smaller, "Zoom out", "Ctrl+-"),
    (Action::UsualSize, "Default size", "Ctrl+0"),
];
impl Action {
    pub fn all() -> impl Iterator<Item = Self> {
        ACTIONS.iter().map(|a| a.0)
    }
    pub fn label(self) -> &'static str {
        ACTIONS[self as usize].1
    }
    fn usual(self) -> Option<Shortcut> {
        Shortcut::parse(ACTIONS[self as usize].2)
    }
    /// Its name in the settings file, so a variant keeps the one it has.
    fn name(self) -> String {
        format!("{self:?}")
    }
    /// Goes on while its keys are held.
    fn repeats(self) -> bool {
        matches!(self, Self::Previous | Self::Next | Self::SeekBack | Self::SeekAhead | Self::Louder | Self::Quieter | Self::Larger | Self::Smaller)
    }
    /// Works in a text field too.
    fn while_typing(self) -> bool {
        matches!(self, Self::Search | Self::FullScreen | Self::Larger | Self::Smaller | Self::UsualSize)
    }
}

/// A key with the modifiers that are held for it. `command` is Control, or Command on macOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    key: Key,
    command: bool,
    alt: bool,
    shift: bool,
}
const KEYS: [(Key, &str); 11] = [
    (Key::Space, "Space"),
    (Key::Backspace, "Backspace"),
    (Key::Delete, "Delete"),
    (Key::Left, "Left"),
    (Key::Right, "Right"),
    (Key::Up, "Up"),
    (Key::Down, "Down"),
    (Key::Home, "Home"),
    (Key::End, "End"),
    (Key::PageUp, "PageUp"),
    (Key::PageDown, "PageDown"),
];
impl Shortcut {
    fn new(key: Key, m: Modifiers) -> Self {
        let key = match key {
            // Plus takes Shift on most keyboards, so its key counts without it too.
            Key::Char('=') => Key::Char('+'),
            Key::Char('_') => Key::Char('-'),
            Key::Char(c) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
            key => key,
        };
        // Other characters say already what Shift did.
        let shift = m.shift && !matches!(key, Key::Char(c) if !c.is_alphabetic());
        Self { key, command: m.command, alt: m.alt, shift }
    }
    /// Reads what [`Self::text`] wrote.
    fn parse(s: &str) -> Option<Self> {
        let mut rest = s;
        let mut held = |name: &str| rest.strip_prefix(name).map(|r| rest = r).is_some();
        let (command, alt, shift) = (held("Ctrl+"), held("Alt+"), held("Shift+"));
        let mut chars = rest.chars();
        let key = match (KEYS.iter().find(|k| k.1 == rest), chars.next(), chars.as_str()) {
            (Some(k), ..) => k.0,
            (_, Some('F'), n) if !n.is_empty() => Key::F(n.parse().ok().filter(|n| (1..=24).contains(n))?),
            (_, Some(c), "") => Key::Char(c.to_lowercase().next()?),
            _ => return None,
        };
        Some(Self { key, command, alt, shift })
    }
    /// How it is saved, the same on every system.
    fn text(self) -> String {
        let key = match self.key {
            Key::Char(c) => c.to_uppercase().collect(),
            Key::F(n) => format!("F{n}"),
            key => KEYS.iter().find(|k| k.0 == key).map_or("", |k| k.1).to_owned(),
        };
        let held = [(self.command, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")];
        held.into_iter().filter(|h| h.0).map(|h| h.1).collect::<String>() + &key
    }
    /// The keys as they are called on the keyboard.
    fn caps(self) -> Vec<String> {
        let key = match self.key {
            Key::Space => tr("Space").to_owned(),
            Key::Left => "←".into(),
            Key::Right => "→".into(),
            Key::Up => "↑".into(),
            Key::Down => "↓".into(),
            Key::PageUp => "Page Up".into(),
            Key::PageDown => "Page Down".into(),
            Key::Char('-') => "−".into(),
            _ => Self { command: false, alt: false, shift: false, ..self }.text(),
        };
        held(self.command, self.alt, self.shift).chain([key]).collect()
    }
    /// A text field has no use for it.
    fn beside_text(self) -> bool {
        matches!(self.key, Key::F(_)) || self.command && matches!(self.key, Key::Char(c) if !"acvxyz".contains(c))
    }
}
/// Names of modifiers that are held.
fn held(command: bool, alt: bool, shift: bool) -> impl Iterator<Item = String> {
    let (ctrl, option) = if cfg!(target_os = "macos") { ("Cmd", "Option") } else { ("Ctrl", "Alt") };
    [(command, ctrl), (alt, option), (shift, "Shift")].into_iter().filter(|h| h.0).map(|h| h.1.to_owned())
}

/// What the listener changed. An empty text is an action without keys.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<String, String>);
impl Shortcuts {
    fn of(&self, action: Action) -> Option<Shortcut> {
        match self.0.get(&action.name()) {
            Some(s) if s.is_empty() => None,
            Some(s) => Shortcut::parse(s).or(action.usual()),
            None => action.usual(),
        }
    }
    /// The keys of an action, one after the other.
    pub fn caps(&self, action: Action) -> Vec<String> {
        self.of(action).map_or_else(Vec::new, Shortcut::caps)
    }
    /// The keys of an action in one word, empty when it has none.
    pub fn label(&self, action: Action) -> String {
        self.caps(action).join("+")
    }
    fn action(&self, s: Shortcut) -> Option<Action> {
        // A later version may bring an action whose usual keys the listener gave to another.
        let own = |a: &Action| self.0.contains_key(&a.name());
        let find = |changed: bool| Action::all().find(|a| own(a) == changed && self.of(*a) == Some(s));
        // Every other app searches with this one.
        find(true).or_else(|| find(false)).or_else(|| (Shortcut::parse("Ctrl+F") == Some(s)).then_some(Action::Search))
    }
    fn set(&mut self, action: Action, s: Option<Shortcut>) {
        if s == action.usual() {
            self.0.remove(&action.name());
        } else {
            self.0.insert(action.name(), s.map(Shortcut::text).unwrap_or_default());
        }
    }
    /// Gives `action` these keys, and returns the action that had them.
    fn give(&mut self, action: Action, s: Shortcut) -> Option<Action> {
        let before = self.action(s).filter(|a| *a != action && self.of(*a) == Some(s));
        if let Some(a) = before {
            self.set(a, None)
        }
        self.set(action, Some(s));
        before
    }
    /// Takes the next pressed shortcut among those `wanted`. In a text field only some work.
    pub fn take(&self, input: &mut Input, typing: bool, wanted: impl Fn(Action) -> bool) -> Option<Action> {
        let mut n = 0;
        while let Some(&(key, m)) = input.keys.get(n) {
            let s = Shortcut::new(key, m);
            match self.action(s).filter(|a| wanted(*a) && (!typing || a.while_typing() && s.beside_text())) {
                Some(a) => {
                    input.keys.remove(n);
                    if !input.repeat || a.repeats() {
                        return Some(a);
                    }
                }
                None => n += 1,
            }
        }
        None
    }
}

/// Height of a line, and the space between two.
const LINE: f32 = 38.;
const SPACE: f32 = 2.;
/// Between the lines and the edge of the card they are on.
const EDGE: f32 = 6.;

impl Desk {
    /// Does what the pressed shortcuts say.
    pub fn shortcuts(&mut self, ctx: &mut Context) {
        let typing = self.v.editing;
        let mut seconds = 0;
        while let Some(a) = self.extra.shortcuts.take(&mut ctx.input, typing, |a| matches!(a, Action::SeekBack | Action::SeekAhead)) {
            seconds += if a == Action::SeekBack { -5 } else { 5 }
        }
        self.seek_by(ctx, seconds * 1000);
        while let Some(a) = self.extra.shortcuts.take(&mut ctx.input, typing, |_| true) {
            self.act(ctx, a)
        }
    }
    fn act(&mut self, ctx: &mut Context, action: Action) {
        match action {
            Action::Play => self.toggle(),
            Action::Previous => self.skip(-1),
            Action::Next => self.skip(1),
            Action::SeekBack | Action::SeekAhead => (),
            Action::Louder => self.set_volume_active((self.audio.volume + 0.05).min(1.)),
            Action::Quieter => self.set_volume_active((self.audio.volume - 0.05).max(0.)),
            Action::Mute => self.mute(),
            // The DJ decides the order of its set.
            Action::Shuffle | Action::Repeat if self.audio.context_uri == rustify_core::dj::URI => (),
            Action::Shuffle => self.toggle_shuffle_active(),
            Action::Repeat => self.cycle_repeat_active(),
            Action::Lyrics if self.v.expanded => self.show_mode(if self.v.stage.mode == 1 { 0 } else { 1 }),
            Action::Lyrics => self.flip(Pane::Lyrics),
            Action::Queue => self.flip(Pane::Queue),
            Action::Search => {
                // The big player hides the field.
                self.v.focus_search = true;
                self.v.expanded = false;
                self.v.fullscreen = false
            }
            Action::Back => {
                ctx.close_popups();
                self.history_back()
            }
            Action::Forward => {
                ctx.close_popups();
                self.history_forward()
            }
            Action::FullScreen => {
                ctx.close_popups();
                self.full_screen()
            }
            Action::MiniPlayer => self.v.mini_requested |= self.can_mini_player(),
            Action::Larger => self.rescale(ctx, 1),
            Action::Smaller => self.rescale(ctx, -1),
            Action::UsualSize => self.rescale(ctx, 0),
        }
    }
    /// Waits for the new keys of an action. Whatever takes the listener elsewhere ends it.
    pub fn record_shortcut(&mut self, ctx: &mut Context, action: Action) {
        let input = &mut ctx.input;
        if self.route != Route::Settings || self.v.expanded || input.pressed || input.secondary_clicked || !input.focused {
            self.v.recording = None;
            return;
        }
        for (key, m) in std::mem::take(&mut input.keys) {
            let s = Shortcut::new(key, m);
            let alone = !s.command && !s.alt && !s.shift;
            match key {
                Key::Enter | Key::Tab => continue,
                Key::Escape => (),
                Key::Backspace | Key::Delete if alone => self.extra.shortcuts.set(action, None),
                _ => {
                    if let Some(other) = self.extra.shortcuts.give(action, s) {
                        let label = tf("{name} had these keys and has none now", &[("name", tr(other.label()))]);
                        ctx.toast(Some(Icon::Info), &label)
                    }
                }
            }
            self.v.recording = None;
            self.save();
            break;
        }
    }
    /// Actions with their keys, on a card. A press on one waits for others.
    pub fn shortcut_lines(&mut self, ui: &mut Ui, actions: &[Action]) {
        let columns = if ui.available_width() < 600. { 1 } else { 2 };
        let lines = actions.len().div_ceil(columns);
        let a = row(ui, lines as f32 * (LINE + SPACE) - SPACE + EDGE * 2.).shrink(EDGE);
        let half = (a.width() - 12. * (columns - 1) as f32) / columns as f32;
        for (n, &action) in actions.iter().enumerate() {
            let b = sub(a, (n / lines) as f32 * (half + 12.), (n % lines) as f32 * (LINE + SPACE), half, LINE);
            self.shortcut_line(ui, b, action)
        }
        if self.extra.shortcuts != Shortcuts::default() {
            let mut usual = false;
            settings::inside(ui, "default-keys", |ui| usual = action(ui, tr("Default keys"), Icon::Undo, false));
            if usual {
                self.extra.shortcuts = Shortcuts::default();
                self.v.recording = None;
                self.save()
            }
        }
    }
    fn shortcut_line(&mut self, ui: &mut Ui, b: Rect, action: Action) {
        let on = self.v.recording == Some(action);
        let mut caps = self.extra.shortcuts.caps(action);
        let name = tr(action.label());
        let keys = if caps.is_empty() { tr("No keys").to_owned() } else { caps.join("+") };
        let (r, h) = hit(ui, ("shortcut", action.label()), b, &format!("{name}, {keys}"));
        let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP);
        ui.painter().fill(b, 11., Color::white(0.06 * h));
        ui.painter().stroke(b, 11., 1.5, accent_color().fade(t));
        if on {
            let m = ui.ctx.input.modifiers;
            caps = held(m.command, m.alt, m.shift).collect()
        }
        let words = if on && caps.is_empty() { Some((tr("Press the new keys"), accent_color())) } else { caps.is_empty().then_some((tr("No keys"), MUTED)) };
        let mut x = b.width() - 9.;
        if let Some((words, color)) = words {
            x -= ui.ctx.measure(words, 13., Weight::Medium).x + 4.;
            text(ui, sub(b, x, 0., b.width() - x, LINE), words, 13., Weight::Medium, color)
        }
        for cap in caps.iter().rev() {
            let size = (ui.ctx.measure(cap, 12.5, Weight::Semibold).x + 14.).max(26.);
            x -= size;
            let key = sub(b, x, (LINE - 24.) * 0.5, size, 24.);
            ui.painter().fill(key, 6., Color::white(0.1));
            ui.painter().stroke(key, 6., 1., Color::white(0.12));
            center(ui, key, cap, 12.5, Weight::Semibold, WHITE);
            x -= 4.
        }
        text(ui, sub(b, 10., 0., x - 16., LINE), name, 14., Weight::Medium, WHITE);
        if r.clicked() {
            self.v.recording = Some(action)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, command: true };
    const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, command: false };
    fn input(keys: &[(Key, Modifiers)]) -> Input {
        let mut input = Input::new();
        input.keys = keys.to_vec();
        input
    }

    #[test]
    fn usual_keys_are_all_there_and_none_is_used_twice() {
        for (n, a) in Action::all().enumerate() {
            let s = a.usual().unwrap_or_else(|| panic!("{a:?}"));
            assert_eq!((a as usize, s.text().as_str()), (n, ACTIONS[n].2));
            assert_eq!(Shortcuts::default().action(s), Some(a), "{a:?}");
        }
    }
    #[test]
    fn the_same_key_counts_however_it_is_typed() {
        let keys = Shortcuts::default();
        let pressed = |key, m| keys.take(&mut input(&[(key, m)]), false, |_| true);
        let shift = Modifiers { shift: true, ..CTRL };
        for (key, m) in [('+', CTRL), ('+', shift), ('=', CTRL)] {
            assert_eq!(pressed(Key::Char(key), m), Some(Action::Larger));
        }
        assert_eq!(pressed(Key::Char('f'), CTRL), Some(Action::Search));
        assert_eq!(pressed(Key::Char('m'), NONE), Some(Action::Mute));
        assert_eq!(pressed(Key::Char('m'), shift), Some(Action::MiniPlayer));
        assert_eq!(pressed(Key::Char('m'), CTRL), None);
    }
    #[test]
    fn keys_belong_to_one_action_and_survive_a_restart() {
        let mut keys = Shortcuts::default();
        let p = Shortcut::new(Key::Char('P'), NONE);
        assert_eq!(keys.give(Action::Play, p), None);
        assert_eq!(keys.give(Action::Next, Shortcut::new(Key::Char('m'), NONE)), Some(Action::Mute));
        let saved = serde_json::to_string(&keys).unwrap();
        assert_eq!(saved, r#"{"Mute":"","Next":"M","Play":"P"}"#);
        let keys: Shortcuts = serde_json::from_str(&saved).unwrap();
        let mut i = input(&[(Key::Space, NONE), (Key::Char('m'), NONE), (Key::Char('p'), NONE)]);
        assert_eq!([(); 3].map(|()| keys.take(&mut i, false, |_| true)), [Some(Action::Next), Some(Action::Play), None]);
        assert_eq!(i.keys, [(Key::Space, NONE)], "what is no shortcut stays for others");
        assert_eq!(keys.label(Action::Mute), "");
        // Something unreadable, or from a later version.
        let odd: Shortcuts = serde_json::from_str(r#"{"Play":"Hyper+?!","Dance":"D"}"#).unwrap();
        assert_eq!(odd.action(Shortcut::new(Key::Space, NONE)), Some(Action::Play));
    }
    #[test]
    fn usual_keys_are_not_kept_as_changes() {
        let mut keys = Shortcuts::default();
        keys.give(Action::Mute, Shortcut::new(Key::F(4), CTRL));
        assert_eq!(keys.label(Action::Mute), if cfg!(target_os = "macos") { "Cmd+F4" } else { "Ctrl+F4" });
        keys.give(Action::Mute, Shortcut::new(Key::Char('m'), NONE));
        assert_eq!(keys, Shortcuts::default());
    }
    #[test]
    fn letters_stay_text_in_a_text_field() {
        let mut keys = Shortcuts::default();
        keys.give(Action::Search, Shortcut::new(Key::Char('s'), NONE));
        keys.give(Action::FullScreen, Shortcut::new(Key::Char('v'), CTRL));
        let mut i = input(&[(Key::Char('s'), NONE), (Key::Char('v'), CTRL), (Key::Char('m'), NONE)]);
        assert_eq!(keys.take(&mut i, true, |_| true), None);
        assert_eq!(i.keys.len(), 3);
        assert_eq!(keys.take(&mut i, false, |_| true), Some(Action::Search));
    }
    #[test]
    fn a_held_key_switches_once() {
        let keys = Shortcuts::default();
        let mut i = input(&[(Key::Space, NONE), (Key::Up, CTRL)]);
        i.repeat = true;
        assert_eq!(keys.take(&mut i, false, |_| true), Some(Action::Louder));
        assert!(i.keys.is_empty());
    }
}
