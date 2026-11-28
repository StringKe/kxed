use crate::task::cron::protocol::{CronCancelRequest, CANCEL_PAYLOAD_LIMIT};
use crate::task::{TaskService, TaskSubmitError};
use bytes::Bytes;

impl TaskService {
    /// `KIND_TASK_CRON_CANCEL` 接收端：解码并按代次落地取消；不设准入拦截，确保 drain 中的成员也能应答。
    pub async fn accept_cron_cancel(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        // 严格解码：短一个字节的载荷宁可拒收，也不要被补成一个看起来合法的取消。
        let request: CronCancelRequest = crate::task::codec::decode_bounded(&wire)
            .map_err(|_| TaskSubmitError::Serialization)?;
        let reply = self.inner.runtime.cron.apply_cancel(
            request.schedule_id,
            request.incarnation,
            &self.inner.runtime.metrics,
        );
        crate::task::codec::encode_bounded(&reply, CANCEL_PAYLOAD_LIMIT)
            .map_err(|_| TaskSubmitError::Serialization)
    }
}

#[cfg(test)]
mod tests {
    use super::{Bytes, CronCancelRequest, TaskService, TaskSubmitError};
    use crate::task::cron::protocol::CronCancelReply;
    use crate::task::cron::CronScheduleId;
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

    fn wire(schedule_id: CronScheduleId, incarnation: u64) -> Bytes {
        CronCancelRequest {
            schedule_id,
            incarnation,
        }
        .encode()
        .expect("cancel request fits the wire budget")
    }

    fn decode(reply: Bytes) -> CronCancelReply {
        crate::task::codec::decode_bounded(&reply).expect("reply must decode")
    }

    #[tokio::test]
    async fn malformed_bytes_are_rejected_without_panicking() {
        let service = service();
        let result = service
            .accept_cron_cancel(Bytes::from_static(b"\xff\xff not postcard"))
            .await;
        assert_eq!(result.unwrap_err(), TaskSubmitError::Serialization);
        service.shutdown().await.unwrap();
    }

    /// 本地尚无 record 时同样记录 tombstone，防止后续重宣告把已取消的 schedule 重新写入。
    #[tokio::test]
    async fn an_unknown_schedule_is_tombstoned_and_later_cancels_are_stale() {
        let service = service();
        let id = CronScheduleId::from_bytes([5; 16]);

        assert_eq!(
            decode(service.accept_cron_cancel(wire(id, 4)).await.unwrap()),
            CronCancelReply::NotFound
        );
        assert_eq!(
            decode(service.accept_cron_cancel(wire(id, 1)).await.unwrap()),
            CronCancelReply::StaleIncarnation,
            "更低代次的迟到取消不得覆盖已知的更高代次"
        );
        assert_eq!(
            decode(service.accept_cron_cancel(wire(id, 4)).await.unwrap()),
            CronCancelReply::NotFound,
            "同代次重发必须幂等"
        );
        service.shutdown().await.unwrap();
    }
}
