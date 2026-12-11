//! 启动受限只读 MCP 服务并打印演示用 PAT，便于本地用 curl 实测 PAT、scope、Cedar 与行级隔离。

use kxed::plugins::auth::AuthGuards;
use kxed::prelude::*;
use kxed_example_mcp::restricted::{app, ORDER_SCOPE, PAT_GUARD};
use std::time::Duration;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let running = app(ConfigLoader::new())?.start().await?;
    let pat = running
        .app()
        .require_state::<AuthGuards>()?
        .pat(PAT_GUARD)
        .ok_or_else(|| AppErr::internal("PAT guard is not registered"))?;
    let issued = pat
        .issue(
            "1",
            "demo-agent",
            [ORDER_SCOPE],
            Some(Duration::from_secs(3600)),
        )
        .await
        .map_err(|err| AppErr::internal(err.to_string()))?;
    eprintln!("restricted MCP listening on http://{}", running.http_addr());
    eprintln!(
        "demo PAT (customer 1, scope={ORDER_SCOPE}): {}",
        issued.token.expose_secret()
    );
    let _ = kxed::tokio::signal::ctrl_c().await;
    running.shutdown().await
}
