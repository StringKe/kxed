use super::super::*;
use crate::plugin::Plugin;
use std::sync::{Arc, Mutex};

/// drain 不理会 stop token：期限加宽限之后被丢弃，shutdown 经 `abandoned()` 看到 Drain。
struct IgnoresStop(Arc<Mutex<Vec<PluginPhase>>>);

impl Plugin for IgnoresStop {
    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        std::future::pending::<()>().await;
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        assert_eq!(ctx.phase(), PluginPhase::Shutdown);
        self.0.lock().unwrap().extend_from_slice(ctx.abandoned());
        Ok(())
    }
}

/// drain 在期限之后才观察到 stop token 并返回：宽限内完成，不算被丢弃。
struct HonoursStop(Arc<Mutex<Vec<PluginPhase>>>);

impl Plugin for HonoursStop {
    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        assert_eq!(ctx.phase(), PluginPhase::BeginDrain);
        std::future::pending::<()>().await;
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        ctx.stop_token().cancelled().await;
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        self.0.lock().unwrap().extend_from_slice(ctx.abandoned());
        Ok(())
    }
}

#[tokio::test]
async fn a_hook_that_ignores_its_stop_token_is_dropped_and_reported_to_shutdown() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(400));
    manager.register(IgnoresStop(seen.clone())).unwrap();
    manager.boot().await.unwrap();
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(error.contains("during drain"), "{error}");
    assert_eq!(*seen.lock().unwrap(), [PluginPhase::Drain]);
}

#[tokio::test]
async fn a_begin_drain_past_its_share_is_dropped_while_drain_finishes_on_cancellation() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(800));
    manager.register(HonoursStop(seen.clone())).unwrap();
    manager.boot().await.unwrap();
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(error.contains("during begin_drain"), "{error}");
    assert_eq!(*seen.lock().unwrap(), [PluginPhase::BeginDrain]);
}
