use crate::handler::{AppCtx, AppErr};
use axum::http::StatusCode;
use futures_util::future::BoxFuture;
use std::str::FromStr;
use std::sync::Arc;

const DENIED: &str = "channel_denied";
const UNAVAILABLE: &str = "channel_unavailable";

/// 频道规则回调的上下文：订阅方连接或请求上的 `AppCtx`，扩展 trait（`require_identity`、`db()` 等）直接可用。
/// 长连接上的身份按认证记录复查，撤销后的重新订阅因此被拒。
#[derive(Clone)]
pub struct ChannelCtx {
    app: AppCtx,
    topic: Arc<str>,
}

impl ChannelCtx {
    #[doc(hidden)]
    pub fn new(app: AppCtx, topic: &str) -> Self {
        Self {
            app,
            topic: Arc::from(topic),
        }
    }

    /// 正在申请订阅的完整 topic。
    pub fn topic(&self) -> &str {
        &self.topic
    }
}

impl AsRef<AppCtx> for ChannelCtx {
    fn as_ref(&self) -> &AppCtx {
        &self.app
    }
}

/// 频道模式里 `{name}` 段匹配到的值，例如 `orders.{id}` 匹配 `orders.42` 时 `get::<i64>("id")` 返回 42。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelParams(Vec<(String, String)>);

impl ChannelParams {
    #[doc(hidden)]
    pub fn new(params: impl IntoIterator<Item = (String, String)>) -> Self {
        Self(params.into_iter().collect())
    }

    pub fn raw(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// # Errors
    /// 缺这个参数或解析失败返回 400；规则里 `?` 传出去的 4xx 一律按订阅被拒处理。
    pub fn get<T: FromStr>(&self, name: &str) -> Result<T, AppErr> {
        let raw = self
            .raw(name)
            .ok_or_else(|| AppErr::bad_request(format!("channel parameter {name} is missing")))?;
        raw.parse()
            .map_err(|_| AppErr::bad_request(format!("channel parameter {name} is malformed")))
    }
}

/// 频道授权的 SPI：facade 按 `App::channel` 登记的规则表实现它并注入 `AppState`。
pub trait ChannelAuthorizer: Send + Sync + 'static {
    /// `Ok` 放行；`Err` 已是对外的结论：401、403 `channel_denied` 或 503 `channel_unavailable`。
    fn authorize(&self, ctx: ChannelCtx) -> BoxFuture<'static, Result<(), AppErr>>;
}

/// `AppState` 里的频道规则入口；没有它时任何订阅都被拒。
#[derive(Clone)]
pub struct SharedChannelAuthorizer(Arc<dyn ChannelAuthorizer>);

impl SharedChannelAuthorizer {
    pub fn new(authorizer: Arc<dyn ChannelAuthorizer>) -> Self {
        Self(authorizer)
    }
}

/// 按 `App::channel` 的规则判定 `ctx` 能否订阅 `topic`；`Ws::subscribe` 与 `Sse::from_topic` 共用它。
/// # Errors
/// 没有匹配的规则或规则返回 `false` 是 403 `channel_denied`，身份失效 401，规则故障 503 `channel_unavailable`。
pub async fn authorize_channel(ctx: &AppCtx, topic: &str) -> Result<(), AppErr> {
    let Some(gate) = ctx.state::<SharedChannelAuthorizer>() else {
        return Err(denied());
    };
    gate.0.authorize(ChannelCtx::new(ctx.clone(), topic)).await
}

fn denied() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "channel subscription denied").with_code(DENIED)
}

/// 规则回调的结论收成对外的三种结果：放行、拒绝、暂不可用；规则内部错误不进响应正文。
#[doc(hidden)]
pub fn rule_outcome(topic: &str, outcome: Result<bool, AppErr>) -> Result<(), AppErr> {
    match outcome {
        Ok(true) => Ok(()),
        Ok(false) => Err(denied()),
        Err(error) if error.status() == StatusCode::UNAUTHORIZED => Err(error),
        Err(error) if error.status().is_client_error() => Err(denied()),
        Err(error) => {
            tracing::warn!(topic, status = error.status().as_u16(), error = %error, "channel rule failed");
            Err(AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "channel authorization unavailable",
            )
            .with_code(UNAVAILABLE))
        }
    }
}
