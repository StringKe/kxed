use kxed::plugin::{Plugin, PluginDependencies, PluginFuture, PluginStart};
use kxed::{App, RuntimeConfig};
use kxed_presence::{PresencePlugin, PresenceService};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct PresenceConsumer {
    observed: Arc<AtomicBool>,
}

impl Plugin for PresenceConsumer {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<PresencePlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let service = ctx.require_state::<PresenceService>()?;
            self.observed
                .store(service.runtime().fabric.is_running(), Ordering::Release);
            Ok(())
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_assembly_reuses_the_public_presence_plugin() {
    let observed = Arc::new(AtomicBool::new(false));
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .plugin(PresenceConsumer {
            observed: observed.clone(),
        })
        .start()
        .await
        .unwrap();

    assert!(observed.load(Ordering::Acquire));
    running.shutdown().await.unwrap();
}
