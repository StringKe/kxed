//! orchestrator 用得到的 HTTP 端点与 WebSocket echo。全部只看状态码与 JSON，不解析错误文本。

use super::account::{Account, AccountReply, Ping};
use super::store;
use super::{Counter, CounterCall, CounterReply};
use kxed::axum::http::StatusCode;
use kxed::net::{Ws, WsFrame};
use kxed::prelude::*;
use kxed::resident::ResidentCallError;

pub(super) async fn increment(
    ctx: AppCtx,
    Path(id): Path<String>,
) -> Result<Json<CounterReply>, AppErr> {
    dispatch(&ctx, id, CounterCall::Increment).await
}

pub(super) async fn read(
    ctx: AppCtx,
    Path(id): Path<String>,
) -> Result<Json<CounterReply>, AppErr> {
    dispatch(&ctx, id, CounterCall::Read).await
}

#[derive(Deserialize)]
pub(super) struct BlockFor {
    millis: u64,
}

/// 慢调用在 handler 里同步阻塞：`residents.call_timeout` 只能取消 await 到的 future，取消不了已经在跑的 handler。
/// 冻结窗口跨过 call_timeout 之后这次 handler 仍会完成并尝试写存储，迟到写入因此真的会发生而不是被静默取消。
pub(super) async fn block(
    ctx: AppCtx,
    Path(id): Path<String>,
    Query(query): Query<BlockFor>,
) -> Result<Json<CounterReply>, AppErr> {
    let call = CounterCall::Block {
        millis: query.millis,
    };
    dispatch(&ctx, id, call).await
}

/// C1：激活或命中 `Account`，应答里的 pid 与 fence 标识当前持有账号连接的激活。
pub(super) async fn account(
    ctx: AppCtx,
    Path(id): Path<String>,
) -> Result<Json<AccountReply>, AppErr> {
    match ctx.resident::<Account>(id).call(Ping).await {
        Ok(reply) => Ok(Json(reply)),
        Err(ResidentCallError::Timeout) => Err(AppErr::new(StatusCode::GATEWAY_TIMEOUT, "timeout")),
        Err(ResidentCallError::Interrupted) => {
            Err(AppErr::new(StatusCode::BAD_GATEWAY, "interrupted"))
        }
        Err(ResidentCallError::InvalidId(error)) => {
            Err(AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
        }
        Err(_) => Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable")),
    }
}

/// 不经过 Resident：放行时前任 owner 还卡在 teardown 里，actor 不可达。
pub(super) async fn release(Path(id): Path<String>) -> StatusCode {
    store::release(id);
    StatusCode::NO_CONTENT
}

/// 把每种调用结局映射成稳定的 HTTP 状态：orchestrator 只看状态码与 JSON，不解析错误文本。
async fn dispatch(
    ctx: &AppCtx,
    id: String,
    call: CounterCall,
) -> Result<Json<CounterReply>, AppErr> {
    let counter = ctx.resident::<Counter>(id);
    store::dispatch();
    match counter.call(call).await {
        Ok(reply) => Ok(Json(reply)),
        Err(ResidentCallError::Unavailable)
        | Err(ResidentCallError::Busy)
        | Err(ResidentCallError::Superseded) => {
            Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable"))
        }
        Err(ResidentCallError::Timeout) => Err(AppErr::new(StatusCode::GATEWAY_TIMEOUT, "timeout")),
        Err(ResidentCallError::Interrupted) => {
            Err(AppErr::new(StatusCode::BAD_GATEWAY, "interrupted"))
        }
        Err(ResidentCallError::Business(error)) => Err(AppErr::new(StatusCode::CONFLICT, error.0)),
        Err(ResidentCallError::InvalidId(error)) => {
            Err(AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
        }
        Err(_) => Err(AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "internal")),
    }
}

#[derive(Deserialize)]
pub(super) struct SlowFor {
    millis: u64,
}

/// self-drain 的 HTTP 负载：不经过 Resident，只占住一个在途请求 `millis` 毫秒，停机窗口能否等完它直接看状态码。
pub(super) async fn slow(Query(query): Query<SlowFor>) -> Json<u32> {
    kxed::tokio::time::sleep(std::time::Duration::from_millis(query.millis)).await;
    Json(std::process::id())
}

/// self-drain 的 WebSocket 负载：每条消息处理 100ms 后原样回送，停机时总有消息正在处理。
pub(super) async fn echo(mut socket: Ws) -> Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        kxed::tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        match frame {
            WsFrame::Text(text) => socket.send_text(text)?,
            WsFrame::Binary(bytes) => socket.send_bytes(bytes)?,
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Probe {
    pid: u32,
    dispatched: u64,
    entered: u64,
    rejected: u64,
    uptime_ms: u64,
    wall_ms: u64,
}

/// 整机暂停场景据此对照 guest 内核时钟的两个读数：单调钟（自启动秒数）与墙钟，恢复前后各读一次。
pub(super) async fn probe() -> Json<Probe> {
    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok())
        .map_or(0, |seconds| (seconds * 1000.0) as u64);
    Json(Probe {
        pid: std::process::id(),
        dispatched: store::dispatched(),
        entered: store::entered(),
        rejected: store::rejected(),
        uptime_ms: uptime,
        wall_ms: kxed_bench::epoch_ms(),
    })
}

#[derive(Serialize)]
pub(super) struct Stored {
    fence: u64,
    value: u64,
}

/// 直接读存储文件，不经过 Resident：接管期间没有任何 owner 能应答时，orchestrator 仍要能证明存储值没有回退。
pub(super) async fn stored(Path(id): Path<String>) -> Result<Json<Stored>, AppErr> {
    let record =
        store::read(&id).map_err(|error| AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    Ok(Json(Stored {
        fence: record.fence,
        value: record.value,
    }))
}
