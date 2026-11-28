#![deny(warnings)]

use kxed::net::Ws;
use kxed::prelude::*;

/// 声明侧首参只接受 `&AppCtx`；调用侧接受任何 `AsRef<AppCtx>`。
#[dispatch]
pub async fn price(_ctx: &AppCtx, quantity: u32) -> std::result::Result<u32, AppErr> {
    Ok(quantity * 120)
}

#[derive(Serialize, Deserialize)]
struct PriceInTask;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for PriceInTask {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        price(ctx, 3).await.map_err(|error| error.to_string())
    }
}

async fn price_over_websocket(ws: Ws) -> std::result::Result<u32, AppErr> {
    price(&ws, 2).await
}

#[test]
fn compiles_with_every_context_reference() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let _ = price(&ctx, 1);
    let _ = price_over_websocket;
}
