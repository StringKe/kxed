use super::*;
use crate::task::runtime::RuntimeShared;
use crate::task::runtime::cron::fence::revalidate_suspects;
use crate::task::{
    CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement, CronRound, CronRoundFuture,
    InstalledTaskAdapter, MAX_REMOTE_ENCODED_BYTES, TaskSettings,
};

/// 每个对端对探针都回同一个应答的 placement。
struct ScriptedProbe {
    reply: CronAdmitReply,
    peers: usize,
}

impl CronPlacement for ScriptedProbe {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        CronOwnership::Owned
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: Bytes,
        _deadline: std::time::Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }

    fn probe_schedule(&self, _payload: Bytes, _deadline: std::time::Duration) -> CronRoundFuture {
        let reply =
            crate::task::codec::encode_bounded(&self.reply, MAX_REMOTE_ENCODED_BYTES).unwrap();
        let replies = vec![reply; self.peers];
        Box::pin(async move {
            CronRound {
                replies,
                unreachable: 0,
            }
        })
    }
}

/// 插入一条 active schedule，模拟停摆恢复后跑一轮 fence，返回 record 与 metrics 文本。
async fn fence_round(reply: CronAdmitReply) -> (Arc<RuntimeShared>, Arc<CronRecord>, String) {
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let shared = RuntimeShared::new(
        Arc::new(TaskSettings::default()),
        InstalledTaskAdapter::local().inner(),
        Arc::new(ScriptedProbe { reply, peers: 2 }),
        Default::default(),
    );
    let record = fresh_record(shared.cron.insert(new_record(&shared.cron, &runner).await));
    assert_eq!(shared.cron.mark_all_suspect(), 1);

    revalidate_suspects(shared.clone()).await;

    let metrics = shared.render_metrics();
    (shared, record, metrics)
}

fn fence_recorded_once(metrics: &str, outcome: &str) -> bool {
    metrics.contains(&format!(
        "kxed_task_cron_fence_total{{outcome=\"{outcome}\"}} 1"
    ))
}

/// 对端因缺少声明返回 `Rejected` 时尚未查询 tombstone，schedule 保持 active 与 suspect 等待下轮重试。
#[tokio::test]
async fn rejected_probes_leave_the_schedule_suspect_instead_of_dropping_it() {
    let (shared, record, metrics) = fence_round(CronAdmitReply::Rejected).await;

    assert!(
        record.is_active(),
        "对端拒绝探针不能停掉仍然有效的 schedule"
    );
    assert!(record.is_suspect(), "没有结论时必须保持 suspect");
    assert!(shared.cron.has_suspects());
    assert!(fence_recorded_once(&metrics, "unresolved"), "{metrics}");
    shared.cron.clear();
}

/// 对端在本机冻结期间重启后均回 `Unknown`（无取消墓碑），本机确认自身记录有效并恢复触发，后续经重宣告同步。
#[tokio::test]
async fn unknown_probes_confirm_the_schedule() {
    let (shared, record, metrics) = fence_round(CronAdmitReply::Unknown).await;

    assert!(record.is_active(), "对端都不认识这条 schedule 时不能停掉它");
    assert!(!record.is_suspect());
    assert_eq!(shared.cron.active_schedules(), 1);
    assert!(fence_recorded_once(&metrics, "confirmed"), "{metrics}");
    shared.cron.clear();
}

/// 对端确认这一代已取消时 fence 仍然落地取消，不会让已取消的 schedule 重新触发。
#[tokio::test]
async fn cancelled_probe_still_stops_the_schedule() {
    let (shared, record, metrics) = fence_round(CronAdmitReply::Cancelled(0)).await;

    assert!(!record.is_active(), "对端确认已取消时必须停掉本机这份");
    assert!(!shared.cron.has_suspects());
    assert_eq!(
        shared.cron.probe(record.id, record.incarnation()),
        CronAdmitReply::Cancelled(0),
        "取消结论必须落成本机 tombstone"
    );
    assert!(fence_recorded_once(&metrics, "cancelled"), "{metrics}");
    shared.cron.clear();
}
