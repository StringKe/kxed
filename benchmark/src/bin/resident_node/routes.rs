//! orchestrator 用得到的七条端点。全部只看状态码与 JSON，不解析错误文本。

use super::account::{Account, AccountReply, Ping};
use super::store;
use super::{Counter, CounterCall, CounterReply};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;

pub(super) async fn increment(Path(id): Path<String>) -> Result<Json<CounterReply>, AppErr> {
    dispatch(id, CounterCall::Increment).await
}

pub(super) async fn read(Path(id): Path<String>) -> Result<Json<CounterReply>, AppErr> {
    dispatch(id, CounterCall::Read).await
}

#[derive(kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct BlockFor {
    millis: u64,
}

/// 慢调用在 handler 里同步阻塞：`residents.call_timeout` 只能取消 await 到的
/// future，取消不了已经在跑的 handler。冻结窗口跨过 call_timeout 之后这次
/// handler 仍会完成并尝试写存储，迟到写入因此真的会发生而不是被静默取消。
pub(super) async fn block(
    Path(id): Path<String>,
    Query(query): Query<BlockFor>,
) -> Result<Json<CounterReply>, AppErr> {
    let call = CounterCall::Block {
        millis: query.millis,
    };
    dispatch(id, call).await
}

/// C1：激活或命中 `Account`，应答里的 pid 与 fence 标识当前持有账号连接的激活。
pub(super) async fn account(Path(id): Path<String>) -> Result<Json<AccountReply>, AppErr> {
    let id = ResidentId::new(id)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let account = kxed::resident::<Account>(id)
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    match account.call(Ping).await {
        Ok(reply) => Ok(Json(reply)),
        Err(ResidentCallError::Timeout) => Err(AppErr::new(StatusCode::GATEWAY_TIMEOUT, "timeout")),
        Err(ResidentCallError::Interrupted) => {
            Err(AppErr::new(StatusCode::BAD_GATEWAY, "interrupted"))
        }
        Err(_) => Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable")),
    }
}

/// 不经过 Resident：放行时旧 owner 还卡在 teardown 里，actor 不可达。
pub(super) async fn release(Path(id): Path<String>) -> StatusCode {
    store::release(id);
    StatusCode::NO_CONTENT
}

/// 把每种调用结局映射成稳定的 HTTP 状态：orchestrator 只看状态码与 JSON，
/// 不解析错误文本。
async fn dispatch(id: String, call: CounterCall) -> Result<Json<CounterReply>, AppErr> {
    let id = ResidentId::new(id)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let counter = kxed::resident::<Counter>(id)
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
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
        Err(other) => Err(AppErr::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{other:?}"),
        )),
    }
}

#[derive(kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct Probe {
    pid: u32,
    dispatched: u64,
    entered: u64,
    rejected: u64,
}

pub(super) async fn probe() -> Json<Probe> {
    Json(Probe {
        pid: std::process::id(),
        dispatched: store::dispatched(),
        entered: store::entered(),
        rejected: store::rejected(),
    })
}

#[derive(kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct Stored {
    fence: u64,
    value: u64,
}

/// 直接读存储文件，不经过 Resident：接管期间没有任何 owner 能应答时，
/// orchestrator 仍要能证明存储值没有回退。
pub(super) async fn stored(Path(id): Path<String>) -> Result<Json<Stored>, AppErr> {
    let record =
        store::read(&id).map_err(|error| AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    Ok(Json(Stored {
        fence: record.fence,
        value: record.value,
    }))
}
