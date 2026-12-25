//! 优雅停机有界排空、多管道隔离、插件预检与 Prometheus 指标端到端集成测试。

use crate::support::{RecordingSink, TrackEvent};
use async_trait::async_trait;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, ProcessLocalSurface, ProcessTopology, StatusCode};
use kxed_plugins::batch_ingest::{
    AppCtxBatchIngest, BatchFlushError, BatchIngestError, BatchIngestPlugin, BatchIngestService,
    BatchPipelineOptions, BatchPipelineSpec, BatchSink,
};
use metrics::{Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit};
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

const VERY_LONG_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct AuditEntry {
    actor: String,
    action: String,
}

#[derive(Clone, Default)]
struct AuditSink {
    entries: Arc<Mutex<Vec<AuditEntry>>>,
}

#[async_trait]
impl BatchSink<AuditEntry> for AuditSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<AuditEntry>) -> Result<(), BatchFlushError> {
        self.entries.lock().extend(batch);
        Ok(())
    }
}

#[tokio::test]
async fn graceful_shutdown_drains_all_buffered_items_without_loss_and_rejects_new_enqueues() {
    let sink = RecordingSink::new();
    let spec = BatchPipelineSpec::new("events", sink.clone()).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(500)
            .with_max_batch_bytes(1024 * 1024)
            .with_flush_interval(VERY_LONG_INTERVAL),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let service = ctx.batch_ingest().unwrap();
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    for id in 1..=123 {
        ingester
            .enqueue(TrackEvent::good(id, format!("evt-{id}")))
            .await
            .unwrap();
    }
    assert_eq!(ingester.snapshot().buffered_items, 123);
    assert!(sink.all_items().is_empty());

    service.begin_drain();
    assert!(ingester.is_draining());
    let rejected = ingester
        .enqueue(TrackEvent::good(999, "late"))
        .await
        .unwrap_err();
    assert!(matches!(rejected, BatchIngestError::Draining { .. }));
    let http = AppErr::from(rejected);
    assert_eq!(http.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(http.code(), Some("batch_ingest_draining"));

    running.shutdown().await.unwrap();

    let flushed_ids: Vec<u64> = sink.all_items().into_iter().map(|item| item.id).collect();
    assert_eq!(flushed_ids, (1..=123).collect::<Vec<_>>());
    let final_snapshot = ingester.snapshot();
    assert_eq!(final_snapshot.buffered_items, 0);
    assert_eq!(final_snapshot.buffered_bytes, 0);
}

#[tokio::test]
async fn multiple_named_pipelines_stay_isolated_and_validate_types() {
    let event_sink = RecordingSink::new();
    let audit_sink = AuditSink::default();
    let plugin = BatchIngestPlugin::new()
        .with_pipeline_spec(
            BatchPipelineSpec::new("events", event_sink.clone())
                .with_options(BatchPipelineOptions::new().with_max_batch_items(2)),
        )
        .with_pipeline("audit", audit_sink.clone());

    let topology = ProcessTopology::cluster();
    topology.allow_process_local(ProcessLocalSurface::BatchIngest);
    let mut running = PluginHarness::new()
        .topology(topology)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let service = ctx.batch_ingest().unwrap();
    assert_eq!(
        service.pipeline_names(),
        vec!["audit".to_owned(), "events".to_owned()]
    );

    let event_ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();
    let audit_ingester = ctx.batch_ingester::<AuditEntry>("audit").unwrap();

    event_ingester
        .try_enqueue(TrackEvent::good(1, "click"))
        .unwrap();
    audit_ingester
        .enqueue(AuditEntry {
            actor: "admin".to_owned(),
            action: "login".to_owned(),
        })
        .await
        .unwrap();

    let wrong_type = ctx.batch_ingester::<AuditEntry>("events").err().unwrap();
    assert!(matches!(
        wrong_type,
        BatchIngestError::PipelineTypeMismatch { .. }
    ));
    let missing = ctx.batch_ingester::<TrackEvent>("unknown").err().unwrap();
    assert!(matches!(missing, BatchIngestError::PipelineNotFound { .. }));

    running.shutdown().await.unwrap();

    assert_eq!(event_sink.all_items().len(), 1);
    assert_eq!(audit_sink.entries.lock().len(), 1);
}

#[tokio::test]
async fn duplicate_or_invalid_pipeline_names_fail_config_check() {
    let dup = BatchIngestPlugin::new()
        .with_pipeline("events", RecordingSink::new())
        .with_pipeline("events", RecordingSink::new());
    let dup_err = PluginHarness::new().plugin(dup).boot().await.err().unwrap();
    assert!(dup_err.to_string().contains("duplicate"), "{dup_err}");

    let bad_name = BatchIngestPlugin::new().with_pipeline("Bad Name!", RecordingSink::new());
    let name_err = PluginHarness::new()
        .plugin(bad_name)
        .boot()
        .await
        .err()
        .unwrap();
    assert!(name_err.to_string().contains("pipeline name"), "{name_err}");
}

#[derive(Default)]
struct CaptureRecorder(Mutex<BTreeSet<String>>);

impl CaptureRecorder {
    fn insert_key(&self, key: &Key) {
        let labels: Vec<String> = key
            .labels()
            .map(|label| format!("{}={}", label.key(), label.value()))
            .collect();
        self.0
            .lock()
            .insert(format!("{}{{{}}}", key.name(), labels.join(",")));
    }
}

impl Recorder for CaptureRecorder {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
        self.insert_key(key);
        Counter::noop()
    }

    fn register_gauge(&self, key: &Key, _: &Metadata<'_>) -> Gauge {
        self.insert_key(key);
        Gauge::noop()
    }

    fn register_histogram(&self, key: &Key, _: &Metadata<'_>) -> Histogram {
        self.insert_key(key);
        Histogram::noop()
    }
}

#[test]
fn end_to_end_pipeline_emits_expected_prometheus_metrics() {
    let recorder = CaptureRecorder::default();
    let sink = RecordingSink::new();
    let spec = BatchPipelineSpec::new("metrics_pipe", sink.clone())
        .with_options(BatchPipelineOptions::new().with_max_batch_items(2));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let seen = metrics::with_local_recorder(&recorder, || {
        rt.block_on(async {
            let mut running = PluginHarness::new()
                .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
                .boot()
                .await
                .unwrap();
            let service = running.require_state::<BatchIngestService>().unwrap();
            let ingester = service.ingester::<TrackEvent>("metrics_pipe").unwrap();
            ingester
                .enqueue_many(vec![TrackEvent::good(1, "a"), TrackEvent::good(2, "b")])
                .await
                .unwrap();
            ingester.flush().await.unwrap();
            running.shutdown().await.unwrap();
        });
        recorder.0.lock().clone()
    });

    assert!(
        seen.contains("kxed_batch_ingest_enqueue_total{name=metrics_pipe,outcome=accepted}"),
        "{seen:?}"
    );
    assert!(
        seen.contains("kxed_batch_ingest_flush_total{name=metrics_pipe,outcome=ok}"),
        "{seen:?}"
    );
    assert!(
        seen.contains("kxed_batch_ingest_flush_duration_seconds{name=metrics_pipe}"),
        "{seen:?}"
    );
    assert!(
        seen.contains("kxed_batch_ingest_buffered_items{name=metrics_pipe}"),
        "{seen:?}"
    );
    assert!(
        seen.contains("kxed_batch_ingest_buffered_bytes{name=metrics_pipe}"),
        "{seen:?}"
    );
}

#[tokio::test]
async fn clustered_memory_pipeline_is_refused_unless_acknowledged() {
    let sink = RecordingSink::new();
    let error = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(BatchIngestPlugin::new().with_pipeline("events", sink.clone()))
        .boot()
        .await
        .err()
        .expect("clustered memory batch_ingest must fail closed");
    assert!(error.to_string().contains("batch_ingest"), "{error}");

    let acknowledged = ProcessTopology::cluster();
    acknowledged.allow_process_local(ProcessLocalSurface::BatchIngest);
    let mut running = PluginHarness::new()
        .topology(acknowledged)
        .plugin(BatchIngestPlugin::new().with_pipeline("events", sink))
        .boot()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}

#[test]
fn batch_locality_follows_resolved_backends_in_any_pipeline_order() {
    use kxed_core::ConfigLoader;
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    use kxed_plugins::batch_ingest::BatchIngestBackendKind::{Memory, Redis};

    let choices = [None, Some(Memory), Some(Redis)];
    for (backend, default) in [("memory", Memory), ("redis", Redis), ("valkey", Redis)] {
        let config = ConfigLoader::testing()
            .with_override("batch_ingest.backend", backend)
            .unwrap()
            .load()
            .unwrap();
        let probe = ProcessLocalProbe::new(config, Vec::new());
        for count in 0..=3 {
            for code in 0..choices.len().pow(count) {
                let overrides: Vec<_> = (0..count)
                    .map(|i| choices[(code / choices.len().pow(i)) % choices.len()])
                    .collect();
                let mut plugin = BatchIngestPlugin::new();
                for (i, kind) in overrides.iter().enumerate() {
                    let mut spec =
                        BatchPipelineSpec::new(format!("pipe_{i}"), AuditSink::default())
                            .with_json_codec();
                    if let Some(kind) = kind {
                        spec = spec.with_options(BatchPipelineOptions::new().with_backend(*kind));
                    }
                    plugin = plugin.with_pipeline_spec(spec);
                }
                let expected = overrides.contains(&Some(Memory))
                    || (default == Memory && (overrides.is_empty() || overrides.contains(&None)));
                let usage = plugin.process_local_surfaces(&probe).unwrap();
                assert_eq!(
                    usage.len(),
                    usize::from(expected),
                    "{backend} {overrides:?}"
                );
                if expected {
                    assert_eq!(usage[0].surface, ProcessLocalSurface::BatchIngest);
                }
            }
        }
    }
}
