use super::TaskService;
use crate::metrics::SeenTransferOutcome;
use crate::runtime::{deliver_handoff, SeenHandoffReply, SeenHandoffRequest, SEEN_LIMIT};
use crate::{CronOwnership, TaskSubmitError};
use bytes::Bytes;
use tokio::time::Instant;

impl TaskService {
    /// 退出路径上主动把本机仍然拥有的 schedule 的 seen window 交给接任者。
    /// 必须在 `close_external` 之前跑：`cron.close()` 之后 record 不再 active，
    /// 调度器也不会再走到 `Owned -> Foreign` 翻转，退出全程一次交接都发不出去。
    pub(super) async fn handoff_owned_schedules(&self, deadline: Instant) {
        let shared = &self.inner.runtime;
        let intents = shared
            .cron
            .exit_handoff_intents(self.inner.settings.cron_transfer_limit);
        for intent in intents {
            if Instant::now() >= deadline {
                return;
            }
            if shared
                .cron_placement
                .ownership(intent.schedule_id.as_bytes())
                != CronOwnership::Owned
            {
                continue;
            }
            deliver_handoff(shared, intent, true).await;
        }
    }

    /// `KIND_TASK_CRON_SEEN_HANDOFF` 的接收端：facade 把 ask 的原始 payload
    /// 转手过来，这里负责解码、按 `revision` 与 record 状态判定、编码应答。
    /// handoff 是优化，任何一步失败都只落地成一个 metrics 结局，不 panic。
    pub async fn accept_seen_handoff(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        let request: SeenHandoffRequest =
            crate::codec::decode_bounded(&wire).map_err(|_| TaskSubmitError::Serialization)?;
        let reply = if request.seen.len() > SEEN_LIMIT {
            // 载荷本身违反了「最多 8 条」的 wire 约定：视为不合规请求直接拒绝，
            // 不查记录、不改任何状态。
            SeenHandoffReply::Stale
        } else {
            match self.inner.runtime.cron.lookup(request.schedule_id) {
                None => SeenHandoffReply::Unknown,
                Some(record) => record.apply_seen_handoff(
                    request.revision,
                    request.cursor_unix_millis,
                    &request.seen,
                ),
            }
        };
        self.inner
            .runtime
            .metrics
            .record_seen_transfer(match reply {
                SeenHandoffReply::Applied => SeenTransferOutcome::Applied,
                SeenHandoffReply::Stale => SeenTransferOutcome::Stale,
                SeenHandoffReply::Unknown => SeenTransferOutcome::Unknown,
            });
        crate::codec::encode_bounded(&reply, u32::MAX as usize)
            .map_err(|_| TaskSubmitError::Serialization)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cron::{CronOccurrenceId, CronScheduleId};
    use crate::{InstalledTaskAdapter, LocalCronPlacement, TaskSettings};
    use std::sync::Arc;

    fn service() -> TaskService {
        TaskService::with_adapter_and_placement(
            TaskSettings::default(),
            InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn malformed_bytes_are_rejected_without_panicking() {
        let service = service();
        let result = service
            .accept_seen_handoff(Bytes::from_static(b"\xff\xff not postcard"))
            .await;
        assert_eq!(result.unwrap_err(), TaskSubmitError::Serialization);
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn unknown_schedule_id_reports_unknown_without_a_local_record() {
        let service = service();
        let request = SeenHandoffRequest {
            schedule_id: CronScheduleId::from_bytes([9; 16]),
            revision: 1,
            cursor_unix_millis: 0,
            seen: Vec::new(),
        };
        let wire = crate::codec::encode_bounded(&request, 4_096).unwrap();

        let reply_wire = service.accept_seen_handoff(wire).await.unwrap();

        let reply: SeenHandoffReply = crate::codec::decode_bounded(&reply_wire).unwrap();
        assert_eq!(reply, SeenHandoffReply::Unknown);
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn oversized_seen_window_is_rejected_as_stale() {
        let service = service();
        let schedule_id = CronScheduleId::from_bytes([3; 16]);
        let request = SeenHandoffRequest {
            schedule_id,
            revision: 1,
            cursor_unix_millis: 0,
            seen: (0..(SEEN_LIMIT as i64 + 1))
                .map(|offset| CronOccurrenceId::new(schedule_id, offset))
                .collect(),
        };
        let wire = crate::codec::encode_bounded(&request, 4_096).unwrap();

        let reply_wire = service.accept_seen_handoff(wire).await.unwrap();

        let reply: SeenHandoffReply = crate::codec::decode_bounded(&reply_wire).unwrap();
        assert_eq!(
            reply,
            SeenHandoffReply::Stale,
            "a seen window over the wire limit must be rejected, not silently truncated"
        );
        service.shutdown().await.unwrap();
    }
}
