use crate::task::cron::{CronOccurrenceId, CronScheduleId};
use crate::task::metrics::SeenTransferOutcome;
use crate::task::runtime::RuntimeShared;
use crate::task::TaskFuture;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 交接帧字节安全上限（覆盖固定头与至多 8 条 `CronOccurrenceId`）。
const HANDOFF_PAYLOAD_LIMIT: usize = 4_096;

/// 归属由 `Owned` 切换为 `Foreign` 时前任持有节点发往接任节点的交接载荷。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SeenHandoffRequest {
    pub schedule_id: CronScheduleId,
    pub revision: u64,
    pub cursor_unix_ms: i64,
    pub seen: Vec<CronOccurrenceId>,
    /// 计划所属代次，防止跨代交接覆盖新代次的首轮触发状态。
    pub incarnation: u64,
}

/// 接收侧对一次 handoff 的处理结果，直接原样编码回 ask 的应答字节。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SeenHandoffReply {
    /// `revision` 比本地已应用的更新，cursor 与 seen 已经合并。
    Applied,
    /// `revision` 不高于本地已应用的版本，或载荷本身不合规：不改状态。
    Stale,
    /// 本地没有这条 `schedule_id` 对应的 record。
    Unknown,
}

/// 归属翻转时提取的待发送交接快照，与 `CronRecord` 锁分离以供异步投递。
pub(crate) struct HandoffIntent {
    pub schedule_id: CronScheduleId,
    pub revision: u64,
    pub cursor_unix_ms: i64,
    pub seen: Vec<CronOccurrenceId>,
    pub incarnation: u64,
}

impl crate::task::runtime::cron::CronRuntime {
    /// 采集停机退出前仍活跃且最近一次归属为 `Owned` 的计划交接意图。
    pub fn exit_handoff_intents(&self, limit: usize) -> Vec<HandoffIntent> {
        let records = self
            .lock()
            .schedules
            .values()
            .filter(|record| record.is_active() && super::owner::was_owned(record))
            .cloned()
            .collect::<Vec<_>>();
        records
            .iter()
            .filter_map(|record| record.handoff_snapshot())
            .take(limit)
            .collect()
    }
}

/// 异步投递单条交接意图；编码或传输失败仅记录指标，不阻塞接管。
pub(crate) fn send_handoff(
    shared: Arc<RuntimeShared>,
    intent: HandoffIntent,
) -> TaskFuture<'static, ()> {
    Box::pin(async move { deliver_handoff(&shared, intent, false).await })
}

/// 发送交接载荷：`on_exit` 为假时投向当前胜出节点，为真时剔除本机后投向接任节点。
pub(crate) async fn deliver_handoff(shared: &RuntimeShared, intent: HandoffIntent, on_exit: bool) {
    let schedule_id = intent.schedule_id;
    let request = SeenHandoffRequest {
        schedule_id,
        revision: intent.revision,
        cursor_unix_ms: intent.cursor_unix_ms,
        seen: intent.seen,
        incarnation: intent.incarnation,
    };
    let outcome = match crate::task::codec::encode_bounded(&request, HANDOFF_PAYLOAD_LIMIT) {
        Ok(payload) => {
            let deadline = shared.settings.control_timeout();
            let placement = shared.cron_placement.as_ref();
            let sent = if on_exit {
                placement.send_seen_handoff_on_exit(schedule_id.as_bytes(), payload, deadline)
            } else {
                placement.send_seen_handoff(schedule_id.as_bytes(), payload, deadline)
            };
            match sent.await {
                Ok(reply) => decode_reply_outcome(&reply),
                Err(_) => SeenTransferOutcome::Failed,
            }
        }
        Err(_) => SeenTransferOutcome::Failed,
    };
    shared.metrics.record_seen_transfer(outcome);
}

fn decode_reply_outcome(reply: &Bytes) -> SeenTransferOutcome {
    match crate::task::codec::decode_bounded::<SeenHandoffReply>(reply) {
        Ok(SeenHandoffReply::Applied) => SeenTransferOutcome::Applied,
        Ok(SeenHandoffReply::Stale) => SeenTransferOutcome::Stale,
        Ok(SeenHandoffReply::Unknown) => SeenTransferOutcome::Unknown,
        Err(_) => SeenTransferOutcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_handoff_request_round_trips_through_the_wire_codec() {
        let request = SeenHandoffRequest {
            schedule_id: CronScheduleId::from_bytes([7; 16]),
            revision: 42,
            cursor_unix_ms: 1_700_000_000_000,
            seen: vec![CronOccurrenceId::new(
                CronScheduleId::from_bytes([7; 16]),
                1_700_000_000_000,
            )],
            incarnation: 3,
        };
        let encoded = crate::task::codec::encode_bounded(&request, HANDOFF_PAYLOAD_LIMIT).unwrap();
        let decoded: SeenHandoffRequest = crate::task::codec::decode_bounded(&encoded).unwrap();
        assert_eq!(decoded.schedule_id, request.schedule_id);
        assert_eq!(decoded.revision, request.revision);
        assert_eq!(decoded.cursor_unix_ms, request.cursor_unix_ms);
        assert_eq!(decoded.seen, request.seen);
        assert_eq!(decoded.incarnation, request.incarnation);
    }

    #[test]
    fn malformed_bytes_fail_to_decode_without_panicking() {
        let garbage = Bytes::from_static(b"\xff\xff\xff not a valid postcard payload");
        assert!(crate::task::codec::decode_bounded::<SeenHandoffRequest>(&garbage).is_err());
        assert_eq!(decode_reply_outcome(&garbage), SeenTransferOutcome::Failed);
    }
}
