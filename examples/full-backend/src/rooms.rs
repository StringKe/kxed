//! 游戏房间：上万个房间实体，每个房间的状态只在一个进程上激活，`tick` 周期封盘，
//! 结算 Task 用 `TaskAffinity` 回到同一个进程，因此结算不必跨进程回读房间状态。

use super::{ServerMessage, ServerMessageType};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed_task::TaskAffinity;

/// 一个房间的内存状态。`activate` 是唯一的重建入口：归属迁到别的进程时框架不搬运
/// 内存，新 owner 只会再跑一次 `activate`，真实业务在那里从存储读回当前回合。
pub(super) struct GameRoom {
    room: String,
    round: u64,
    pending: u64,
    settled_round: u64,
    settled: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) enum RoomCall {
    Score(u64),
    /// 结算 Task 的回执；`round` 让重复投递可判定，房间据此忽略重放。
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
// 6100..6105，启动期的 kind 冲突检查会直接拒绝启动。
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
                round: 0,
                pending: 0,
                settled_round: 0,
                settled: 0,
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
                RoomCall::Score(points) => {
                    self.pending = self.pending.saturating_add(points);
                    Ok(RoomReply::Accepted)
                }
                RoomCall::Settled { round, amount } => {
                    // 回合号单调递增，重复回执被忽略，Task 重试因此是幂等的。
                    if round > self.settled_round {
                        self.settled_round = round;
                        self.settled = self.settled.saturating_add(amount);
                    }
                    Ok(RoomReply::Accepted)
                }
                RoomCall::Snapshot => Ok(RoomReply::Snapshot {
                    round: self.round,
                    pending: self.pending,
                    settled: self.settled,
                }),
            }
        })
    }

    /// 周期封盘与 `handle` 走同一条 actor loop，天然独占 `&mut self`，
    /// 也只在当前 owner 上触发，因此一个回合在整个集群里只会被封一次。
    fn tick<'a>(&'a mut self, ctx: &'a ResidentCtx) -> ResidentFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if self.pending == 0 {
                return Ok(());
            }
            let amount = std::mem::replace(&mut self.pending, 0);
            self.round += 1;
            let service = ctx.state::<TaskService>().map_err(text)?;
            SettleRoom {
                room: self.room.clone(),
                round: self.round,
                amount,
            }
            .submit(&service, settle_options(&self.room)?)
            .await
            .map_err(text)?;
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
fn settle_options(room: &str) -> Result<TaskOptions, String> {
    let affinity = TaskAffinity::new(GameRoom::NAMESPACE, room.to_owned()).map_err(text)?;
    Ok(TaskOptions::new(256).map_err(text)?.with_affinity(affinity))
}

pub(super) async fn score(
    Path(room): Path<String>,
    Json(request): Json<ScoreRequest>,
) -> Result<&'static str, AppErr> {
    let room = room_ref(&room).map_err(bad_request)?;
    room.call(RoomCall::Score(request.points))
        .await
        .map_err(call_error)?;
    Ok("accepted\n")
}

pub(super) async fn snapshot(Path(room): Path<String>) -> Result<String, AppErr> {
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
