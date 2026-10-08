use kxed::axum::http::{header::AUTHORIZATION, HeaderMap, StatusCode};
use kxed::plugins::livecell::{Effect, LivecellRuntime};
use kxed::prelude::*;
use kxed::{serde_json, tracing};
use subtle::ConstantTimeEq;

pub const TOKEN_ENV: &str = "KXED_EXAMPLE_BROADCAST_TOKEN";

/// 只供 cluster smoke 证明 push 从非 owner 进程扇出到另一进程的订阅连接；每次调用都触发全集群 relay，
/// 所以只在设置了 token 时注册，且只接受带 Bearer token 的 POST，跨站 GET 无法触发。
pub fn install(router: &mut Router, realtime: LivecellRuntime, token: &str) {
    let expected = format!("Bearer {token}");
    router.post("/cluster-broadcast", move |headers: HeaderMap| {
        let realtime = realtime.clone();
        let authorized = headers
            .get(AUTHORIZATION)
            .is_some_and(|value| bool::from(value.as_bytes().ct_eq(expected.as_bytes())));
        async move {
            if !authorized {
                return (StatusCode::UNAUTHORIZED, "unauthorized\n".to_string());
            }
            let effect = Effect::Event {
                name: "cluster:broadcast".to_string(),
                payload: serde_json::json!({"marker": "cluster-fanout-smoke"}),
            };
            // push 失败必须变成非 200，否则门禁只会在对端 socket 上读超时；内部错误原文只进日志。
            match realtime.push("cluster:broadcast", effect).await {
                Ok(local) => (StatusCode::OK, format!("pushed to {local} local pages\n")),
                Err(error) => {
                    tracing::error!(%error, "cluster broadcast push failed");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "push failed\n".to_string(),
                    )
                }
            }
        }
    });
}
