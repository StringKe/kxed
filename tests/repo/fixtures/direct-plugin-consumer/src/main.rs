use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginBuild, PluginDependencies, PluginFuture, PluginManager,
    PluginStart,
};
use kxed_core::{ConfigLoader, ConfigRepository, ProcessTopology};
use kxed_livecell::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, ComponentFuture, Effect,
    EventContext, Html, LiveComponent, LivecellRuntime, MountContext, RenderContext, Viewer,
    PROTOCOL_VERSION,
};
use kxed_plugin_cache::{CacheKey, CachePlugin, CacheValue, LocalCache};
use serde_json::json;
use std::sync::Arc;

struct ConsumerState {
    cache: Arc<LocalCache>,
}

struct ConsumerPlugin {
    repository: Option<ConfigRepository>,
}

struct DirectPage {
    visits: u64,
}

impl LiveComponent for DirectPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        assert_eq!(context.path(), "/direct");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != "visit" {
                return Err("unexpected event".to_string());
            }
            self.visits += 1;
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&format!("visits={}", self.visits))
    }
}

impl Plugin for ConsumerPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<CachePlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> kxed_core::plugin::PluginResult {
        let repository = self.repository.take().expect("config repository");
        ctx.provide(repository)?;
        // 没有 Fabric 的 assembly 就是 N=1，官方 plugin 的进程内 store 据此判定自己不是降级语义。
        ctx.provide(ProcessTopology::default())?;
        Ok(())
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let cache = ctx.state::<LocalCache>()?;
            ctx.provide(ConsumerState { cache })?;
            Ok(())
        })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository = ConfigLoader::new()
        .read_files(false)
        .read_dotenv(false)
        .read_process_environment(false)
        .load()?;
    let mut manager = PluginManager::new();
    manager.register(CachePlugin::new())?;
    manager.register(ConsumerPlugin {
        repository: Some(repository),
    })?;
    manager.boot().await?;

    assert!(manager.readiness().is_ready());
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Ready);
    let consumer = manager.app_state().require::<ConsumerState>()?;
    let key: CacheKey = Arc::from("direct:consumer");
    let value: CacheValue = Arc::from(&b"composable"[..]);
    consumer.cache.insert(key.clone(), value.clone()).await;
    let loaded = consumer.cache.get(&key).await.expect("cache value");
    assert!(Arc::ptr_eq(&value, &loaded));

    manager.shutdown().await?;
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(consumer.cache.get(&key).await.is_none());

    let livecell = LivecellRuntime::default();
    livecell.page("/direct", || DirectPage { visits: 0 })?;
    let viewer = Viewer::anonymous();
    let mounted = livecell.mount("/direct", None, viewer.clone()).await?;
    let response = livecell
        .handle(
            ClientMessage {
                version: PROTOCOL_VERSION,
                connection: mounted.connection.clone(),
                page: mounted.page.clone(),
                guard: None,
                csrf: mounted.csrf.clone(),
                revision: mounted.revision,
                event_id: "direct-visit".to_string(),
                kind: ClientKind::Event,
                target: "visit".to_string(),
                payload: json!({}),
                updates: Vec::new(),
                calls: vec![ComponentCall {
                    method: "visit".to_string(),
                    params: Vec::new(),
                    metadata: json!(null),
                }],
            },
            &viewer,
        )
        .await?;
    assert!(
        matches!(&response.effects[0], Effect::Morph { target, html } if target == &mounted.page && html.contains("visits=1"))
    );
    livecell.shutdown().await?;
    println!("PASS: direct core, cache, Livecell, and consumer plugin composition");
    Ok(())
}
