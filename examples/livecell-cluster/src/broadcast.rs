use crate::config::LivecellClusterConfig;
use crate::page::ANNOUNCEMENTS;
use kxed::axum::http::{header::AUTHORIZATION, HeaderMap};
use kxed::http::Router;
use kxed::plugins::livecell::{Effect, LivecellRuntime};
use kxed::prelude::*;
use kxed::{serde_json, tracing};
use subtle::ConstantTimeEq;

type Triggered = Result<(StatusCode, String), AppErr>;

/// 只供 cluster smoke 证明 push 与 publish 从非 owner 进程到达另一进程的订阅页；每次调用都触发全集群 relay，
/// 所以没有设置 token 时回 404，且只接受带 Bearer token 的 POST，跨站 GET 无法触发。
pub fn install(router: &mut Router) {
    router
        .route("/cluster-broadcast", post(broadcast))
        .route("/cluster-publish", post(publish));
}

/// 放行时返回 `None`；未设置 token 是 404，token 不对是 401。
fn refuse(ctx: &AppCtx, headers: &HeaderMap) -> Result<Option<(StatusCode, String)>, AppErr> {
    let config = ctx.config::<LivecellClusterConfig>()?;
    let Some(token) = config.broadcast_token() else {
        return Err(AppErr::not_found("not found"));
    };
    let expected = format!("Bearer {token}");
    let authorized = headers
        .get(AUTHORIZATION)
        .is_some_and(|value| bool::from(value.as_bytes().ct_eq(expected.as_bytes())));
    Ok((!authorized).then(|| (StatusCode::UNAUTHORIZED, "unauthorized\n".to_string())))
}

async fn broadcast(ctx: AppCtx, headers: HeaderMap) -> Triggered {
    if let Some(refused) = refuse(&ctx, &headers)? {
        return Ok(refused);
    }
    let realtime = ctx.require_state::<LivecellRuntime>()?;
    let effect = Effect::Event {
        name: "cluster:broadcast".to_string(),
        payload: serde_json::json!({"marker": "cluster-fanout-smoke"}),
    };
    // push 失败必须变成非 200，否则门禁只会在对端 socket 上读超时；内部错误原文只进日志。
    match realtime.push("cluster:broadcast", effect).await {
        Ok(local) => Ok((StatusCode::OK, format!("pushed to {local} local pages\n"))),
        Err(error) => {
            tracing::error!(%error, "cluster broadcast push failed");
            Ok((
                StatusCode::INTERNAL_SERVER_ERROR,
                "push failed\n".to_string(),
            ))
        }
    }
}

/// 与 push 不同，publish 不带渲染结果：订阅页在各自的进程上执行 `info` 后按自己的状态重渲染。
async fn publish(ctx: AppCtx, headers: HeaderMap) -> Triggered {
    if let Some(refused) = refuse(&ctx, &headers)? {
        return Ok(refused);
    }
    let realtime = ctx.require_state::<LivecellRuntime>()?;
    match realtime
        .publish(ANNOUNCEMENTS, "announce", "cluster-publish-smoke")
        .await
    {
        Ok(local) => Ok((
            StatusCode::OK,
            format!("published to {local} local pages\n"),
        )),
        Err(error) => {
            tracing::error!(%error, "cluster publish failed");
            Ok((
                StatusCode::INTERNAL_SERVER_ERROR,
                "publish failed\n".to_string(),
            ))
        }
    }
}
