//! 游戏房间：上万个房间实体，每个房间的状态只在一个进程上激活，`tick` 周期封盘，
//! 结算 Task 用 `TaskAffinity` 回到同一个进程，因此结算不必跨进程回读房间状态。

mod ledger;

use super::access::Operator;
use super::{ServerMessage, ServerMessageType};
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::{IdempotencyKey, RetryPolicy, RetryableFailure, TaskAffinity};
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
pub(super) struct Score(pub u64);

/// 结算 Task 的回执；房间按 `(fence, round)` 精确去重，迟到的旧回合照常入账，
/// 重放与其他激活的回执被忽略。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Settled {
    fence: u64,
    round: u64,
    amount: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Snapshot;

/// `fence` 标识当前激活：归属迁移后新激活从空账本开始，调用方据此区分两次激活的计数。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct RoomSnapshot {
    round: u64,
    pending: u64,
    settled: u64,
    fence: u64,
}

#[resident(
    namespace = "full_backend.game_room",
    max_call = 256,
    max_reply = 256,
    idle = "10m",
    tick = "1s",
    version = 4
)]
impl Resident for GameRoom {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(GameRoom {
            room: ctx.id().as_str().to_owned(),
            ledger: RoomLedger::new(ctx.fence()),
        })
    }

    /// 周期封盘与消息处理走同一条 actor loop，天然独占 `&mut self`，
    /// 也只在当前 owner 上触发，因此一个回合在整个集群里只会被封一次。
    async fn tick(&mut self, ctx: &ResidentCtx) -> Result<(), AppErr> {
        let overdue = self.ledger.advance();
        if let Some(settlement) = self.ledger.seal() {
            submit_settlement(ctx, &self.room, settlement).await?;
            self.ledger.submitted(settlement.round);
        }
        if let Some(settlement) = overdue {
            submit_settlement(ctx, &self.room, settlement).await?;
        }
        Ok(())
    }
}

#[handles]
impl Handles<Score> for GameRoom {
    type Reply = ();

    async fn handle(&mut self, Score(points): Score, _ctx: &ResidentCtx) -> Result<(), AppErr> {
        self.ledger.score(points);
        Ok(())
    }
}

#[handles]
impl Handles<Settled> for GameRoom {
    type Reply = ();

    async fn handle(&mut self, settled: Settled, _ctx: &ResidentCtx) -> Result<(), AppErr> {
        self.ledger.settle(settled.fence, settled.round);
        Ok(())
    }
}

#[handles]
impl Handles<Snapshot> for GameRoom {
    type Reply = RoomSnapshot;

    async fn handle(&mut self, _: Snapshot, ctx: &ResidentCtx) -> Result<RoomSnapshot, AppErr> {
        let (round, pending, settled) = self.ledger.snapshot();
        Ok(RoomSnapshot {
            round,
            pending,
            settled,
            fence: ctx.fence(),
        })
    }
}

async fn submit_settlement(
    ctx: &ResidentCtx,
    room: &str,
    settlement: Settlement,
) -> Result<(), AppErr> {
    let task = SettleRoom {
        room: room.to_owned(),
        fence: settlement.fence,
        round: settlement.round,
        amount: settlement.amount,
    };
    ctx.app()
        .submit(task, settle_options(room, settlement)?)
        .await?;
    Ok(())
}

#[task(output = (), max_input = 512, max_result = 256)]
pub(super) struct SettleRoom {
    room: String,
    fence: u64,
    round: u64,
    amount: u64,
}

impl NormalTask for SettleRoom {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let room = room_ref(ctx.app(), &self.room)?;
        // 调用方不写重试循环：成员变化窗口里的 Unavailable 与 Busy 由框架的
        // residents.call_retry 在同一个调用 deadline 内吸收，耗尽才抛出来。
        room.call(Settled {
            fence: self.fence,
            round: self.round,
            amount: self.amount,
        })
        .await?;
        ctx.app().broadcast(
            "lobby",
            ServerMessage {
                message_type: ServerMessageType::RoomSettled,
                text: format!("{} round {} +{}", self.room, self.round, self.amount),
            },
        )?;
        Ok(())
    }
}

/// affinity 的 namespace 取 `GameRoom::NAMESPACE`、key 取房间 id，于是这个 Task 与
/// 房间实体用同一份 HRW 判据落到同一个进程；放置面不可用时框架退化到本机执行。
/// 幂等键带 fence，重交同一回合复用已提交的那次，新激活从 1 重来的回合号不撞旧记录。
fn settle_options(room: &str, settlement: Settlement) -> Result<TaskOptions, AppErr> {
    let affinity =
        TaskAffinity::new(GameRoom::NAMESPACE, room.to_owned()).map_err(AppErr::internal)?;
    let Settlement { fence, round, .. } = settlement;
    let key = IdempotencyKey::new(format!("settle-room:{fence}:{round}:{room}"))
        .map_err(AppErr::internal)?;
    // 回写房间的 call 失败是业务错误，默认策略只重试确定未执行的 attempt，这里显式选入。
    let retry = RetryPolicy::fixed(5, Duration::from_secs(1))
        .and_then(|retry| {
            retry.with_retryable_failures(&[
                RetryableFailure::NotExecuted,
                RetryableFailure::Business,
            ])
        })
        .map_err(AppErr::internal)?;
    Ok(TaskOptions::new(256)
        .map_err(AppErr::internal)?
        .with_affinity(affinity)
        .with_idempotency_key(key)
        .with_retry(retry))
}

#[utoipa::path(
    post, path = "/rooms/{room}/score", tag = "residents", request_body = ScoreRequest, params(("room" = String, Path, description = "Room Resident id")),
    responses((status = 200, description = "Score accepted by the room Resident", body = String), (status = 400, description = "Invalid room id")),
)]
pub(super) async fn score(
    _operator: Operator,
    ctx: AppCtx,
    Path(room): Path<String>,
    Json(request): Json<ScoreRequest>,
) -> Result<&'static str, AppErr> {
    let room = room_ref(&ctx, &room)?;
    room.call(Score(request.points)).await?;
    Ok("accepted\n")
}

#[utoipa::path(
    get, path = "/rooms/{room}", tag = "residents", params(("room" = String, Path, description = "Room Resident id")),
    responses((status = 200, description = "`round=<n> pending=<n> settled=<n> fence=<n>`", body = String), (status = 400, description = "Invalid room id")),
)]
pub(super) async fn snapshot(
    _operator: Operator,
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<String, AppErr> {
    let room = room_ref(&ctx, &room)?;
    let RoomSnapshot {
        round,
        pending,
        settled,
        fence,
    } = room.call(Snapshot).await?;
    Ok(format!(
        "round={round} pending={pending} settled={settled} fence={fence}\n"
    ))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub(super) struct ScoreRequest {
    points: u64,
}

fn room_ref(ctx: &AppCtx, room: &str) -> Result<ResidentRef<GameRoom>, AppErr> {
    if room.len() > MAX_ROOM_BYTES {
        return Err(bad_request(format!(
            "room id exceeds {MAX_ROOM_BYTES} bytes"
        )));
    }
    let id = ResidentId::new(room).map_err(|error| bad_request(error.to_string()))?;
    Ok(ctx.resident::<GameRoom>(id)?)
}

fn bad_request(message: String) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, message)
}
