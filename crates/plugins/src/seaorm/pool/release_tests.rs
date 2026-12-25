use super::dialect::{MYSQL_DIALECT_MYSQL, MYSQL_DIALECT_TIDB, classify_mysql_dialect};
use super::mysql_release::{
    MysqlReleaseInput, MysqlReleasePlan, MysqlReleaseState, opened_before, plan_mysql_release,
};
use super::quarantine::ReleaseQuarantine;
use super::release::{
    MYSQL_SESSION_TIME_ZONE_SQL, Released, TIDB_RESET_SNAPSHOT_SQL, bounded_release,
};
use crate::seaorm::DatabaseConfig;
use crate::seaorm::tests::metrics_support::Counters;
use kxed_core::ConfigLoader;
use std::sync::Arc;
use std::time::Duration;

fn config(overrides: &[(&str, &str)]) -> Result<Arc<DatabaseConfig>, kxed_core::ConfigError> {
    let mut loader = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    loader.load().unwrap().config::<DatabaseConfig>()
}

fn writable(url: &str, value: bool) -> Result<Arc<DatabaseConfig>, kxed_core::ConfigError> {
    ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .with_override("database.require_writable", value)
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
}

/// 归还 ping 要读完被取消语句的剩余结果，默认期限不能短于业务借连接愿意等待的 acquire 期限。
#[test]
fn the_release_ping_bound_is_independent_of_the_health_probe() {
    let default = config(&[]).unwrap();
    assert_eq!(default.health_check_timeout, Duration::from_secs(2));
    assert_eq!(default.release_ping_timeout(), Duration::from_secs(5));

    let slow_probe = config(&[
        ("database.acquire_timeout", "1s"),
        ("database.health_check_timeout", "3s"),
    ])
    .unwrap();
    assert_eq!(slow_probe.release_ping_timeout(), Duration::from_secs(3));

    let explicit = config(&[("database.release_ping_timeout", "12s")]).unwrap();
    assert_eq!(explicit.release_ping_timeout(), Duration::from_secs(12));
    assert_eq!(explicit.health_check_timeout, Duration::from_secs(2));

    for rejected in ["0s", "300001ms"] {
        let error = config(&[("database.release_ping_timeout", rejected)])
            .err()
            .expect("out of range release ping timeout must fail closed")
            .to_string();
        assert!(error.contains("release_ping_timeout"), "{error}");
    }
}

/// 每条被归还检查关闭的连接都按原因计数：超时与错误硬关闭，残留事务与只读节点正常关闭，健康归还不计。
#[tokio::test]
async fn closed_releases_are_counted_by_reason() {
    let counters = Counters::default();
    let _guard = metrics::set_default_local_recorder(&counters);
    let limit = Duration::from_secs(1);

    assert!(
        bounded_release(limit, async { Ok(Released::Clean) })
            .await
            .unwrap()
    );
    bounded_release(Duration::from_millis(20), std::future::pending())
        .await
        .unwrap_err();
    bounded_release(limit, async { Err(sea_orm::SqlxError::PoolClosed) })
        .await
        .unwrap_err();
    for verdict in [
        Released::Transaction,
        Released::ReadOnly,
        Released::DirtySession,
    ] {
        let kept = bounded_release(limit, async move { Ok(verdict) }).await;
        assert!(!kept.unwrap(), "{verdict:?} must not return to the pool");
    }
    bounded_release(limit, async { Ok(Released::Quarantined) })
        .await
        .unwrap_err();

    for reason in [
        "timeout",
        "error",
        "transaction",
        "read_only",
        "dirty_session",
        "quarantined",
    ] {
        let name = format!("kxed_database_release_close_total{{reason={reason}}}");
        assert_eq!(counters.value(&name), 1, "{reason}");
    }
}

/// 配置文件关闭、`.env` 开启时以环境变量为准，运维只改环境变量就能启用可写检查。
#[cfg(feature = "seaorm-postgres")]
#[test]
fn require_writable_takes_the_environment_over_the_config_file() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/database.toml"),
        "url = \"postgres://alice:secret@localhost/example\"\nrequire_writable = false\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__DATABASE__REQUIRE_WRITABLE=true\n",
    )
    .unwrap();
    let load = |dotenv: bool| {
        ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .read_dotenv(dotenv)
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .unwrap()
            .require_writable
    };
    assert!(!load(false));
    assert!(load(true));
}

/// URL 可能本来就指向只读副本，可写检查默认关闭；SQLite 没有主备之分，开启时启动前失败且不回显 URL。
#[test]
fn require_writable_is_opt_in_and_needs_a_primary_capable_url() {
    assert!(!config(&[]).unwrap().require_writable);
    let error = writable("sqlite:secret.db?mode=rwc", true)
        .err()
        .expect("require_writable on sqlite must fail closed")
        .to_string();
    assert!(error.contains("require_writable"), "{error}");
    assert!(!error.contains("secret"), "{error}");
    assert!(writable("sqlite:secret.db?mode=rwc", false).is_ok());
    #[cfg(feature = "seaorm-postgres")]
    assert!(
        writable("postgres://alice:secret@localhost/example", true)
            .unwrap()
            .require_writable
    );
    #[cfg(feature = "seaorm-mysql")]
    assert!(
        writable("mysql://alice:secret@localhost/example", true)
            .unwrap()
            .require_writable
    );
}

/// 仅 TiDB 协议版本会被识别为 TiDB 并在归还时清理 `tidb_snapshot`，普通 MySQL 不会触发该语句；建连钩子统一以 `+00:00` 固定 UTC 会话时区。
#[test]
fn mysql_release_dialect_classification_separates_tidb_from_mysql() {
    assert_eq!(
        classify_mysql_dialect("8.0.11-TiDB-v8.1.0"),
        MYSQL_DIALECT_TIDB
    );
    assert_eq!(classify_mysql_dialect("8.0.39"), MYSQL_DIALECT_MYSQL);
    assert_eq!(
        classify_mysql_dialect("10.11.6-MariaDB"),
        MYSQL_DIALECT_MYSQL
    );
    assert_eq!(
        MYSQL_SESSION_TIME_ZONE_SQL,
        "SET SESSION time_zone = '+00:00'"
    );
    assert_eq!(TIDB_RESET_SNAPSHOT_SQL, "SET SESSION tidb_snapshot = ''");
}

#[test]
fn mysql_release_plan_fast_path_and_dirty_triggers() {
    let base = MysqlReleaseInput {
        is_tidb: true,
        writable: false,
        in_transaction: false,
        had_pending_write: false,
        was_interrupted: false,
        tidb_snapshot_active: false,
        tidb_snapshot_leaked: false,
        pending_sync_check: false,
    };
    let clean_tidb = plan_mysql_release(base);
    assert!(clean_tidb.is_fast_clean());
    assert!(
        plan_mysql_release(MysqlReleaseInput {
            is_tidb: false,
            ..base
        })
        .is_fast_clean()
    );

    assert_eq!(
        plan_mysql_release(MysqlReleaseInput {
            tidb_snapshot_active: true,
            ..base
        }),
        MysqlReleasePlan {
            rollback: false,
            reset_tidb_snapshot: true,
            close_after_reset: false,
            check_sequence: false,
            check_read_only: false,
        }
    );
    assert_eq!(
        plan_mysql_release(MysqlReleaseInput {
            is_tidb: false,
            tidb_snapshot_active: true,
            tidb_snapshot_leaked: true,
            ..base
        }),
        MysqlReleasePlan {
            rollback: false,
            reset_tidb_snapshot: false,
            close_after_reset: false,
            check_sequence: false,
            check_read_only: false,
        }
    );
    assert_eq!(
        plan_mysql_release(MysqlReleaseInput {
            tidb_snapshot_leaked: true,
            ..base
        }),
        MysqlReleasePlan {
            rollback: false,
            reset_tidb_snapshot: true,
            close_after_reset: true,
            check_sequence: false,
            check_read_only: false,
        }
    );
    assert_eq!(
        plan_mysql_release(MysqlReleaseInput {
            was_interrupted: true,
            ..base
        }),
        MysqlReleasePlan {
            rollback: true,
            reset_tidb_snapshot: false,
            close_after_reset: false,
            check_sequence: true,
            check_read_only: false,
        }
    );
    assert_eq!(
        plan_mysql_release(MysqlReleaseInput {
            writable: true,
            ..base
        }),
        MysqlReleasePlan {
            rollback: false,
            reset_tidb_snapshot: false,
            close_after_reset: false,
            check_sequence: false,
            check_read_only: true,
        }
    );
}

#[test]
fn mysql_release_state_tracks_snapshot_guards_and_sync_checks() {
    let state = MysqlReleaseState::new();
    assert!(!state.has_active_tidb_snapshot());
    assert!(!state.predates_tidb_snapshot_leak(Duration::from_secs(10)));
    assert!(!state.take_reply_sync_check());

    let mut clean_guard = state.enter_tidb_snapshot();
    assert!(state.has_active_tidb_snapshot());
    clean_guard.mark_clean();
    drop(clean_guard);
    assert!(!state.has_active_tidb_snapshot());
    assert!(!state.predates_tidb_snapshot_leak(Duration::from_secs(10)));

    let leaked_guard = state.enter_tidb_snapshot();
    assert!(state.has_active_tidb_snapshot());
    drop(leaked_guard);
    assert!(!state.has_active_tidb_snapshot());
    assert!(state.predates_tidb_snapshot_leak(Duration::from_secs(10)));

    state.mark_reply_sync_check();
    assert!(state.take_reply_sync_check());
    assert!(!state.take_reply_sync_check());

    assert!(!opened_before(None, 10_000, Duration::from_millis(10_000)));
    assert!(opened_before(
        Some(5_000),
        10_000,
        Duration::from_millis(6_000)
    ));
    assert!(opened_before(
        Some(5_000),
        10_000,
        Duration::from_millis(5_000)
    ));
    assert!(!opened_before(
        Some(5_000),
        10_000,
        Duration::from_millis(4_999)
    ));
}

#[test]
fn release_quarantine_matches_only_older_dirty_connections_and_expires() {
    let quarantine = ReleaseQuarantine::new();
    let t0 = std::time::Instant::now();
    assert!(!quarantine.take_if_predates(Duration::from_secs(1), t0));

    quarantine.mark_at(t0);
    let t1 = t0 + Duration::from_millis(20);
    // 建连在 mark 之后（age = 5ms => created_at = t0 + 15ms > t0 + 2ms）不消费票据。
    assert!(!quarantine.take_if_predates(Duration::from_millis(5), t1));
    // 建连在 mark 之前（age = 30ms => created_at < t0）消费唯一票据。
    assert!(quarantine.take_if_predates(Duration::from_millis(30), t1));
    assert!(!quarantine.take_if_predates(Duration::from_millis(30), t1));

    // 超过 TTL 后票据自动失效。
    quarantine.mark_at(t0);
    let expired = t0 + Duration::from_secs(11);
    assert!(!quarantine.take_if_predates(Duration::from_secs(20), expired));
}
