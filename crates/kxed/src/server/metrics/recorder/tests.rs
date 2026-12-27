use super::render::render_state;
use super::storage::{LocalPrometheusRecorder, MAX_PENDING_SAMPLES, RecorderState};
use super::summary::RollingSummary;
use crate::server::boot_runtime;
use kxed_runtime::fabric::FabricSettings as InternalFabricConfig;
use metrics::{Key, KeyName, Label, Metadata, Recorder as _, SharedString};
use std::sync::Arc;
use std::time::{Duration, Instant};

async fn runtime() -> Arc<crate::server::Runtime> {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime")
}

/// 应用只用 `metrics::counter!` 埋点，不做任何 exporter 配置，数据就必须出现在 /metrics。
#[tokio::test]
async fn application_counters_reach_the_metrics_text() {
    let runtime = runtime().await;
    metrics::counter!("recorder_probe_total").increment(3);

    let output = runtime.render_metrics();
    assert!(
        output.contains("recorder_probe_total 3"),
        "application counter missing from /metrics: {output}"
    );
    assert!(output.contains("kxed_ready 0"));
    assert!(output.contains("kxed_handler_panic_total 0"));
    assert!(output.ends_with('\n'));

    runtime.shutdown().await.expect("shutdown");
}

/// 应用埋点插在框架文本和 custom renderer 之间，拼接不能粘行，custom renderer 仍是最后一段。
#[tokio::test]
async fn appended_sections_keep_valid_exposition_format() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let renderer: crate::protocol::http::MetricsRenderer =
        Arc::new(|| "kxed_custom_probe 7\n".to_string());
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), Some(renderer))
        .await
        .expect("runtime");
    metrics::counter!("recorder_format_probe_total").increment(1);

    let output = runtime.render_metrics();
    assert!(output.contains("recorder_format_probe_total 1"));
    assert!(output.ends_with("kxed_custom_probe 7\n"));
    for line in output.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let value = line
            .rsplit(' ')
            .next()
            .expect("sample line carries a value");
        assert!(
            value.parse::<f64>().is_ok(),
            "malformed exposition line: {line}"
        );
    }

    runtime.shutdown().await.expect("shutdown");
}

/// `APP_SLOT` 允许同一进程顺序运行多个 App，第二次组装不能因为 recorder 已安装而失败。
#[tokio::test]
async fn sequential_runtimes_reuse_the_installed_recorder() {
    let first = runtime().await;
    first.shutdown().await.expect("first shutdown");

    let second = runtime().await;
    metrics::counter!("recorder_second_runtime_total").increment(1);
    assert!(
        second
            .render_metrics()
            .contains("recorder_second_runtime_total 1")
    );

    second.shutdown().await.expect("second shutdown");
}

#[test]
fn counter_monotonicity_gauge_and_histogram_render_contract() {
    let state = Arc::new(RecorderState::default());
    let recorder = LocalPrometheusRecorder::new(Arc::clone(&state));
    let metadata = Metadata::new(module_path!(), metrics::Level::INFO, None);

    recorder.describe_counter(
        KeyName::from("app_req_total"),
        None,
        SharedString::from("Total requests\nline2"),
    );
    let counter_key = Key::from_parts("app_req_total", vec![Label::new("path", "/a\"b")]);
    let counter = recorder.register_counter(&counter_key, &metadata);
    counter.increment(5);
    counter.absolute(3);
    counter.absolute(9);

    let gauge_key = Key::from_name("app_inflight");
    let gauge = recorder.register_gauge(&gauge_key, &metadata);
    gauge.set(10.0);
    gauge.increment(2.5);
    gauge.decrement(1.5);

    let hist_key = Key::from_name("app_latency_seconds");
    let hist = recorder.register_histogram(&hist_key, &metadata);
    for value in [0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0] {
        hist.record(value);
    }

    state.drain_histograms();
    let rendered = render_state(&state);
    assert!(rendered.contains("# HELP app_req_total Total requests\\nline2\n"));
    assert!(rendered.contains("app_req_total{path=\"/a\\\"b\"} 9\n"));
    assert!(rendered.contains("app_inflight 11\n"));
    assert!(rendered.contains("# TYPE app_latency_seconds summary\n"));
    assert!(rendered.contains("app_latency_seconds_count 7\n"));
    assert!(rendered.contains("app_latency_seconds_sum 3.91\n"));
}

#[test]
fn rolling_summary_quantiles_are_monotonic_and_accurate() {
    let mut summary = RollingSummary::default();
    let base = Instant::now();
    for i in 1..=1000 {
        summary.record(i as f64, base);
    }
    let snap = summary.snapshot(base);
    assert_eq!(snap.count, 1000);
    assert!((snap.sum - 500_500.0).abs() < 1e-6);

    for pair in snap.quantiles.windows(2) {
        assert!(
            pair[0].1 <= pair[1].1,
            "quantiles must be monotonic: {:?}",
            snap.quantiles
        );
    }
    let q0 = snap.quantiles[0].1;
    let q50 = snap.quantiles[1].1;
    let q99 = snap.quantiles[4].1;
    let q100 = snap.quantiles[6].1;
    assert_eq!(q0, 1.0);
    assert_eq!(q100, 1000.0);
    assert!((q50 - 500.0).abs() / 500.0 < 0.02, "q50={q50}");
    assert!((q99 - 990.0).abs() / 990.0 < 0.02, "q99={q99}");

    // 超过 60s 滚动窗口后分位数归零，累计 count/sum 保持单调不减。
    let expired = summary.snapshot(base + Duration::from_secs(65));
    assert_eq!(expired.count, 1000);
    assert!((expired.sum - 500_500.0).abs() < 1e-6);
    assert!(expired.quantiles.iter().all(|&(_, value)| value == 0.0));
}

#[test]
fn histogram_slot_bounds_pending_buffer_and_preserves_snapshot_accuracy() {
    let state = Arc::new(RecorderState::default());
    let recorder = LocalPrometheusRecorder::new(Arc::clone(&state));
    let metadata = Metadata::new(module_path!(), metrics::Level::INFO, None);
    let key = Key::from_name("bounded_latency_seconds");
    let hist = recorder.register_histogram(&key, &metadata);
    let slot = state.get_or_register_histogram(&key);

    let total = MAX_PENDING_SAMPLES * 2 + 37;
    for i in 1..=total {
        hist.record(i as f64);
        assert!(
            slot.pending_len() <= MAX_PENDING_SAMPLES,
            "pending len exceeded bound at sample {i}: {}",
            slot.pending_len()
        );
    }
    assert_eq!(slot.pending_len(), 37);
    assert!(
        slot.pending_capacity() <= MAX_PENDING_SAMPLES,
        "pending capacity exceeded bound: {}",
        slot.pending_capacity()
    );

    let expected_sum = (total as f64) * ((total + 1) as f64) * 0.5;
    let snap = slot.snapshot(Instant::now());
    assert_eq!(slot.pending_len(), 0);
    assert_eq!(snap.count, total as u64);
    assert!((snap.sum - expected_sum).abs() < 1e-3);
    for pair in snap.quantiles.windows(2) {
        assert!(
            pair[0].1 <= pair[1].1,
            "quantiles must be monotonic: {:?}",
            snap.quantiles
        );
    }
    assert_eq!(snap.quantiles[0].1, 1.0);
    assert_eq!(snap.quantiles[6].1, total as f64);
    let expected_q50 = (total as f64) * 0.5;
    let expected_q99 = (total as f64) * 0.99;
    assert!(
        (snap.quantiles[1].1 - expected_q50).abs() / expected_q50 < 0.02,
        "q50={}",
        snap.quantiles[1].1
    );
    assert!(
        (snap.quantiles[4].1 - expected_q99).abs() / expected_q99 < 0.02,
        "q99={}",
        snap.quantiles[4].1
    );

    let rendered = render_state(&state);
    assert!(rendered.contains(&format!("bounded_latency_seconds_count {total}\n")));
}

#[test]
fn histogram_slot_record_many_respects_pending_bound_and_accuracy() {
    let state = Arc::new(RecorderState::default());
    let recorder = LocalPrometheusRecorder::new(Arc::clone(&state));
    let metadata = Metadata::new(module_path!(), metrics::Level::INFO, None);
    let key = Key::from_name("bounded_batch_seconds");
    let hist = recorder.register_histogram(&key, &metadata);
    let slot = state.get_or_register_histogram(&key);

    hist.record(1.0);
    hist.record_many(10.0, MAX_PENDING_SAMPLES * 3);
    hist.record_many(100.0, 5);

    assert!(
        slot.pending_len() <= MAX_PENDING_SAMPLES,
        "pending len exceeded bound: {}",
        slot.pending_len()
    );
    assert!(
        slot.pending_capacity() <= MAX_PENDING_SAMPLES,
        "pending capacity exceeded bound: {}",
        slot.pending_capacity()
    );

    state.drain_histograms();
    assert_eq!(slot.pending_len(), 0);

    let expected_count = (1 + MAX_PENDING_SAMPLES * 3 + 5) as u64;
    let expected_sum = 1.0 + 10.0 * ((MAX_PENDING_SAMPLES * 3) as f64) + 500.0;
    let snap = slot.snapshot(Instant::now());
    assert_eq!(snap.count, expected_count);
    assert!((snap.sum - expected_sum).abs() < 1e-3);
    assert_eq!(snap.quantiles[0].1, 1.0);
    assert!((snap.quantiles[1].1 - 10.0).abs() / 10.0 < 0.02);
    assert_eq!(snap.quantiles[6].1, 100.0);
}
