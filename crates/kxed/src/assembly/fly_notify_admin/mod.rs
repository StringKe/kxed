//! Fly 通知通道与死信页的数据面。
//! 每次调用按需从 `AppState` 读取 `NotifyStore`，不强依赖 `NotifyPlugin` 的注册顺序。

use crate::plugin::{Plugin, PluginResult, PluginRun};
use kxed_core::plugin::AppState;
use kxed_livecell::fly::sdui::{ComponentFuture, WarnWindow};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use kxed_plugins::livecell::{
    NotifyAdmin, NotifyChannelView, NotifyDeadLetterPageView, StoreNotifyAdmin,
};
use kxed_plugins::notify::NotifyStore;
use std::sync::{Arc, LazyLock};

pub(crate) struct FlyNotifyAdminPlugin;

impl Plugin for FlyNotifyAdminPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let admin: Arc<dyn NotifyAdmin> = Arc::new(AppStateNotifyAdmin {
            state: ctx.app_state(),
        });
        ctx.provide(admin)?;
        Ok(())
    }
}

struct AppStateNotifyAdmin {
    state: AppState,
}

impl AppStateNotifyAdmin {
    fn store_admin(&self) -> Result<StoreNotifyAdmin, ResourceError> {
        let Some(store) = self.state.get::<NotifyStore>() else {
            if let Some(suppressed) = UNAVAILABLE.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    suppressed,
                    "the Fly notify ops page requires NotifyPlugin to be registered"
                );
            }
            return Err(ResourceError::operation(ResourceErrorKind::Failed));
        };
        Ok(StoreNotifyAdmin::new(store))
    }
}

impl NotifyAdmin for AppStateNotifyAdmin {
    fn channels(&self) -> ComponentFuture<'_, Result<Vec<NotifyChannelView>, ResourceError>> {
        Box::pin(async move { self.store_admin()?.channels().await })
    }

    fn dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        limit: u64,
    ) -> ComponentFuture<'a, Result<NotifyDeadLetterPageView, ResourceError>> {
        Box::pin(async move {
            self.store_admin()?
                .dead_letters(channel, after, limit)
                .await
        })
    }

    fn replay_channel<'a>(
        &'a self,
        channel: &'a str,
        max_rows: u64,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move { self.store_admin()?.replay_channel(channel, max_rows).await })
    }

    fn replay_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move { self.store_admin()?.replay_by_id(ids).await })
    }

    fn purge_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move { self.store_admin()?.purge_by_id(ids).await })
    }
}

static UNAVAILABLE: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);
