use super::admission::HTTP_OPERATIONS_CAPACITY;
use super::types::Runtime;
use crate::plugin::LifecyclePhase;
use std::fmt::Write as _;
use std::sync::atomic::Ordering;

pub(crate) mod build_info;
pub(crate) mod http;
pub(crate) mod http_latency;
mod log_drops;
pub(crate) mod model;
mod official;
pub(crate) mod receiver_rejects;
pub(crate) mod recorder;
pub(crate) mod shutdown;
mod sink;

#[cfg(feature = "otel")]
pub(crate) use sink::{install_sink, uninstall_sink, MetricSink};
pub(crate) use sink::{record_http_duration, record_http_finished, record_http_started};

/// 写一个 family 的 `# HELP` 与 `# TYPE` 头。
pub(crate) fn write_family(output: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(output, "# HELP {name} {help}");
    let _ = writeln!(output, "# TYPE {name} {kind}");
}

fn write_scalar(
    output: &mut String,
    name: &str,
    kind: &str,
    help: &str,
    value: impl std::fmt::Display,
) {
    write_family(output, name, kind, help);
    let _ = writeln!(output, "{name} {value}");
}

impl Runtime {
    /// 持有业务请求 permit 的 HTTP 请求数，与 kxed_http_request_in_flight 同一个数。
    pub(crate) fn http_in_flight(&self) -> usize {
        self.limits
            .http_max_in_flight
            .saturating_sub(self.http_request_slots.available_permits())
    }

    /// kxed_http_responses_total 按 1xx..5xx 的累计值。
    pub(crate) fn http_responses_by_class(&self) -> [u64; 5] {
        std::array::from_fn(|index| self.http_responses.0[index].load(Ordering::Relaxed))
    }

    /// 采集统一结构化指标快照，供 Prometheus `/metrics` 与 OTLP 导出共同消费。
    pub(crate) fn collect_metrics(&self) -> model::MetricsSnapshot {
        model::MetricsSnapshot::from_rendered(self.render_metrics_text())
    }

    pub(crate) fn render_metrics(&self) -> String {
        self.collect_metrics().into_prometheus_text()
    }

    fn render_metrics_text(&self) -> String {
        let mut output = self.fabric.render_metrics();
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        build_info::render(&mut output, &self.app_version, &self.app_revision);
        write_scalar(
            &mut output,
            "kxed_ready",
            "gauge",
            "1 when /readyz answers 200.",
            u8::from(self.is_ready()),
        );
        write_scalar(
            &mut output,
            "kxed_placement_readiness",
            "gauge",
            "1 when the Fabric placement view agrees with enough peers.",
            u8::from(self.placement_is_ready()),
        );
        self.render_plugin_metrics(&mut output);
        self.remote_task_rejects.render(
            &mut output,
            "kxed_task_remote_reject_total",
            "Remote Task executions refused by this receiver, by reason.",
        );
        output.push_str(
            &self
                .plugin_state
                .get::<kxed_runtime::task::TaskService>()
                .map(|service| service.render_metrics())
                .unwrap_or_else(kxed_runtime::task::TaskService::idle_metrics),
        );
        output.push_str(
            &self
                .plugin_state
                .get::<kxed_runtime::resident::ResidentService>()
                .map(|service| service.render_metrics())
                .unwrap_or_else(kxed_runtime::resident::ResidentService::idle_metrics),
        );
        self.render_livecell_metrics(&mut output);
        self.render_official_plugin_metrics(&mut output);
        crate::mailbox::render_dispatch_metrics(&mut output);
        self.connection_push_rejects.render(
            &mut output,
            "kxed_connection_push_reject_total",
            "Pushes to a connection owned by this process that were refused, by reason.",
        );
        write_scalar(
            &mut output,
            "kxed_connection_wire_drop_total",
            "counter",
            "Connection frames dropped because they could not be encoded for the wire.",
            self.presence.conns.wire_drop_total(),
        );
        output.push_str(&self.presence.render_metrics());
        self.connection_admission_rejects.render(&mut output);
        write_scalar(
            &mut output,
            "kxed_connection_limit",
            "gauge",
            "server.connections.max: WebSocket and business TCP connection slots.",
            self.connection_capacity,
        );
        write_scalar(
            &mut output,
            "kxed_connection_in_flight",
            "gauge",
            "WebSocket and business TCP connection slots in use.",
            self.connections_open(),
        );
        crate::protocol::render_read_timeout_metrics(&mut output);
        let http_in_flight = self.http_in_flight();
        write_scalar(
            &mut output,
            "kxed_http_request_in_flight",
            "gauge",
            "Business HTTP requests holding a request permit.",
            http_in_flight,
        );
        write_scalar(
            &mut output,
            "kxed_http_request_limit",
            "gauge",
            "server.http.max_in_flight.",
            self.limits.http_max_in_flight,
        );
        self.http_request_admission_rejects.render(
            &mut output,
            "kxed_http_request_admission_reject_total",
            "Business HTTP requests refused at admission, by reason.",
        );
        self.http_responses.render(&mut output);
        self.http_request_abandons.render(&mut output);
        self.shutdown_metrics.render(&mut output);
        self.http_handler_timeouts.render(&mut output);
        self.http_latency.render(&mut output);
        let operations_in_flight =
            HTTP_OPERATIONS_CAPACITY.saturating_sub(self.http_operations_slots.available_permits());
        write_scalar(
            &mut output,
            "kxed_http_operation_in_flight",
            "gauge",
            "Requests to /healthz, /readyz and /metrics holding an operations permit.",
            operations_in_flight,
        );
        write_scalar(
            &mut output,
            "kxed_http_operation_limit",
            "gauge",
            "Operations permit capacity shared by probes and scrapes.",
            HTTP_OPERATIONS_CAPACITY,
        );
        self.http_operations_admission_rejects.render(
            &mut output,
            "kxed_http_operation_admission_reject_total",
            "Operations requests refused at admission, by reason.",
        );
        self.topics.render_metrics(&mut output);
        output.push_str(&self.events.render_metrics());
        self.udp_inbound.render(&mut output);
        crate::protocol::render_protocol_metrics(&mut output);
        crate::protocol::render_linger_metrics(&mut output);
        crate::protocol::render_write_timeout_metrics(&mut output);
        crate::protocol::render_listener_error_metrics(&mut output);
        crate::protocol::tls::render_tls_metrics(&mut output);
        crate::outbound::render_outbound_metrics(&mut output);
        write_scalar(
            &mut output,
            "kxed_udp_bindings",
            "gauge",
            "UDP sources currently bound to a uid.",
            self.udp_bindings.count(),
        );
        write_scalar(
            &mut output,
            "kxed_udp_binding_limit",
            "gauge",
            "server.udp.max_bindings.",
            self.limits.udp_max_bindings,
        );
        write_family(
            &mut output,
            "kxed_udp_reply_reject_total",
            "counter",
            "UDP replies refused before the source was bound, by reason.",
        );
        let _ = writeln!(
            output,
            "kxed_udp_reply_reject_total{{reason=\"amplification\"}} {}",
            self.udp_reply_amplification.load(Ordering::Relaxed)
        );
        write_family(
            &mut output,
            "kxed_udp_binding_admission_reject_total",
            "counter",
            "UDP bind requests refused, by reason.",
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
        write_scalar(
            &mut output,
            "kxed_handler_panic_total",
            "counter",
            "Handler panics caught by the framework across HTTP, WebSocket, TCP, UDP and dispatch.",
            self.handler_panic.load(Ordering::Relaxed),
        );
        log_drops::render(
            &mut output,
            crate::logging::installed_drop_counter().as_ref(),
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

    #[cfg(not(feature = "livecell"))]
    fn render_livecell_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "livecell")]
    fn render_livecell_metrics(&self, output: &mut String) {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        let forward = self
            .plugin_state
            .get::<crate::plugins::livecell::LivecellForward>();
        match forward {
            Some(forward) => {
                output.push_str(&forward.render_metrics());
            }
            None => {
                output.push_str(&crate::plugins::livecell::idle_metrics());
            }
        }
        let runtime = self
            .plugin_state
            .get::<crate::plugins::livecell::LivecellRuntime>();
        output.push_str(&crate::plugins::livecell::runtime_metrics(
            runtime.as_deref(),
        ));
    }

    fn render_plugin_metrics(&self, output: &mut String) {
        let Some(lifecycle) = &self.plugin_lifecycle else {
            return;
        };
        let current = lifecycle.phase();
        write_family(
            output,
            "kxed_lifecycle_phase",
            "gauge",
            "1 for the current plugin lifecycle phase.",
        );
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
        let statuses = readiness.statuses();
        write_family(
            output,
            "kxed_plugin_ready",
            "gauge",
            "1 when the plugin reports ready.",
        );
        for status in &statuses {
            let _ = writeln!(
                output,
                "kxed_plugin_ready{{name=\"{}\"}} {}",
                metric_label(status.plugin),
                u8::from(status.ready)
            );
        }
        write_family(
            output,
            "kxed_plugin_failure_total",
            "counter",
            "Readiness failures reported by the plugin.",
        );
        for status in &statuses {
            let _ = writeln!(
                output,
                "kxed_plugin_failure_total{{name=\"{}\"}} {}",
                metric_label(status.plugin),
                status.failure_count
            );
        }
    }
}

pub(crate) fn metric_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}
