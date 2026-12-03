use super::super::counters::RuntimeCounters;
use crate::runtime::{LivecellRuntime, RuntimeError, RuntimeInner};
use crate::sync::atomic::Ordering;
use std::sync::Arc;

/// 上传 body 在内存里的字节预留。宿主在读 body 之前取得，持有到 handler 结束；
/// 请求被取消而 handler 仍在后台写入时，预留随 handler 一起留存。
#[must_use = "dropping the reservation returns its bytes to the upload budget"]
pub struct UploadReservation {
    inner: Arc<RuntimeInner>,
    bytes: usize,
}

/// 每条上传至少按这么多字节计入预算（不超过 `max_upload_bytes`）：0 字节申报不占预算时，在途条数只剩宿主名额约束。
const MIN_UPLOAD_CHARGE: usize = 4096;

impl Drop for UploadReservation {
    fn drop(&mut self) {
        release_upload(&self.inner.counters, self.bytes);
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
    /// 按申报大小预留上传字节与一个在途名额：并发上传的 body 与 handler 期间常驻的字节合计不超过 `max_in_flight_upload_bytes`，同时在途的上传不超过 `max_in_flight_uploads`，超出回 Busy 让浏览器稍后重试。
    pub fn upload_reserve(&self, bytes: usize) -> Result<UploadReservation, RuntimeError> {
        let config = &self.inner.config;
        let counters = &self.inner.counters;
        let charge = bytes.max(MIN_UPLOAD_CHARGE.min(config.max_upload_bytes));
        if !reserve_upload(
            counters,
            charge,
            config.max_in_flight_uploads,
            config.max_in_flight_upload_bytes,
        ) {
            counters
                .upload_budget_reject_total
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

/// 先占在途名额再记字节；字节超出上限时名额随即退回，被拒绝的预留不留下占用。
fn reserve_upload(
    counters: &RuntimeCounters,
    charge: usize,
    max_in_flight: usize,
    max_bytes: usize,
) -> bool {
    let mut current = counters.upload_in_flight.load(Ordering::Acquire);
    let slot_reserved = loop {
        if current >= max_in_flight {
            break false;
        }
        match counters.upload_in_flight.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break true,
            Err(observed) => current = observed,
        }
    };
    if !slot_reserved {
        return false;
    }
    let mut current_bytes = counters.upload_in_flight_bytes.load(Ordering::Acquire);
    let bytes_reserved = loop {
        let Some(total) = current_bytes
            .checked_add(charge)
            .filter(|total| *total <= max_bytes)
        else {
            break false;
        };
        match counters.upload_in_flight_bytes.compare_exchange_weak(
            current_bytes,
            total,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break true,
            Err(observed) => current_bytes = observed,
        }
    };
    if !bytes_reserved {
        counters.upload_in_flight.fetch_sub(1, Ordering::AcqRel);
    }
    bytes_reserved
}

fn release_upload(counters: &RuntimeCounters, bytes: usize) {
    counters
        .upload_in_flight_bytes
        .fetch_sub(bytes, Ordering::AcqRel);
    counters.upload_in_flight.fetch_sub(1, Ordering::AcqRel);
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::{release_upload, reserve_upload};
    use crate::runtime::counters::RuntimeCounters;
    use crate::sync::atomic::{AtomicUsize, Ordering};
    use loom::sync::Arc;
    use loom::thread;

    /// 两道预算在并发下都不越界，字节预留失败的线程把名额退回；全部释放后两个计数归零。
    /// 两边都预留过之前不归还，否则先成功的一方释放后另一方还能再占一份，测不到上限。
    #[test]
    fn concurrent_reservations_stay_within_both_budgets_and_roll_back() {
        loom::model(|| {
            let counters = Arc::new(RuntimeCounters::default());
            let attempts = Arc::new(AtomicUsize::new(0));
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let counters = Arc::clone(&counters);
                    let attempts = Arc::clone(&attempts);
                    thread::spawn(move || {
                        let granted = reserve_upload(&counters, 1, 2, 1);
                        attempts.fetch_add(1, Ordering::AcqRel);
                        while attempts.load(Ordering::Acquire) < 2 {
                            thread::yield_now();
                        }
                        if granted {
                            assert!(counters.upload_in_flight.load(Ordering::Acquire) <= 2);
                            assert!(counters.upload_in_flight_bytes.load(Ordering::Acquire) <= 1);
                            release_upload(&counters, 1);
                        }
                        granted
                    })
                })
                .collect();
            let granted: Vec<bool> = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect();
            assert_eq!(
                granted.iter().filter(|granted| **granted).count(),
                1,
                "{granted:?}"
            );
            assert_eq!(counters.upload_in_flight.load(Ordering::Acquire), 0);
            assert_eq!(counters.upload_in_flight_bytes.load(Ordering::Acquire), 0);
        });
    }
}
