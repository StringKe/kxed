//! 游戏房间：上万个房间实体，每个房间的状态只在一个进程上激活，`tick` 周期封盘，
//! 结算 Task 用 `TaskAffinity` 回到同一个进程，因此结算不必跨进程回读房间状态。

mod ledger;

use super::access::Operator;
use super::{ServerMessage, ServerMessageType};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed_task::{IdempotencyKey, RetryPolicy, TaskAffinity};
use ledger::RoomLedger;
use std::time::Duration;

/// 幂等键带上房间 id 与回合号，须留在 `MAX_IDEMPOTENCY_KEY_BYTES` 之内。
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
    /// 结算 Task 的回执；房间按回合号精确去重，迟到的旧回合照常入账，重放被忽略。
    Settled {
        round: u64,
        amount: u64,
    },
    Snapshot,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) enum RoomReply {
    Accepted,
    Snapshot {
        round: u64,
        pending: u64,
        settled: u64,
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
    version = 1,
)]
impl Resident for GameRoom {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async move {
            Ok(GameRoom {
                room: ctx.id().as_str().to_owned(),
                ledger: RoomLedger::default(),
            })
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: RoomCall,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<RoomReply, String>> {
        Box::pin(async move {
            match call {
                RoomCall::Score(points) => self.ledger.score(points),
                RoomCall::Settled { round, .. } => self.ledger.settle(round),
                RoomCall::Snapshot => {
                    let (round, pending, settled) = self.ledger.snapshot();
                    return Ok(RoomReply::Snapshot {
                        round,
                        pending,
                        settled,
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
            let Some(settlement) = self.ledger.seal() else {
                return Ok(());
            };
            let service = ctx.state::<TaskService>().map_err(text)?;
            SettleRoom {
                room: self.room.clone(),
                round: settlement.round,
                amount: settlement.amount,
            }
            .submit(&service, settle_options(&self.room, settlement.round)?)
            .await
            .map_err(text)?;
            self.ledger.submitted(settlement.round);
            Ok(())
        })
    }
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
/// 提交结果未知时 tick 会原样重交同一回合，幂等键让已提交的那次直接复用。
fn settle_options(room: &str, round: u64) -> Result<TaskOptions, String> {
    let affinity = TaskAffinity::new(GameRoom::NAMESPACE, room.to_owned()).map_err(text)?;
    let key = IdempotencyKey::new(format!("settle-room:{round}:{room}")).map_err(text)?;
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
        } => Ok(format!(
            "round={round} pending={pending} settled={settled}\n"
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

/// 到这里的 `Unavailable` 与 `Busy` 已经过框架的有界重试，是「当前确实没有可用
/// owner」而不是一次瞬时抖动，按 503 交给调用方退避，不在 handler 里再套一层循环。
fn call_error(error: ResidentCallError<String>) -> AppErr {
    let status = match error {
        ResidentCallError::Unavailable
        | ResidentCallError::Busy
        | ResidentCallError::Timeout
        | ResidentCallError::Interrupted
        | ResidentCallError::Closed => StatusCode::SERVICE_UNAVAILABLE,
        ResidentCallError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    AppErr::new(status, error.to_string())
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
