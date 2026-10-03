//! 进程内限流在集群中会按进程数放大上限，启动时或加入集群时写一条 warn。

use crate::SecurityPlugin;
use kxed_core::testing::PluginHarness;
use kxed_core::ProcessTopology;
use std::sync::atomic::{AtomicUsize, Ordering};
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

#[tokio::test]
async fn process_local_rate_limits_warn_once_the_process_is_clustered() {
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
    topology.mark_clustered();
    topology.mark_clustered();
    assert_eq!(warnings.count(), 1);
    running.shutdown().await.unwrap();

    let mut running = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap();
    assert_eq!(warnings.count(), 2);
    running.shutdown().await.unwrap();
}
