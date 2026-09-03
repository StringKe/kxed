//! 接入节点侧背压：并发闸 try_acquire 失败直接 503 不排队，令牌桶按来源分桶。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::Semaphore;

/// 接入节点的并发闸与按来源限流。信号量 try_acquire 失败直接 503 不排队；
/// 令牌桶按来源分桶，防止单一来源 1:1 驱动跨节点 ask。
pub(crate) struct AdmissionGate {
    inflight: Arc<Semaphore>,
    source_rps: f64,
    source_burst: usize,
    sources: Mutex<HashMap<String, SourceBucket>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionRejected {
    Inflight,
    Rate,
}

struct SourceBucket {
    tokens: f64,
    last_refill: Instant,
}

impl AdmissionGate {
    pub(crate) fn new(max_inflight: usize, source_rps: usize) -> Self {
        Self {
            inflight: Arc::new(Semaphore::new(max_inflight)),
            source_rps: source_rps as f64,
            source_burst: source_rps.saturating_mul(2),
            sources: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) async fn admit(
        self: &Arc<Self>,
        source: Option<&str>,
    ) -> Result<Admission, AdmissionRejected> {
        let permit = self.inflight.clone().try_acquire_owned().map_err(|_| {
            self.sweep_sources();
            AdmissionRejected::Inflight
        })?;
        let key = source.unwrap_or("anonymous").to_string();
        if !self.allow(&key) {
            return Err(AdmissionRejected::Rate);
        }
        Ok(Admission { _permit: permit })
    }

    fn allow(&self, key: &str) -> bool {
        let mut sources = self.sources.lock().expect("Livewire source buckets");
        let now = Instant::now();
        let bucket = sources.entry(key.to_string()).or_insert(SourceBucket {
            tokens: self.source_burst as f64,
            last_refill: now,
        });
        let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * self.source_rps).min(self.source_burst as f64);
        bucket.last_refill = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    fn sweep_sources(&self) {
        let mut sources = self.sources.lock().expect("Livewire source buckets");
        if sources.len() < 1024 {
            return;
        }
        let now = Instant::now();
        sources.retain(|_, bucket| now.duration_since(bucket.last_refill).as_secs() < 60);
    }
}

pub(crate) struct Admission {
    _permit: tokio::sync::OwnedSemaphorePermit,
}
