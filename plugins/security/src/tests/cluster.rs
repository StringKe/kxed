//! 进程内限流在集群中会按进程数放大上限：启动时已在集群中须显式承认，运行期加入只告警。

use crate::{SecurityMetrics, SecurityPlugin};
use kxed_core::plugin::{Plugin, PluginFuture, PluginShutdown};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::ProcessTopology;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// 只数本 crate 的 warn；`set_default` 装在 current-thread runtime 上，plugin start 在同一线程执行。
#[derive(Clone, Default)]
struct Warnings(Arc<AtomicUsize>);

impl Warnings {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_plugin_security")
    }

    fn event(&self, event: &Event<'_>) {
        if *event.metadata().level() == Level::WARN {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 先于 SecurityPlugin 启动，SecurityPlugin start 失败时由 rollback 调到 shutdown。
struct StartedBefore(Arc<AtomicBool>);

impl Plugin for StartedBefore {
    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        })
    }
}

fn gauge(running: &RunningPluginHarness) -> bool {
    running
        .state::<SecurityMetrics>()
        .unwrap()
        .process_local_clustered()
}

#[tokio::test]
async fn process_local_rate_limits_warn_and_raise_the_gauge_once_the_process_joins_a_cluster() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    let topology = ProcessTopology::single_process();
    let mut running = PluginHarness::new()
        .topology(topology.clone())
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap();
    assert_eq!(warnings.count(), 0);
    assert!(!gauge(&running));
    topology.mark_clustered();
    topology.mark_clustered();
    assert_eq!(warnings.count(), 1);
    assert!(gauge(&running));
    let rendered = running.state::<SecurityMetrics>().unwrap().render_metrics();
    assert!(rendered.contains("kxed_security_rate_limit_process_local_clustered 1\n"));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unacknowledged_clustered_process_fails_start_and_rolls_back() {
    let stopped = Arc::new(AtomicBool::new(false));
    let error = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(StartedBefore(stopped.clone()))
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .err()
        .expect("process-local rate limits in a cluster must be acknowledged");
    let message = error.to_string();
    assert!(
        message.contains("security.rate_limit.per_process_in_cluster"),
        "{message}"
    );
    assert!(message.contains("SecurityPlugin::redis()"), "{message}");
    assert!(stopped.load(Ordering::SeqCst));
}

#[tokio::test]
async fn an_acknowledged_clustered_process_starts_with_a_warning_and_the_gauge_raised() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    let mut running = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .config_override("security.rate_limit.per_process_in_cluster", true)
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap();
    assert_eq!(warnings.count(), 1);
    assert!(gauge(&running));
    running.shutdown().await.unwrap();
}
