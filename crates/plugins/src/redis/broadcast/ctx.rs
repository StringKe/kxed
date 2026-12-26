//! `AppCtx` 扩展方法：便捷获取默认装配的 [`BroadcastBus`](super::BroadcastBus)。

use super::BroadcastBus;
use crate::redis::RedisPool;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, ConfigRepository};
use std::sync::Arc;

/// 挂在 `AppState` 上的应用级备用本地总线槽位，与 `RedisPlugin` 注册的 `BroadcastBus` 隔离。
struct FallbackBroadcastBus(BroadcastBus);

/// 从任意持有 [`AppCtx`] 的上下文获取全副本广播总线句柄。
pub trait AppCtxBroadcast {
    /// 返回应用注册的 [`BroadcastBus`]（由 [`RedisPlugin`](crate::redis::RedisPlugin) 自动装配；未注册时返回 500 `state_not_registered`）。
    fn broadcast(&self) -> Result<Arc<BroadcastBus>, AppErr>;

    /// 返回已注册的 [`BroadcastBus`]，或在未注册 [`RedisPlugin`](crate::redis::RedisPlugin) 时自动按 `AppCtx` 复用应用级本地备用总线。
    fn broadcast_or_local(&self) -> BroadcastBus;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxBroadcast for C {
    #[track_caller]
    fn broadcast(&self) -> Result<Arc<BroadcastBus>, AppErr> {
        self.as_ref().require_state::<BroadcastBus>()
    }

    fn broadcast_or_local(&self) -> BroadcastBus {
        BroadcastBus::from_ctx(self.as_ref())
    }
}

pub(super) fn resolve_from_app_state(state: &AppState) -> BroadcastBus {
    if let Some(bus) = state.get::<BroadcastBus>() {
        return (*bus).clone();
    }
    if let Some(fallback) = state.get::<FallbackBroadcastBus>() {
        return fallback.0.clone();
    }
    let slug = state
        .get::<ConfigRepository>()
        .and_then(|repo| repo.config::<AppConfig>().ok())
        .and_then(|cfg| cfg.effective_slug());
    let pool = state.get::<RedisPool>().map(|pool| (*pool).clone());
    let bus = BroadcastBus::new(slug, pool);
    match state.insert(
        "redis.broadcast.fallback",
        FallbackBroadcastBus(bus.clone()),
    ) {
        Ok(stored) => stored.0.clone(),
        Err(_) => state
            .get::<FallbackBroadcastBus>()
            .map_or(bus, |fallback| fallback.0.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::AppCtxBroadcast;
    use crate::redis::RedisPlugin;
    use crate::redis::broadcast::{BroadcastEvent, BroadcastSubscribeOptions};
    use kxed_core::AppCtx;
    use kxed_core::plugin::AppState;
    use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
    use std::time::Duration;

    const QUIET_WINDOW: Duration = Duration::from_millis(80);

    async fn recv_u64(
        sub: &mut crate::redis::broadcast::BroadcastSubscription<u64>,
    ) -> BroadcastEvent<u64> {
        tokio::time::timeout(EVENT_LIMIT, sub.recv())
            .await
            .expect("broadcast recv timed out")
            .expect("broadcast stream closed")
            .expect("broadcast decode failed")
    }

    #[tokio::test]
    async fn broadcast_or_local_shares_single_bus_per_app_and_isolates_between_apps() {
        let app_a = AppCtx::new(AppState::default());
        let app_b = AppCtx::new(AppState::default());

        let first_a = app_a.broadcast_or_local();
        let second_a = app_a.broadcast_or_local();
        let bus_b = app_b.broadcast_or_local();

        // 备用本地总线不污染显式注册的 BroadcastBus 槽位。
        assert!(app_a.broadcast().is_err());

        let mut sub_a = first_a.subscribe::<u64>("shared", BroadcastSubscribeOptions::new());
        let mut sub_b = bus_b.subscribe::<u64>("shared", BroadcastSubscribeOptions::new());
        assert!(
            tokio::time::timeout(EVENT_LIMIT, sub_a.wait_ready())
                .await
                .unwrap()
        );
        assert!(
            tokio::time::timeout(EVENT_LIMIT, sub_b.wait_ready())
                .await
                .unwrap()
        );

        second_a.publish("shared", &1_u64).await.unwrap();
        first_a.publish("shared", &2_u64).await.unwrap();

        assert_eq!(recv_u64(&mut sub_a).await, BroadcastEvent::Message(1));
        assert_eq!(recv_u64(&mut sub_a).await, BroadcastEvent::Message(2));
        assert!(
            tokio::time::timeout(QUIET_WINDOW, sub_b.recv())
                .await
                .is_err(),
            "不同 AppCtx 的本地备用总线必须相互隔离"
        );

        let mut running = PluginHarness::new()
            .plugin(RedisPlugin::new())
            .boot()
            .await
            .unwrap();
        let plugin_ctx = AppCtx::new(running.app_state());
        let p1 = plugin_ctx.broadcast_or_local();
        let p2 = plugin_ctx.broadcast_or_local();
        let mut sub_p = p1.subscribe::<u64>("shared", BroadcastSubscribeOptions::new());
        assert!(
            tokio::time::timeout(EVENT_LIMIT, sub_p.wait_ready())
                .await
                .unwrap()
        );
        p2.publish("shared", &9_u64).await.unwrap();
        assert_eq!(recv_u64(&mut sub_p).await, BroadcastEvent::Message(9));
        running.shutdown().await.unwrap();
    }
}
