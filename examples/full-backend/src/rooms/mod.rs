//! 游戏房间：上万个房间实体，每个房间的状态只在一个进程上激活，`tick` 周期封盘，
//! 结算 Task 用 `TaskAffinity` 回到同一个进程，因此结算不必跨进程回读房间状态。

mod ledger;

use super::access::Operator;
use super::{ServerMessage, ServerMessageType};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::{IdempotencyKey, RetryPolicy, TaskAffinity};
use ledger::{RoomLedger, Settlement};
use std::time::Duration;

/// 幂等键带上 fence、回合号与房间 id，须留在 `MAX_IDEMPOTENCY_KEY_BYTES` 之内。
const MAX_ROOM_BYTES: usize = 200;

/// 一个房间的内存状态。`activate` 是唯一的重建入口：归属迁到别的进程时框架不搬运
/// 内存，新 owner 只会再跑一次 `activate`，真实业务在那里从存储读回当前回合。
pub(super) struct GameRoom {
    room: String,
    ledger: RoomLedger,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) enum RoomCall {
    Score(u64),
    /// 结算 Task 的回执；房间按 `(fence, round)` 精确去重，迟到的旧回合照常入账，
    /// 重放与其他激活的回执被忽略。
    Settled {
        fence: u64,
        round: u64,
        amount: u64,
    },
    Snapshot,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) enum RoomReply {
    Accepted,
    /// `fence` 标识当前激活：归属迁移后新激活从空账本开始，调用方据此区分两次激活的计数。
    Snapshot {
        round: u64,
        pending: u64,
        settled: u64,
        fence: u64,
    },
}

// KIND 手工与本 example 的 Task 编号连号：默认由 NAMESPACE 派生的值可能落进
// 6100..6107，启动期的 kind 冲突检查会直接拒绝启动。
#[kxed::resident(
    namespace = "full_backend.game_room",
    call = RoomCall,
    reply = RoomReply,
    error = String,
    max_call = 256,
    max_reply = 256,
    idle = "10m",
    tick = "1s",
    kind = 6110,
    version = 3,
)]
impl Resident for GameRoom {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async move {
            Ok(GameRoom {
                room: ctx.id().as_str().to_owned(),
                ledger: RoomLedger::new(ctx.fence()),
            })
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: RoomCall,
        ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<RoomReply, String>> {
        Box::pin(async move {
            match call {
                RoomCall::Score(points) => self.ledger.score(points),
                RoomCall::Settled { fence, round, .. } => self.ledger.settle(fence, round),
                RoomCall::Snapshot => {
                    let (round, pending, settled) = self.ledger.snapshot();
                    return Ok(RoomReply::Snapshot {
                        round,
                        pending,
                        settled,
                        fence: ctx.fence(),
                    });
                }
            }
            Ok(RoomReply::Accepted)
        })
    }

    /// 周期封盘与 `handle` 走同一条 actor loop，天然独占 `&mut self`，
    /// 也只在当前 owner 上触发，因此一个回合在整个集群里只会被封一次。
    fn tick<'a>(&'a mut self, ctx: &'a ResidentCtx) -> ResidentFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let overdue = self.ledger.advance();
            if let Some(settlement) = self.ledger.seal() {
                submit_settlement(ctx, &self.room, settlement).await?;
                self.ledger.submitted(settlement.round);
            }
            if let Some(settlement) = overdue {
                submit_settlement(ctx, &self.room, settlement).await?;
            }
            Ok(())
        })
    }
}

async fn submit_settlement(
    ctx: &ResidentCtx,
    room: &str,
    settlement: Settlement,
) -> Result<(), String> {
    let service = ctx.state::<TaskService>().map_err(text)?;
    SettleRoom {
        room: room.to_owned(),
        fence: settlement.fence,
        round: settlement.round,
        amount: settlement.amount,
    }
    .submit(&service, settle_options(room, settlement)?)
    .await
    .map_err(text)?;
    Ok(())
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 512,
    max_result = 256,
    kind = 6105
)]
pub(super) struct SettleRoom {
    room: String,
    fence: u64,
    round: u64,
    amount: u64,
}

impl NormalTask for SettleRoom {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let room = room_ref(&self.room).map_err(text)?;
            // 调用方不写重试循环：成员变化窗口里的 Unavailable 与 Busy 由框架的
            // residents.call_retry 在同一个调用 deadline 内吸收，耗尽才抛出来。
            room.call(RoomCall::Settled {
                fence: self.fence,
                round: self.round,
                amount: self.amount,
            })
            .await
            .map_err(text)?;
            JobCtx::current()
                .broadcast(
                    "lobby",
                    ServerMessage {
                        message_type: ServerMessageType::RoomSettled,
                        text: format!("{} round {} +{}", self.room, self.round, self.amount),
                    },
                )
                .map_err(|reject| format!("{reject:?}"))
        })
    }
}

/// affinity 的 namespace 取 `GameRoom::NAMESPACE`、key 取房间 id，于是这个 Task 与
/// 房间实体用同一份 HRW 判据落到同一个进程；放置面不可用时框架退化到本机执行。
/// 幂等键带 fence，重交同一回合复用已提交的那次，新激活从 1 重来的回合号不撞旧记录。
fn settle_options(room: &str, settlement: Settlement) -> Result<TaskOptions, String> {
    let affinity = TaskAffinity::new(GameRoom::NAMESPACE, room.to_owned()).map_err(text)?;
    let Settlement { fence, round, .. } = settlement;
    let key = IdempotencyKey::new(format!("settle-room:{fence}:{round}:{room}")).map_err(text)?;
    let retry = RetryPolicy::fixed(5, Duration::from_secs(1)).map_err(text)?;
    Ok(TaskOptions::new(256)
        .map_err(text)?
        .with_affinity(affinity)
        .with_idempotency_key(key)
        .with_retry(retry))
}

pub(super) async fn score(
    _operator: Operator,
    Path(room): Path<String>,
    Json(request): Json<ScoreRequest>,
) -> Result<&'static str, AppErr> {
    let room = room_ref(&room).map_err(bad_request)?;
    room.call(RoomCall::Score(request.points))
        .await
        .map_err(call_error)?;
    Ok("accepted\n")
}

pub(super) async fn snapshot(
    _operator: Operator,
    Path(room): Path<String>,
) -> Result<String, AppErr> {
    let room = room_ref(&room).map_err(bad_request)?;
    match room.call(RoomCall::Snapshot).await.map_err(call_error)? {
        RoomReply::Snapshot {
            round,
            pending,
            settled,
            fence,
        } => Ok(format!(
            "round={round} pending={pending} settled={settled} fence={fence}\n"
        )),
        RoomReply::Accepted => Err(AppErr::message("room returned an unexpected reply")),
    }
}

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct ScoreRequest {
    points: u64,
}

fn room_ref(room: &str) -> Result<ResidentRef<GameRoom>, String> {
    if room.len() > MAX_ROOM_BYTES {
        return Err(format!("room id exceeds {MAX_ROOM_BYTES} bytes"));
    }
    let id = ResidentId::new(room).map_err(text)?;
    kxed::resident::<GameRoom>(id).map_err(text)
}

fn bad_request(message: String) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, message)
}

/// 503 只给确定没进 handler 的错误，调用方可以退避重试；`Score` 不幂等，
/// owner 可能已执行的 `Timeout`、`Interrupted`、`ReplyUndeliverable` 映射成 504/502，
/// 与 facade 的 dispatch 口径一致，调用方不能盲目重发。
fn call_error(error: ResidentCallError<String>) -> AppErr {
    let status = match error {
        ResidentCallError::Unavailable
        | ResidentCallError::Busy
        | ResidentCallError::Superseded
        | ResidentCallError::Closed => StatusCode::SERVICE_UNAVAILABLE,
        ResidentCallError::Timeout => StatusCode::GATEWAY_TIMEOUT,
        ResidentCallError::Interrupted | ResidentCallError::ReplyUndeliverable => {
            StatusCode::BAD_GATEWAY
        }
        ResidentCallError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    AppErr::new(status, error.to_string())
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_superseded_call_is_a_retryable_503() {
        let error = call_error(ResidentCallError::Superseded);
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn a_call_that_may_have_executed_is_never_a_retryable_503() {
        let cases = [
            (ResidentCallError::Timeout, StatusCode::GATEWAY_TIMEOUT),
            (ResidentCallError::Interrupted, StatusCode::BAD_GATEWAY),
            (
                ResidentCallError::ReplyUndeliverable,
                StatusCode::BAD_GATEWAY,
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(call_error(error).status(), expected);
        }
    }
}
