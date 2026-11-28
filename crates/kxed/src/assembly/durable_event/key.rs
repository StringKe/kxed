use kxed_runtime::task::IdempotencyKey;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

/// 同一次 emit 的同一订阅者只接纳一次；不同 emit 的 event id 不同，各自独立投递。
/// 它也是订阅者经 `TaskCtx::delivery_key` 拿到的投递键：同一事件、同一订阅者的每次重试都相同。
pub(super) fn idempotency_key(event_id: &[u8; 32], handler: &str) -> String {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.event.durable.delivery.v1");
    hasher.update(event_id);
    hasher.update(handler.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// 调用方给的 key 按 Event 名分域：不同事件类型用同一个业务 key 互不去重。
pub(super) fn keyed_event_id(name: &str, key: &IdempotencyKey) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.event.durable.caller-key.v1");
    hasher.update(&(name.len() as u64).to_le_bytes());
    hasher.update(name.as_bytes());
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
