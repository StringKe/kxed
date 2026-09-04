use super::admission::HTTP_OPERATIONS_CAPACITY;
use super::types::Runtime;
use crate::plugin::LifecyclePhase;
use std::fmt::Write as _;
use std::sync::atomic::Ordering;

#[cfg(feature = "livewire")]
pub(crate) mod livewire;
pub(crate) mod recorder;

impl Runtime {
    pub(crate) fn render_metrics(&self) -> String {
        let mut output = self.fabric.render_metrics();
        let _ = writeln!(output, "# TYPE kxed_ready gauge");
        let _ = writeln!(output, "kxed_ready {}", u8::from(self.is_ready()));
        let _ = writeln!(output, "# TYPE kxed_placement_readiness gauge");
        let _ = writeln!(
            output,
            "kxed_placement_readiness {}",
            u8::from(self.placement_is_ready())
        );
        self.render_plugin_metrics(&mut output);
        self.remote_task_rejects
            .render(&mut output, "kxed_task_remote_reject_total");
        output.push_str(
            &self
                .plugin_state
                .get::<crate::TaskService>()
                .map(|service| service.render_metrics())
                .unwrap_or_else(crate::TaskService::idle_metrics),
        );
        output.push_str(
            &self
                .plugin_state
                .get::<crate::ResidentService>()
                .map(|service| service.render_metrics())
                .unwrap_or_else(crate::ResidentService::idle_metrics),
        );
        self.render_livewire_metrics(&mut output);
        crate::render_dispatch_metrics(&mut output);
        self.connection_push_rejects
            .render(&mut output, "kxed_connection_push_reject_total");
        let _ = writeln!(output, "# TYPE kxed_connection_wire_drop_total counter");
        let _ = writeln!(
            output,
            "kxed_connection_wire_drop_total {}",
            self.presence.conns.wire_drops()
        );
        self.connection_admission_rejects.render(&mut output);
        let http_in_flight = self
            .http_max_in_flight
            .saturating_sub(self.http_request_slots.available_permits());
        let _ = writeln!(output, "# TYPE kxed_http_requests_in_flight gauge");
        let _ = writeln!(output, "kxed_http_requests_in_flight {http_in_flight}");
        let _ = writeln!(output, "# TYPE kxed_http_request_limit gauge");
        let _ = writeln!(
            output,
            "kxed_http_request_limit {}",
            self.http_max_in_flight
        );
        self.http_request_admission_rejects
            .render(&mut output, "kxed_http_request_admission_reject_total");
        let operations_in_flight =
            HTTP_OPERATIONS_CAPACITY.saturating_sub(self.http_operations_slots.available_permits());
        let _ = writeln!(output, "# TYPE kxed_http_operations_in_flight gauge");
        let _ = writeln!(
            output,
            "kxed_http_operations_in_flight {operations_in_flight}"
        );
        let _ = writeln!(output, "# TYPE kxed_http_operations_limit gauge");
        let _ = writeln!(
            output,
            "kxed_http_operations_limit {HTTP_OPERATIONS_CAPACITY}"
        );
        self.http_operations_admission_rejects
            .render(&mut output, "kxed_http_operations_admission_reject_total");
        self.map_reduce.render(&mut output);
        self.topics.render_metrics(&mut output);
        output.push_str(&self.events.render_metrics());
        let _ = writeln!(output, "# TYPE kxed_udp_drop_total counter");
        let _ = writeln!(
            output,
            "kxed_udp_drop_total {}",
            self.udp_drop.load(Ordering::Relaxed)
        );
        let _ = writeln!(output, "# TYPE kxed_udp_bindings gauge");
        let _ = writeln!(output, "kxed_udp_bindings {}", self.udp_bindings.count());
        let _ = writeln!(
            output,
            "# TYPE kxed_udp_binding_admission_reject_total counter"
        );
        for (reason, value) in [
            (
                "capacity",
                self.udp_bindings.capacity_rejects.load(Ordering::Relaxed),
            ),
            (
                "closed",
                self.udp_bindings.closed_rejects.load(Ordering::Relaxed),
            ),
            (
                "too_large",
                self.udp_bindings.too_large_rejects.load(Ordering::Relaxed),
            ),
        ] {
            let _ = writeln!(
                output,
                "kxed_udp_binding_admission_reject_total{{reason=\"{reason}\"}} {value}"
            );
        }
        let _ = writeln!(output, "# TYPE kxed_handler_panic_total counter");
        let _ = writeln!(
            output,
            "kxed_handler_panic_total {}",
            self.handler_panic.load(Ordering::Relaxed)
        );
        recorder::render_into(&mut output);
        if let Some(render) = &self.metrics_override {
            let custom = render();
            if !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&custom);
            if !output.ends_with('\n') {
                output.push('\n');
            }
        }
        output
    }

    #[cfg(not(feature = "livewire"))]
    fn render_livewire_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "livewire")]
    fn render_livewire_metrics(&self, output: &mut String) {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        let forward = self
            .plugin_state
            .get::<crate::plugins::livewire::LivewireForward>();
        match forward {
            Some(forward) => {
                output.push_str(&forward.metrics().render());
                output.push_str(&forward.stage().render());
            }
            None => {
                output.push_str(&livewire::idle_metrics());
            }
        }
    }

    fn render_plugin_metrics(&self, output: &mut String) {
        let Some(lifecycle) = &self.plugin_lifecycle else {
            return;
        };
        let current = lifecycle.phase();
        let _ = writeln!(output, "# TYPE kxed_lifecycle_phase gauge");
        for phase in LifecyclePhase::ALL {
            let _ = writeln!(
                output,
                "kxed_lifecycle_phase{{phase=\"{}\"}} {}",
                phase.as_str(),
                u8::from(phase == current)
            );
        }
        let Some(readiness) = &self.plugin_readiness else {
            return;
        };
        let _ = writeln!(output, "# TYPE kxed_plugin_ready gauge");
        let _ = writeln!(output, "# TYPE kxed_plugin_failure_total counter");
        for status in readiness.statuses() {
            let plugin = metric_label(status.plugin);
            let _ = writeln!(
                output,
                "kxed_plugin_ready{{plugin=\"{plugin}\"}} {}",
                u8::from(status.ready)
            );
            let _ = writeln!(
                output,
                "kxed_plugin_failure_total{{plugin=\"{plugin}\"}} {}",
                status.failure_count
            );
        }
    }
}

fn metric_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}
