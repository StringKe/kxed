use kxed::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed::App;
use kxed_runtime::presence::{PresencePlugin, PresenceService};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct PresenceConsumer {
    observed: Arc<AtomicBool>,
}

impl Plugin for PresenceConsumer {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<PresencePlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let service = ctx.require_state::<PresenceService>()?;
        self.observed
            .store(service.runtime().fabric.is_running(), Ordering::Release);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_assembly_reuses_the_public_presence_plugin() {
    let observed = Arc::new(AtomicBool::new(false));
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(PresenceConsumer {
            observed: observed.clone(),
        })
        .start()
        .await
        .unwrap();

    assert!(observed.load(Ordering::Acquire));
    running.shutdown().await.unwrap();
}
