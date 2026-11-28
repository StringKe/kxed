use super::histogram::{escape, LabeledHistogram};
use std::time::Duration;

const FAMILY: (&str, &str) = (
    "kxed_task_queue_wait_seconds",
    "Time a Task attempt waited between becoming runnable and starting to execute, by queue and Task name.",
);

/// 键是队列名与 Task 名。
#[derive(Default)]
pub(super) struct QueueWaitHistogram(LabeledHistogram<(&'static str, &'static str)>);

impl QueueWaitHistogram {
    pub fn record(&self, queue: &'static str, name: &'static str, wait: Duration) {
        self.0.record((queue, name), wait);
    }

    pub fn render(&self, output: &mut String) {
        self.0.render(output, FAMILY, |(queue, name)| {
            format!("queue=\"{}\",name=\"{}\"", escape(queue), escape(name))
        });
    }
}
