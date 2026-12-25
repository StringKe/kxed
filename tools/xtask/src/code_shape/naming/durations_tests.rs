use super::durations::failures;

fn names(source: &[&str]) -> Vec<String> {
    failures("capabilities/x/src/storage.rs", source)
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap().to_owned())
        .collect()
}

#[test]
fn millis_and_seconds_fields_and_functions_are_rejected() {
    let source = [
        "pub struct CronAdvance {",
        "    pub next_due_unix_millis: Option<i64>,",
        "    pub(crate) skew_offset_millis: AtomicU64,",
        "    pub idle_seconds: u64,",
        "}",
        "pub fn lease_millis(duration: Duration) -> Result<i64, TaskStoreError> {",
        "pub(super) const fn scheduled_unix_millis(self) -> i64 {",
        "    fn clock_unix_millis(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>>;",
        "fn boot_unix_seconds()",
        "    -> u64",
        "{",
    ];
    assert_eq!(
        names(&source),
        [
            "next_due_unix_millis",
            "skew_offset_millis",
            "idle_seconds",
            "lease_millis",
            "scheduled_unix_millis",
            "clock_unix_millis",
            "boot_unix_seconds",
        ]
    );
    assert!(
        failures("capabilities/x/src/storage.rs", &source)[0]
            .contains("name it `next_due_unix_ms`")
    );
}

#[test]
fn short_suffixes_switches_metric_fields_and_private_fields_pass() {
    let source = [
        "pub struct PlacementMetricsSnapshot {",
        "    pub fence_skew_max_seconds: u64,",
        "    pub next_due_unix_ms: Option<i64>,",
        "    pub idle_secs: u64,",
        "    skew_offset_millis: AtomicU64,",
        "    pub render: fn(&str) -> u64,",
        "}",
        "const GAUGE: &str = \"kxed_placement_fence_skew_max_seconds\";",
        "pub fn with_seconds(self) -> Self {",
        "pub(crate) fn whole_seconds(name: &str, value: Duration) -> Result<(), ConfigError> {",
        "fn render_seconds(out: &mut String, micros: &[AtomicU64]) {",
        "fn system_time_from_millis(millis: u64) -> Option<SystemTime> {",
        "pub fn lease_ms(duration: Duration) -> Result<i64, TaskStoreError> {",
        "// pub fn lease_millis(duration: Duration) -> i64 {",
        "#[cfg(test)]",
        "mod tests {",
        "    fn far_future_millis() -> i64 {",
        "}",
    ];
    assert_eq!(names(&source), Vec::<String>::new());
}
