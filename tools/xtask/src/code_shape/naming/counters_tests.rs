use super::counters::failures;

#[test]
fn counter_getters_named_after_the_metric_pass() {
    let source = [
        "impl SessionMetrics {",
        "    pub fn evict_total(&self) -> u64 {",
        "    pub fn backend_error_total(&self, operation: &str) -> u64 {",
        "    pub fn sweep_failure_total() -> u64 {",
        "    pub fn store_timeout_total(",
        "        &self,",
        "        guard: impl AsRef<str>,",
        "        source: &str,",
        "    ) -> u64 {",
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
