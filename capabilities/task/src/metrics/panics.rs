use super::TaskMetrics;
use crate::{TaskId, TaskMode};
use kxed_core::CaughtPanic;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy)]
pub(crate) enum PanicStage {
    Normal,
    Map,
    Reduce,
}

impl PanicStage {
    fn index(self) -> usize {
        match self {
            Self::Normal => 0,
            Self::Map => 1,
            Self::Reduce => 2,
        }
    }
}

#[derive(Default)]
pub(super) struct PanicMetrics([AtomicU64; 3]);

const STAGES: [&str; 3] = ["normal", "map", "reduce"];

impl PanicMetrics {
    pub(super) fn render(&self, output: &mut String) {
        super::render::write_single_labeled(
            output,
            "kxed_task_panic_total",
            "Task handler panics caught, by stage.",
            "stage",
            &STAGES,
            &self.0,
        );
    }
}

impl TaskMetrics {
    pub(crate) fn record_panic(
        &self,
        stage: PanicStage,
        mode: TaskMode,
        id: TaskId,
        kind: u16,
        identity: &'static str,
        panic: &CaughtPanic,
    ) {
        let index = stage.index();
        self.panics.0[index].fetch_add(1, Ordering::Relaxed);
        tracing::error!(
            stage = STAGES[index],
            mode = ?mode,
            kind,
            task_id = %id,
            identity,
            location = panic.location.as_deref(),
            "Task panicked"
        );
    }
}
