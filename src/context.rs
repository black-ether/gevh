//! Index into the headless input arrays. No prompt or result bodies live here.
use crate::session::{Activity, Kind, Occurrence, Round, Session};

#[derive(Default)]
pub(crate) struct Context {
    pub rows: Vec<Row>,
    pub count: usize,
    /// (round index, recorded input tokens), in display priority order.
    pub references: Vec<(usize, u64)>,
    replacements: Vec<usize>,
    // History references identify individual source records. Store one first
    // membership per source line, independent of how many snapshots retain it.
    first_round: std::collections::HashMap<usize, usize>,
}

pub(crate) struct Row {
    pub id: String,
    pub start: usize,
    pub dot: usize,
    activity: usize,
    line: usize,
    input_lines: Vec<usize>,
}

// Several request-local copies or replacement items can share one record.
// Their ordinal within that immutable record disambiguates pins only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Source {
    line: usize,
    within_line: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Input<'a> {
    pub number: usize,
    pub index: usize,
    pub model: &'a Activity,
    pub item: &'a Occurrence,
    pub origin: Option<usize>,
    pub prior: Option<usize>,
}

impl Context {
    pub fn new(s: &Session) -> Self {
        let mut index = Self::default();
        for (activity, a) in s.activities.iter().enumerate() {
            if a.kind == Kind::Compaction {
                index.replacements.extend(a.records.iter().map(|r| r.line));
            }
            if let Some(r) = &a.round {
                let dot = index.count + r.inputs.len();
                index.rows.push(Row {
                    id: a.id.clone(),
                    activity,
                    start: index.count,
                    dot,
                    line: a.records[0].line,
                    input_lines: r.inputs.iter().map(|o| o.line).collect(),
                });
                for item in &r.inputs {
                    if item.reference.is_some() {
                        index
                            .first_round
                            .entry(item.line)
                            .or_insert(index.rows.len());
                    }
                }
                index.count = dot + 1;
            }
        }
        index.replacements.sort_unstable();
        index.references = index.sample_usage(s);
        index
    }

    /// Sample once per snapshot so panning never changes which requests
    /// supply the numbers. Distance is measured in occurrences, not tokens.
    fn sample_usage(&self, s: &Session) -> Vec<(usize, u64)> {
        let mut candidates = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(n, row)| {
                let usage = row.round(s).usage.as_ref()?;
                let input = crate::session::semantic::tokens(usage).input?;
                Some((n, input, row.dot - row.start))
            })
            .collect::<Vec<_>>();
        let mut samples = Vec::new();
        // Start at the latest known usage. Farthest-first sampling fills
        // gaps on either side of compaction. Last wins ties at equal counts.
        let mut next = candidates.last().copied();
        while let Some((n, input, endpoint)) = next {
            samples.push((n, input));
            if samples.len() == 4 {
                break;
            }
            candidates.retain(|&(_, _, count)| count != endpoint);
            next = candidates.iter().copied().max_by_key(|&(_, _, count)| {
                samples
                    .iter()
                    .map(|&(i, _)| {
                        let row = &self.rows[i];
                        count.abs_diff(row.dot - row.start)
                    })
                    .min()
            });
        }
        samples
    }

    pub fn margin(&self, width: u16, tile: u16) -> u16 {
        let digits = self.rows.len().max(10).ilog10() as u16 + 1;
        (digits + 1).min(width.saturating_sub(tile))
    }

    pub fn locate(&self, slot: usize) -> (usize, &Row) {
        let n = self.rows.partition_point(|r| r.dot < slot);
        (n, &self.rows[n])
    }

    pub fn input<'a>(&self, s: &'a Session, slot: usize) -> Option<Input<'a>> {
        let (n, row) = self.locate(slot);
        let index = slot - row.start;
        let model = &s.activities[row.activity];
        let item = row.round(s).inputs.get(index)?;
        // A history reference anchors an observation. Replacements start at
        // compaction. A request-local copy alone says nothing about its origin.
        // Outputs on a boundary line follow the dot in Execution order.
        let anchored =
            item.reference.is_some() || self.replacements.binary_search(&item.line).is_ok();
        let origin = anchored.then(|| self.rows.partition_point(|r| r.line <= item.line));
        Some(Input {
            number: n + 1,
            index,
            model,
            item,
            origin,
            prior: item
                .reference
                .as_ref()
                .and_then(|_| self.first_round.get(&item.line).copied())
                .filter(|&first| first <= n),
        })
    }

    pub fn slot(&self, id: &str, input: Option<Source>) -> Option<usize> {
        let row = self.rows.iter().find(|row| row.id == id)?;
        let Some(source) = input else {
            return Some(row.dot);
        };
        let i = row.input_lines.partition_point(|&line| line < source.line) + source.within_line;
        (row.input_lines.get(i) == Some(&source.line)).then_some(row.start + i)
    }

    pub fn execution_id<'a>(&'a self, s: &'a Session, slot: usize) -> Option<&'a str> {
        let Some(input) = self.input(s, slot) else {
            return Some(&self.locate(slot).1.id);
        };
        let mut matches = s.execution().filter(|a| owns_input(a, input.item));
        let owner = matches.next()?;
        matches.next().is_none().then_some(&owner.id)
    }

    pub fn matching_slot(&self, s: &Session, id: &str, previous: Option<usize>) -> Option<usize> {
        let activity = s.resolve(id)?;
        if activity.round.is_some() {
            return self.slot(id, None);
        }
        let find = |row: &Row| {
            let index = row
                .round(s)
                .inputs
                .iter()
                .position(|o| owns_input(activity, o))?;
            Some(row.start + index)
        };
        if let Some(slot) = previous {
            if self
                .input(s, slot)
                .is_some_and(|i| owns_input(activity, i.item))
            {
                return Some(slot);
            }
            if let Some(found) = find(self.locate(slot).1) {
                return Some(found);
            }
        }
        self.rows.iter().find_map(find)
    }
}

fn owns_input(a: &Activity, item: &Occurrence) -> bool {
    // Only sampled native history has a cross-round identity. A command's
    // parent link does not make the command the owner of a tool result.
    item.reference.is_some()
        && matches!(
            a.kind,
            Kind::Instruction | Kind::User | Kind::Assistant | Kind::Tool
        )
        && (a.details.iter().any(|o| o.line == item.line && o.role == item.role && o.reference == item.reference)
            // Codex can fold a repeated developer message into base instructions.
            || (a.kind == Kind::Instruction && a.records.iter().any(|r| r.line == item.line && r.event == "message")))
}

impl Row {
    pub fn source(&self, slot: usize) -> Source {
        let index = slot - self.start;
        let line = self.input_lines[index];
        Source {
            line,
            within_line: index - self.input_lines.partition_point(|&n| n < line),
        }
    }

    pub fn model<'a>(&self, s: &'a Session) -> &'a Activity {
        &s.activities[self.activity]
    }

    pub fn round<'a>(&self, s: &'a Session) -> &'a Round {
        self.model(s).round.as_ref().unwrap()
    }
}

#[cfg(test)]
mod tests;
