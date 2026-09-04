use super::CronRuntime;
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
    pub kind: u16,
    pub identity: &'static str,
    pub version: u32,
    pub expression: Arc<str>,
    pub payload: Bytes,
    pub options: TaskOptions,
}

impl CronRuntime {
    pub fn template_snapshot_of(
        &self,
        record: &Arc<super::CronRecord>,
    ) -> Option<CronTemplateSnapshot> {
        record.template_snapshot()
    }

    /// 重宣告用的模板快照：按 id 排序后从轮转游标取最多 `limit` 条，
    /// 保证 schedule 数超过单轮上限时也能在若干轮内全部覆盖。
    pub fn template_snapshots(&self, limit: usize) -> Vec<CronTemplateSnapshot> {
        let mut records = self
            .lock()
            .schedules
            .values()
            .filter(|record| record.is_active())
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
            .filter_map(|record| record.template_snapshot())
            .collect()
    }
}

/// schedule 模板的 wire 形态：接收侧用同一组字段派生出同一个 `CronScheduleId`，
/// 因此不需要（也不能）在 wire 上传 id，否则伪造的 id 会绕过内容派生这一保证。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CronAdmitRequest {
    pub kind: u16,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CronAdmitReply {
    /// 本地新建了这条 schedule。
    Accepted,
    /// 本地已经有同一个内容派生 id 的 active schedule。
    AlreadyPresent,
    /// 声明不匹配、容量不足或本地已停止接纳：不落地。
    Rejected,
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
            max_encoded_result_bytes: snapshot
                .options
                .max_encoded_result_bytes()
                .min(u32::MAX as usize) as u32,
            affinity: snapshot.options.affinity().cloned(),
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
        for snapshot in snapshots {
            match shared.cron_placement.ownership(snapshot.id.as_bytes()) {
                CronOwnership::Owned => {
                    announce(&shared, &snapshot).await;
                }
                CronOwnership::Foreign => announce_to_owner(&shared, &snapshot).await,
                CronOwnership::Unavailable => continue,
            }
        }
    })
}

async fn announce_to_owner(shared: &RuntimeShared, snapshot: &CronTemplateSnapshot) {
    let Some(payload) = CronAdmitRequest::from_snapshot(snapshot).encode() else {
        return;
    };
    shared
        .cron_placement
        .announce_schedule_to_owner(
            snapshot.id.as_bytes(),
            payload,
            shared.settings.control_deadline,
        )
        .await;
}

async fn announce(shared: &RuntimeShared, snapshot: &CronTemplateSnapshot) -> usize {
    let Some(payload) = CronAdmitRequest::from_snapshot(snapshot).encode() else {
        return 0;
    };
    let replies = shared
        .cron_placement
        .announce_schedule(payload, shared.settings.control_deadline)
        .await;
    count_holders(&replies)
}

/// 只有明确回了「已落地」的成员才算持有这条 schedule。送达但拒绝（声明不匹配、
/// 容量不足、已停止接纳）与送不到等价：那个进程当上 owner 也不会触发。
fn count_holders(replies: &[Bytes]) -> usize {
    replies
        .iter()
        .filter(|reply| {
            matches!(
                crate::codec::decode_bounded::<CronAdmitReply>(reply),
                Ok(CronAdmitReply::Accepted | CronAdmitReply::AlreadyPresent)
            )
        })
        .count()
}

/// `schedule_cron` 立即扇出一次：稳态集群里全部 scheduling 资格成员因此在
/// 返回前就持有同一条 record，HRW 选出的 owner 不会落在没有 record 的进程上。
pub(crate) async fn announce_new_schedule(
    shared: &RuntimeShared,
    request: &CronAdmitRequest,
    deadline: Duration,
) -> usize {
    let Some(payload) = request.encode() else {
        return 0;
    };
    let replies = shared
        .cron_placement
        .announce_schedule(payload, deadline)
        .await;
    count_holders(&replies)
}
