//! `App::resident_roster`：由应用给出 Resident key 清单，进程启动与放置视图每次变化时对本机拥有、还没激活的 key 触发冷激活（`ResidentRef::ensure_active`），不投递业务消息。

use super::App;
use std::future::Future;
use std::pin::Pin;

/// 应用给出 Resident key 清单；启动时与放置视图每次变化时执行一次。
pub(crate) type ResidentRoster =
    Box<dyn Fn(crate::AppCtx) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

impl App {
    /// 由应用给出 Resident key 清单。进程启动时执行一次，之后放置视图每次变化再执行一次；本机拥有、还没激活的 key 各触发一次冷激活，不投递业务消息。
    /// 进程重启或接管后，没有调用命中的实体靠它重建。
    pub fn resident_roster<R, F, Fut>(mut self, roster: F) -> Self
    where
        R: kxed_runtime::resident::Resident,
        F: Fn(&crate::AppCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Vec<String>> + Send + 'static,
    {
        self.resident_rosters
            .push(Box::new(move |ctx: crate::AppCtx| {
                let keys = roster(&ctx);
                Box::pin(async move {
                    use kxed_runtime::resident::AppCtxResidents as _;
                    for key in keys.await {
                        if ctx.resident::<R>(&key).ensure_active().await.is_err() {
                            tracing::warn!(
                                target: "kxed::resident",
                                key,
                                "resident roster could not activate a key"
                            );
                        }
                    }
                })
            }));
        self
    }
}
