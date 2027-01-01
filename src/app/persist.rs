//! Layout and appearance preference serialization and restoration.
//!
//! Loading validates the whole layout file before mutating window state and
//! never starts terminal processes: saved terminal slots reserve fresh
//! `ShellId`s and launch configurations in `pending_shells` for
//! `open_restored_terminals` to spawn after acceptance. Pane lines carry the
//! whole ordered tab strip in the existing `layout.conf` vocabulary, with
//! optional per-tab shell configuration in field 7; displaced terminal
//! resources stay in `Workspace` as detached entries rather than being dropped.

use super::*;

/// One tab slot as it is written to `layout.conf`.
///
/// A terminal tab has no identity of its own: it comes back as a fresh shell in the same position,
/// so every terminal shares one token and the strip order carries the rest.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TabSlot {
    Named(pane::Kind),
    /// A terminal tab and the shell it must run. `None` is the generic token written before shells
    /// were recorded, which keeps following whatever default shell the next launch has.
    Terminal(Option<std::path::PathBuf>),
    /// A persistent Notepad document by stable identity.
    Notepad(NoteId),
    /// An explicit empty pane with no active tab content.
    Empty,
}

impl TabSlot {
    /// What field 2 writes for this tab. A terminal's shell lives in the strip, not in this name.
    fn active_name(&self) -> String {
        match self {
            Self::Terminal(_) => TERMINAL_TOKEN.to_owned(),
            Self::Named(kind) => kind.config_name().expect("named tabs are serializable"),
            Self::Notepad(_) => "notepad".to_owned(),
            Self::Empty => "empty".to_owned(),
        }
    }

    fn token(&self) -> String {
        match self {
            Self::Terminal(None) => TERMINAL_TOKEN.to_owned(),
            Self::Terminal(Some(shell)) => format!(
                "{TERMINAL_TOKEN}{SHELL_SEPARATOR}{}",
                escape_shell(&shell.to_string_lossy())
            ),
            Self::Named(kind) => kind.config_name().expect("named tabs are serializable"),
            Self::Notepad(id) => format!("notepad@{}", id.as_str()),
            Self::Empty => "empty".to_owned(),
        }
    }

    fn parse(token: &str) -> Option<Self> {
        if let Some(encoded) = token
            .strip_prefix(TERMINAL_TOKEN)
            .and_then(|rest| rest.strip_prefix(SHELL_SEPARATOR))
        {
            let shell = unescape_shell(encoded)?;
            return (!shell.is_empty()).then(|| Self::Terminal(Some(shell.into())));
        }
        if token == TERMINAL_TOKEN {
            return Some(Self::Terminal(None));
        }
        if token == "empty" {
            return Some(Self::Empty);
        }
        if let Some(id) = token.strip_prefix("notepad@") {
            return NoteId::parse(id).map(Self::Notepad);
        }
        match pane::Kind::from_config(token)? {
            // Session tab indices start at one, so zero is a corrupt entry rather than a tab.
            pane::Kind::SessionTab(0) | pane::Kind::SessionTab(usize::MAX) => None,
            pane::Kind::Shell(_) => None,
            kind => Some(Self::Named(kind)),
        }
    }
}

/// Persistent per-terminal-tab configuration carried in field 7 of a pane line.
///
/// `group` names a sharing relationship inside one saved layout, never a runtime
/// `ShellId`. Tabs with the same group restore as one fresh shell; tabs with
/// different groups (or legacy terminal tabs with no group) remain independent.
/// `options` contains only non-secret launch configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ShellTabConfig {
    group: Option<u32>,
    shared: bool,
    options: crate::pty::ShellOptions,
}

fn escape_config(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '%' => out.push_str("%25"),
            '|' => out.push_str("%7C"),
            ',' => out.push_str("%2C"),
            ';' => out.push_str("%3B"),
            '=' => out.push_str("%3D"),
            '&' => out.push_str("%26"),
            ':' => out.push_str("%3A"),
            c if c.is_control() => {
                for byte in c.to_string().bytes() {
                    out.push_str(&format!("%{byte:02X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn unescape_config(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('%') {
        out.push_str(rest.get(..index)?);
        let code = u8::from_str_radix(rest.get(index + 1..index + 3)?, 16).ok()?;
        out.push(char::from(code));
        rest = rest.get(index + 3..)?;
    }
    out.push_str(rest);
    Some(out)
}

fn serialize_shell_configs(configs: &[Option<ShellTabConfig>]) -> String {
    let mut records = Vec::new();
    for (index, config) in configs.iter().enumerate() {
        let Some(config) = config else { continue };
        let mut fields = Vec::new();
        if let Some(group) = config.group {
            fields.push(format!("g={group}"));
        }
        fields.push(format!("s={}", if config.shared { 1 } else { 0 }));
        for arg in &config.options.args {
            fields.push(format!("a={}", escape_config(arg)));
        }
        if let Some(title) = &config.options.title {
            fields.push(format!("t={}", escape_config(title)));
        }
        if let Some(directory) = &config.options.working_directory {
            fields.push(format!("c={}", escape_config(&directory.to_string_lossy())));
        }
        records.push(format!("{index}:{}", fields.join("&")));
    }
    records.join(";")
}

fn parse_shell_configs(field: &str, slots: &[TabSlot]) -> Option<Vec<Option<ShellTabConfig>>> {
    let mut configs = vec![None; slots.len()];
    for record in field.split(';').filter(|record| !record.is_empty()) {
        let (index, body) = record.split_once(':')?;
        let index: usize = index.parse().ok()?;
        if index >= slots.len() || !matches!(slots[index], TabSlot::Terminal(_)) {
            return None;
        }
        if configs[index].is_some() {
            return None;
        }
        let mut config = ShellTabConfig::default();
        for pair in body.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=')?;
            match key {
                "g" => config.group = Some(value.parse().ok()?),
                "s" => {
                    config.shared = match value {
                        "0" => false,
                        "1" => true,
                        _ => return None,
                    }
                }
                "a" => config.options.args.push(unescape_config(value)?),
                "t" => config.options.title = Some(unescape_config(value)?),
                "c" => {
                    config.options.working_directory =
                        Some(std::path::PathBuf::from(unescape_config(value)?))
                }
                _ => {}
            }
        }
        configs[index] = Some(config);
    }
    Some(configs)
}

const TERMINAL_TOKEN: &str = "terminal";

/// Separates a terminal token from the shell it runs.
const SHELL_SEPARATOR: char = '@';

/// A pane line is `|`-separated and its strip is `,`-separated, so a shell path escapes those and
/// `%` itself. Windows paths keep their own backslashes and drive colon, neither being a separator.
pub(super) fn escape_shell(text: &str) -> String {
    text.replace('%', "%25")
        .replace(',', "%2C")
        .replace('|', "%7C")
}

fn unescape_shell(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('%') {
        out.push_str(rest.get(..index)?);
        let code = rest.get(index + 1..index + 3)?;
        out.push(match code {
            "25" => '%',
            "2C" | "2c" => ',',
            "7C" | "7c" => '|',
            _ => return None,
        });
        rest = rest.get(index + 3..)?;
    }
    out.push_str(rest);
    Some(out)
}

/// One validated pane line from a saved layout, still free of runtime IDs.
struct ParsedPane {
    slots: Vec<TabSlot>,
    active: usize,
    shell_configs: Vec<Option<ShellTabConfig>>,
    note_configs: Vec<Option<NoteTabConfig>>,
}

fn serialize_note_configs(configs: &[Option<NoteTabConfig>]) -> String {
    let mut records = Vec::new();
    for (index, config) in configs.iter().enumerate() {
        let Some(config) = config else { continue };
        let fields = [
            format!("t={}", escape_config(&config.title)),
            format!("c={}", config.cursor),
            format!("s={}", config.scroll),
        ];
        records.push(format!("{index}:{}", fields.join("&")));
    }
    records.join(";")
}

fn parse_note_configs(field: &str, slots: &[TabSlot]) -> Option<Vec<Option<NoteTabConfig>>> {
    let mut configs = vec![None; slots.len()];
    for record in field.split(';').filter(|record| !record.is_empty()) {
        let (index, body) = record.split_once(':')?;
        let index: usize = index.parse().ok()?;
        if index >= slots.len() || !matches!(slots[index], TabSlot::Notepad(_)) {
            return None;
        }
        if configs[index].is_some() {
            return None;
        }
        let mut config = NoteTabConfig::default();
        for pair in body.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=')?;
            match key {
                "t" => config.title = unescape_config(value)?,
                "c" => config.cursor = value.parse().ok()?,
                "s" => config.scroll = value.parse().ok()?,
                _ => {}
            }
        }
        configs[index] = Some(config);
    }
    Some(configs)
}

/// Reads one pane line, preferring the full tab strip and falling back to the original fields.
///
/// The fallback is deliberate: a corrupt or hand-edited strip costs the pane its tab order, not the
/// whole workspace.
fn parse_pane_tabs(fields: &[&str]) -> Option<ParsedPane> {
    let extra = fields[2]
        .split(',')
        .filter(|field| !field.is_empty())
        .map(str::parse)
        .collect::<Result<Vec<usize>, _>>()
        .ok()?;
    if extra.iter().any(|&tab| tab == 0 || tab == usize::MAX)
        || extra.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return None;
    }
    let hidden = fields[3]
        .split(',')
        .filter(|field| !field.is_empty())
        .map(pane::Kind::from_config)
        .collect::<Option<Vec<_>>>()?;
    if hidden.iter().any(|kind| {
        !matches!(
            kind,
            pane::Kind::Wall | pane::Kind::Detail | pane::Kind::Answer | pane::Kind::System
        )
    }) {
        return None;
    }
    if let (Some(strip), Some(index)) = (fields.get(4), fields.get(5)) {
        if let Some(mut tabs) = parse_tab_strip(strip, index, fields[1], &extra, &hidden) {
            if let Some(config) = fields.get(6) {
                tabs.shell_configs = parse_shell_configs(config, &tabs.slots)?;
            }
            if let Some(config) = fields.get(7) {
                tabs.note_configs = parse_note_configs(config, &tabs.slots)?;
            }
            return Some(tabs);
        }
    }
    let active = pane::Kind::from_config(fields[1])?;
    if matches!(active, pane::Kind::SessionTab(tab) if !extra.contains(&tab))
        || hidden.contains(&active)
    {
        return None;
    }
    // The four original fields describe the open tabs; reconstruct their canonical
    // order so the explicit strip says exactly what open_tabs used to derive.
    let mut slots = Vec::new();
    let kind = pane::Kind::Wall;
    if !hidden.contains(&kind) {
        slots.push(TabSlot::Named(kind));
    }
    for tab in &extra {
        slots.push(TabSlot::Named(pane::Kind::SessionTab(*tab)));
    }
    for kind in [pane::Kind::Detail, pane::Kind::Answer, pane::Kind::System] {
        if !hidden.contains(&kind) {
            slots.push(TabSlot::Named(kind));
        }
    }
    let active = slots
        .iter()
        .position(|slot| matches!(slot, TabSlot::Named(kind) if *kind == active))?;
    let shell_configs = vec![None; slots.len()];
    let note_configs = vec![None; slots.len()];
    Some(ParsedPane {
        slots,
        active,
        shell_configs,
        note_configs,
    })
}

/// Reads the tab strip field and its active position, rejecting any disagreement with fields 2-4.
fn parse_tab_strip(
    strip: &str,
    index: &str,
    active_name: &str,
    extra: &[usize],
    hidden: &[pane::Kind],
) -> Option<ParsedPane> {
    let index: usize = index.parse().ok()?;
    let mut slots = Vec::new();
    for token in strip.split(',') {
        let slot = TabSlot::parse(token)?;
        // Any number of terminals may appear; every other tab exists at most once per pane.
        if !matches!(slot, TabSlot::Terminal(_)) && slots.contains(&slot) {
            return None;
        }
        slots.push(slot);
    }
    if slots.is_empty() || index >= slots.len() {
        return None;
    }
    if slots.contains(&TabSlot::Empty) {
        if slots != [TabSlot::Empty] || index != 0 || active_name != "empty" || !extra.is_empty() {
            return None;
        }
        let mut declared = hidden.to_vec();
        let mut closed = [
            pane::Kind::Wall,
            pane::Kind::Detail,
            pane::Kind::Answer,
            pane::Kind::System,
        ]
        .into_iter()
        .collect::<Vec<_>>();
        closed.sort_by_key(|kind| kind.config_name());
        declared.sort_by_key(|kind| kind.config_name());
        let shell_configs = vec![None; slots.len()];
        let note_configs = vec![None; slots.len()];
        return (closed == declared).then_some(ParsedPane {
            slots,
            active: 0,
            shell_configs,
            note_configs,
        });
    }
    match (&slots[index], pane::Kind::from_config(active_name)) {
        (TabSlot::Terminal(_), None) if active_name == TERMINAL_TOKEN => {}
        (TabSlot::Named(kind), Some(named)) if *kind == named => {}
        (TabSlot::Notepad(_), _) if active_name == "notepad" => {}
        _ => return None,
    }
    let session = slots
        .iter()
        .filter_map(|slot| match slot {
            TabSlot::Named(pane::Kind::SessionTab(tab)) => Some(*tab),
            _ => None,
        })
        .collect::<Vec<_>>();
    if session != extra {
        return None;
    }
    let mut closed = [
        pane::Kind::Wall,
        pane::Kind::Detail,
        pane::Kind::Answer,
        pane::Kind::System,
    ]
    .into_iter()
    .filter(|kind| !slots.contains(&TabSlot::Named(*kind)))
    .collect::<Vec<_>>();
    let mut declared = hidden.to_vec();
    closed.sort_by_key(|kind| kind.config_name());
    declared.sort_by_key(|kind| kind.config_name());
    if closed != declared {
        return None;
    }
    let shell_configs = vec![None; slots.len()];
    let note_configs = vec![None; slots.len()];
    Some(ParsedPane {
        slots,
        active: index,
        shell_configs,
        note_configs,
    })
}

impl App {
    pub fn layout_preferences(&self) -> String {
        let mut output = self.current_layout_preferences();
        for (name, saved) in &self.layout_presets {
            output.push_str(&format!("\n[preset {name}]\n{saved}"));
        }
        output
    }

    /// The persisted layout: the tree and focus, then one line per pane.
    ///
    /// A pane line carries its whole tab strip, so duplicate tabs, terminals and the active tab all
    /// survive a relaunch. Fields 2-4 keep the original meaning (active tab, extra Session tabs,
    /// closed default tabs) so older files still read exactly as they did; fields 5-6 add the strip
    /// and the active position, which the older three cannot express once a pane owns terminals.
    /// Field 7 adds per-terminal persistent configuration (sharing group, arguments, optional tab
    /// name, configured launch directory), never runtime process identities.
    pub(super) fn current_layout_preferences(&self) -> String {
        self.serialize_layout_body().0
    }

    /// Serialize the current layout body and report the existing runtime shell
    /// bound to each layout-local group id. The body is the same persisted
    /// vocabulary; the binding is runtime-only and never written to disk.
    fn serialize_layout_body(&self) -> (String, std::collections::HashMap<u32, ParkedShell>) {
        use std::fmt::Write;

        let mut output = self.win.layout.preferences();
        output.push('\n');
        let mut shell_groups: std::collections::HashMap<ShellId, u32> =
            std::collections::HashMap::new();
        let mut shell_placements: std::collections::HashMap<ShellId, usize> =
            std::collections::HashMap::new();
        let mut next_group = 0u32;
        for pane in self.win.layout.panes(ratatui::layout::Rect::default()) {
            let id = pane.id;
            let (slots, index, configs, note_configs) = self.serialized_strip(
                id,
                &mut shell_groups,
                &mut next_group,
                &mut shell_placements,
            );
            let extra = slots
                .iter()
                .filter_map(|slot| match slot {
                    TabSlot::Named(pane::Kind::SessionTab(tab)) => Some(tab.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(",");
            let hidden = [
                pane::Kind::Wall,
                pane::Kind::Detail,
                pane::Kind::Answer,
                pane::Kind::System,
            ]
            .into_iter()
            .filter(|kind| !slots.contains(&TabSlot::Named(*kind)))
            .filter_map(pane::Kind::config_name)
            .filter(|name| name != &slots[index].active_name())
            .collect::<Vec<_>>()
            .join(",");
            let tabs = slots
                .iter()
                .map(|slot| slot.token())
                .collect::<Vec<_>>()
                .join(",");
            let active = slots[index].active_name();
            let config = serialize_shell_configs(&configs);
            let note_config = serialize_note_configs(&note_configs);
            if note_config.is_empty() {
                if config.is_empty() {
                    writeln!(output, "{id}|{active}|{extra}|{hidden}|{tabs}|{index}").unwrap();
                } else {
                    writeln!(
                        output,
                        "{id}|{active}|{extra}|{hidden}|{tabs}|{index}|{config}"
                    )
                    .unwrap();
                }
            } else {
                writeln!(
                    output,
                    "{id}|{active}|{extra}|{hidden}|{tabs}|{index}|{config}|{note_config}"
                )
                .unwrap();
            }
        }
        let shells = shell_groups
            .into_iter()
            .map(|(shell, group)| {
                (
                    group,
                    ParkedShell {
                        shell,
                        placements: shell_placements.get(&shell).copied().unwrap_or(0),
                    },
                )
            })
            .collect();
        (output, shells)
    }

    /// Every persisted tab of a pane in strip order, with the position of the
    /// pane's active tab and the persistent configuration for each terminal slot.
    ///
    /// Both pane-owned and explicitly shared terminal tabs are persisted. Shared
    /// tabs with the same runtime shell receive one layout-local group id, so
    /// restoration creates one fresh shell and places it in every saved pane
    /// tab. A pane in a degenerate state without a written tab still names an
    /// explicit empty pane.
    fn serialized_strip(
        &self,
        id: crate::bsp::PaneId,
        shell_groups: &mut std::collections::HashMap<ShellId, u32>,
        next_group: &mut u32,
        shell_placements: &mut std::collections::HashMap<ShellId, usize>,
    ) -> (
        Vec<TabSlot>,
        usize,
        Vec<Option<ShellTabConfig>>,
        Vec<Option<NoteTabConfig>>,
    ) {
        let mut slots = Vec::new();
        let mut configs = Vec::new();
        let mut note_configs = Vec::new();
        let active = self
            .win
            .tab_strip(id)
            .and_then(TabStrip::active_tab)
            .map(Tab::id);
        let mut active_index = None;
        if let Some(strip) = self.win.tab_strip(id) {
            for tab in strip.tabs() {
                let mut note_config = None;
                let (slot, config) = match tab.kind() {
                    TabKind::Session(_) if tab.session_slot() == 0 => {
                        (Some(TabSlot::Named(pane::Kind::Wall)), None)
                    }
                    TabKind::Session(_) => (
                        Some(TabSlot::Named(pane::Kind::SessionTab(tab.session_slot()))),
                        None,
                    ),
                    TabKind::Detail => (Some(TabSlot::Named(pane::Kind::Detail)), None),
                    TabKind::Answer => (Some(TabSlot::Named(pane::Kind::Answer)), None),
                    TabKind::System => (Some(TabSlot::Named(pane::Kind::System)), None),
                    TabKind::Changes => (Some(TabSlot::Named(pane::Kind::Changes)), None),
                    TabKind::Notepad => match self.win.notepads.get(&tab.id()) {
                        Some(doc) => match doc.note_id() {
                            Some(id) => {
                                note_config = Some(NoteTabConfig {
                                    title: doc.document().title.clone(),
                                    cursor: doc.cursor(),
                                    scroll: doc.scroll(),
                                });
                                (Some(TabSlot::Notepad(id.clone())), None)
                            }
                            None => (None, None),
                        },
                        None => (None, None),
                    },
                    TabKind::Shell(shell) => {
                        let known = self.ws.shells.contains_key(&shell)
                            || self.ws.missing_shells.contains_key(&shell)
                            || self.win.pending_shells.contains_key(&shell);
                        if known {
                            let group = *shell_groups.entry(shell).or_insert_with(|| {
                                let group = *next_group;
                                *next_group += 1;
                                group
                            });
                            *shell_placements.entry(shell).or_default() += 1;
                            let config = ShellTabConfig {
                                group: Some(group),
                                shared: self.ws.is_shared(shell),
                                options: self.terminal_options(shell),
                            };
                            (
                                Some(TabSlot::Terminal(self.terminal_shell(shell))),
                                Some(config),
                            )
                        } else {
                            (None, None)
                        }
                    }
                };
                if let Some(slot) = slot {
                    if Some(tab.id()) == active {
                        active_index = Some(slots.len());
                    }
                    slots.push(slot);
                    configs.push(config);
                    note_configs.push(note_config);
                }
            }
        }
        if slots.is_empty() {
            // An empty pane has its own explicit persisted state, never a fake tab.
            slots.push(TabSlot::Empty);
            configs.push(None);
            note_configs.push(None);
            active_index = Some(0);
        }
        let index = active_index.unwrap_or(0).min(slots.len() - 1);
        (slots, index, configs, note_configs)
    }

    /// Snapshot the active layout body together with its live shell bindings.
    /// Calling this never mutates workspace resources or window presentation.
    fn parked_snapshot(&self) -> ParkedLayout {
        let (body, shells) = self.serialize_layout_body();
        ParkedLayout {
            body,
            shells,
            excluded_groups: std::collections::BTreeSet::new(),
        }
    }

    /// The current layout as it will be preserved when switching away. Besides
    /// the active layout identity, identical saved preset bodies are parked
    /// too, so a preset created from the current live layout can be revisited
    /// without recreating its shells (including presets saved while in a
    /// built-in layout).
    fn parking_entries_before_switch(&self, target: &LayoutKey) -> Vec<(LayoutKey, ParkedLayout)> {
        let snapshot = self.parked_snapshot();
        let mut keys = Vec::new();
        if let Some(active) = &self.win.active_layout {
            if active != target {
                keys.push(active.clone());
            }
        }
        for (name, saved) in &self.layout_presets {
            if saved == &snapshot.body {
                let key = LayoutKey::Preset(name.clone());
                if &key != target && !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        keys.into_iter()
            .map(|key| (key, snapshot.clone()))
            .collect()
    }

    fn finish_layout_switch(&mut self, target: LayoutKey, parked: Vec<(LayoutKey, ParkedLayout)>) {
        if let Some(target_layout) = self.win.inactive_layouts.get(&target).cloned() {
            self.win
                .inactive_layouts
                .retain(|key, layout| key == &target || layout != &target_layout);
        }
        self.win.inactive_layouts.remove(&target);
        for (key, layout) in parked {
            if key != target {
                self.win.inactive_layouts.insert(key, layout);
            }
        }
        self.win.active_layout = Some(target);
    }

    /// Drop preserved layouts whose named preset no longer exists. Their
    /// terminal resources are not terminated; losing the last placement makes
    /// them genuinely detached again.
    fn prune_orphaned_parked_presets(&mut self) {
        let names: Vec<String> = self
            .layout_presets
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        self.win.inactive_layouts.retain(|key, _| match key {
            LayoutKey::BuiltIn(_) => true,
            LayoutKey::Preset(name) => names.iter().any(|existing| existing == name),
        });
    }

    /// Keep the current live presentation and give it the selected layout
    /// identity when the saved body already matches it.
    fn adopt_current_layout(&mut self, target: LayoutKey) {
        let parked = self.parking_entries_before_switch(&target);
        self.finish_layout_switch(target, parked);
    }

    fn current_layout_body_matches(&self, saved: &str) -> bool {
        self.current_layout_preferences() == saved.replace("\r\n", "\n")
    }

    /// Restores a saved layout. `None` means the whole file was rejected and nothing changed.
    pub fn restore_layout(&mut self, saved: &str) -> Option<()> {
        self.restore_layout_inner(saved, &NoteDiscardSet::new(), None)
    }

    pub(crate) fn restore_layout_inner(
        &mut self,
        saved: &str,
        discarded: &NoteDiscardSet,
        context: Option<LayoutRestoreContext>,
    ) -> Option<()> {
        let normalized = saved.replace("\r\n", "\n");
        let continuation_saved = normalized.clone();
        let layout_target = context
            .as_ref()
            .and_then(|context| context.layout_target.clone());
        let saved = normalized.as_str();
        let mut sections = saved.split("\n[preset ");
        let saved = sections.next()?;
        let mut presets = Vec::new();
        for section in sections {
            let (name, body) = section.split_once("]\n")?;
            if name.trim().is_empty() || name.contains(['[', ']', '\r', '\n']) {
                return None;
            }
            let mut validation =
                App::workspace(self.snapshot().map(|_| crate::session::Session::default()));
            validation.restore_layout(body)?;
            if presets.iter().any(|(existing, _)| existing == name) {
                return None;
            }
            presets.push((name.to_owned(), body.to_owned()));
        }
        let (tree, tabs) = saved
            .split_once("\n\n")
            .or_else(|| saved.split_once("\r\n\r\n"))?;
        let layout = crate::bsp::Layout::from_preferences(tree)?;
        let panes = layout.panes(ratatui::layout::Rect::default());
        let mut parsed: std::collections::HashMap<crate::bsp::PaneId, ParsedPane> =
            std::collections::HashMap::new();
        for line in tabs.lines() {
            let fields: Vec<&str> = line.split('|').collect();
            // Four fields is the original format; six adds the tab strip and its
            // active position; seven adds per-terminal persistent configuration;
            // eight adds per-Notepad tab configuration.
            if !matches!(fields.len(), 4 | 6 | 7 | 8) {
                return None;
            }
            let id: crate::bsp::PaneId = fields[0].parse().ok()?;
            if !panes.iter().any(|pane| pane.id == id) {
                return None;
            }
            let parsed_pane = parse_pane_tabs(&fields)?;
            if parsed.insert(id, parsed_pane).is_some() {
                return None;
            }
        }
        if parsed.len() != panes.len() {
            return None;
        }
        // A note has one authoritative editable view; reject a layout that
        // tries to open the same persistent document twice.
        let mut note_ids = std::collections::HashSet::new();
        for pane in parsed.values() {
            for slot in &pane.slots {
                if let TabSlot::Notepad(id) = slot {
                    if !note_ids.insert(id.clone()) {
                        return None;
                    }
                }
            }
        }
        match self.flush_all_notes_checked_with(discarded) {
            Ok(()) => {}
            Err((tab, NoteSaveError::Conflict { kind, disk, .. })) => {
                let continuation = NoteConflictContinuation::new(
                    NoteConflictAction::ApplyLayout {
                        saved: continuation_saved,
                        presets: context
                            .as_ref()
                            .and_then(|context| context.presets_after.clone()),
                        open_terminals: context
                            .as_ref()
                            .is_some_and(|context| context.open_terminals),
                        layout_target: layout_target.clone(),
                    },
                    discarded,
                );
                self.open_note_conflict(tab, kind, disk, Some(continuation));
                return None;
            }
            Err((_, error)) => {
                self.feedback = Some(format!("Cannot replace layout · {}", error.message()));
                return None;
            }
        }
        // When returning to a preserved layout, its terminal groups resolve to
        // the same live/failed resources instead of reserving fresh shells.
        // Groups whose resource was explicitly terminated while hidden are
        // skipped rather than resurrected.
        let (reuse_shells, excluded_groups) = layout_target
            .as_ref()
            .and_then(|key| self.win.inactive_layouts.get(key))
            .map(|parked| (parked.shells.clone(), parked.excluded_groups.clone()))
            .unwrap_or_default();
        let parked_before = layout_target
            .as_ref()
            .map(|target| self.parking_entries_before_switch(target));
        // Shared shells that already exist survive layout replacement. When a
        // saved shared group matches one of them exactly, reuse that live shell
        // instead of spawning a duplicate; otherwise restore it as one fresh
        // shared shell below.
        let existing_shared: Vec<ShellId> = self.ws.shared_shells().collect();
        let mut reusable_shared = existing_shared.clone();
        self.replace_layout(layout);
        self.layout_presets = presets;
        // Build every strip only after the whole file validated. Session tabs allocate
        // fresh views bound to the session they inspect; terminal slots reserve fresh
        // ShellIds and a pending executable without starting any process.
        let session = self.ws.default_id();
        let mut restored_groups: std::collections::HashMap<u32, ShellId> =
            std::collections::HashMap::new();
        let mut pane_ids: Vec<crate::bsp::PaneId> = panes.iter().map(|pane| pane.id).collect();
        pane_ids.sort_unstable();
        for id in pane_ids {
            let parsed_pane = parsed.remove(&id)?;
            let ParsedPane {
                slots,
                active: active_index,
                shell_configs,
                note_configs,
            } = parsed_pane;
            let mut strip = TabStrip::new();
            if slots == [TabSlot::Empty] {
                self.win.tabs.insert(id, strip);
                continue;
            }
            let mut tab_ids: Vec<Option<TabId>> = vec![None; slots.len()];
            for (slot_index, slot) in slots.into_iter().enumerate() {
                let tab = match slot {
                    TabSlot::Empty => continue,
                    TabSlot::Named(kind) => match kind {
                        pane::Kind::Wall => {
                            let view = self.allocate_session_view_with(session, true);
                            let tab_id = self.win.allocate_tab_id();
                            Tab::session(tab_id, view, 0)
                        }
                        pane::Kind::SessionTab(tab) => {
                            let view = self.allocate_session_view(session);
                            let tab_id = self.win.allocate_tab_id();
                            Tab::session(tab_id, view, tab)
                        }
                        pane::Kind::Detail => {
                            let tab_id = self.win.allocate_tab_id();
                            Tab::new(tab_id, TabKind::Detail)
                        }
                        pane::Kind::Answer => {
                            let tab_id = self.win.allocate_tab_id();
                            Tab::new(tab_id, TabKind::Answer)
                        }
                        pane::Kind::System => {
                            let tab_id = self.win.allocate_tab_id();
                            Tab::new(tab_id, TabKind::System)
                        }
                        pane::Kind::Changes => {
                            let tab_id = self.win.allocate_tab_id();
                            Tab::new(tab_id, TabKind::Changes)
                        }
                        pane::Kind::Shell(_) | pane::Kind::Empty | pane::Kind::Notepad => continue,
                    },
                    TabSlot::Notepad(id) => {
                        let config = note_configs
                            .get(slot_index)
                            .and_then(Clone::clone)
                            .unwrap_or_default();
                        let loaded = notes::load_note(self.notes_directory.as_deref(), &id);
                        let title = if config.title.is_empty() {
                            loaded.title.clone().unwrap_or_else(|| "Notepad".to_owned())
                        } else {
                            config.title.clone()
                        };
                        let mut doc = NotepadDoc::from_loaded(id, title, loaded);
                        doc.set_presentation(config.cursor, config.scroll);
                        let tab_id = self.win.allocate_tab_id();
                        self.win.notepads.insert(tab_id, doc);
                        Tab::new(tab_id, TabKind::Notepad)
                    }
                    TabSlot::Terminal(path) => {
                        let mut config = shell_configs
                            .get(slot_index)
                            .and_then(Clone::clone)
                            .unwrap_or_default();
                        if config
                            .group
                            .is_some_and(|group| excluded_groups.contains(&group))
                        {
                            continue;
                        }
                        let shell = if let Some(group) = config.group {
                            if let Some(&shell) = restored_groups.get(&group) {
                                shell
                            } else if let Some(shell) = reuse_shells
                                .get(&group)
                                .map(|placed| placed.shell)
                                .filter(|&shell| {
                                    self.ws.shells.contains_key(&shell)
                                        || self.ws.missing_shells.contains_key(&shell)
                                })
                            {
                                if config.shared {
                                    self.ws.mark_shared_shell(shell);
                                }
                                restored_groups.insert(group, shell);
                                shell
                            } else if config.shared {
                                let target = path.clone().unwrap_or_else(crate::shell::executable);
                                let reusable = reusable_shared.iter().position(|&shell| {
                                    self.terminal_shell(shell) == Some(target.clone())
                                        && self.terminal_options(shell) == config.options
                                });
                                let shell = if let Some(position) = reusable {
                                    reusable_shared.remove(position)
                                } else {
                                    self.assign_pending_shell_name(
                                        &mut config.options,
                                        path.as_deref(),
                                    );
                                    let shell = self.reserve_shell_id();
                                    self.ws.mark_shared_shell(shell);
                                    self.win
                                        .pending_shells
                                        .insert(shell, PendingShell::new(path, config.options));
                                    shell
                                };
                                restored_groups.insert(group, shell);
                                shell
                            } else {
                                self.assign_pending_shell_name(
                                    &mut config.options,
                                    path.as_deref(),
                                );
                                let shell = self.reserve_shell_id();
                                self.win
                                    .pending_shells
                                    .insert(shell, PendingShell::new(path, config.options));
                                restored_groups.insert(group, shell);
                                shell
                            }
                        } else {
                            // Legacy terminal slots have no group: every slot is
                            // its own independent pane-owned shell.
                            self.assign_pending_shell_name(&mut config.options, path.as_deref());
                            let shell = self.reserve_shell_id();
                            self.win
                                .pending_shells
                                .insert(shell, PendingShell::new(path, config.options));
                            shell
                        };
                        let tab_id = self.win.allocate_tab_id();
                        Tab::new(tab_id, TabKind::Shell(shell))
                    }
                };
                tab_ids[slot_index] = Some(tab.id());
                strip.push(tab);
            }
            let active_original = active_index.min(tab_ids.len().saturating_sub(1));
            let active = tab_ids
                .get(active_original)
                .copied()
                .flatten()
                .or_else(|| {
                    tab_ids
                        .iter()
                        .skip(active_original)
                        .flatten()
                        .next()
                        .copied()
                })
                .or_else(|| {
                    tab_ids
                        .iter()
                        .take(active_original)
                        .rev()
                        .flatten()
                        .next()
                        .copied()
                });
            if let Some(active) = active {
                strip.activate(active);
            }
            self.win.tabs.insert(id, strip);
        }
        // Shared shells that survived this layout replacement stay displayed in
        // every pane; add an explicit tab for them wherever the new strips do
        // not already name it. Shared groups restored from the saved layout
        // already placed their own exact tabs above.
        let shared = existing_shared;
        if !shared.is_empty() {
            let mut panes: Vec<crate::bsp::PaneId> = self.win.tabs.keys().copied().collect();
            panes.sort_unstable();
            for pane in panes {
                for &shell in &shared {
                    if self.win.tab_strip(pane).is_some_and(|strip| {
                        strip
                            .tabs()
                            .iter()
                            .any(|tab| tab.kind() == TabKind::Shell(shell))
                    }) {
                        continue;
                    }
                    let tab_id = self.win.allocate_tab_id();
                    if let Some(strip) = self.win.tab_strip_mut(pane) {
                        super::tabs::insert_tab_canonical(
                            strip,
                            Tab::new(tab_id, TabKind::Shell(shell)),
                        );
                    }
                }
            }
        }
        // Restored Session tabs already carry fresh views; a mode is not part of a
        // layout file.
        self.sync_session_views();
        if let Some(context) = context {
            if let Some(presets) = context.presets_after {
                self.layout_presets = presets;
            }
            if context.open_terminals {
                self.open_restored_terminals();
            }
        }
        self.prune_orphaned_parked_presets();
        match layout_target {
            Some(target) => self.finish_layout_switch(target, parked_before.unwrap_or_default()),
            None => {
                // A direct/startup restore replaces the whole layout history: previously
                // hidden resources are no longer placed and become detached recoverable
                // terminals, exactly like displaced active terminals did before.
                self.win.inactive_layouts.clear();
                self.win.active_layout = None;
            }
        }
        Some(())
    }

    fn replace_layout(&mut self, layout: crate::bsp::Layout) {
        // A replacement creates new panes, even when their numeric IDs match the old ones.
        // Explicitly shared shells remain available and their tabs are re-added below;
        // displaced pane-owned terminals stay in Workspace as detached resources.
        // Applying a preset replaces inspection views and Detail pins, but workspace
        // sessions and terminal resources survive.
        self.win.layout = layout;
        self.win.tabs.clear();
        self.win.details.clear();
        self.win.answers.clear();
        self.win.notepads.clear();
        self.win.empty_notepads.clear();
        self.note_menu = None;
        self.note_rename = None;
        self.shell_rename = None;
        // Reservations belong to the replaced strips; an accepted restore repopulates
        // this for its own fresh shells after this call.
        self.win.pending_shells.clear();
        // Session views belong to the replaced layout's tabs, so none of them outlives it.
        for id in self.win.views.ids().collect::<Vec<_>>() {
            self.win.views.remove(id);
        }
        self.win.session_focus = None;
        // Terminal resources and failed-start entries are not dropped here:
        // without a strip placement they are detached and recoverable.
        self.invalidate_pane_geometry();
    }

    pub fn layout_labels(&self) -> Vec<String> {
        ["Single", "Columns", "Rows", "Workspace"]
            .into_iter()
            .map(str::to_owned)
            .chain(self.layout_presets.iter().map(|(name, _)| name.clone()))
            .chain(std::iter::once("Save current as…".to_owned()))
            .collect()
    }

    pub(super) fn choose_layout(&mut self, index: usize) {
        self.choose_layout_with(index, &NoteDiscardSet::new());
    }

    pub(super) fn choose_layout_with(&mut self, index: usize, discarded: &NoteDiscardSet) {
        self.layout_menu = None;
        self.prune_orphaned_parked_presets();
        if index == 4 + self.layout_presets.len() {
            self.layout_name = Some(CustomShell::default());
            return;
        }
        if index >= 4 {
            let Some((name, saved)) = self.layout_presets.get(index - 4).cloned() else {
                return;
            };
            let target = LayoutKey::Preset(name);
            if self.win.active_layout.as_ref() == Some(&target) {
                return;
            }
            let presets = self.layout_presets.clone();
            if let Some(parked) = self
                .win
                .inactive_layouts
                .get(&target)
                .map(|p| p.body.clone())
            {
                let context = LayoutRestoreContext {
                    presets_after: Some(presets),
                    open_terminals: true,
                    layout_target: Some(target),
                };
                let _ = self.restore_layout_inner(&parked, discarded, Some(context));
            } else if self.current_layout_body_matches(&saved) {
                self.adopt_current_layout(target);
            } else {
                let context = LayoutRestoreContext {
                    presets_after: Some(presets),
                    open_terminals: true,
                    layout_target: Some(target),
                };
                let _ = self.restore_layout_inner(&saved, discarded, Some(context));
            }
        } else {
            let target = LayoutKey::BuiltIn(index);
            if self.win.active_layout.as_ref() == Some(&target) {
                return;
            }
            if let Some(parked) = self
                .win
                .inactive_layouts
                .get(&target)
                .map(|p| p.body.clone())
            {
                let presets = self.layout_presets.clone();
                let context = LayoutRestoreContext {
                    presets_after: Some(presets),
                    open_terminals: true,
                    layout_target: Some(target),
                };
                let _ = self.restore_layout_inner(&parked, discarded, Some(context));
                return;
            }
            match self.flush_all_notes_checked_with(discarded) {
                Ok(()) => self.apply_built_in_layout(index),
                Err((tab, NoteSaveError::Conflict { kind, disk, .. })) => {
                    self.open_note_conflict(
                        tab,
                        kind,
                        disk,
                        Some(NoteConflictContinuation::new(
                            NoteConflictAction::BuiltInLayout(index),
                            discarded,
                        )),
                    );
                }
                Err((_, error)) => {
                    self.feedback = Some(format!("Cannot replace layout · {}", error.message()));
                }
            }
        }
    }

    pub(crate) fn apply_built_in_layout(&mut self, index: usize) {
        self.prune_orphaned_parked_presets();
        let target = LayoutKey::BuiltIn(index);
        let parked = self.parking_entries_before_switch(&target);
        self.replace_layout(crate::bsp::Layout::new(0));
        self.install_initial_strip();
        match index {
            1 | 2 => {
                let dir = if index == 1 {
                    crate::bsp::Dir::Horizontal
                } else {
                    crate::bsp::Dir::Vertical
                };
                if let Some(id) = self.win.layout.split(0, dir, 0.5) {
                    self.set_kind_in(id, pane::Kind::Detail);
                }
                self.win.layout.set_focus(0);
            }
            3 => self.open_prompt_workspace(),
            _ => {}
        }
        self.sync_session_views();
        self.finish_layout_switch(target, parked);
    }

    pub fn appearance_preferences(&self) -> String {
        use std::fmt::Write as _;

        let colors = &self.session_colors;
        // Brick sizes are saved for the workspace, so they come from the view the user
        // was last working in; restoring them seeds every view.
        let execution = self.default_view_id().map_or(Size::default(), |id| {
            self.win.views.get(id).state(WallMode::Round).size
        });
        let context = self.default_view_id().map_or(Size::default(), |id| {
            self.win.views.get(id).state(WallMode::Context).size
        });
        let mut output = format!(
            "top={}\nbottom={}\ntimeline={}\nhints={}\ntheme={}\nweight={}\nborder_style={}\nbackground={}\ninput={}\noutput={}\nrequest={}\nanswer={}\nselection={}\nexecution_size={}\ncontext_size={}\ncolor_profile={:?}\nduration_thresholds_ms={:?}\nmonitor_gev={}\nmonitor_codex={}\nrecord_input={}\nrecord_output={}\n",
            self.show_top_bar, self.show_bottom_bar, self.show_timeline, self.show_shortcut_hints,
            self.theme.label(), self.brick_weight.label(), self.border_style.label(),
            colors.background.label(), colors.input.label(), colors.output.label(),
            colors.request.label(), colors.answer.label(), colors.selection.label(),
            execution.label(), context.label(), colors.profile, colors.thresholds.0,
            self.monitor_gev, self.monitor_codex,
            self.record_terminal_input, self.record_terminal_output,
        );
        if let Some(value) = self
            .border_focused_color
            .and_then(crate::appearance::format_hex_color)
        {
            let _ = writeln!(output, "border_focused_color={value}");
        }
        if let Some(value) = self
            .border_unfocused_color
            .and_then(crate::appearance::format_hex_color)
        {
            let _ = writeln!(output, "border_unfocused_color={value}");
        }
        self.detail_settings.append_preferences(&mut output);
        self.notepad_settings.append_preferences(&mut output);
        let _ = writeln!(output, "changes_grid={}", self.changes.grid_level);
        let _ = writeln!(output, "changes_diff_single={}", self.changes.diff_single);
        let _ = writeln!(output, "changes_tree={}", self.changes.tree_mode);
        let _ = writeln!(
            output,
            "editor_mode={}",
            match self.editor_mode {
                EditorMode::Default => "default",
                EditorMode::Custom => "custom",
            }
        );
        // Rest of the line verbatim: paths may contain spaces and '='.
        let _ = writeln!(output, "editor_path={}", self.editor_path);
        output
    }

    pub fn restore_appearance(&mut self, saved: &str) {
        use crate::appearance::{BrickWeight, ColorChoice, Theme};

        let colors = &mut self.session_colors;
        for (key, value) in saved.lines().filter_map(|line| line.split_once('=')) {
            if self.detail_settings.restore_line(key, value) {
                continue;
            }
            if self.notepad_settings.restore_line(key, value) {
                continue;
            }
            let (choice, palette) = match key.trim() {
                "color_profile" => {
                    colors.profile = match value.trim() {
                        "Duration" => crate::appearance::ColorProfile::Duration,
                        _ => crate::appearance::ColorProfile::Rounds,
                    };
                    continue;
                }
                "duration_thresholds_ms" => {
                    colors.thresholds =
                        crate::appearance::Thresholds::parse(value).unwrap_or_default();
                    continue;
                }
                "execution_size" | "round_size" | "context_size" => {
                    if let Some(size) = Size::ALL.into_iter().find(|s| s.label() == value) {
                        let mode = if key == "context_size" {
                            WallMode::Context
                        } else {
                            WallMode::Round
                        };
                        // A saved size seeds every view: appearance is workspace-wide.
                        for id in self.win.views.ids().collect::<Vec<_>>() {
                            self.win.views.get_mut(id).state_mut(mode).size = size;
                        }
                    }
                    continue;
                }
                "top" => {
                    self.show_top_bar = value.parse().unwrap_or(self.show_top_bar);
                    continue;
                }
                "bottom" => {
                    self.show_bottom_bar = value.parse().unwrap_or(self.show_bottom_bar);
                    continue;
                }
                "timeline" => {
                    self.show_timeline = value.parse().unwrap_or(self.show_timeline);
                    continue;
                }
                "hints" => {
                    self.show_shortcut_hints = value.parse().unwrap_or(self.show_shortcut_hints);
                    continue;
                }
                "repository" => {
                    // Legacy repository-bar preference; the separate row was
                    // replaced by top-bar checkout metadata.
                    continue;
                }
                "monitor_gev" => {
                    self.monitor_gev = value.parse().unwrap_or(self.monitor_gev);
                    continue;
                }
                "monitor_codex" => {
                    self.monitor_codex = value.parse().unwrap_or(self.monitor_codex);
                    continue;
                }
                "record_input" => {
                    self.record_terminal_input =
                        value.parse().unwrap_or(self.record_terminal_input);
                    continue;
                }
                "record_output" => {
                    self.record_terminal_output =
                        value.parse().unwrap_or(self.record_terminal_output);
                    continue;
                }
                "theme" => {
                    if let Some(theme) = [Theme::Slate, Theme::Ocean, Theme::Forest, Theme::Plum]
                        .into_iter()
                        .find(|theme| theme.label() == value)
                    {
                        self.theme = theme;
                    }
                    continue;
                }
                "weight" => {
                    if let Some(weight) =
                        [BrickWeight::Auto, BrickWeight::Regular, BrickWeight::Bold]
                            .into_iter()
                            .find(|weight| weight.label() == value)
                    {
                        self.brick_weight = weight;
                    }
                    continue;
                }
                "border_style" => {
                    self.border_style =
                        crate::appearance::BorderStyle::parse(value).unwrap_or_default();
                    continue;
                }
                "border_focused_color" => {
                    self.border_focused_color = Some(
                        crate::appearance::parse_hex_color(value)
                            .unwrap_or(crate::appearance::DEFAULT_BORDER_FOCUSED_COLOR),
                    );
                    continue;
                }
                "changes_grid" => {
                    if let Ok(level) = value.trim().parse::<u8>() {
                        self.changes.grid_level = level.min(3);
                    }
                    continue;
                }
                "changes_diff_single" => {
                    self.changes.diff_single = value.parse().unwrap_or(self.changes.diff_single);
                    continue;
                }
                "changes_tree" => {
                    self.changes.tree_mode = value.parse().unwrap_or(self.changes.tree_mode);
                    continue;
                }
                "editor_mode" => {
                    self.editor_mode = match value.trim() {
                        "custom" => EditorMode::Custom,
                        _ => EditorMode::Default,
                    };
                    continue;
                }
                "editor_path" => {
                    self.editor_path = value.to_owned();
                    continue;
                }
                "border_unfocused_color" => {
                    self.border_unfocused_color = Some(
                        crate::appearance::parse_hex_color(value)
                            .unwrap_or(crate::appearance::DEFAULT_BORDER_UNFOCUSED_COLOR),
                    );
                    continue;
                }
                "background" => (&mut colors.background, ColorChoice::BACKGROUNDS),
                "input" => (&mut colors.input, ColorChoice::BRICKS),
                "output" => (&mut colors.output, ColorChoice::BRICKS),
                "request" => (&mut colors.request, ColorChoice::BRICKS),
                "answer" => (&mut colors.answer, ColorChoice::BRICKS),
                "selection" => (&mut colors.selection, ColorChoice::HIGHLIGHTS),
                _ => continue,
            };
            if let Some(preset) = palette.iter().find(|preset| preset.label() == value) {
                *choice = *preset;
            }
        }
        self.apply_terminal_recording_settings();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_preferences_parse_fallback_and_round_trip() {
        use crate::appearance::BorderStyle;
        use ratatui::style::Color;

        let mut app = App::new();
        assert_eq!(app.border_style, BorderStyle::Modern);
        assert_eq!(app.border_focused_color, Some(Color::Rgb(0x6c, 0xb4, 0xee)));
        assert_eq!(
            app.border_unfocused_color,
            Some(Color::Rgb(0x00, 0x47, 0xab))
        );

        app.restore_appearance(
            "border_style=vintage\nborder_focused_color=#112233\nborder_unfocused_color=#aAbBcC\n",
        );
        assert_eq!(app.border_style, BorderStyle::Vintage);
        assert_eq!(app.border_focused_color, Some(Color::Rgb(0x11, 0x22, 0x33)));
        assert_eq!(
            app.border_unfocused_color,
            Some(Color::Rgb(0xaa, 0xbb, 0xcc))
        );
        let prefs = app.appearance_preferences();
        assert!(prefs.contains("border_style=vintage\n"), "{prefs}");
        assert!(prefs.contains("border_focused_color=#112233\n"), "{prefs}");
        assert!(
            prefs.contains("border_unfocused_color=#aabbcc\n"),
            "{prefs}"
        );
        let mut restored = App::new();
        restored.restore_appearance(&prefs);
        assert_eq!(restored.border_style, BorderStyle::Vintage);
        assert_eq!(restored.border_focused_color, app.border_focused_color);
        assert_eq!(restored.border_unfocused_color, app.border_unfocused_color);

        app.restore_appearance(
            "border_style=bogus\nborder_focused_color=nope\nborder_unfocused_color=#fff\n",
        );
        assert_eq!(app.border_style, BorderStyle::Modern);
        assert_eq!(app.border_focused_color, Some(Color::Rgb(0x6c, 0xb4, 0xee)));
        assert_eq!(
            app.border_unfocused_color,
            Some(Color::Rgb(0x00, 0x47, 0xab))
        );
        let defaults = app.appearance_preferences();
        assert!(defaults.contains("border_style=modern\n"), "{defaults}");
        assert!(
            defaults.contains("border_focused_color=#6cb4ee\n"),
            "{defaults}"
        );
        assert!(
            defaults.contains("border_unfocused_color=#0047ab\n"),
            "{defaults}"
        );
    }

    #[test]
    fn shell_config_field_round_trips_delimiters_and_arguments() {
        let config = ShellTabConfig {
            group: Some(7),
            shared: true,
            options: crate::pty::ShellOptions {
                args: vec![
                    "--flag=a;b&c".into(),
                    r"C:\path with, comma|pipe%percent".into(),
                    "utf8-雪".into(),
                ],
                title: Some("Build | stage ; 1".into()),
                working_directory: Some(std::path::PathBuf::from(r"C:\work\a;b=c")),
            },
        };
        let slots = vec![TabSlot::Terminal(Some(std::path::PathBuf::from(
            r"C:\shell.exe",
        )))];
        let field = serialize_shell_configs(&[Some(config.clone())]);
        let parsed = parse_shell_configs(&field, &slots).expect("config field parses");
        assert_eq!(parsed, vec![Some(config)]);
        assert!(!field.contains('|'), "field delimiter escaped: {field}");
        assert!(!field.contains(';'), "record delimiter escaped: {field}");
        assert!(unescape_config(&escape_config("100% ;=,&:|")).as_deref() == Some("100% ;=,&:|"));
    }
}
