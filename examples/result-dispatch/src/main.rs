//! HTTP 请求在接入进程处理，报价计算用 `#[dispatch]` 交给有执行资格的进程，调用方取回 typed 结果或带 code 的错误。

mod error;
mod pricing;
#[cfg(test)]
mod tests;

use error::{QuoteError, QuoteFailure, Retry};
use kxed::prelude::*;
use pricing::Quote;
use std::future::Future;
use std::time::Duration;

const MAX_ATTEMPTS: u32 = 3;
const BACKOFF: Duration = Duration::from_millis(100);

#[kxed::tokio::main]
async fn main() -> Result<(), String> {
    let _logs = kxed::logging::init().map_err(text)?;
    app(ConfigLoader::new())?.run().await.map_err(text)
}

pub(crate) fn app(loader: ConfigLoader) -> Result<App, String> {
    let repository = loader.load().map_err(text)?;
    let runtime = RuntimeConfig::from_repository(repository).map_err(text)?;
    Ok(App::new().runtime_config(runtime).routes(|router| {
        router.route("/quotes/{sku}/{quantity}", get(get_quote));
    }))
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
    let (quote, attempts) =
        with_retry(true, || pricing::quote(&ctx, sku.clone(), quantity)).await?;
    Ok(Json(QuoteReply {
        quote,
        gateway_pid: std::process::id(),
        attempts,
    }))
}

/// 只按框架错误 code 决定是否重发；业务错误重发也得到同一结果。
pub(crate) async fn with_retry<T, F, Fut>(
    idempotent: bool,
    mut call: F,
) -> Result<(T, u32), QuoteFailure>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, QuoteError>>,
{
    let mut attempts = 0;
    loop {
        attempts += 1;
        let error = match call().await {
            Ok(value) => return Ok((value, attempts)),
            Err(error) => error,
        };
        let again = match error.retry() {
            Retry::Safe => true,
            Retry::IfIdempotent => idempotent,
            Retry::Never => false,
        };
        if !again || attempts == MAX_ATTEMPTS {
            return Err(QuoteFailure { error, attempts });
        }
        kxed::tokio::time::sleep(BACKOFF * attempts).await;
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
