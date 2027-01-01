use std::fmt::Write;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MediaKeyCode};

const MODIFIERS: [(KeyModifiers, &str); 6] = [
    (KeyModifiers::CONTROL, "Ctrl+"),
    (KeyModifiers::ALT, "Alt+"),
    (KeyModifiers::SHIFT, "Shift+"),
    (KeyModifiers::SUPER, "Super+"),
    (KeyModifiers::HYPER, "Hyper+"),
    (KeyModifiers::META, "Meta+"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Settings,
    Global,
    Prompt,
    Local,
    Shared,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Chord(KeyCode, KeyModifiers);

impl Chord {
    fn from_key(key: KeyEvent) -> Self {
        let mut code = key.code;
        let mut modifiers = key.modifiers;
        if let KeyCode::Char(c) = code {
            if modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
                code = KeyCode::Char(c.to_ascii_lowercase());
            } else if c.is_ascii_graphic() {
                modifiers.remove(KeyModifiers::SHIFT);
            }
        }
        Self(code, modifiers)
    }

    pub fn label(self) -> String {
        self.with_modifiers(&self.0.to_string())
    }

    fn with_modifiers(self, key: &str) -> String {
        let mut label = String::new();
        for (modifier, name) in MODIFIERS {
            if self.1.contains(modifier) {
                label.push_str(name);
            }
        }
        label.push_str(key);
        label
    }

    fn config_name(self) -> String {
        let key = match self.0 {
            KeyCode::Char(' ') => "Space".to_owned(),
            KeyCode::Char(c) if c.is_control() || c.is_whitespace() => {
                format!("U+{:04X}", u32::from(c))
            }
            KeyCode::Char(c) => c.to_string(),
            KeyCode::F(number) => format!("F{number}"),
            code => format!("{code:?}"),
        };
        self.with_modifiers(&key)
    }

    fn from_config(mut key: &str) -> Option<Self> {
        use KeyCode::*;

        let mut modifiers = KeyModifiers::NONE;
        while let Some((modifier, rest)) = MODIFIERS
            .iter()
            .find_map(|&(modifier, prefix)| key.strip_prefix(prefix).map(|rest| (modifier, rest)))
        {
            modifiers.insert(modifier);
            key = rest;
        }
        let code = match key {
            "Space" => Char(' '),
            _ if key.chars().count() == 1 => Char(key.chars().next()?),
            _ if key.starts_with("U+") => {
                Char(char::from_u32(u32::from_str_radix(&key[2..], 16).ok()?)?)
            }
            _ => {
                if let Some(number) = key.strip_prefix('F').and_then(|s| s.parse().ok()) {
                    return Some(Self(F(number), modifiers));
                }
                [
                    Backspace,
                    Enter,
                    Left,
                    Right,
                    Up,
                    Down,
                    Home,
                    End,
                    PageUp,
                    PageDown,
                    Tab,
                    BackTab,
                    Delete,
                    Insert,
                    Esc,
                    CapsLock,
                    ScrollLock,
                    NumLock,
                    PrintScreen,
                    Pause,
                    Menu,
                    KeypadBegin,
                ]
                .into_iter()
                .chain(
                    [
                        MediaKeyCode::Play,
                        MediaKeyCode::Pause,
                        MediaKeyCode::PlayPause,
                        MediaKeyCode::Reverse,
                        MediaKeyCode::Stop,
                        MediaKeyCode::FastForward,
                        MediaKeyCode::Rewind,
                        MediaKeyCode::TrackNext,
                        MediaKeyCode::TrackPrevious,
                        MediaKeyCode::Record,
                        MediaKeyCode::LowerVolume,
                        MediaKeyCode::RaiseVolume,
                        MediaKeyCode::MuteVolume,
                    ]
                    .map(Media),
                )
                .find(|code| format!("{code:?}") == key)?
            }
        };
        Some(Self::from_key(KeyEvent::new(code, modifiers)))
    }
}

pub struct Binding {
    pub label: &'static str,
    pub key: Chord,
    original: Chord,
    scope: Scope,
}

pub struct Shortcuts {
    pub bindings: Vec<Binding>,
    pub selected: usize,
    pub capturing: bool,
    pub searching: bool,
    pub query: String,
    pub message: &'static str,
}

impl Shortcuts {
    pub fn preferences(&self) -> String {
        let mut settings = String::new();
        for binding in &self.bindings {
            let _ = writeln!(
                settings,
                "{} = {}",
                binding.original.config_name(),
                binding.key.config_name()
            );
        }
        settings
    }

    pub fn restore_preferences(&mut self, settings: &str) {
        let mut keys: Vec<_> = self
            .bindings
            .iter()
            .map(|binding| binding.original)
            .collect();
        for (original, key) in settings.lines().filter_map(|line| line.split_once(" = ")) {
            if let (Some(original), Some(key)) =
                (Chord::from_config(original), Chord::from_config(key))
            {
                let legacy_quit = Chord(KeyCode::Char('c'), KeyModifiers::CONTROL);
                let index = self
                    .bindings
                    .iter()
                    .position(|binding| binding.original == original)
                    .or_else(|| {
                        // Old files used Ctrl+c as Quit's original key. Migrate
                        // customized bindings but drop the old default so
                        // Ctrl+C never quits gevh again.
                        (original == legacy_quit && key != legacy_quit)
                            .then(|| {
                                self.bindings
                                    .iter()
                                    .position(|binding| binding.label == "Quit")
                            })
                            .flatten()
                    });
                if let Some(index) = index {
                    keys[index] = key;
                }
            }
        }
        // Check the final assignment so an override can reuse a key freed by another override.
        if keys
            .iter()
            .enumerate()
            .all(|(index, key)| !keys[..index].contains(key))
        {
            for (binding, key) in self.bindings.iter_mut().zip(keys) {
                binding.key = key;
            }
        }
    }

    pub fn new() -> Self {
        use KeyCode::*;
        use Scope::*;
        const N: KeyModifiers = KeyModifiers::NONE;
        const C: KeyModifiers = KeyModifiers::CONTROL;
        const A: KeyModifiers = KeyModifiers::ALT;
        const S: KeyModifiers = KeyModifiers::SHIFT;
        let bindings = [
            (Settings, "Open settings", F(12), N),
            (Global, "New shell", Char('r'), C),
            (Global, "Close pane", Char('w'), C),
            (Global, "Close tab", Char('w'), A),
            (Global, "Vertical split", Char('l'), A),
            (Global, "Horizontal split", Char('j'), A),
            (Global, "Toggle pane zoom", Char('z'), A),
            (Global, "Show Session", Char('g'), C),
            (Global, "Show details", Char('d'), C),
            (Global, "Show changes", Char('g'), A),
            (Global, "Search session", Char('f'), C),
            (Global, "Next tab", Right, C),
            (Global, "Previous tab", Left, C),
            (Global, "Focus pane left", Left, C.union(A)),
            (Global, "Focus pane right", Right, C.union(A)),
            (Global, "Focus pane up", Up, C.union(A)),
            (Global, "Focus pane down", Down, C.union(A)),
            (Global, "Grow pane", Down, A),
            (Global, "Shrink pane", Up, A),
            (Global, "Return to Session", Esc, N),
            (Shared, "Submit prompt / Show details", Enter, N),
            (Prompt, "Delete before cursor", Backspace, N),
            (Prompt, "Delete word before cursor", Backspace, C),
            (Prompt, "Delete after cursor", Delete, N),
            (Global, "Quit", Char('q'), C.union(S)),
            (Local, "Show Turn wall", Char('1'), N),
            (Local, "Show Round wall", Char('2'), N),
            (Local, "Show Execution wall", Char('3'), N),
            (Local, "Show Context wall", Char('4'), N),
            (Local, "Open event file", Char('o'), N),
            (Local, "Pin / unpin Detail", Char('p'), N),
            (Local, "Toggle animation", Char('a'), N),
            (Local, "Toggle glyphs", Char('e'), N),
            (Local, "Cycle tile size", Char('t'), N),
            (Local, "Toggle stress mode", Char('s'), N),
            (Local, "Restart session", Char('r'), N),
            (Local, "Changes grid larger", Char('+'), N),
            (Local, "Changes grid smaller", Char('-'), N),
            (Local, "Toggle diff single view", Char('v'), N),
            (Local, "Toggle changes tree view", Char('g'), N),
            (Local, "Scroll up a page", PageUp, N),
            (Local, "Scroll down a page", PageDown, N),
            (Local, "Move down / Scroll down", Char('j'), N),
            (Local, "Move up / Scroll up", Char('k'), N),
            (Shared, "Top / Start of prompt", Home, N),
            (Shared, "End / End of prompt", End, N),
            (Shared, "Start of document", Home, C),
            (Shared, "End of document", End, C),
            (Shared, "Previous event / Cursor left", Left, N),
            (Shared, "Next event / Cursor right", Right, N),
            (Local, "Pan Context left", Left, KeyModifiers::SHIFT),
            (Local, "Pan Context right", Right, KeyModifiers::SHIFT),
        ]
        .into_iter()
        .map(|(scope, label, code, modifiers)| {
            let chord = Chord(code, modifiers);
            Binding {
                label,
                key: chord,
                original: chord,
                scope,
            }
        })
        .collect();
        Self {
            bindings,
            selected: 0,
            capturing: false,
            searching: false,
            query: String::new(),
            message: "",
        }
    }

    pub fn hint(&self, code: KeyCode, modifiers: KeyModifiers) -> String {
        let original = Chord(code, modifiers);
        self.bindings
            .iter()
            .find(|binding| binding.original == original)
            .expect("shortcut hint must reference a registered binding")
            .key
            .label()
    }

    pub fn is_bound(&self, key: KeyEvent) -> bool {
        let chord = Chord::from_key(key);
        self.bindings.iter().any(|binding| binding.key == chord)
    }

    pub fn is_quit(&self, key: KeyEvent) -> bool {
        let chord = Chord::from_key(key);
        self.bindings.iter().any(|binding| {
            binding.label == "Quit" && binding.scope == Scope::Global && binding.key == chord
        })
    }

    pub fn resolve(&self, key: KeyEvent, scope: Scope) -> Option<KeyEvent> {
        let chord = Chord::from_key(key);
        self.bindings
            .iter()
            .find(|binding| {
                binding.key == chord
                    && (binding.scope == scope
                        || binding.scope == Scope::Shared
                            && matches!(scope, Scope::Local | Scope::Prompt))
            })
            .map(|binding| KeyEvent::new(binding.original.0, binding.original.1))
    }

    pub fn matches(&self) -> Vec<usize> {
        let query = self.query.to_lowercase();
        self.bindings
            .iter()
            .enumerate()
            .filter_map(|(index, binding)| {
                let label = binding.label.to_lowercase();
                let chord = binding.key.label().to_lowercase();
                query
                    .split_whitespace()
                    .all(|word| label.contains(word) || chord.contains(word))
                    .then_some(index)
            })
            .collect()
    }

    pub fn edit(&mut self, key: KeyEvent) -> bool {
        if self.capturing {
            if key.code == KeyCode::Esc && key.modifiers.is_empty() {
                self.capturing = false;
                self.message = "";
            } else if !matches!(key.code, KeyCode::Modifier(_) | KeyCode::Null) {
                self.assign(Chord::from_key(key));
            }
            return true;
        }
        self.message = "";
        if self.searching {
            match key.code {
                KeyCode::Esc => {
                    self.query.clear();
                    self.searching = false;
                }
                KeyCode::Enter => self.searching = false,
                KeyCode::Backspace => {
                    self.query.pop();
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.query.push(c);
                }
                _ => {}
            }
            let matches = self.matches();
            if !matches.contains(&self.selected) {
                self.selected = matches.first().copied().unwrap_or_default();
            }
            return true;
        }
        match key.code {
            KeyCode::Esc => return false,
            KeyCode::Char('/') => self.searching = true,
            _ => {
                let matches = self.matches();
                if let Some(position) = matches.iter().position(|&index| index == self.selected) {
                    match key.code {
                        KeyCode::Up => self.selected = matches[position.saturating_sub(1)],
                        KeyCode::Down => {
                            self.selected = matches[(position + 1).min(matches.len() - 1)]
                        }
                        KeyCode::Enter => self.capturing = true,
                        KeyCode::Delete => self.assign(self.bindings[self.selected].original),
                        _ => {}
                    }
                }
            }
        }
        true
    }

    fn assign(&mut self, chord: Chord) {
        if self
            .bindings
            .iter()
            .enumerate()
            .any(|(i, binding)| i != self.selected && binding.key == chord)
        {
            self.message = "Already assigned. Choose another key.";
        } else {
            self.bindings[self.selected].key = chord;
            let matches = self.matches();
            if !matches.contains(&self.selected) {
                self.selected = matches.first().copied().unwrap_or_default();
            }
            self.capturing = false;
            self.message = "";
        }
    }
}
