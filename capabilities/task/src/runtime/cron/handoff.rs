use crate::cron::{CronOccurrenceId, CronScheduleId};
use crate::metrics::SeenTransferOutcome;
use crate::runtime::RuntimeShared;
use crate::TaskFuture;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// handoff 载荷是固定几个字段外加最多 8 条 `CronOccurrenceId`，远小于这个上限；
/// 只是给 postcard 编码一个安全边界，不是容量设计点。
const HANDOFF_PAYLOAD_LIMIT: usize = 4_096;

/// `Owned -> Foreign` 翻转时旧 owner 送给新 owner 的 wire 载荷。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SeenHandoffRequest {
    pub schedule_id: CronScheduleId,
    pub revision: u64,
    pub cursor_unix_millis: i64,
    pub seen: Vec<CronOccurrenceId>,
    /// 交接只在同一代次之间有意义：同内容重建复用同一个 id，没有代次的话
    /// 上一代的 seen window 会把新一代的第一次触发直接抹掉。滚动升级期旧帧
    /// 缺这一段，补零解码成第 0 代。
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

/// owner.rs 在 `Owned -> Foreign` 翻转处构造的发送意图，与具体 `CronRecord`
/// 解耦，方便调度器主循环把发送动作放进异步 future 而不阻塞 due 扫描。
pub(crate) struct HandoffIntent {
    pub schedule_id: CronScheduleId,
    pub revision: u64,
    pub cursor_unix_millis: i64,
    pub seen: Vec<CronOccurrenceId>,
    pub incarnation: u64,
}

impl crate::runtime::cron::CronRuntime {
    /// 退出前的一次性快照：仍然 active、且最后一次确定归属判定是 `Owned` 的
    /// schedule 各出一份 handoff 意图。从未被扫到 due 的 record 停在 UNKNOWN，
    /// 它 revision 为 0、seen 为空，本来就没有可交接内容。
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

/// 把一次 handoff 发送变成调度器主循环可以 `push` 进 `FuturesUnordered` 的
/// future：编码失败、对端不可达、超时都只落地成 `{outcome="failed"}`，
/// handoff 是优化而非正确性前提，任何失败都不阻塞接管。
pub(crate) fn send_handoff(
    shared: Arc<RuntimeShared>,
    intent: HandoffIntent,
) -> TaskFuture<'static, ()> {
    Box::pin(async move { deliver_handoff(&shared, intent, false).await })
}

/// `on_exit` 决定选目标的方式：常规翻转时本机已经不是 winner，直接投给当前
/// winner；退出路径上本机往往还是 winner，必须剔除自己后交给接任者。
pub(crate) async fn deliver_handoff(shared: &RuntimeShared, intent: HandoffIntent, on_exit: bool) {
    let schedule_id = intent.schedule_id;
    let request = SeenHandoffRequest {
        schedule_id,
        revision: intent.revision,
        cursor_unix_millis: intent.cursor_unix_millis,
        seen: intent.seen,
        incarnation: intent.incarnation,
    };
    let outcome = match crate::codec::encode_bounded(&request, HANDOFF_PAYLOAD_LIMIT) {
        Ok(payload) => {
            let deadline = shared.settings.control_deadline;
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
    match crate::codec::decode_bounded::<SeenHandoffReply>(reply) {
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
            cursor_unix_millis: 1_700_000_000_000,
            seen: vec![CronOccurrenceId::new(
                CronScheduleId::from_bytes([7; 16]),
                1_700_000_000_000,
            )],
            incarnation: 3,
        };
        let encoded = crate::codec::encode_bounded(&request, HANDOFF_PAYLOAD_LIMIT).unwrap();
        let decoded: SeenHandoffRequest = crate::codec::decode_bounded(&encoded).unwrap();
        assert_eq!(decoded.schedule_id, request.schedule_id);
        assert_eq!(decoded.revision, request.revision);
        assert_eq!(decoded.cursor_unix_millis, request.cursor_unix_millis);
        assert_eq!(decoded.seen, request.seen);
        assert_eq!(decoded.incarnation, request.incarnation);
    }

    /// 滚动升级窗口：不带尾字段的旧帧必须解码成第 0 代，而不是整批解码失败。
    #[test]
    fn a_frame_without_the_incarnation_tail_decodes_as_the_zeroth_one() {
        #[derive(serde::Serialize)]
        struct Legacy {
            schedule_id: CronScheduleId,
            revision: u64,
            cursor_unix_millis: i64,
            seen: Vec<CronOccurrenceId>,
        }
        let legacy = Legacy {
            schedule_id: CronScheduleId::from_bytes([1; 16]),
            revision: 9,
            cursor_unix_millis: 5,
            seen: Vec::new(),
        };
        let encoded = crate::codec::encode_bounded(&legacy, HANDOFF_PAYLOAD_LIMIT).unwrap();
        let decoded: SeenHandoffRequest = crate::codec::decode_optional_tail(&encoded).unwrap();
        assert_eq!(decoded.revision, 9);
        assert_eq!(decoded.incarnation, 0);
    }

    #[test]
    fn seen_handoff_reply_round_trips_through_the_wire_codec() {
        for reply in [
            SeenHandoffReply::Applied,
            SeenHandoffReply::Stale,
            SeenHandoffReply::Unknown,
        ] {
            let encoded = crate::codec::encode_bounded(&reply, HANDOFF_PAYLOAD_LIMIT).unwrap();
            let decoded: SeenHandoffReply = crate::codec::decode_bounded(&encoded).unwrap();
            assert_eq!(decoded, reply);
        }
    }

    #[test]
    fn malformed_bytes_fail_to_decode_without_panicking() {
        let garbage = Bytes::from_static(b"\xff\xff\xff not a valid postcard payload");
        assert!(crate::codec::decode_bounded::<SeenHandoffRequest>(&garbage).is_err());
        assert_eq!(decode_reply_outcome(&garbage), SeenTransferOutcome::Failed);
    }
}
