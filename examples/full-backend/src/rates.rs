//! 出站 HTTP：`ctx.http()?` 调第三方汇率 API，上游失败按分类转成 503、504 或 502；测试用 `HttpFake` 替换上游。

use kxed::plugins::http_client::HttpClientPlugin;
use kxed::plugins::openapi::{routes, utoipa};
use kxed::prelude::*;
use std::time::Duration;

/// 演示用的上游地址，部署时换成真实的汇率服务；测试里 `HttpFake` 按这个地址回包。
pub(super) const UPSTREAM: &str = "https://rates.example.com/v1/latest?base=EUR";

#[derive(Debug, Deserialize, Serialize, utoipa::ToSchema)]
pub(super) struct Rate {
    base: String,
    usd: f64,
}

pub(super) fn install(app: App) -> App {
    app.routes(|router| {
        router.api(routes!(usd_rate));
    })
    .plugin(HttpClientPlugin::new())
}

#[utoipa::path(
    get, path = "/rates/usd", tag = "outbound",
    responses(
        (status = 200, body = Rate),
        (status = 502, description = "The upstream rejected the call or answered something other than the expected JSON"),
        (status = 503, description = "The upstream is unreachable, busy or rate limited; nothing was executed"),
        (status = 504, description = "The upstream did not answer in time"),
    ),
)]
pub(super) async fn usd_rate(ctx: AppCtx) -> Result<Json<Rate>, AppErr> {
    let rate: Rate = ctx
        .http()?
        .get(UPSTREAM)
        .retry(3, Duration::from_millis(200))
        .receive_json()
        .await?;
    Ok(Json(rate))
}
