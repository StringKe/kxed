//! `rpc-jsonrpc` 集成测试：覆盖服务端 JSON-RPC 2.0 完整契约、8 步安全流水线与 `JsonRpcClient` + `HttpFake` 联调。

mod batch_notify;
mod client;
mod client_strict;
mod direct_retry;
mod flexible;
mod params_presence;
mod pipeline;
mod server;
mod strict;
mod support;

use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_runtime::procedure::{Streamed, idempotency_key, mutation, query, subscription};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub(crate) static NOTIFY_HITS: AtomicUsize = AtomicUsize::new(0);
pub(crate) static IDEMPOTENT_EXECUTIONS: AtomicUsize = AtomicUsize::new(0);
static IDEMPOTENT_STORE: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddInput {
    #[garde(range(min = 0, max = 1000))]
    pub(crate) left: i64,
    #[garde(range(min = 0, max = 1000))]
    pub(crate) right: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EchoInput {
    #[garde(length(chars, min = 1, max = 64))]
    pub(crate) text: String,
}

#[query(name = "jrpc.add", public)]
async fn add(_ctx: &AppCtx, input: AddInput) -> Result<i64, AppErr> {
    Ok(input.left + input.right)
}

#[query(name = "jrpc.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[mutation(name = "jrpc.noop", public)]
async fn noop(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[mutation(name = "jrpc.record_notify", public)]
async fn record_notify(_ctx: &AppCtx, input: EchoInput) -> Result<String, AppErr> {
    NOTIFY_HITS.fetch_add(1, Ordering::SeqCst);
    Ok(input.text)
}

#[query(name = "jrpc.fact_list", public)]
async fn fact_list(_ctx: &AppCtx) -> Result<Vec<String>, AppErr> {
    Ok(vec!["f1".to_owned(), "f2".to_owned()])
}

#[mutation(name = "jrpc.merge_users", role = "admin")]
async fn merge_users(ctx: &AppCtx, input: EchoInput) -> Result<Value, AppErr> {
    let key = idempotency_key(ctx)?;
    let who = ctx.require_identity().await?;
    Ok(json!({
        "merged": input.text,
        "actor": who.subject(),
        "idempotency_key": key,
    }))
}

#[mutation(name = "jrpc.idempotent_create", role = "admin")]
async fn idempotent_create(ctx: &AppCtx, input: EchoInput) -> Result<Value, AppErr> {
    let key = idempotency_key(ctx)?;
    let store = IDEMPOTENT_STORE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(existing_key) = key.as_ref()
        && let Some(cached) = store.lock().unwrap().get(existing_key).cloned()
    {
        return Ok(cached);
    }
    let seq = IDEMPOTENT_EXECUTIONS.fetch_add(1, Ordering::SeqCst) + 1;
    let output = json!({
        "seq": seq,
        "item": input.text,
        "idempotency_key": key,
    });
    if let Some(existing_key) = key {
        store.lock().unwrap().insert(existing_key, output.clone());
    }
    Ok(output)
}

#[query(name = "jrpc.limited", public, rate_limit = 1u32)]
async fn limited(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("allowed".to_owned())
}

#[query(name = "jrpc.fail_business", public)]
async fn fail_business(_ctx: &AppCtx, input: EchoInput) -> Result<String, AppErr> {
    match input.text.as_str() {
        "conflict" => Err(AppErr::new(StatusCode::CONFLICT, "duplicate entity")
            .with_code("rpc_conflict")
            .with_detail("entity", "user")),
        "unavailable" => Err(
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "cutoff not ready")
                .with_code("rpc_unavailable")
                .with_retry_after(Duration::from_secs(60)),
        ),
        "internal" => Err(AppErr::internal("secret database password leaked here")),
        _ => Err(AppErr::not_found()),
    }
}

#[mutation(name = "jrpc.hidden_job", internal)]
async fn hidden_job(_ctx: &AppCtx) -> Result<bool, AppErr> {
    Ok(true)
}

fn default_page() -> u32 {
    7
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DefaultPageInput {
    #[garde(skip)]
    #[serde(default = "default_page")]
    pub(crate) page: u32,
}

#[query(name = "jrpc.default_page", public)]
async fn default_page_query(_ctx: &AppCtx, input: DefaultPageInput) -> Result<u32, AppErr> {
    Ok(input.page)
}

#[subscription(name = "jrpc.events", public)]
async fn events(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter([Ok(1_u64)])))
}
