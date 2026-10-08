use kxed_task::IdempotencyKey;
use std::future::Future;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

tokio::task_local! {
    static DELIVERY: Option<IdempotencyKey>;
}

/// 同一次 emit 的同一订阅者只接纳一次；不同 emit 的 event id 不同，各自独立投递。
pub(super) fn idempotency_key(event_id: &[u8; 32], handler: &str) -> String {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.event.durable.delivery.v1");
    hasher.update(event_id);
    hasher.update(handler.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// 调用方给的 key 按 Event identity 分域：不同事件类型用同一个业务 key 互不去重。
pub(super) fn keyed_event_id(identity: &str, key: &IdempotencyKey) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.event.durable.caller-key.v1");
    hasher.update(&(identity.len() as u64).to_le_bytes());
    hasher.update(identity.as_bytes());
    hasher.update(key.as_str().as_bytes());
    *hasher.finalize().as_bytes()
}

/// 进程级随机种子加单调计数：跨进程、跨重启不重复，不需要协调。
pub(super) fn next_event_id() -> [u8; 32] {
    static SEED: LazyLock<[u8; 32]> = LazyLock::new(|| {
        let random = RandomState::new();
        let mut hasher = blake3::Hasher::new_derive_key("kxed.event.durable.seed.v1");
        hasher.update(&random.hash_one(std::process::id()).to_le_bytes());
        hasher.update(&RandomState::new().hash_one(0_u8).to_le_bytes());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        hasher.update(&now.as_nanos().to_le_bytes());
        *hasher.finalize().as_bytes()
    });
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = blake3::Hasher::new_keyed(&SEED);
    hasher.update(&COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    *hasher.finalize().as_bytes()
}

/// 投递键只在订阅者自己的 future 里可见，订阅者 `tokio::spawn` 出去的工作读不到。
pub(super) async fn within_delivery<F: Future>(
    key: Option<IdempotencyKey>,
    future: F,
) -> F::Output {
    DELIVERY.scope(key, future).await
}

pub(super) fn current_delivery_key() -> Option<IdempotencyKey> {
    DELIVERY.try_with(Option::clone).ok().flatten()
}
