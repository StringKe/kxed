use crate::config::LivecellClusterConfig;
use crate::page::ANNOUNCEMENTS;
use kxed::axum::http::HeaderMap;
use kxed::http::Router;
use kxed::identity::GuardName;
use kxed::net::Uid;
use kxed::plugins::livecell::Effect;
use kxed::prelude::*;
use kxed::serde_json;
use subtle::ConstantTimeEq;

type Triggered = Result<(StatusCode, String), AppErr>;

/// `Authorization: Bearer` 归 AuthPlugin 验 JWT，门禁 token 走自己的头。
const TOKEN_HEADER: &str = "x-cluster-token";

/// 只供 cluster smoke 证明 broadcast、publish 与会话通知从非 owner 进程到达另一进程的页面；每次调用都触发全集群 relay，
/// 所以没有设置 token 时回 404，且只接受带 token 头的 POST，跨站 GET 无法触发。
pub fn install(router: &mut Router) {
    router
        .route("/cluster-broadcast", post(broadcast))
        .route("/cluster-publish", post(publish))
        .route("/cluster-notify/{guard}/{user}", post(notify));
}

/// 放行时返回 `None`；未设置 token 是 404，token 不对是 401。
fn refuse(ctx: &AppCtx, headers: &HeaderMap) -> Result<Option<(StatusCode, String)>, AppErr> {
    let config = ctx.config::<LivecellClusterConfig>()?;
    let Some(token) = config.broadcast_token() else {
        return Err(AppErr::not_found());
    };
    let authorized = headers
        .get(TOKEN_HEADER)
        .is_some_and(|value| bool::from(value.as_bytes().ct_eq(token.as_bytes())));
    Ok((!authorized).then(|| (StatusCode::UNAUTHORIZED, "unauthorized\n".to_string())))
}

/// 句柄的失败与浏览器同一状态码：满载与归址不可用是带 `Retry-After` 的 503，smoke 照样判非 200。
async fn broadcast(ctx: AppCtx, headers: HeaderMap) -> Triggered {
    if let Some(refused) = refuse(&ctx, &headers)? {
        return Ok(refused);
    }
    let effect = Effect::Event {
        name: "cluster:broadcast".to_string(),
        payload: serde_json::json!({"marker": "cluster-fanout-smoke"}),
    };
    let local = ctx
        .livecell()?
        .broadcast("cluster:broadcast", effect)
        .await?;
    Ok((StatusCode::OK, format!("pushed to {local} local pages\n")))
}

/// 与 broadcast 不同，publish 不带渲染结果：订阅页在各自的进程上执行 `info` 后按自己的状态重渲染。
async fn publish(ctx: AppCtx, headers: HeaderMap) -> Triggered {
    if let Some(refused) = refuse(&ctx, &headers)? {
        return Ok(refused);
    }
    let local = ctx
        .livecell()?
        .publish(ANNOUNCEMENTS, "announce", "cluster-publish-smoke")
        .await?;
    Ok((
        StatusCode::OK,
        format!("published to {local} local pages\n"),
    ))
}

/// 后台任务完成后给用户弹提示的写法：收件人是登录用户的 uid，写进他在全集群打开的每个页面。
/// Task 里写 `Uid::of(&ctx.default_guard()?, &user)`；这里 guard 由调用方在路径里给出，请求体非空时作为通知文本。
async fn notify(
    ctx: AppCtx,
    headers: HeaderMap,
    Path((guard, user)): Path<(String, String)>,
    text: String,
) -> Triggered {
    if let Some(refused) = refuse(&ctx, &headers)? {
        return Ok(refused);
    }
    let guard = GuardName::new(guard).map_err(|_| AppErr::bad_request("invalid guard name"))?;
    let text = if text.is_empty() {
        "cluster-notify-smoke".to_owned()
    } else {
        text
    };
    let local = ctx
        .livecell()?
        .notify(Uid::of(&guard, &user), ("info", text))
        .await?;
    Ok((StatusCode::OK, format!("notified {local} local sessions\n")))
}
