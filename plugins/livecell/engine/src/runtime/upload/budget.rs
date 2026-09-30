use super::*;

/// 上传 body 在内存里的字节预留。宿主在读 body 之前取得，持有到 handler 结束；
/// 请求被取消而 handler 仍在后台写入时，预留随 handler 一起留存。
#[must_use = "dropping the reservation returns its bytes to the upload budget"]
pub struct UploadReservation {
    inner: Arc<RuntimeInner>,
    bytes: usize,
}

impl Drop for UploadReservation {
    fn drop(&mut self) {
        self.inner
            .counters
            .upload_inflight_bytes
            .fetch_sub(self.bytes, Ordering::AcqRel);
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
    /// 按申报大小预留上传字节：并发上传的 body 与 handler 期间常驻的字节合计不超过
    /// `max_inflight_upload_bytes`，超出回 Busy 让浏览器稍后重试。
    pub fn upload_reserve(&self, bytes: usize) -> Result<UploadReservation, RuntimeError> {
        let limit = self.inner.config.max_inflight_upload_bytes;
        let inflight = &self.inner.counters.upload_inflight_bytes;
        let reserved = inflight.fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            current.checked_add(bytes).filter(|total| *total <= limit)
        });
        if reserved.is_err() {
            self.inner
                .counters
                .upload_budget_rejected
                .fetch_add(1, Ordering::Relaxed);
            return Err(RuntimeError::Busy {
                resource: "upload byte budget",
            });
        }
        Ok(UploadReservation {
            inner: self.inner.clone(),
            bytes,
        })
    }
}
