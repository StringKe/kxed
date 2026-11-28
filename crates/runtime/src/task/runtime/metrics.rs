use super::RuntimeShared;
use crate::task::metrics::TaskGaugeSnapshot;

impl RuntimeShared {
    pub fn render_metrics(&self) -> String {
        let settings = &self.settings;
        let ready_items = self.ready_pool.used_items(settings.ready_items);
        let ready_bytes = self.ready_pool.used_bytes();
        let scheduled_items = self.scheduled_pool.used_items(settings.scheduled_items);
        let scheduled_bytes = self.scheduled_pool.used_bytes();
        let results_items = self.result_pool.used_items(settings.result_items);
        let result_reserved_bytes = self.result_pool.used_bytes();
        let results_bytes = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .published_bytes();
        let graphs = self
            .graphs
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let children = graphs
            .values()
            .map(|graph| graph.in_flight_children())
            .sum();
        let roots = graphs.len();
        drop(graphs);
        self.metrics.render(TaskGaugeSnapshot {
            ready_items,
            ready_bytes,
            scheduled_items,
            scheduled_bytes,
            running: self
                .running
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .len()
                .saturating_add(self.remote_running_count()),
            roots,
            children,
            results_items,
            results_bytes,
            result_reserved_bytes,
            cron_schedules: self.cron.active_schedules(),
            cron_occurrences: self.cron.active_occurrences(),
        })
    }
}
