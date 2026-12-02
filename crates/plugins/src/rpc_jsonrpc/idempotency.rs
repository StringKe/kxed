//! JSON-RPC 2.0 批量调用的子幂等键派生：保持 `kxed.jsonrpc.batch.v1` 域与 `jrpc-batch:` 前缀逐字节兼容。

const BATCH_DOMAIN: &[u8] = b"kxed.jsonrpc.batch.v1\0";
const BATCH_PREFIX: &str = "jrpc-batch:";

/// 为批量请求中的第 `index` 条子调用确定性派生独立子幂等键（固定 75 字节可见 ASCII，避免批内碰撞与超长截断）。
pub(crate) fn derive_batch_key(base_key: &str, index: usize) -> String {
    crate::rpc_idempotency::derive_batch_key(BATCH_DOMAIN, BATCH_PREFIX, base_key, index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::IdempotencyKeyHeader;

    #[test]
    fn derived_batch_keys_are_deterministic_distinct_and_bounded_ascii() {
        let first_0 = derive_batch_key("batch-req-1", 0);
        let first_1 = derive_batch_key("batch-req-1", 1);
        let replay_0 = derive_batch_key("batch-req-1", 0);
        let other_base = derive_batch_key("batch-req-1:0", 1);

        assert_eq!(first_0, replay_0);
        assert_ne!(first_0, first_1);
        assert_ne!(first_0, other_base);
        assert_ne!(first_1, other_base);
        assert_eq!(first_0.len(), BATCH_PREFIX.len() + 64);
        assert!(IdempotencyKeyHeader::check_client_key(&first_0).is_ok());
        assert!(IdempotencyKeyHeader::check_client_key(&first_1).is_ok());

        let long_base = "k".repeat(512);
        let derived_long = derive_batch_key(&long_base, 31);
        assert_eq!(derived_long.len(), BATCH_PREFIX.len() + 64);
        assert!(IdempotencyKeyHeader::check_client_key(&derived_long).is_ok());
    }

    #[test]
    fn derived_batch_key_matches_fixed_v1_vector() {
        assert_eq!(
            derive_batch_key("batch-req-1", 0),
            "jrpc-batch:c450fd9de60989d52e1b5134d98331a9acd13d0520e03cf21401e934c4c034cd"
        );
    }
}
