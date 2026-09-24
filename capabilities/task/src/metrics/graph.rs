use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

#[derive(Clone, Copy)]
pub(crate) enum GraphPhase {
    Prepare,
    Map,
    Children,
    Reduce,
    Settle,
}

#[derive(Default)]
pub(super) struct GraphMetrics {
    calls: [AtomicU64; 5],
    nanos: [AtomicU64; 5],
}

pub(crate) struct GraphPhaseTimer<'a> {
    metrics: &'a GraphMetrics,
    phase: GraphPhase,
    started: Instant,
}

impl GraphMetrics {
    pub(super) fn time(&self, phase: GraphPhase) -> GraphPhaseTimer<'_> {
        GraphPhaseTimer {
            metrics: self,
            phase,
            started: Instant::now(),
        }
    }

    pub(super) fn render(&self, output: &mut String) {
        let _ = writeln!(output, "# TYPE kxed_task_graph_phase_seconds_total counter");
        let _ = writeln!(
            output,
            "# TYPE kxed_task_graph_phase_observations_total counter"
        );
        for (index, phase) in ["prepare", "map", "children", "reduce", "settle"]
            .iter()
            .enumerate()
        {
            let _ = writeln!(
                output,
                "kxed_task_graph_phase_seconds_total{{phase=\"{phase}\"}} {}",
                self.nanos[index].load(Ordering::Relaxed) as f64 / 1e9
            );
            let _ = writeln!(
                output,
                "kxed_task_graph_phase_observations_total{{phase=\"{phase}\"}} {}",
                self.calls[index].load(Ordering::Relaxed)
            );
        }
    }
}

impl Drop for GraphPhaseTimer<'_> {
    fn drop(&mut self) {
        let index = self.phase as usize;
        self.metrics.nanos[index].fetch_add(
            u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        self.metrics.calls[index].fetch_add(1, Ordering::Relaxed);
    }
}
