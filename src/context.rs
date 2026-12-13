//! Index into the headless input arrays. No prompt or result bodies live here.
use crate::session::{Activity, Kind, Occurrence, Round, Session};

#[derive(Default)]
pub(crate) struct Context {
    pub rows: Vec<Row>,
    pub count: usize,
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
        index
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

    pub fn slot(&self, id: &str, input: Option<usize>) -> Option<usize> {
        let row = self.rows.iter().find(|row| row.id == id)?;
        match input {
            Some(i) => (i < row.dot - row.start).then(|| row.start + i),
            None => Some(row.dot),
        }
    }
}

impl Row {
    pub fn model<'a>(&self, s: &'a Session) -> &'a Activity {
        &s.activities[self.activity]
    }

    pub fn round<'a>(&self, s: &'a Session) -> &'a Round {
        self.model(s).round.as_ref().unwrap()
    }
}

#[cfg(test)]
mod tests;
