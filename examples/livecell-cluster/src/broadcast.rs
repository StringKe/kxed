use crate::config::LivecellClusterConfig;
use kxed::axum::http::{header::AUTHORIZATION, HeaderMap};
use kxed::http::Router;
use kxed::plugins::livecell::{Effect, LivecellRuntime};
use kxed::prelude::*;
use kxed::{serde_json, tracing};
use subtle::ConstantTimeEq;

/// 只供 cluster smoke 证明 push 从非 owner 进程扇出到另一进程的订阅连接；每次调用都触发全集群 relay，
/// 所以没有设置 token 时回 404，且只接受带 Bearer token 的 POST，跨站 GET 无法触发。
pub fn install(router: &mut Router) {
    router.route("/cluster-broadcast", post(trigger));
}

async fn trigger(ctx: AppCtx, headers: HeaderMap) -> Result<(StatusCode, String), AppErr> {
    let config = ctx.config::<LivecellClusterConfig>()?;
    let Some(token) = config.broadcast_token() else {
        return Err(AppErr::not_found("not found"));
    };
    let expected = format!("Bearer {token}");
    let authorized = headers
        .get(AUTHORIZATION)
        .is_some_and(|value| bool::from(value.as_bytes().ct_eq(expected.as_bytes())));
    if !authorized {
        return Ok((StatusCode::UNAUTHORIZED, "unauthorized\n".to_string()));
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
