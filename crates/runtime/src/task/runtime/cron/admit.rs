use super::{CronRecord, CronRuntime};
use crate::task::cron::CronScheduleId;
use crate::task::runtime::RuntimeShared;
use crate::task::{
    CronOwnership, IdempotencyKey, RetryPolicy, TaskAffinity, TaskFuture, TaskOptions,
    MAX_REMOTE_ENCODED_BYTES,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// 用于跨节点重宣告的模板快照，在释放 `CronRecord` 内部状态锁后独立编码发送。
pub(crate) struct CronTemplateSnapshot {
    pub id: CronScheduleId,
    pub incarnation: u64,
    pub kind: u64,
    pub task: &'static str,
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
    pub declared_unix_ms: u64,
}

impl CronRuntime {
    pub fn template_snapshot_of(&self, record: &Arc<CronRecord>) -> Option<CronTemplateSnapshot> {
        record.template_snapshot()
    }

    /// 按 ID 排序并从轮转游标提取至多 `limit` 条活跃且非存疑的模板快照。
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

/// 计划模板的跨节点传输形态；接收端根据相同字段独立派生 `CronScheduleId` 以防止伪造 ID。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CronAdmitRequest {
    pub kind: u64,
    pub task: String,
    pub version: u32,
    pub expression: String,
    pub payload: Bytes,
    pub timeout: Option<Duration>,
    pub retry: RetryPolicy,
    pub idempotency_key: Option<IdempotencyKey>,
    pub max_encoded_result_bytes: u32,
    /// 亲和配置参与 `CronScheduleId` 派生，与源端保持一致。
    pub affinity: Option<TaskAffinity>,
    /// 模板所属代次。
    pub incarnation: u64,
    /// 只读探针标记：为 `true` 时接收端仅回报本地已知代次，不创建记录。
    pub probe: bool,
    /// 命名计划标签，参与 `CronScheduleId` 派生。
    pub label: Option<CronLabel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CronAdmitReply {
    /// 本地新建了该计划。
    Accepted,
    /// 无代次字段的已存在应答（固定判别索引变体，按代次 0 计）。
    AlreadyPresent,
    /// 声明不匹配、容量不足或本地已停止接纳。
    Rejected,
    /// 本地持有该计划的活跃记录，附带本地代次。
    Present(u64),
    /// 本地已在不低于入站帧的代次上取消了该计划。
    Cancelled(u64),
    /// 本地无该计划记录且请求为只读探针。
    Unknown,
}

impl CronAdmitRequest {
    pub fn from_snapshot(snapshot: &CronTemplateSnapshot) -> Self {
        Self {
            kind: snapshot.kind,
            task: snapshot.task.to_owned(),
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
        crate::task::codec::encode_bounded(self, MAX_REMOTE_ENCODED_BYTES).ok()
    }
}

/// 周期性重宣告：持有节点全量扇出，非持有节点仅向当前持有节点单点补发，均受 `cron_scan_limit` 限制。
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
            shared.settings.control_timeout(),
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
        .announce_schedule(payload, shared.settings.control_timeout())
        .await;
    decode_replies(&replies)
}

/// 根据重宣告应答收敛本地状态：对端已取消时在本地应用取消，对端代次更高时直接更新当前 `record` 代次。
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
    if let Some(present) = CronAdmitReply::max_present(replies).filter(|it| *it > local) {
        record.adopt_incarnation(present);
    }
}

fn decode_replies(replies: &[Bytes]) -> Vec<CronAdmitReply> {
    replies
        .iter()
        .filter_map(|reply| crate::task::codec::decode_bounded::<CronAdmitReply>(reply).ok())
        .collect()
}

impl CronAdmitReply {
    pub fn cancelled_incarnation(&self) -> Option<u64> {
        match self {
            Self::Cancelled(incarnation) => Some(*incarnation),
            _ => None,
        }
    }

    /// 提取确认已持有该计划的成员代次；无显式代次的 `Accepted` 与 `AlreadyPresent` 按代次 0 计算。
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

/// 新建计划时立即向全部调度成员扇出一次模板，确保 HRW 选出的持有节点在返回前已持有记录。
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
