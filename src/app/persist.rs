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

/// Terminal tabs a restored layout still has to spawn, and which of them was active.
#[derive(Clone, Debug, Default)]
pub(super) struct PendingTabs {
    /// One entry per terminal slot, in strip order: the shell that tab must run.
    pub(super) shells: Vec<Option<std::path::PathBuf>>,
    pub(super) active: Option<usize>,
}

/// One validated pane line from a saved layout.
struct PaneTabs {
    active: pane::Kind,
    session: Vec<usize>,
    closed: Vec<pane::Kind>,
    pending: PendingTabs,
}

/// Reads one pane line, preferring the full tab strip and falling back to the original fields.
///
/// The fallback is deliberate: a corrupt or hand-edited strip costs the pane its tab order, not the
/// whole workspace.
fn parse_pane_tabs(fields: &[&str]) -> Option<PaneTabs> {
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
    Some(PaneTabs {
        active,
        session: extra,
        closed: hidden,
        pending: PendingTabs::default(),
    })
}

/// Reads the tab strip field and its active position, rejecting any disagreement with fields 2-4.
fn parse_tab_strip(
    strip: &str,
    index: &str,
    active_name: &str,
    extra: &[usize],
    hidden: &[pane::Kind],
) -> Option<PaneTabs> {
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
    // The terminal slots in strip order: index 0 of this list is the pane's first terminal tab.
    let terminals = slots
        .iter()
        .filter_map(|slot| match slot {
            TabSlot::Terminal(shell) => Some(shell.clone()),
            TabSlot::Named(_) => None,
        })
        .collect::<Vec<_>>();
    let active = slots
        .iter()
        .take(index + 1)
        .filter(|slot| matches!(slot, TabSlot::Terminal(_)))
        .count();
    Some(PaneTabs {
        active: match &slots[index] {
            TabSlot::Named(kind) => *kind,
            // The shell that owns this tab does not exist yet, so the pane keeps a placeholder
            // until `open_restored_terminals` binds the real one.
            TabSlot::Terminal(_) => pane::Kind::Detail,
        },
        session,
        closed,
        pending: PendingTabs {
            shells: terminals,
            active: matches!(slots[index], TabSlot::Terminal(_)).then(|| active - 1),
        },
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
            let slots = self.pane_tab_slots(id);
            let index = self.active_tab_index(id, &slots);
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
            .filter(|&kind| self.win.closed_tabs.contains(&(id, kind)))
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

    /// Every tab a pane should remember, in strip order.
    ///
    /// This is the open set, not the drawn set: a read-only import cannot display Answer or System,
    /// but the pane still remembers them so the same file restores its demo tabs again.
    fn pane_tab_slots(&self, id: crate::bsp::PaneId) -> Vec<TabSlot> {
        use pane::Kind;

        // Only owned terminals belong to this pane's saved strip: a detached shell is a runtime
        // attachment, and inventing a private copy of it on the next launch would be wrong.
        let open = |kind: Kind| match kind {
            Kind::Shell(shell) => self.shells.get(&shell).is_some_and(|tab| {
                tab.owner == Some(id) && !self.win.closed_tabs.contains(&(id, kind))
            }),
            kind => !self.win.closed_tabs.contains(&(id, kind)),
        };
        let mut slots: Vec<TabSlot> = [Kind::Wall]
            .into_iter()
            .chain(
                self.extra_session_tabs(id)
                    .iter()
                    .copied()
                    .map(Kind::SessionTab),
            )
            .chain([Kind::Detail, Kind::Answer, Kind::System])
            .chain(self.terminal_ids().into_iter().map(Kind::Shell))
            .filter(|&kind| open(kind))
            .map(|kind| match kind {
                Kind::Shell(shell) => TabSlot::Terminal(self.terminal_shell(shell)),
                kind => TabSlot::of(kind),
            })
            .collect();
        if slots.is_empty() {
            // A pane always shows something, so the line has to name a tab even in a degenerate
            // state where every default is closed.
            let fallback = self.configured_kind(id);
            let fallback = match fallback.config_name() {
                Some(_) => fallback,
                None => Kind::Detail,
            };
            slots.push(TabSlot::of(fallback));
        }
        slots
    }

    /// Where the pane's configured tab sits in its strip.
    ///
    /// Terminals share one token, so the shell identity decides which of them was active; without
    /// that, a pane whose second terminal is active would come back on its first.
    fn active_tab_index(&self, id: crate::bsp::PaneId, slots: &[TabSlot]) -> usize {
        let terminals = self.pane_terminals(id);
        let first_terminal = slots
            .iter()
            .position(|slot| matches!(slot, TabSlot::Terminal(_)))
            .unwrap_or(slots.len());
        let index = match self.configured_kind(id) {
            pane::Kind::Shell(shell) => terminals
                .iter()
                .position(|&terminal| terminal == shell)
                .map(|position| first_terminal + position),
            kind => slots.iter().position(|slot| *slot == TabSlot::Named(kind)),
        };
        index.unwrap_or(0).min(slots.len() - 1)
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
        let mut kinds = std::collections::HashMap::new();
        let mut session_tabs = std::collections::HashMap::new();
        let mut closed_tabs = std::collections::HashSet::new();
        let mut pending_shells = std::collections::HashMap::new();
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
            let parsed = parse_pane_tabs(&fields)?;
            if kinds.insert(id, parsed.active).is_some() {
                return None;
            }
            for kind in parsed.closed {
                closed_tabs.insert((id, kind));
            }
            if !parsed.pending.shells.is_empty() {
                pending_shells.insert(id, parsed.pending);
            }
            session_tabs.insert(id, parsed.session);
        }
        if kinds.len() != panes.len() {
            return None;
        }
        self.replace_layout(layout);
        self.win.kinds = kinds;
        self.win.session_tabs = session_tabs;
        self.win.closed_tabs = closed_tabs;
        self.win.pending_shells = pending_shells;
        self.layout_presets = presets;
        // Restored Session tabs get fresh views; a mode is not part of a layout file.
        self.sync_session_views();
        Some(())
    }

    fn replace_layout(&mut self, layout: crate::bsp::Layout) {
        // A replacement creates new panes, even when their numeric IDs match the old ones.
        // Shared shells remain available through the new tab lists.
        self.win.layout = layout;
        self.win.kinds.clear();
        self.win.session_tabs.clear();
        self.win.closed_tabs.clear();
        self.win.details.clear();
        self.win.answers.clear();
        self.shells.retain(|_, shell| shell.owner.is_none());
        // Session views belong to the replaced layout's tabs, so none of them outlives it.
        for id in self.win.views.ids().collect::<Vec<_>>() {
            self.win.views.remove(id);
        }
        self.win.view_ids.clear();
        self.win.session_focus = None;
        // A failed tab belongs to the layout that asked for it.
        self.missing_shells.clear();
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
            self.win.kinds.insert(0, pane::Kind::Wall);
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
            "top={}\nbottom={}\ntimeline={}\nhints={}\ntheme={}\nweight={}\nbackground={}\ninput={}\noutput={}\nrequest={}\nanswer={}\nselection={}\nexecution_size={}\ncontext_size={}\ncolor_profile={:?}\nduration_thresholds_ms={:?}\n",
            self.show_top_bar, self.show_bottom_bar, self.show_timeline, self.show_shortcut_hints,
            self.theme.label(), self.brick_weight.label(), colors.background.label(),
            colors.input.label(), colors.output.label(), colors.request.label(),
            colors.answer.label(), colors.selection.label(), execution.label(), context.label(), colors.profile, colors.thresholds.0,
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
    }
}
