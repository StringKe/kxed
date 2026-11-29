//! `kxed-plugins::batch_ingest` 集成测试：三触发刷批、双背压、退避重试、二分拆条隔离、优雅停机零丢数排空与指标。

mod backpressure;
mod lifecycle_and_metrics;
mod retry_and_isolation;
mod support;
mod triggers;
