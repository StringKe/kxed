use crate::cron::protocol::{CronCancelRequest, CANCEL_PAYLOAD_LIMIT};
use crate::{TaskService, TaskSubmitError};
use bytes::Bytes;

impl TaskService {
    /// `KIND_TASK_CRON_CANCEL` 的接收端：facade 把 ask 的原始 payload 转手过来，
    /// 这里负责解码、按代次判定并落地。这条 kind 没有 capability 与准入 gate，
    /// drain 中的成员也必须回话，否则取消永远收不齐一轮。
    pub async fn accept_cron_cancel(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        // 取消是新增 wire kind，没有需要补零兼容的旧帧：这里用严格解码，
        // 短一个字节的载荷宁可拒收，也不要被补成一个看起来合法的取消。
        let request: CronCancelRequest =
            crate::codec::decode_bounded(&wire).map_err(|_| TaskSubmitError::Serialization)?;
        let reply = self.inner.runtime.cron.apply_cancel(
            request.schedule_id,
            request.incarnation,
            &self.inner.runtime.metrics,
        );
        crate::codec::encode_bounded(&reply, CANCEL_PAYLOAD_LIMIT)
            .map_err(|_| TaskSubmitError::Serialization)
    }
}

#[cfg(test)]
mod tests {
    use super::{Bytes, CronCancelRequest, TaskService, TaskSubmitError};
    use crate::cron::protocol::CronCancelReply;
    use crate::cron::CronScheduleId;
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

    fn wire(schedule_id: CronScheduleId, incarnation: u64) -> Bytes {
        CronCancelRequest {
            schedule_id,
            incarnation,
        }
        .encode()
        .expect("cancel request fits the wire budget")
    }

    fn decode(reply: Bytes) -> CronCancelReply {
        crate::codec::decode_bounded(&reply).expect("reply must decode")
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

    /// 本地没有 record 时也必须留下 tombstone，否则宣告者会在下一个重宣告周期
    /// 把这条已取消的 schedule 原样种回来。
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
