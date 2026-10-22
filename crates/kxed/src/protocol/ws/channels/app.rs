use super::whisper::WhisperTopicRate;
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
                channel_rules(plugins)?
                    .insert(&pattern, rule)
                    .map_err(|error| PluginError::config(format!("App::channel: {error}")))
            }));
        self
    }

    /// 允许匹配 `pattern` 的 topic 上的 whisper（`kxed::net::channels()` 的客户端事件转发），缺省一律不允许。
    /// 订阅仍由 `App::channel` 的规则判定；`data` 序列化后至多 4 KiB，每条连接每秒至多 10 帧，每个 topic 在本进程每秒至多 50 帧。
    /// 模式写法同 `App::channel`，非法或重复登记时 `start` 失败。
    pub fn allow_whisper(mut self, pattern: &str) -> Self {
        if let Err(error) = ChannelRules::check_pattern(pattern) {
            self.startup_errors
                .push(format!("App::allow_whisper: {error}"));
            return self;
        }
        let pattern = pattern.to_owned();
        self.provided
            .push(Box::new(move |plugins: &mut PluginManager| {
                if plugins.app_state().get::<WhisperTopicRate>().is_none() {
                    plugins.provide(WhisperTopicRate::default())?;
                }
                channel_rules(plugins)?
                    .allow_whisper(&pattern)
                    .map_err(|error| PluginError::config(format!("App::allow_whisper: {error}")))
            }));
        self
    }
}

/// `App::channel` 与 `App::allow_whisper` 谁先登记都共用同一张规则表。
fn channel_rules(plugins: &mut PluginManager) -> Result<Arc<ChannelRules>, PluginError> {
    if let Some(rules) = plugins.app_state().get::<ChannelRules>() {
        return Ok(rules);
    }
    let rules = plugins.provide(ChannelRules::default())?;
    let authorizer: Arc<dyn ChannelAuthorizer> = rules.clone();
    plugins.provide(SharedChannelAuthorizer::new(authorizer))?;
    Ok(rules)
}
