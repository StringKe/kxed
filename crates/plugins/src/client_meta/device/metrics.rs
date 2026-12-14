//! 设备识别与规则热更新的 Prometheus 指标埋点，遵循 `docs/maintainers/NAMING.md` 第 7 节。

const LOOKUP_TOTAL: &str = "kxed_device_lookup_total";
const CACHE_HIT_TOTAL: &str = "kxed_device_cache_hit_total";
const CACHE_MISS_TOTAL: &str = "kxed_device_cache_miss_total";
const RULES_RELOAD_TOTAL: &str = "kxed_device_rules_reload_total";

pub(crate) fn record_lookup(outcome: &'static str) {
    metrics::counter!(LOOKUP_TOTAL, "outcome" => outcome).increment(1);
}

pub(crate) fn record_cache_hit() {
    metrics::counter!(CACHE_HIT_TOTAL).increment(1);
}

pub(crate) fn record_cache_miss() {
    metrics::counter!(CACHE_MISS_TOTAL).increment(1);
}

pub(crate) fn record_rules_reload(outcome: &'static str) {
    metrics::counter!(RULES_RELOAD_TOTAL, "outcome" => outcome).increment(1);
}
