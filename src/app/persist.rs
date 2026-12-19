//! Layout and appearance preference serialization and restoration.
//!
//! Loading validates the whole layout file before mutating window state and
//! never starts terminal processes: saved terminal slots reserve fresh
//! `ShellId`s and executables in `pending_shells` for `open_restored_terminals`
//! to spawn after acceptance. Pane lines carry the whole ordered tab strip in
//! the existing `layout.conf` vocabulary; displaced terminal resources stay in
//! `Workspace` as detached entries rather than being dropped.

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
}

impl TabSlot {
    fn of(kind: pane::Kind) -> Self {
        match kind {
            pane::Kind::Shell(_) => Self::Terminal(None),
            kind => Self::Named(kind),
        }
    }

    /// What field 2 writes for this tab. A terminal's shell lives in the strip, not in this name.
    fn active_name(&self) -> String {
        match self {
            Self::Terminal(_) => TERMINAL_TOKEN.to_owned(),
            Self::Named(kind) => kind.config_name().expect("named tabs are serializable"),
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
        match pane::Kind::from_config(token)? {
            // Session tab indices start at one, so zero is a corrupt entry rather than a tab.
            pane::Kind::SessionTab(0) | pane::Kind::SessionTab(usize::MAX) => None,
            pane::Kind::Shell(_) => None,
            kind => Some(Self::Named(kind)),
        }
    }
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
            pane::Kind::Wall
                | pane::Kind::Detail
                | pane::Kind::Answer
                | pane::Kind::System
                | pane::Kind::Changes
        )
    }) {
        return None;
    }
    if let (Some(strip), Some(index)) = (fields.get(4), fields.get(5)) {
        if let Some(tabs) = parse_tab_strip(strip, index, fields[1], &extra, &hidden) {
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
    for kind in [
        pane::Kind::Detail,
        pane::Kind::Answer,
        pane::Kind::System,
        pane::Kind::Changes,
    ] {
        if !hidden.contains(&kind) {
            slots.push(TabSlot::Named(kind));
        }
    }
    let active = slots
        .iter()
        .position(|slot| matches!(slot, TabSlot::Named(kind) if *kind == active))?;
    Some(ParsedPane { slots, active })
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
    match (&slots[index], pane::Kind::from_config(active_name)) {
        (TabSlot::Terminal(_), None) if active_name == TERMINAL_TOKEN => {}
        (TabSlot::Named(kind), Some(named)) if *kind == named => {}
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
    // Changes is deliberately absent: layout files written before it existed
    // neither list it in the strip nor declare it hidden, and must keep
    // loading (and round-tripping) exactly as written. A closed Changes tab
    // is recorded by its absence from the strip alone.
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
    Some(ParsedPane {
        slots,
        active: index,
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
    pub(super) fn current_layout_preferences(&self) -> String {
        use std::fmt::Write;

        let mut output = self.win.layout.preferences();
        output.push('\n');
        for pane in self.win.layout.panes(ratatui::layout::Rect::default()) {
            let id = pane.id;
            let (slots, index) = self.serialized_strip(id);
            let extra = slots
                .iter()
                .filter_map(|slot| match slot {
                    TabSlot::Named(pane::Kind::SessionTab(tab)) => Some(tab.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(",");
            // See parse_tab_strip: Changes stays out of the hidden field so
            // pre-Changes layouts round-trip byte-identically.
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
            writeln!(output, "{id}|{active}|{extra}|{hidden}|{tabs}|{index}").unwrap();
        }
        output
    }

    /// Every persisted tab of a pane in strip order, with the position of the
    /// pane's active tab in that written list.
    ///
    /// Only pane-owned terminal tabs are serialized: an explicitly shared shell
    /// is a runtime attachment and never persisted. A pane in a degenerate state
    /// without a written tab still names a fallback so the line stays readable.
    fn serialized_strip(&self, id: crate::bsp::PaneId) -> (Vec<TabSlot>, usize) {
        let mut slots = Vec::new();
        let active = self
            .win
            .tab_strip(id)
            .and_then(TabStrip::active_tab)
            .map(Tab::id);
        let mut active_index = None;
        if let Some(strip) = self.win.tab_strip(id) {
            for tab in strip.tabs() {
                let slot = match tab.kind() {
                    TabKind::Session(_) if tab.session_slot() == 0 => {
                        Some(TabSlot::Named(pane::Kind::Wall))
                    }
                    TabKind::Session(_) => {
                        Some(TabSlot::Named(pane::Kind::SessionTab(tab.session_slot())))
                    }
                    TabKind::Detail => Some(TabSlot::Named(pane::Kind::Detail)),
                    TabKind::Answer => Some(TabSlot::Named(pane::Kind::Answer)),
                    TabKind::System => Some(TabSlot::Named(pane::Kind::System)),
                    TabKind::Changes => Some(TabSlot::Named(pane::Kind::Changes)),
                    TabKind::Shell(shell) => {
                        let owned = !self.ws.is_shared(shell)
                            && (self.ws.shells.contains_key(&shell)
                                || self.ws.missing_shells.contains_key(&shell));
                        let pending = self.win.pending_shells.contains_key(&shell);
                        if owned || pending {
                            Some(TabSlot::Terminal(self.terminal_shell(shell)))
                        } else {
                            None
                        }
                    }
                };
                if let Some(slot) = slot {
                    if Some(tab.id()) == active {
                        active_index = Some(slots.len());
                    }
                    slots.push(slot);
                }
            }
        }
        if slots.is_empty() {
            // A pane always shows something, so the line has to name a tab even in a degenerate
            // state where every default is closed.
            let fallback = self.active_pane_kind(id);
            let fallback = match fallback.config_name() {
                Some(_) => fallback,
                None => pane::Kind::Detail,
            };
            slots.push(TabSlot::of(fallback));
            active_index = Some(0);
        }
        let index = active_index.unwrap_or(0).min(slots.len() - 1);
        (slots, index)
    }

    /// Restores a saved layout. `None` means the whole file was rejected and nothing changed.
    pub fn restore_layout(&mut self, saved: &str) -> Option<()> {
        let normalized = saved.replace("\r\n", "\n");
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
            // Four fields is the original format; six adds the tab strip and its active position.
            if !matches!(fields.len(), 4 | 6) {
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
        self.replace_layout(layout);
        self.layout_presets = presets;
        // Build every strip only after the whole file validated. Session tabs allocate
        // fresh views bound to the session they inspect; terminal slots reserve fresh
        // ShellIds and a pending executable without starting any process.
        let session = self.ws.default_id();
        let mut pane_ids: Vec<crate::bsp::PaneId> = panes.iter().map(|pane| pane.id).collect();
        pane_ids.sort_unstable();
        for id in pane_ids {
            let parsed_pane = parsed.remove(&id)?;
            let mut strip = TabStrip::new();
            let mut tab_ids = Vec::with_capacity(parsed_pane.slots.len());
            for slot in parsed_pane.slots {
                let tab = match slot {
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
                        pane::Kind::Shell(_) => continue,
                    },
                    TabSlot::Terminal(path) => {
                        let shell = self.reserve_shell_id();
                        self.win.pending_shells.insert(shell, path);
                        let tab_id = self.win.allocate_tab_id();
                        Tab::new(tab_id, TabKind::Shell(shell))
                    }
                };
                tab_ids.push(tab.id());
                strip.push(tab);
            }
            let Some(active) = tab_ids.get(parsed_pane.active).copied() else {
                continue;
            };
            strip.activate(active);
            self.win.tabs.insert(id, strip);
        }
        // An explicitly attached shell is a runtime attachment displayed in every
        // pane; add an explicit tab for it wherever the new strips do not already
        // name it.
        let shared: Vec<ShellId> = self.ws.shared_shells().collect();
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
        self.layout_menu = None;
        if index == 4 + self.layout_presets.len() {
            self.layout_name = Some(CustomShell::default());
            return;
        }
        if index >= 4 {
            if let Some((_, saved)) = self.layout_presets.get(index - 4) {
                let saved = saved.clone();
                let presets = self.layout_presets.clone();
                if self.restore_layout(&saved).is_some() {
                    self.layout_presets = presets;
                    // A preset remembers its terminals too; they come back as fresh shells.
                    self.open_restored_terminals();
                }
            }
        } else {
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
        }
        self.sync_session_views();
    }

    pub fn appearance_preferences(&self) -> String {
        let colors = &self.session_colors;
        // Brick sizes are saved for the workspace, so they come from the view the user
        // was last working in; restoring them seeds every view.
        let (execution, context) = match self.default_view_id() {
            Some(id) => {
                let view = self.win.views.get(id);
                if view.in_context {
                    (view.other_size, view.size)
                } else {
                    (view.size, view.other_size)
                }
            }
            None => (Size::default(), Size::default()),
        };
        format!(
            "top={}\nbottom={}\ntimeline={}\nhints={}\nrepository={}\ntheme={}\nweight={}\nbackground={}\ninput={}\noutput={}\nrequest={}\nanswer={}\nselection={}\nexecution_size={}\ncontext_size={}\ncolor_profile={:?}\nduration_thresholds_ms={:?}\nmonitor_gev={}\nmonitor_codex={}\nrecord_input={}\nrecord_output={}\nchanges_grid={}\nchanges_diff_single={}\nchanges_tree={}\neditor_mode={}\neditor_path={}\n",
            self.show_top_bar, self.show_bottom_bar, self.show_timeline, self.show_shortcut_hints,
            self.show_repository_bar, self.theme.label(), self.brick_weight.label(),
            colors.background.label(), colors.input.label(), colors.output.label(),
            colors.request.label(), colors.answer.label(), colors.selection.label(),
            execution.label(), context.label(), colors.profile, colors.thresholds.0,
            self.monitor_gev, self.monitor_codex,
            self.record_terminal_input, self.record_terminal_output,
            self.changes.grid_level, self.changes.diff_single, self.changes.tree_mode,
            match self.editor_mode { EditorMode::Default => "default", EditorMode::Custom => "custom" },
            self.editor_path,
        )
    }

    pub fn restore_appearance(&mut self, saved: &str) {
        use crate::appearance::{BrickWeight, ColorChoice, Theme};

        let colors = &mut self.session_colors;
        for (key, value) in saved.lines().filter_map(|line| line.split_once('=')) {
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
                "execution_size" | "context_size" => {
                    if let Some(size) = Size::ALL.into_iter().find(|s| s.label() == value) {
                        // A saved size seeds every view: appearance is workspace-wide.
                        for id in self.win.views.ids().collect::<Vec<_>>() {
                            let view = self.win.views.get_mut(id);
                            if view.in_context == (key == "context_size") {
                                view.size = size;
                            } else {
                                view.other_size = size;
                            }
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
                    self.show_repository_bar = value.parse().unwrap_or(self.show_repository_bar);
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
                    // The rest of the line is the path verbatim (spaces and
                    // '=' included); only the line ending is stripped.
                    self.editor_path = value.trim_end().to_owned();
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
