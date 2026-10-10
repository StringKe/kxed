//! HTTP 请求在接入进程处理，报价计算用 `#[dispatch]` 交给有执行资格的进程，调用方取回 typed 结果或带 code 的错误。

mod error;
mod pricing;
#[cfg(test)]
mod tests;

use error::QuoteFailure;
use kxed::error::CallRetry;
use kxed::prelude::*;
use pricing::Quote;
use std::time::Duration;

/// `quote` 只读价目表，是幂等调用，所以结果未知（超时、中断）时也重发。
pub(crate) const QUOTE_RETRY: CallRetry = CallRetry::new(3)
    .backoff(Duration::from_millis(100))
    .idempotent();

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app().run().await
}

pub(crate) fn app() -> App {
    App::new().routes(|router| {
        router.route("/quotes/{sku}/{quantity}", get(get_quote));
    })
}

#[derive(Serialize)]
struct QuoteReply {
    quote: Quote,
    gateway_pid: u32,
    attempts: u32,
}

async fn get_quote(
    ctx: AppCtx,
    Path((sku, quantity)): Path<(String, u32)>,
) -> Result<Json<QuoteReply>, QuoteFailure> {
    let quoted = QUOTE_RETRY
        .run_counted(|| pricing::quote(&ctx, sku.clone(), quantity))
        .await
        .map_err(|failed| QuoteFailure {
            error: failed.value,
            attempts: failed.attempts,
        })?;
    Ok(Json(QuoteReply {
        quote: quoted.value,
        gateway_pid: std::process::id(),
        attempts: quoted.attempts,
    }))
}
