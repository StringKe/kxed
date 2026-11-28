//! 示例的远程 kxed，把 `Authorization: Bearer <subject>` 当作登录身份；真实部署由认证 plugin 完成同一件事。
//! 用法：`remote <端口> [--hide-local]`，就绪后打印 `READY <地址>`，收到 Ctrl-C 或 stdin 关闭时停机。

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use kxed::prelude::*;
use kxed_core::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed_core::{GuardName, Identity, RequestContext};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::io::AsyncReadExt;

struct Bearer {
    hide_local: bool,
}

impl Plugin for Bearer {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let hide = self.hide_local;
        ctx.http_transform(HttpStage::Authentication, move |graphs| {
            let graphs = graphs.layer_all(axum::middleware::from_fn(authenticate));
            if hide {
                graphs.layer_all(axum::middleware::from_fn(hide_local))
            } else {
                graphs
            }
        })
    }
}

async fn authenticate(request: Request, next: Next) -> Response {
    let subject = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::to_owned);
    if let (Some(subject), Some(context)) = (subject, request.extensions().get::<RequestContext>())
    {
        let guard = GuardName::new("user").expect("a valid guard name");
        if let Ok(identity) = Identity::new(guard, subject.as_str(), "session") {
            let _ = context.set_identity(Arc::new(identity));
        }
    }
    next.run(request).await
}

/// 混合模式下远程不应有 `desk.local.` 的名字：从描述里去掉，放置核对才与「只在桌面存在」一致。
async fn hide_local(request: Request, next: Next) -> Response {
    let describe = request.uri().path() == "/_rpc/_describe";
    let response = next.run(request).await;
    if !describe {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return Response::from_parts(parts, axum::body::Body::empty());
    };
    let mut document: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if let Some(listed) = document["procedures"].as_array_mut() {
        listed.retain(|entry| {
            !entry["name"]
                .as_str()
                .unwrap_or_default()
                .starts_with(kxed_tauri_example::LOCAL_PREFIX)
        });
    }
    parts.headers.remove("content-length");
    Response::from_parts(
        parts,
        axum::body::Body::from(serde_json::to_vec(&document).unwrap_or_default()),
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    kxed_tauri_example::PROCESS.set("remote").ok();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port: u16 = args
        .first()
        .ok_or("usage: remote <port> [--hide-local]")?
        .parse()?;
    let hide_local = args.iter().any(|arg| arg == "--hide-local");
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let running = App::new()
        .plugin(Bearer { hide_local })
        .http_bind(addr)
        .start()
        .await?;
    println!("READY http://{}", running.http_addr());
    let mut stdin = tokio::io::stdin();
    let mut sink = Vec::new();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = stdin.read_to_end(&mut sink) => {}
    }
    running.shutdown().await?;
    Ok(())
}
