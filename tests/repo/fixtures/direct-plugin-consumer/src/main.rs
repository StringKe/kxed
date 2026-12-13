use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun,
};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_livecell::{
    view, ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellRuntime,
    MountCtx, RenderCtx, RenderSsr, Viewer,
};
use kxed_plugins::cache::{Cache, CachePlugin, CacheValue};
use std::sync::Arc;

struct ConsumerState {
    cache: Arc<Cache>,
}

struct ConsumerPlugin;

struct DirectPage {
    visits: u64,
}

impl LiveComponent for DirectPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        assert_eq!(ctx.path(), "/direct");
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "visit" {
            return Err(LiveError::invalid("unexpected event"));
        }
        self.visits += 1;
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        let visits = self.visits;
        view! {
            <button type="button" data-livecell-click="visit" data-visits={visits}>
                "Visits: "{visits}
            </button>
        }
    }
}

impl Plugin for ConsumerPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<CachePlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let cache = ctx.require_state::<Cache>()?;
        ctx.provide(ConsumerState { cache })?;
        Ok(())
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
    manager.provide_framework_state(repository)?;
    // 没有 Fabric 的 assembly 就是 N=1，官方 plugin 的进程内 store 据此判定自己不是降级语义。
    manager.provide(ProcessTopology::single_process())?;
    manager.register(CachePlugin::new())?;
    manager.register(ConsumerPlugin)?;
    manager.boot().await?;

    assert!(manager.readiness().is_ready());
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Ready);
    let consumer = manager.app_state().require::<ConsumerState>()?;
    let key = "direct:consumer";
    let value: CacheValue = Arc::from(&b"composable"[..]);
    consumer.cache.insert(key, value.clone()).await?;
    let loaded = consumer.cache.get(key).await?.expect("cache value");
    assert!(Arc::ptr_eq(&value, &loaded));

    manager.shutdown().await?;
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(consumer.cache.get(key).await?.is_none());

    let livecell = LivecellRuntime::default();
    livecell.page("/direct", || DirectPage { visits: 0 })?;
    let viewer = Viewer::anonymous();
    let mut page = livecell.test("/direct", viewer).await?;
    page.assert_see(r#"data-visits="0""#);
    page.call("visit", []).await?;
    page.assert_see(r#"data-visits="1""#)
        .assert_dont_see(r#"data-visits="0""#);
    livecell.shutdown().await?;
    println!("PASS: direct core, cache, Livecell, and consumer plugin composition");
    Ok(())
}
