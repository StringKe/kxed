use crate::plugin::{PluginError, PluginManager};
use crate::topic::ChannelRules;
use crate::{App, AppErr};
use kxed_core::{ChannelAuthorizer, ChannelCtx, ChannelParams, SharedChannelAuthorizer};
use std::future::Future;
use std::sync::Arc;

impl App {
    /// 登记频道规则：`kxed::net::channels()`、`Ws::subscribe` 与 `Sse::from_topic` 申请匹配 `pattern` 的 topic 时调用 `rule`，
    /// `Ok(true)` 才加入；没有规则匹配的 topic 一律拒绝。`pattern` 以 `.` 分段，`{name}` 匹配一段，`{*rest}` 匹配其后全部。
    /// ```no_run
    /// use kxed::prelude::*;
    ///
    /// # fn app() -> App {
    /// App::new()
    ///     .channel("news", |_, _| async { Ok(true) })
    ///     .channel("orders.{id}", |ctx: ChannelCtx, params: ChannelParams| async move {
    ///         let id: i64 = params.get("id")?;
    ///         let identity = ctx.require_identity().await?;
    ///         Ok(identity.guard() == "user" && identity.subject() == id.to_string())
    ///     })
    ///     .ws("/ws", kxed::net::channels())
    /// # }
    /// ```
    /// 规则返回 `false` 或 4xx 是 403，身份失效 401，5xx 是 503 且不放行；模式非法或与已有模式冲突时 `start` 失败。
    pub fn channel<F, Fut>(mut self, pattern: &str, rule: F) -> Self
    where
        F: Fn(ChannelCtx, ChannelParams) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool, AppErr>> + Send + 'static,
    {
        if let Err(error) = ChannelRules::check_pattern(pattern) {
            self.startup_errors.push(format!("App::channel: {error}"));
            return self;
        }
        let pattern = pattern.to_owned();
        self.provided
            .push(Box::new(move |plugins: &mut PluginManager| {
                let rules = match plugins.app_state().get::<ChannelRules>() {
                    Some(rules) => rules,
                    None => {
                        let rules = plugins.provide(ChannelRules::default())?;
                        let authorizer: Arc<dyn ChannelAuthorizer> = rules.clone();
                        plugins.provide(SharedChannelAuthorizer::new(authorizer))?;
                        rules
                    }
                };
                rules
                    .insert(&pattern, rule)
                    .map_err(|error| PluginError::config(format!("App::channel: {error}")))
            }));
        self
    }
}
