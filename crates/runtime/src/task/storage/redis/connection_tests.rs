use super::{persistence_warnings, validate_backend_info};
use crate::task::storage::TaskStoreError;

const NOEVICTION: &str = "# Memory\r\nmaxmemory_policy:noeviction\r\n";
const MASTER: &str = "# Replication\r\nrole:master\r\n";
const REDIS_STANDALONE: &str = "# Server\r\nredis_version:8.0.0\r\nredis_mode:standalone\r\n";
const VALKEY_STANDALONE: &str = "# Server\r\nvalkey_version:8.1.0\r\nserver_mode:standalone\r\n";
const REDIS_CLUSTER: &str = "# Server\r\nredis_version:8.0.0\r\nredis_mode:cluster\r\n";
const VALKEY_CLUSTER: &str = "# Server\r\nvalkey_version:9.0.0\r\nserver_mode:cluster\r\n";
const REDIS_SENTINEL_NODE: &str = "# Server\r\nredis_version:8.0.0\r\nredis_mode:sentinel\r\n";

#[test]
fn persistence_warnings_report_disabled_aof_even_when_config_is_unavailable() {
    assert_eq!(
        persistence_warnings("# Persistence\r\naof_enabled:0\r\n", None),
        ["aof_disabled"]
    );
}

#[test]
fn persistence_warnings_report_each_weaker_fsync_policy() {
    for policy in ["everysec", "no"] {
        assert_eq!(
            persistence_warnings("aof_enabled:1\n", Some(policy)),
            ["appendfsync_not_always"]
        );
    }
    assert_eq!(
        persistence_warnings("aof_enabled:0\n", Some("everysec")),
        ["aof_disabled", "appendfsync_not_always"]
    );
}

#[test]
fn persistence_warnings_accept_always_and_do_not_guess_unavailable_settings() {
    assert!(persistence_warnings("aof_enabled:1\n", Some("always")).is_empty());
    assert!(persistence_warnings("aof_enabled:1\n", None).is_empty());
    assert!(persistence_warnings("# Persistence\n", None).is_empty());
    assert!(persistence_warnings("other_aof_enabled:0\n", None).is_empty());
}

#[test]
fn backend_health_accepts_standalone_sentinel_primary_and_cluster_modes() {
    assert_eq!(
        validate_backend_info(false, NOEVICTION, REDIS_STANDALONE, Some(MASTER)),
        Ok(())
    );
    assert_eq!(
        validate_backend_info(false, NOEVICTION, VALKEY_STANDALONE, Some(MASTER)),
        Ok(())
    );
    assert_eq!(
        validate_backend_info(true, NOEVICTION, REDIS_CLUSTER, Some(MASTER)),
        Ok(())
    );
    assert_eq!(
        validate_backend_info(true, NOEVICTION, VALKEY_CLUSTER, Some(MASTER)),
        Ok(())
    );
    // 托管服务禁用 `INFO replication` 时优雅降级放行。
    assert_eq!(
        validate_backend_info(false, NOEVICTION, REDIS_STANDALONE, None),
        Ok(())
    );
    assert_eq!(
        validate_backend_info(true, NOEVICTION, REDIS_CLUSTER, None),
        Ok(())
    );
}

#[test]
fn backend_health_rejects_mode_mismatch_sentinel_endpoint_replica_eviction_and_old_version() {
    // 非 Cluster 客户端不得直连 Cluster 节点或 Sentinel 自身端口；Cluster 客户端也不接受 standalone。
    assert_eq!(
        validate_backend_info(false, NOEVICTION, REDIS_CLUSTER, Some(MASTER)),
        Err(TaskStoreError::UnsupportedBackend)
    );
    assert_eq!(
        validate_backend_info(false, NOEVICTION, REDIS_SENTINEL_NODE, Some(MASTER)),
        Err(TaskStoreError::UnsupportedBackend)
    );
    assert_eq!(
        validate_backend_info(true, NOEVICTION, REDIS_STANDALONE, Some(MASTER)),
        Err(TaskStoreError::UnsupportedBackend)
    );

    // 只读副本一律拒绝，无论单机/主备/Sentinel 还是 Cluster。
    for replica in ["# Replication\r\nrole:slave\r\n", "role:replica\n"] {
        assert_eq!(
            validate_backend_info(false, NOEVICTION, REDIS_STANDALONE, Some(replica)),
            Err(TaskStoreError::Unavailable)
        );
        assert_eq!(
            validate_backend_info(true, NOEVICTION, REDIS_CLUSTER, Some(replica)),
            Err(TaskStoreError::Unavailable)
        );
    }

    // 可逐出策略与过旧版本在 Cluster 下同样拒绝。
    assert_eq!(
        validate_backend_info(
            true,
            "# Memory\r\nmaxmemory_policy:allkeys-lru\r\n",
            REDIS_CLUSTER,
            Some(MASTER),
        ),
        Err(TaskStoreError::BackendMisconfigured(
            "maxmemory-policy must be noeviction"
        ))
    );
    assert!(matches!(
        validate_backend_info(
            true,
            NOEVICTION,
            "# Server\r\nredis_version:6.0.16\r\nredis_mode:cluster\r\n",
            Some(MASTER),
        ),
        Err(TaskStoreError::BackendMisconfigured(_))
    ));
}

#[test]
fn all_script_keys_share_the_namespace_hash_slot() {
    for namespace in ["kxed", "prod_app-1.v2", "tenant_a"] {
        let base = format!("kxed:task:{{{namespace}}}");
        let expected_slot = fred::util::redis_keyslot(base.as_bytes());
        assert_eq!(
            expected_slot,
            fred::util::redis_keyslot(namespace.as_bytes()),
            "hash tag must hash to namespace slot"
        );
        let keys = [
            format!("{base}:format"),
            format!("{base}:task:0123456789abcdef"),
            format!("{base}:graph:0123456789abcdef:inc"),
            format!("{base}:graph:0123456789abcdef:inc:children"),
            format!("{base}:graph:0123456789abcdef:inc:pending"),
            format!("{base}:graph:0123456789abcdef:inc:active"),
            format!("{base}:graph:0123456789abcdef:inc:parked"),
            format!("{base}:graph:0123456789abcdef:inc:keys"),
            format!("{base}:ready:deadbeef:0"),
            format!("{base}:exclusive"),
            format!("{base}:exclusive:until"),
            format!("{base}:slots:group-1"),
            format!("{base}:rate:group-1"),
            format!("{base}:unique"),
            format!("{base}:idempotency"),
            format!("{base}:occurrences:cron-1:inc"),
            format!("{base}:expires"),
            format!("{base}:dead"),
            format!("{base}:dead:order.{{nested}}"),
            format!("{base}:types"),
            format!("{base}:quarantine"),
            format!("{base}:cron:cron-1"),
            format!("{base}:cron-ready:deadbeef"),
            format!("{base}:cron-index:deadbeef"),
            format!("{base}:cron-catalog"),
            format!("{base}:cron-backfill:deadbeef"),
            format!("{base}:control"),
            format!("{base}:control:until"),
        ];
        for key in keys {
            assert_eq!(
                fred::util::redis_keyslot(key.as_bytes()),
                expected_slot,
                "key {key} diverged from base slot"
            );
        }
    }
}
