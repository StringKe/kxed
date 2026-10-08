use super::{CronRecord, CronRuntime};
use crate::cron::CronScheduleId;
use crate::runtime::RuntimeShared;
use crate::{
    CronOwnership, IdempotencyKey, RetryPolicy, TaskAffinity, TaskFuture, TaskOptions,
    MAX_REMOTE_ENCODED_BYTES,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// 重宣告需要的模板事实：与 `CronRecord` 的内部锁解耦，调用方拿到它之后
/// 可以自由编码与发送，不再持有 record 的状态锁。
pub(crate) struct CronTemplateSnapshot {
    pub id: CronScheduleId,
    pub incarnation: u64,
    pub kind: u64,
    pub identity: &'static str,
    pub version: u32,
    pub expression: Arc<str>,
    pub payload: Bytes,
    pub options: TaskOptions,
    pub label: Option<CronLabel>,
}

/// 显式内存模式命名计划的名字与声明时刻（Unix 毫秒）：同名计划只留 `(declared, id)` 最大的一条。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CronLabel {
    pub name: String,
    pub declared_unix_millis: u64,
}

impl CronRuntime {
    pub fn template_snapshot_of(&self, record: &Arc<CronRecord>) -> Option<CronTemplateSnapshot> {
        record.template_snapshot()
    }

    /// 重宣告用的模板快照：按 id 排序后从轮转游标取最多 `limit` 条，
    /// 保证 schedule 数超过单轮上限时也能在若干轮内全部覆盖。suspect record
    /// 不参与：本机对它的认知还没重新确认，重宣告等于替集群做主。
    pub fn template_snapshots(&self, limit: usize) -> Vec<(Arc<CronRecord>, CronTemplateSnapshot)> {
        let mut records = self
            .lock()
            .schedules
            .values()
            .filter(|record| record.is_active() && !record.is_suspect())
            .cloned()
            .collect::<Vec<_>>();
        if records.is_empty() || limit == 0 {
            return Vec::new();
        }
        records.sort_by_key(|record| record.id);
        let start = self.announce_cursor.fetch_add(limit, Ordering::Relaxed) % records.len();
        records
            .iter()
            .cycle()
            .skip(start)
            .take(limit.min(records.len()))
            .filter_map(|record| Some((record.clone(), record.template_snapshot()?)))
            .collect()
    }
}

/// schedule 模板的 wire 形态：接收侧用同一组字段派生出同一个 `CronScheduleId`，
/// 因此不需要（也不能）在 wire 上传 id，否则伪造的 id 会绕过内容派生这一保证。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CronAdmitRequest {
    pub kind: u64,
    pub identity: String,
    pub version: u32,
    pub expression: String,
    pub payload: Bytes,
    pub timeout: Option<Duration>,
    pub retry: RetryPolicy,
    pub idempotency_key: Option<IdempotencyKey>,
    pub max_encoded_result_bytes: u32,
    /// 不带这一段的话，接收侧按缺 affinity 的 options 派生出另一个
    /// `CronScheduleId`，同一条 schedule 在集群里分裂成两条。
    pub affinity: Option<TaskAffinity>,
    /// 这一份模板属于哪一代。滚动升级期旧进程发来的帧没有这两段尾字段，
    /// 补零解码成第 0 代与非探针，与升级前的行为一致。
    pub incarnation: u64,
    /// 只读探针：接收侧只回报自己知道的代次，绝不落地这条 schedule。
    pub probe: bool,
    /// 命名计划的标签参与 id 派生；不认识它的旧版本按内容派生出另一个 id，当作内容计划落地。
    pub label: Option<CronLabel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CronAdmitReply {
    /// 本地新建了这条 schedule。
    Accepted,
    /// 旧版本进程回的「已存在」，不带代次。判别索引保留给滚动升级窗口。
    AlreadyPresent,
    /// 声明不匹配、容量不足或本地已停止接纳：不落地。
    Rejected,
    /// 本地持有这条 schedule 的 active record，携带本地代次。
    Present(u64),
    /// 本地这条 id 已经在这个代次上被取消，来帧的代次不更高。
    Cancelled(u64),
    /// 本地对这条 id 一无所知，且这是一次不落地的探针。
    Unknown,
}

impl CronAdmitRequest {
    pub fn from_snapshot(snapshot: &CronTemplateSnapshot) -> Self {
        Self {
            kind: snapshot.kind,
            identity: snapshot.identity.to_owned(),
            version: snapshot.version,
            expression: snapshot.expression.to_string(),
            payload: snapshot.payload.clone(),
            timeout: snapshot.options.timeout(),
            retry: snapshot.options.retry(),
            idempotency_key: snapshot.options.idempotency_key().cloned(),
            max_encoded_result_bytes: snapshot.options.result_limit().min(u32::MAX as usize) as u32,
            affinity: snapshot.options.affinity().cloned(),
            incarnation: snapshot.incarnation,
            probe: false,
            label: snapshot.label.clone(),
        }
    }

    pub fn encode(&self) -> Option<Bytes> {
        crate::codec::encode_bounded(self, MAX_REMOTE_ENCODED_BYTES).ok()
    }
}

/// 周期性重宣告：owner 全量扇出，非 owner 的持有者只定向补给当前 owner。
/// 非 owner 也全量扇出会让流量随成员数平方增长，完全不发则「持有者不是 owner、
/// owner 没有 record」无人能打破；两条路径都受 `cron_scan_limit` 与 30 秒周期约束。
pub(crate) fn announce_owned_templates(shared: Arc<RuntimeShared>) -> TaskFuture<'static, ()> {
    Box::pin(async move {
        let snapshots = shared
            .cron
            .template_snapshots(shared.settings.cron_scan_limit);
        for (record, snapshot) in snapshots {
            let replies = match shared.cron_placement.ownership(snapshot.id.as_bytes()) {
                CronOwnership::Owned => announce(&shared, &snapshot).await,
                CronOwnership::Foreign => announce_to_owner(&shared, &snapshot).await,
                CronOwnership::Unavailable => continue,
            };
            settle_announcement(&shared, &record, &snapshot, &replies);
        }
    })
}

async fn announce_to_owner(
    shared: &RuntimeShared,
    snapshot: &CronTemplateSnapshot,
) -> Vec<CronAdmitReply> {
    let Some(payload) = CronAdmitRequest::from_snapshot(snapshot).encode() else {
        return Vec::new();
    };
    let replies = shared
        .cron_placement
        .announce_schedule_to_owner(
            snapshot.id.as_bytes(),
            payload,
            shared.settings.control_deadline(),
        )
        .await;
    decode_replies(&replies)
}

async fn announce(shared: &RuntimeShared, snapshot: &CronTemplateSnapshot) -> Vec<CronAdmitReply> {
    let Some(payload) = CronAdmitRequest::from_snapshot(snapshot).encode() else {
        return Vec::new();
    };
    let replies = shared
        .cron_placement
        .announce_schedule(payload, shared.settings.control_deadline())
        .await;
    decode_replies(&replies)
}

/// 重宣告撞上对端的取消记录时必须就地收敛：不处理这条应答，本机会在每个周期
/// 把一条已经被确认取消的 schedule 原样送回去，取消永远不生效。
fn settle_announcement(
    shared: &RuntimeShared,
    record: &Arc<CronRecord>,
    snapshot: &CronTemplateSnapshot,
    replies: &[CronAdmitReply],
) {
    let local = snapshot.incarnation;
    if let Some(cancelled) = CronAdmitReply::max_cancelled(replies).filter(|it| *it >= local) {
        shared
            .cron
            .apply_cancel(snapshot.id, cancelled, &shared.metrics);
        return;
    }
    // 直接落在发起这一轮宣告的那个 record 上，不按 id 回查：await 期间入站
    // insert 可能已经用更高代次的新 record 顶替了槽位，回查会把它的代次改小。
    if let Some(present) = CronAdmitReply::max_present(replies).filter(|it| *it > local) {
        record.adopt_incarnation(present);
    }
}

fn decode_replies(replies: &[Bytes]) -> Vec<CronAdmitReply> {
    replies
        .iter()
        .filter_map(|reply| crate::codec::decode_bounded::<CronAdmitReply>(reply).ok())
        .collect()
}

impl CronAdmitReply {
    pub fn cancelled_incarnation(&self) -> Option<u64> {
        match self {
            Self::Cancelled(incarnation) => Some(*incarnation),
            _ => None,
        }
    }

    /// 只有明确回了「已落地」的成员才算持有这条 schedule。送达但拒绝（声明不
    /// 匹配、容量不足、已停止接纳）与送不到等价：那个进程当上 owner 也不会触发。
    /// 旧版本的 `Accepted` / `AlreadyPresent` 不带代次，按第 0 代计。
    pub fn present_incarnation(&self) -> Option<u64> {
        match self {
            Self::Present(incarnation) => Some(*incarnation),
            Self::Accepted | Self::AlreadyPresent => Some(0),
            _ => None,
        }
    }

    pub fn max_cancelled(replies: &[Self]) -> Option<u64> {
        replies.iter().filter_map(Self::cancelled_incarnation).max()
    }

    pub fn max_present(replies: &[Self]) -> Option<u64> {
        replies.iter().filter_map(Self::present_incarnation).max()
    }
}

/// `schedule_cron` 立即扇出一次：稳态集群里全部 scheduling 资格成员因此在
/// 返回前就持有同一条 record，HRW 选出的 owner 不会落在没有 record 的进程上。
/// 解码不了的应答直接丢弃，与送不到等价。
pub(crate) async fn announce_new_schedule(
    shared: &RuntimeShared,
    request: &CronAdmitRequest,
    deadline: Duration,
) -> Vec<CronAdmitReply> {
    let Some(payload) = request.encode() else {
        return Vec::new();
    };
    let replies = shared
        .cron_placement
        .announce_schedule(payload, deadline)
        .await;
    decode_replies(&replies)
}
