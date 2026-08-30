#![cfg(feature = "livewire")]

use kxed::plugins::livewire::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivewirePlugin,
    RenderContext, RuntimeConfig as LivewireRuntimeConfig, Viewer,
};
use kxed::{App, RuntimeConfig};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct ExpiringPage(Arc<AtomicUsize>);

impl LiveComponent for ExpiringPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("expiring")
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.0.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_managed_sweep_expires_an_unconnected_page() {
    let drops = Arc::new(AtomicUsize::new(0));
    let component_drops = drops.clone();
    let plugin = LivewirePlugin::with_config(LivewireRuntimeConfig {
        resume_ttl: Duration::from_millis(5),
        sweep_interval: Duration::from_millis(5),
        ..LivewireRuntimeConfig::default()
    })
    .unwrap()
    .page("/expiring", move || ExpiringPage(component_drops.clone()))
    .unwrap();
    let livewire = plugin.runtime();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    livewire
        .mount("/expiring", None, Viewer::anonymous())
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(1), async {
        while drops.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("managed Livewire sweep");
    assert_eq!(drops.load(Ordering::Acquire), 1);
    assert_eq!(livewire.sweep_expired().await, 0);
    running.shutdown().await.unwrap();
    assert_eq!(drops.load(Ordering::Acquire), 1);
}
