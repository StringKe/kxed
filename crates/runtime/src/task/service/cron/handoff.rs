use crate::task::metrics::SeenTransferOutcome;
use crate::task::runtime::{deliver_handoff, SeenHandoffReply, SeenHandoffRequest, SEEN_LIMIT};
use crate::task::service::TaskService;
use crate::task::TaskSubmitError;
use bytes::Bytes;
use tokio::time::Instant;

impl TaskService {
    /// 停机退出阶段在 `close_external` 停用记录前，将本机最后确认持有的活跃计划触发窗口交接给接任节点。
    pub(in crate::task::service) async fn handoff_owned_schedules(&self, deadline: Instant) {
        let shared = &self.inner.runtime;
        let intents = shared
            .cron
            .exit_handoff_intents(self.inner.settings.cron_transfer_limit);
        for intent in intents {
            if Instant::now() >= deadline {
                return;
            }
            deliver_handoff(shared, intent, true).await;
        }
    }

    /// `KIND_TASK_CRON_SEEN_HANDOFF` 接收端：解码并按 `revision` 与记录状态合并触发窗口，记录对应指标后返回应答。
    pub async fn accept_seen_handoff(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        let request: SeenHandoffRequest = crate::task::codec::decode_bounded(&wire)
            .map_err(|_| TaskSubmitError::Serialization)?;
        let reply = if request.seen.len() > SEEN_LIMIT {
            // 超出最多 8 条的协议上限时直接按 `Stale` 拒绝，不修改本地状态。
            SeenHandoffReply::Stale
        } else {
            match self.inner.runtime.cron.get(request.schedule_id) {
                None => SeenHandoffReply::Unknown,
                Some(record) => record.apply_seen_handoff(
                    request.incarnation,
                    request.revision,
                    request.cursor_unix_ms,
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
        crate::task::codec::encode_bounded(&reply, u32::MAX as usize)
            .map_err(|_| TaskSubmitError::Serialization)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Bytes, SeenHandoffReply, SeenHandoffRequest, TaskService, TaskSubmitError, SEEN_LIMIT,
    };
    use crate::task::cron::{CronOccurrenceId, CronScheduleId};
    use crate::task::{InstalledTaskAdapter, LocalCronPlacement, TaskSettings};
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
            cursor_unix_ms: 0,
            seen: Vec::new(),
            incarnation: 0,
        };
        let wire = crate::task::codec::encode_bounded(&request, 4_096).unwrap();

        let reply_wire = service.accept_seen_handoff(wire).await.unwrap();

        let reply: SeenHandoffReply = crate::task::codec::decode_bounded(&reply_wire).unwrap();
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
            cursor_unix_ms: 0,
            seen: (0..(SEEN_LIMIT as i64 + 1))
                .map(|offset| CronOccurrenceId::new(schedule_id, offset))
                .collect(),
            incarnation: 0,
        };
        let wire = crate::task::codec::encode_bounded(&request, 4_096).unwrap();

        let reply_wire = service.accept_seen_handoff(wire).await.unwrap();

        let reply: SeenHandoffReply = crate::task::codec::decode_bounded(&reply_wire).unwrap();
        assert_eq!(
            reply,
            SeenHandoffReply::Stale,
            "a seen window over the wire limit must be rejected, not silently truncated"
        );
        service.shutdown().await.unwrap();
    }
}
