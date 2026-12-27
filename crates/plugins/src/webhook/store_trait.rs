//! 出站 Webhook 传输抽象与持久化 Outbox 存储抽象（含 `Arc<T>` 委托与脱敏截断辅助）。

use super::types::{
    WebhookAttemptRecord, WebhookDeliveryRequest, WebhookDeliveryResponse, WebhookOutboxError,
    WebhookOutboxRecord, WebhookTransportError,
};
use futures_util::future::BoxFuture;
use kxed_utils::text::{mask_url_credentials, truncate_chars_with_ellipsis};

const MAX_ERROR_CHARS: usize = 512;

/// 出站 Webhook HTTP 传输抽象，便于接入 `HttpClient` 或单测桩实现。
pub trait WebhookTransport: Send + Sync {
    fn send(
        &self,
        request: WebhookDeliveryRequest,
    ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>>;
}

/// 持久化 Outbox 存储抽象（支持内存实现与 SeaORM SQL 实现）。
pub trait WebhookOutboxStore: Send + Sync {
    /// 是否为进程内存储（例如 [`super::MemoryWebhookOutboxStore`]）；多进程拓扑下由 `task_storage` 本地数据面守卫拦截。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 进程内存储判定：`Ok(true)` 确定进程内，`Ok(false)` 确定共享，`Err(reason)` 无法确认。
    fn check_process_local(&self) -> Result<bool, String> {
        Ok(self.is_process_local())
    }

    /// 为一次领取及其后续回写提供独立的存储句柄。默认直接使用原存储。
    /// 调度器只在该句柄上调用一次 `claim_due`，再用同一句柄结算或归还该批记录。
    fn delivery_batch(&self) -> Option<Box<dyn WebhookOutboxStore + '_>> {
        None
    }

    fn enqueue(&self, record: WebhookOutboxRecord)
    -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn claim_due(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<WebhookOutboxRecord>, WebhookOutboxError>>;

    fn mark_delivered(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn schedule_retry(
        &self,
        id: &str,
        next_attempt_at_ms: i64,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn mark_dead_letter(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn get(
        &self,
        id: &str,
    ) -> BoxFuture<'_, Result<Option<WebhookOutboxRecord>, WebhookOutboxError>>;

    /// 归还因分道队头阻塞而本轮未投递的已认领记录租约，使下一轮可立即按序重领；默认空实现供无租约存储复用。
    fn release_claimed(&self, _ids: &[String]) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        Box::pin(async { Ok(()) })
    }
}

impl<T: WebhookOutboxStore + ?Sized> WebhookOutboxStore for std::sync::Arc<T> {
    fn is_process_local(&self) -> bool {
        (**self).is_process_local()
    }

    fn check_process_local(&self) -> Result<bool, String> {
        (**self).check_process_local()
    }

    fn delivery_batch(&self) -> Option<Box<dyn WebhookOutboxStore + '_>> {
        (**self).delivery_batch()
    }

    fn enqueue(
        &self,
        record: WebhookOutboxRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).enqueue(record)
    }

    fn claim_due(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<WebhookOutboxRecord>, WebhookOutboxError>> {
        (**self).claim_due(now_ms, limit)
    }

    fn mark_delivered(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).mark_delivered(id, attempt)
    }

    fn schedule_retry(
        &self,
        id: &str,
        next_attempt_at_ms: i64,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).schedule_retry(id, next_attempt_at_ms, attempt)
    }

    fn mark_dead_letter(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).mark_dead_letter(id, attempt)
    }

    fn get(
        &self,
        id: &str,
    ) -> BoxFuture<'_, Result<Option<WebhookOutboxRecord>, WebhookOutboxError>> {
        (**self).get(id)
    }

    fn release_claimed(&self, ids: &[String]) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).release_claimed(ids)
    }
}

pub(super) fn sanitize_error_text(raw: &str) -> String {
    let scrubbed = mask_url_credentials(raw);
    truncate_chars_with_ellipsis(&scrubbed, MAX_ERROR_CHARS)
}
