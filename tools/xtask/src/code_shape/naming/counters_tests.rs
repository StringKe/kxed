use super::counters::failures;

#[test]
fn counter_getters_named_after_the_metric_pass() {
    let source = [
        "impl SessionMetrics {",
        "    pub fn evict_total(&self) -> u64 {",
        "    pub fn backend_error_total(&self, operation: SessionBackendOperation) -> u64 {",
        "    pub fn sweep_failure_total() -> u64 {",
        "    pub fn store_timeout_total(",
        "        &self,",
        "        guard: &str,",
        "        source: AuthStoreOrigin,",
        "    ) -> u64 {",
        "    pub fn decisions_total(&self, guard: &str, outcome: AuthOutcome) -> u64 {",
        "    pub fn render_metrics(&self) -> String {",
        "    pub fn sessions(&self) -> usize {",
        "    pub fn is_process_local_clustered(&self) -> bool {",
        "    pub(crate) fn inbound_drop_count(&self, reason: InboundDrop) -> u64 {",
        "    // pub fn evictions(&self) -> u64 {",
        "}",
        "impl Default for SessionMetrics {",
        "    pub fn evictions(&self) -> u64 {",
        "}",
        "impl MemorySessionStore {",
        "    pub fn evictions(&self) -> u64 {",
        "}",
    ];
    assert_eq!(
        failures("plugins/x/src/metrics.rs", &source),
        Vec::<String>::new()
    );
}

#[test]
fn label_parameters_that_accept_any_text_are_rejected() {
    let source = [
        "impl AuthMetrics {",
        "    pub fn store_timeout_total(&self, guard: impl AsRef<str>, source: &str) -> u64 {",
        "    pub fn decisions_total(&self, guard: impl AsRef<str>, outcome: AuthOutcome) -> u64 {",
        "}",
        "impl SessionMetrics {",
        "    pub fn backend_error_total(",
        "        &self,",
        "        operation: impl Into<String>,",
        "    ) -> u64 {",
        "    pub fn reject_total(&self, reason: String, map: HashMap<String, u64>) -> u64 {",
        "    pub fn queue_total(&self, queue: &str, phase: Phase) -> u64 {",
        "    pub fn with_total(mut self, total: u64) -> Self {",
        "}",
    ];
    let found: Vec<_> = failures("plugins/x/src/metrics.rs", &source)
        .iter()
        .map(|failure| {
            let mut quoted = failure.split('`').skip(1).step_by(2);
            let function = quoted.next().unwrap().to_owned();
            (function, quoted.next().unwrap().to_owned())
        })
        .collect();
    let expected = [
        ("store_timeout_total", "guard"),
        ("store_timeout_total", "source"),
        ("decisions_total", "guard"),
        ("backend_error_total", "operation"),
        ("reject_total", "reason"),
    ];
    assert_eq!(
        found,
        expected.map(|(function, label)| (function.to_owned(), label.to_owned()))
    );
}

#[test]
fn counter_getters_outside_metrics_impls_are_rejected() {
    let source = [
        "static COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];",
        "impl Cause {",
        "    pub fn count(self) -> u64 {",
        "        COUNTS[self as usize].load(Ordering::Relaxed)",
        "    }",
        "}",
        "impl RouteTable {",
        "    pub fn refusals(&self) -> u64 { self.refusals.load(Ordering::Relaxed) }",
        "    pub fn refusal_total(&self) -> u64 {",
        "        self.refusals.load(Ordering::Relaxed)",
        "    }",
        "    fn record(&self, cause: Cause) {",
        "        COUNTS[cause as usize].fetch_add(1, Ordering::Relaxed);",
        "        self.inner",
        "            .refusals",
        "            .fetch_add(1, Ordering::Relaxed);",
        "    }",
        "}",
    ];
    let failures = failures("crates/x/src/routes.rs", &source);
    let names: Vec<_> = failures
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap())
        .collect();
    assert_eq!(names, ["count", "refusals"]);
    assert!(
        failures[0].starts_with("crates/x/src/routes.rs:3: "),
        "{failures:?}"
    );
}

#[test]
fn getters_delegating_to_a_total_getter_are_rejected() {
    let source = [
        "static WRITES: AtomicUsize = AtomicUsize::new(0);",
        "impl LogGuard {",
        "    pub fn dropped_lines(&self) -> u64 {",
        "        self.counter.line_drop_total()",
        "    }",
        "    pub fn drops(&self) -> usize { self.inner.metrics.drop_total(reason) as usize }",
        "    pub fn line_drop_total(&self) -> u64 {",
        "        self.counter.line_drop_total()",
        "    }",
        "    pub fn writes(&self) -> usize {",
        "        WRITES.load(Ordering::Relaxed)",
        "    }",
        "    fn record(&self) {",
        "        WRITES.fetch_add(1, Ordering::Relaxed);",
        "    }",
        "}",
    ];
    let names: Vec<_> = failures("crates/x/src/logging.rs", &source)
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap().to_owned())
        .collect();
    assert_eq!(names, ["dropped_lines", "drops", "writes"]);
}

#[test]
fn delegating_gauges_and_derived_values_pass() {
    let source = [
        "impl PresenceService {",
        "    pub fn online_count(&self) -> usize {",
        "        self.runtime.online_count()",
        "    }",
        "    pub fn backlog(&self) -> u64 {",
        "        let total = self.counter.line_drop_total();",
        "        total - self.seen",
        "    }",
        "    pub fn ratio(&self) -> u64 {",
        "        self.reject_total().saturating_div(self.request_total())",
        "    }",
        "    pub fn label(&self) -> String {",
        "        self.reject_total().to_string()",
        "    }",
        "}",
    ];
    assert_eq!(
        failures("capabilities/x/src/plugin.rs", &source),
        Vec::<String>::new()
    );
}

#[test]
fn gauges_versions_and_private_counters_outside_metrics_impls_pass() {
    let source = [
        "impl FabricHandle {",
        "    pub fn connection_count(&self) -> u64 {",
        "        self.inner.connection_count.load(Ordering::Relaxed)",
        "    }",
        "    pub fn set_connection_count(&self, count: u64) {",
        "        self.inner.connection_count.store(count, Ordering::Relaxed);",
        "    }",
        "    pub fn chitchat_live(&self) -> u64 {",
        "        self.inner.metrics.live_nodes.load(Ordering::Relaxed)",
        "    }",
        "    pub fn reset_peak(&self) -> u64 {",
        "        let live = self.peak.load(Ordering::Relaxed);",
        "        self.peak.store(live, Ordering::Release);",
        "        live",
        "    }",
        "    pub fn in_flight(&self) -> u64 {",
        "        self.in_flight.load(Ordering::Relaxed)",
        "    }",
        "    pub fn digest(&self) -> u64 {",
        "        digest(&self.members.load())",
        "    }",
        "    pub(crate) fn sends(&self) -> u64 {",
        "        self.sends.load(Ordering::Relaxed)",
        "    }",
        "    fn record(&self) {",
        "        self.peak.fetch_add(1, Ordering::Relaxed);",
        "        self.in_flight.fetch_add(1, Ordering::Relaxed);",
        "        self.in_flight.fetch_sub(1, Ordering::Relaxed);",
        "        self.sends.fetch_add(1, Ordering::Relaxed);",
        "    }",
        "}",
        "impl Counted for FabricHandle {",
        "    fn sends(&self) -> u64 {",
        "        self.sends.load(Ordering::Relaxed)",
        "    }",
        "}",
    ];
    assert_eq!(
        failures("crates/x/src/status.rs", &source),
        Vec::<String>::new()
    );
}

#[test]
fn counter_getters_with_other_shapes_are_rejected() {
    let source = [
        "impl AuthMetrics {",
        "    pub fn login_limit_saturation() -> u64 {",
        "    pub fn count(&self, guard: &str, outcome: AuthOutcome) -> u64 {",
        "}",
        "impl<S> StoreMetrics<S> {",
        "    pub fn rejects(",
        "        &self,",
        "        reason: Reason,",
        "    ) -> u64 {",
        "}",
        "    impl Metrics {",
        "        pub fn evictions(&self) -> u64 {",
        "            fn nested() -> u64 {",
        "    }",
    ];
    let failures = failures("plugins/x/src/metrics.rs", &source);
    let names: Vec<_> = failures
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap())
        .collect();
    assert_eq!(
        names,
        ["login_limit_saturation", "count", "rejects", "evictions"]
    );
    assert!(
        failures[0].starts_with("plugins/x/src/metrics.rs:2: "),
        "{failures:?}"
    );
}
