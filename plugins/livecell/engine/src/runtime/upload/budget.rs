use crate::runtime::{LivecellRuntime, RuntimeError, RuntimeInner};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// 上传 body 在内存里的字节预留。宿主在读 body 之前取得，持有到 handler 结束；
/// 请求被取消而 handler 仍在后台写入时，预留随 handler 一起留存。
#[must_use = "dropping the reservation returns its bytes to the upload budget"]
pub struct UploadReservation {
    inner: Arc<RuntimeInner>,
    bytes: usize,
}

/// 每条上传至少按这么多字节计入预算（不超过 `max_upload_bytes`）：0 字节申报不占预算时，
/// 在途条数只剩宿主名额约束。
const MIN_UPLOAD_CHARGE: usize = 4096;

impl Drop for UploadReservation {
    fn drop(&mut self) {
        let counters = &self.inner.counters;
        counters
            .upload_inflight_bytes
            .fetch_sub(self.bytes, Ordering::AcqRel);
        counters.upload_inflight.fetch_sub(1, Ordering::AcqRel);
    }
}

impl std::fmt::Debug for UploadReservation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UploadReservation")
            .field("bytes", &self.bytes)
            .finish()
    }
}

impl LivecellRuntime {
    /// 按申报大小预留上传字节与一个在途名额：并发上传的 body 与 handler 期间常驻的字节合计不超过
    /// `max_inflight_upload_bytes`，同时在途的上传不超过 `max_inflight_uploads`，超出回 Busy 让浏览器稍后重试。
    pub fn upload_reserve(&self, bytes: usize) -> Result<UploadReservation, RuntimeError> {
        let config = &self.inner.config;
        let counters = &self.inner.counters;
        let charge = bytes.max(MIN_UPLOAD_CHARGE.min(config.max_upload_bytes));
        let slot =
            counters
                .upload_inflight
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                    (current < config.max_inflight_uploads).then_some(current + 1)
                });
        let reserved = slot.is_ok()
            && counters
                .upload_inflight_bytes
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                    current
                        .checked_add(charge)
                        .filter(|total| *total <= config.max_inflight_upload_bytes)
                })
                .is_ok();
        if !reserved {
            if slot.is_ok() {
                counters.upload_inflight.fetch_sub(1, Ordering::AcqRel);
            }
            counters
                .upload_budget_rejected
                .fetch_add(1, Ordering::Relaxed);
            return Err(RuntimeError::Busy {
                resource: "upload byte budget",
            });
        }
        Ok(UploadReservation {
            inner: self.inner.clone(),
            bytes: charge,
        })
    }
}
