//! 账本运行时 Prometheus / `metrics` 指标埋点。

use metrics::{counter, histogram};

/// 记录一次成功落盘的批提交及其包含的请求批次数。
pub fn record_batch_committed(batch_items: usize) {
    counter!("kxed_ledger_batches_total").increment(1);
    histogram!("kxed_ledger_batch_size").record(batch_items as f64);
}

/// 记录一次冷账户或冷单存储回查。
pub fn record_cold_load(kind: &'static str) {
    counter!("kxed_ledger_cold_loads_total", "kind" => kind).increment(1);
}

/// 记录一次持久化提交失败。
pub fn record_commit_failure() {
    counter!("kxed_ledger_commit_failure_total").increment(1);
}

/// 记录一次因落盘不确定或 Fencing 过期触发的分片内存驱逐。
pub fn record_shard_eviction(reason: &'static str) {
    counter!("kxed_ledger_shard_evictions_total", "reason" => reason).increment(1);
}
