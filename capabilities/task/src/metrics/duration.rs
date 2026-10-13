use super::histogram::{escape, LabeledHistogram};
use super::labels::{MODES, TERMINALS};
use std::time::Duration;

const FAMILY: (&str, &str) = (
    "kxed_task_duration_seconds",
    "Task time from admission to its terminal state, by mode, terminal status and Task name.",
);

/// 键是 `labels::terminal_index` 给出的 (mode, status) 下标与 Task 名。
#[derive(Default)]
pub(super) struct DurationHistogram(LabeledHistogram<(usize, &'static str)>);

impl DurationHistogram {
    pub fn record(&self, series: usize, name: &'static str, elapsed: Duration) {
        self.0.record((series, name), elapsed);
    }

    pub fn render(&self, output: &mut String) {
        self.0.render(output, FAMILY, |(series, name)| {
            let mode = MODES[series / TERMINALS.len()];
            let status = TERMINALS[series % TERMINALS.len()];
            let name = escape(name);
            format!("mode=\"{mode}\",status=\"{status}\",name=\"{name}\"")
        });
    }
}
