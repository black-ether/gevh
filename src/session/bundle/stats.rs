use super::super::{semantic, RoundResource};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    read: Option<u64>,
    write: Option<u64>,
    reasoning: Option<u64>,
    cost: Option<f64>,
}

impl Usage {
    pub fn recorded(value: &Value) -> Self {
        let tokens = semantic::tokens(value);
        let count = |keys: &[&str]| keys.iter().find_map(|key| value.pointer(key)?.as_u64());
        Self {
            input: tokens.input,
            output: tokens.output,
            read: tokens
                .cached_input
                .or_else(|| count(&["/cache_read_input_tokens", "/cache_read_tokens"])),
            write: tokens.cache_write.or_else(|| {
                count(&[
                    "/cache_creation_input_tokens",
                    "/prompt_tokens_details/cache_creation_tokens",
                    "/cache_write_tokens",
                ])
            }),
            reasoning: tokens.reasoning,
            cost: value["cost"].as_f64(),
        }
    }

    pub fn add(&mut self, other: &Self) {
        accumulate(&mut self.input, other.input);
        accumulate(&mut self.output, other.output);
        accumulate(&mut self.read, other.read);
        accumulate(&mut self.write, other.write);
        accumulate(&mut self.reasoning, other.reasoning);
        if let Some(cost) = other.cost {
            self.cost = Some(self.cost.unwrap_or_default() + cost);
        }
    }

    pub fn prefer(&mut self, recorded: Self) {
        self.input = recorded.input.or(self.input);
        self.output = recorded.output.or(self.output);
        self.read = recorded.read.or(self.read);
        self.write = recorded.write.or(self.write);
        self.reasoning = recorded.reasoning.or(self.reasoning);
        self.cost = recorded.cost.or(self.cost);
    }

    pub fn input_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(input) = self.input {
            parts.push(format!("input {}", compact(input, false)));
            if self.read.is_some() || self.write.is_some() {
                let cached = self
                    .read
                    .unwrap_or(0)
                    .saturating_add(self.write.unwrap_or(0));
                parts.push(format!(
                    "fresh {}",
                    compact(input.saturating_sub(cached), false)
                ));
            }
        }
        if let Some(read) = self.read {
            let mut text = format!("cache read {}", compact(read, false));
            if let Some(input) = self.input {
                let hit = if input == 0 {
                    0.0
                } else {
                    percent(read, input)
                };
                text.push_str(&format!(" ({}% hit)", hit.round() as u64));
            }
            parts.push(text);
        }
        parts.join(" · ")
    }

    pub fn output_summary(&self) -> String {
        let mut parts = Vec::new();
        let reasoning = self
            .reasoning
            .map(|count| format!("reasoning {}", compact(count, false)));
        if let Some(output) = self.output {
            let mut text = format!("output {}", compact(output, false));
            if let Some(reasoning) = reasoning {
                text.push_str(&format!(" ({reasoning})"));
            }
            parts.push(text);
        } else if let Some(reasoning) = reasoning {
            parts.push(reasoning);
        }
        if let Some(cost) = self.cost.filter(|cost| cost.is_finite()) {
            let precision = if cost < 1.0 { 4 } else { 2 };
            parts.push(format!("${cost:.precision$}"));
        }
        parts.join(" · ")
    }
}

fn accumulate(total: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        *total = Some(total.unwrap_or(0).saturating_add(value));
    }
}

fn compact(count: u64, window: bool) -> String {
    let (scale, suffix) = match count {
        0..=999 => return count.to_string(),
        1000..=999_999 => (1_000.0, "k"),
        _ => (1_000_000.0, "M"),
    };
    let digits = format!("{:.1}", count as f64 / scale);
    let digits = if window && suffix == "M" {
        &digits
    } else {
        digits.strip_suffix(".0").unwrap_or(&digits)
    };
    format!("{digits}{suffix}")
}

fn percent(numerator: u64, denominator: u64) -> f64 {
    100.0 * (numerator as f64 / denominator as f64)
}

pub(super) fn window(row: &Value) -> Option<u64> {
    [
        &row["context_window"],
        &row["context_window_tokens"],
        &row["effective"]["context_window"],
        &row["effective"]["context_window_tokens"],
    ]
    .into_iter()
    .find_map(|value| value.as_u64().filter(|&tokens| tokens > 0))
}

pub(super) fn context_summary(peak: u64, window: Option<u64>) -> String {
    let mut text = format!("context peak {}", compact(peak, true));
    if let Some(window) = window {
        text.push_str(&format!(
            " / {} ({:.1}%)",
            compact(window, true),
            percent(peak, window)
        ));
    }
    text
}

pub(super) fn seconds(ms: u128) -> String {
    format!("{}.{:03}s", ms / 1000, ms % 1000)
}

#[derive(Default)]
pub(super) struct TurnStats {
    previous_prompt: Option<u64>,
    output: Option<u64>,
}

impl TurnStats {
    pub fn line(
        &mut self,
        usage: &Usage,
        window: Option<u64>,
        first: bool,
        elapsed: Option<u128>,
    ) -> String {
        accumulate(&mut self.output, usage.output);
        let count = |tokens: Option<u64>| tokens.map_or_else(|| "?".into(), |n| compact(n, false));
        let mut prompt = count(usage.input);
        let mut output = count(self.output);
        if !first {
            if let Some((current, previous)) = usage.input.zip(self.previous_prompt) {
                let sign = if current < previous { '-' } else { '+' };
                prompt.push_str(&format!(
                    "({sign}{})",
                    compact(current.abs_diff(previous), false)
                ));
            }
            if let Some(delta) = usage.output {
                output.push_str(&format!("(+{})", compact(delta, false)));
            }
        }
        self.previous_prompt = usage.input;
        let mut line = format!("↓{prompt} ↑{output}");
        if let Some((input, window)) = usage.input.zip(window) {
            line.push_str(&format!(
                " · ({:.1}%/{})",
                percent(input, window),
                compact(window, true)
            ));
        }
        if let Some(elapsed) = elapsed {
            line.push_str(&format!(" · {}", seconds(elapsed)));
        }
        line
    }
}

pub(super) fn round_window(round: RoundResource<'_>) -> Option<u64> {
    let model = round.model();
    model
        .records()
        .iter()
        .rev()
        .find_map(|record| window(model.raw_record(record.line)?))
}
