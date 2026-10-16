//! 接入节点侧背压：并发闸 try_acquire 失败直接 503 不排队，令牌桶按来源分桶。

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// 令牌桶表是定长数组，来源经哈希落桶：桶数与来源基数无关，远端可控的字符串
/// 因此无法把内存推高，也不需要任何清扫路径。
const SOURCE_BUCKETS: usize = 4096;
/// 参与哈希的来源字符串上限：更长的输入不增加区分度，只增加每请求的哈希开销。
const MAX_SOURCE_BYTES: usize = 256;
/// 背压等待单次睡眠的下限：按令牌亏空算出的时长低于它只会空转。
const WAIT_GRANULARITY: Duration = Duration::from_millis(5);

/// 接入节点的并发闸与按来源限流。信号量 try_acquire 失败直接 503 不排队；
/// 令牌桶按来源分桶，防止单一来源 1:1 驱动跨节点 ask。
pub(crate) struct AdmissionGate {
    inflight: Arc<Semaphore>,
    /// WS 代理与 HTTP 转发分持并发额度：共用一份时长连接的背压等待会把令牌
    /// 全部占住，同进程的 HTTP 命令只能拿到 503。
    sessions: Arc<Semaphore>,
    source_requests_per_second: f64,
    source_burst: f64,
    sources: Mutex<Vec<SourceBucket>>,
    /// 每进程随机密钥：落桶不可离线预测，攻击者无法构造与指定受害者同桶的来源字符串。
    bucket_hasher: RandomState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionRejected {
    Inflight,
    Rate,
}

#[derive(Clone, Copy)]
struct SourceBucket {
    tokens: f64,
    last_refill: Instant,
}

impl AdmissionGate {
    pub(crate) fn new(max_in_flight: usize, source_requests_per_second: usize) -> Self {
        let burst = source_requests_per_second.saturating_mul(2) as f64;
        let now = Instant::now();
        Self {
            inflight: Arc::new(Semaphore::new(max_in_flight)),
            sessions: Arc::new(Semaphore::new(session_in_flight(max_in_flight))),
            source_requests_per_second: source_requests_per_second as f64,
            source_burst: burst,
            sources: Mutex::new(vec![
                SourceBucket {
                    tokens: burst,
                    last_refill: now,
                };
                SOURCE_BUCKETS
            ]),
            bucket_hasher: RandomState::new(),
        }
    }

    pub(crate) async fn admit(
        self: &Arc<Self>,
        source: Option<&str>,
    ) -> Result<Admission, AdmissionRejected> {
        let permit = self
            .inflight
            .clone()
            .try_acquire_owned()
            .map_err(|_| AdmissionRejected::Inflight)?;
        if self.take_token(source.unwrap_or("anonymous")).is_none() {
            return Err(AdmissionRejected::Rate);
        }
        Ok(Admission { _permit: permit })
    }

    /// WS 代理会话面的即时变体：与 HTTP 转发面分持并发额度。
    pub(crate) async fn admit_session(
        self: &Arc<Self>,
        source: &str,
    ) -> Result<Admission, AdmissionRejected> {
        let permit = self
            .sessions
            .clone()
            .try_acquire_owned()
            .map_err(|_| AdmissionRejected::Inflight)?;
        if self.take_token(source).is_none() {
            return Err(AdmissionRejected::Rate);
        }
        Ok(Admission { _permit: permit })
    }

    /// 背压变体：并发与令牌都等到 `budget` 用完才放弃，供 WS 代理逐帧使用。
    /// 拒绝即断连会把一次突发变成成片重连，等待才是代理该有的语义。
    pub(crate) async fn admit_wait(
        self: &Arc<Self>,
        source: &str,
        budget: Duration,
    ) -> Result<Admission, AdmissionRejected> {
        let deadline = Instant::now() + budget;
        // 先等令牌再取并发额度：被限速的连接不能在等待期间占住会话面的额度。
        while let Err(deficit) = self.try_token(source) {
            let now = Instant::now();
            if now >= deadline {
                return Err(AdmissionRejected::Rate);
            }
            tokio::time::sleep(deficit.max(WAIT_GRANULARITY).min(deadline - now)).await;
        }
        let permit =
            tokio::time::timeout_at(deadline.into(), self.sessions.clone().acquire_owned())
                .await
                .map_err(|_| AdmissionRejected::Inflight)?
                .map_err(|_| AdmissionRejected::Inflight)?;
        Ok(Admission { _permit: permit })
    }

    fn bucket_index(&self, key: &str) -> usize {
        let bytes = key.as_bytes();
        let truncated = &bytes[..bytes.len().min(MAX_SOURCE_BYTES)];
        (self.bucket_hasher.hash_one(truncated) % SOURCE_BUCKETS as u64) as usize
    }

    fn take_token(&self, key: &str) -> Option<()> {
        self.try_token(key).ok()
    }

    /// 取不到令牌时返回补足一枚令牌还需的时长，等待方据此一次睡够而不是轮询。
    fn try_token(&self, key: &str) -> Result<(), Duration> {
        let index = self.bucket_index(key);
        let mut sources = self.sources.lock().expect("Livecell source buckets");
        let bucket = &mut sources[index];
        let now = Instant::now();
        let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
        bucket.tokens =
            (bucket.tokens + elapsed * self.source_requests_per_second).min(self.source_burst);
        bucket.last_refill = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            return Ok(());
        }
        let deficit =
            (1.0 - bucket.tokens) / self.source_requests_per_second.max(f64::MIN_POSITIVE);
        Err(Duration::try_from_secs_f64(deficit).unwrap_or(Duration::MAX))
    }
}

/// 会话面额度取 HTTP 面的一半（至少 1）：代理会话是长连接，占满它不应该
/// 连带把同进程的 HTTP 命令面一起压到 503。
fn session_in_flight(max_in_flight: usize) -> usize {
    (max_in_flight / 2).max(1)
}

pub(crate) struct Admission {
    _permit: tokio::sync::OwnedSemaphorePermit,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn distinct_sources_never_grow_the_bucket_table() {
        let gate = Arc::new(AdmissionGate::new(64, 8));
        for index in 0..10_000u32 {
            let source = format!("203.0.113.{index}");
            let _ = gate.admit(Some(&source)).await;
        }
        assert_eq!(
            gate.sources.lock().unwrap().len(),
            SOURCE_BUCKETS,
            "source table is fixed size regardless of how many keys arrive"
        );
    }

    #[tokio::test]
    async fn a_saturated_bucket_rejects_the_rate_before_it_touches_in_flight() {
        let gate = Arc::new(AdmissionGate::new(1024, 1));
        let mut held = Vec::new();
        for _ in 0..2 {
            held.push(gate.admit(Some("same")).await.expect("burst"));
        }
        assert_eq!(
            gate.admit(Some("same")).await.err(),
            Some(AdmissionRejected::Rate)
        );
    }

    #[tokio::test]
    async fn the_session_face_and_the_http_face_do_not_share_concurrency() {
        // max_in_flight=2 -> HTTP 面 2 个额度，会话面 1 个；占满会话面之后
        // HTTP 面必须仍能放行，反之亦然。
        let gate = Arc::new(AdmissionGate::new(2, 1000));
        let session = gate.admit_session("ws:1").await.expect("session face");
        assert!(
            gate.admit(Some("http")).await.is_ok(),
            "HTTP 面不受会话面影响"
        );
        assert_eq!(
            gate.admit_session("ws:2").await.err(),
            Some(AdmissionRejected::Inflight)
        );
        drop(session);
        let http_one = gate.admit(Some("http")).await.expect("http face");
        let http_two = gate.admit(Some("http")).await.expect("http face");
        assert!(
            gate.admit_session("ws:3").await.is_ok(),
            "会话面不受 HTTP 面占满影响"
        );
        drop((http_one, http_two));
    }

    #[tokio::test]
    async fn the_backpressure_variant_waits_for_a_token_instead_of_rejecting() {
        let gate = Arc::new(AdmissionGate::new(1024, 100));
        let mut held = Vec::new();
        for _ in 0..200 {
            held.push(gate.admit(Some("session-1")).await.expect("burst"));
        }
        assert_eq!(
            gate.admit(Some("session-1")).await.err(),
            Some(AdmissionRejected::Rate)
        );
        assert!(gate
            .admit_wait("session-1", Duration::from_secs(2))
            .await
            .is_ok());
    }

    #[test]
    fn a_collision_found_against_one_process_does_not_carry_to_another() {
        let probe = AdmissionGate::new(1, 1);
        let victim = probe.bucket_index("198.51.100.7");
        let colliding: Vec<String> = (0u32..)
            .map(|index| format!("attacker-{index}"))
            .filter(|key| probe.bucket_index(key) == victim)
            .take(8)
            .collect();
        let target = AdmissionGate::new(1, 1);
        let victim = target.bucket_index("198.51.100.7");
        assert!(
            colliding
                .iter()
                .any(|key| target.bucket_index(key) != victim),
            "离线算出的同桶来源不应在另一个进程里仍与受害者同桶"
        );
    }
}
