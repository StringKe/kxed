//! 游戏房间：每个房间实体的状态仅在单个进程上激活，`tick` 周期封盘；结算 Task 经 `TaskAffinity` 路由回同一进程，无需跨进程回读房间状态。

mod ledger;
pub(super) mod reconcile;

use super::{ServerMessage, ServerMessageType};
use kxed::plugins::openapi::utoipa;
use kxed::prelude::*;
use kxed::resident::ResidentRef;
use kxed::task::{RetryPolicy, TaskAffinity};
use kxed::tracing;
use ledger::{RoomLedger, Settlement};
use std::time::Duration;

/// 幂等键带上 fence、回合号与房间 id，须留在 `MAX_IDEMPOTENCY_KEY_BYTES` 之内。
const MAX_ROOM_BYTES: usize = 200;

/// 单个房间的内存状态：`activate` 是唯一的重建入口，归属迁移时新 owner 重新执行 `activate` 从存储恢复当前回合。
pub(super) struct GameRoom {
    room: String,
    ledger: RoomLedger,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Score(pub u64);

/// 结算 Task 的回执：房间按 `(fence, round)` 精确去重，迟到的前序回合照常入账，重放与其他激活周期的回执直接忽略。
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

#[resident(max_call = 256, max_reply = 256, idle = "10m", tick = "1s")]
impl Resident for GameRoom {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(GameRoom {
            room: ctx.id().as_str().to_owned(),
            ledger: RoomLedger::new(ctx.fence()),
        })
    }

    /// 周期封盘与消息处理共用同一条 actor loop 独占 `&mut self`，且仅在当前 owner 触发，保证每个回合全集群只封盘一次。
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
    let Settlement {
        fence,
        round,
        amount,
    } = settlement;
    let task = SettleRoom {
        room: room.to_owned(),
        fence,
        round,
        amount,
    };
    // affinity 与房间实体按同一 HRW 判据落到同一进程；幂等键携带 fence，新激活从 1 起算的回合号不与先前记录碰撞。
    // 回写房间的 call 结果未知时照常重发，由房间按 (fence, round) 去重。
    ctx.submit(task)
        .affinity(TaskAffinity::new(GameRoom::NAME, room.to_owned())?)
        .key(format!("settle-room:{fence}:{round}:{room}"))
        .retry(RetryPolicy::fixed(5, Duration::from_secs(1)).idempotent())
        .await?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(super) struct SettleRoom {
    room: String,
    fence: u64,
    round: u64,
    amount: u64,
}

#[task(max_input = 512, max_result = 256)]
impl NormalTask for SettleRoom {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        // 成员变化窗口内的 Unavailable 与 Busy 由框架 residents.call_retry 在同一调用 deadline 内吸收。
        ctx.resident::<GameRoom>(self.room.as_str())
            .call(Settled {
                fence: self.fence,
                round: self.round,
                amount: self.amount,
            })
            .await?;
        let event = ServerMessage {
            message_type: ServerMessageType::RoomSettled,
            text: format!("{} round {} +{}", self.room, self.round, self.amount),
        };
        if let Err(error) = ctx.broadcast("lobby", event).await {
            tracing::warn!(%error, room = %self.room, "settlement broadcast was rejected by every target");
        }
        Ok(())
    }
}

#[utoipa::path(
    post, path = "/rooms/{room}/score", tag = "residents", request_body = ScoreRequest, params(("room" = String, Path, description = "Room Resident id")),
    responses((status = 200, description = "Score accepted by the room Resident", body = String), (status = 400, description = "Invalid room id")),
)]
pub(super) async fn score(
    ctx: AppCtx,
    Path(room): Path<String>,
    Json(request): Json<ScoreRequest>,
) -> Result<&'static str, AppErr> {
    room_ref(&ctx, room)?.call(Score(request.points)).await?;
    Ok("accepted\n")
}

#[utoipa::path(
    get, path = "/rooms/{room}", tag = "residents", params(("room" = String, Path, description = "Room Resident id")),
    responses((status = 200, description = "`round=<n> pending=<n> settled=<n> fence=<n>`", body = String), (status = 400, description = "Invalid room id")),
)]
pub(super) async fn snapshot(ctx: AppCtx, Path(room): Path<String>) -> Result<String, AppErr> {
    let RoomSnapshot {
        round,
        pending,
        settled,
        fence,
    } = room_ref(&ctx, room)?.call(Snapshot).await?;
    Ok(format!(
        "round={round} pending={pending} settled={settled} fence={fence}\n"
    ))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub(super) struct ScoreRequest {
    points: u64,
}

/// 结算的幂等键带房间 id，长度上限比 Resident id 的上限更紧，在入口拒绝；其余非法 id 由调用返回 400。
fn room_ref(ctx: &AppCtx, room: String) -> Result<ResidentRef<GameRoom>, AppErr> {
    if room.len() > MAX_ROOM_BYTES {
        return Err(AppErr::bad_request(format!(
            "room id exceeds {MAX_ROOM_BYTES} bytes"
        )));
    }
    Ok(ctx.resident::<GameRoom>(room))
}
