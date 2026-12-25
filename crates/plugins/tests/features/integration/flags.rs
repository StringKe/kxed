//! 判定顺序（scope 覆盖 -> 全局覆盖 -> 声明的放量）、参数错误、两个服务进程对同一 scope 的结论与重读收敛、覆盖表上限。

use crate::support::{serving, sqlite, until_async};
use kxed_core::{AppErr, StatusCode};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugins::settings::{
    AppCtxFeatures, FEATURES_TABLE, Features, FeaturesError, MAX_OVERRIDES, MAX_SCOPE_BYTES,
};

fn scopes() -> Vec<String> {
    (0..200).map(|n| format!("user:{n}")).collect()
}

async fn decisions(features: &Features, feature: &str) -> Vec<bool> {
    let mut decided = Vec::new();
    for scope in scopes() {
        decided.push(features.is_active(feature, &scope).await.unwrap());
    }
    decided
}

#[tokio::test]
async fn overrides_win_over_the_declared_rollout_and_a_scope_wins_over_global() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    assert!(features.is_active("launched", "user:1").await.unwrap());
    assert!(!features.is_active("dark", "user:1").await.unwrap());
    let opened = decisions(&features, "beta")
        .await
        .iter()
        .filter(|active| **active)
        .count();
    assert!(
        (5..=40).contains(&opened),
        "10% of 200 scopes, got {opened}"
    );

    features.enable("dark", Some("user:7")).await.unwrap();
    assert!(
        features.is_active("dark", "user:7").await.unwrap(),
        "the writer reads its own write"
    );
    assert!(!features.is_active("dark", "user:8").await.unwrap());

    features.disable("launched", None).await.unwrap();
    features.enable("launched", Some("user:7")).await.unwrap();
    assert!(
        !features.is_active("launched", "user:8").await.unwrap(),
        "a global disable is a kill switch"
    );
    assert!(
        features.is_active("launched", "user:7").await.unwrap(),
        "a scope override beats the global one"
    );

    features.enable("beta", None).await.unwrap();
    assert!(
        decisions(&features, "beta")
            .await
            .iter()
            .all(|active| *active)
    );
    features.disable("beta", None).await.unwrap();
    assert!(
        decisions(&features, "beta")
            .await
            .iter()
            .all(|active| !*active),
        "disable is an upsert of the same row"
    );
    drop(features);
    running.shutdown().await.unwrap();
}

/// `reset` 只删指定的那一条覆盖：删全局覆盖后 scope 覆盖仍然生效，再删 scope 覆盖就回到声明的放量。
#[tokio::test]
async fn reset_removes_one_override_and_the_declared_rollout_applies_again() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    let declared = decisions(&features, "beta").await;
    features.disable("beta", None).await.unwrap();
    features.enable("beta", Some("user:7")).await.unwrap();

    assert!(features.reset("beta", None).await.unwrap());
    assert!(
        features.is_active("beta", "user:7").await.unwrap(),
        "the scope override outlives the global reset"
    );
    assert!(features.reset("beta", Some("user:7")).await.unwrap());
    assert_eq!(decisions(&features, "beta").await, declared);
    assert!(
        !features.reset("beta", Some("user:7")).await.unwrap(),
        "nothing left to remove"
    );

    let unknown = features.reset("nope", None).await.unwrap_err();
    assert_eq!(unknown, FeaturesError::UnknownFeature("nope".to_owned()));
    assert!(features.reset("beta", Some("")).await.is_err());
    drop(features);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn undeclared_names_and_bad_scopes_are_errors() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    let unknown = features.is_active("nope", "user:1").await.unwrap_err();
    assert_eq!(unknown, FeaturesError::UnknownFeature("nope".to_owned()));
    assert_eq!(AppErr::from(unknown).code(), Some("feature_not_registered"));
    assert!(features.enable("nope", None).await.is_err());
    for scope in [String::new(), "s".repeat(MAX_SCOPE_BYTES + 1)] {
        let invalid = AppErr::from(features.is_active("beta", &scope).await.unwrap_err());
        assert_eq!(
            (invalid.status(), invalid.code()),
            (StatusCode::BAD_REQUEST, Some("feature_invalid_scope"))
        );
        assert!(features.enable("beta", Some(&scope)).await.is_err());
    }
    assert!(
        features
            .is_active("beta", &"s".repeat(MAX_SCOPE_BYTES))
            .await
            .is_ok()
    );
    drop(features);
    running.shutdown().await.unwrap();
}

/// 两个服务进程共用一张覆盖表：声明的放量逐 scope 结论相同；一处写下覆盖，另一处在重读后读到同一结论。
#[tokio::test]
async fn two_processes_agree_per_scope_and_converge_after_a_write() {
    let db = sqlite();
    let mut one = serving(&db.url).boot().await.unwrap();
    let mut two = serving(&db.url).boot().await.unwrap();
    let (first, second) = (one.app().features().unwrap(), two.app().features().unwrap());
    assert_eq!(
        decisions(&first, "beta").await,
        decisions(&second, "beta").await
    );

    first.enable("beta", Some("user:3")).await.unwrap();
    first.disable("beta", Some("user:4")).await.unwrap();
    until_async("the other process to reload the overrides", async || {
        second.is_active("beta", "user:3").await.unwrap()
            && !second.is_active("beta", "user:4").await.unwrap()
    })
    .await;
    assert_eq!(
        decisions(&first, "beta").await,
        decisions(&second, "beta").await
    );

    second.disable("beta", Some("user:3")).await.unwrap();
    until_async("the first process to see the later write", async || {
        !first.is_active("beta", "user:3").await.unwrap()
    })
    .await;
    drop((first, second));
    one.shutdown().await.unwrap();
    two.shutdown().await.unwrap();
}

/// 表满以后新 scope 的写入返回 409，已有的行照常改写；`reset` 删掉一行后新 scope 又能写入。
#[tokio::test]
async fn a_full_override_table_refuses_new_scopes_but_rewrites_existing_rows() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let fill = format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {MAX_OVERRIDES}) \
         INSERT INTO {FEATURES_TABLE} (feature, scope, active, updated_at) SELECT 'dark', 'user:' || i, 1, 0 FROM n"
    );
    connection.execute_unprepared(&fill).await.unwrap();
    let features = running.app().features().unwrap();
    let full = features.enable("dark", Some("user:0")).await.unwrap_err();
    assert_eq!(full, FeaturesError::OverridesExhausted);
    let mapped = AppErr::from(full);
    assert_eq!(
        (mapped.status(), mapped.code()),
        (StatusCode::CONFLICT, Some("feature_overrides_exhausted"))
    );
    features.disable("dark", Some("user:1")).await.unwrap();
    assert!(!features.is_active("dark", "user:1").await.unwrap());
    assert!(features.is_active("dark", "user:2").await.unwrap());
    assert!(features.reset("dark", Some("user:2")).await.unwrap());
    features.enable("dark", Some("user:0")).await.unwrap();
    drop((features, connection));
    running.shutdown().await.unwrap();
}

/// 内存快照同步读无需 async/block_on：初始反映声明放量，写操作后立即可见变化，scope 级覆盖不影响全局同步读，未知开关返回 false。
#[tokio::test]
async fn sync_snapshot_reflects_initial_defaults_writes_and_unknown_flags() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    let snapshot = features.snapshot();

    // 初始快照：launched=all -> true，dark=none -> false，beta=10% -> false，未知 -> false。
    assert!(features.is_enabled_sync("launched"));
    assert!(!features.is_enabled_sync("dark"));
    assert!(!features.is_enabled_sync("beta"));
    assert!(!features.is_enabled_sync("unknown_flag"));
    assert!(snapshot.is_enabled_sync("launched"));
    assert!(!snapshot.is_enabled_sync("dark"));

    // 仅写 scope 覆盖不改变全局同步读结果。
    features.enable("dark", Some("user:7")).await.unwrap();
    assert!(!features.is_enabled_sync("dark"));
    assert!(!snapshot.is_enabled_sync("dark"));

    // 写全局覆盖后同步读立即可见变化。
    features.enable("dark", None).await.unwrap();
    assert!(features.is_enabled_sync("dark"));
    assert!(snapshot.is_enabled_sync("dark"));

    features.disable("launched", None).await.unwrap();
    assert!(!features.is_enabled_sync("launched"));
    assert!(!snapshot.is_enabled_sync("launched"));

    // reset 全局覆盖后立即回退到声明的默认放量。
    features.reset("dark", None).await.unwrap();
    features.reset("launched", None).await.unwrap();
    assert!(!features.is_enabled_sync("dark"));
    assert!(features.is_enabled_sync("launched"));
    assert!(!snapshot.is_enabled_sync("dark"));
    assert!(snapshot.is_enabled_sync("launched"));

    drop((features, snapshot));
    running.shutdown().await.unwrap();
}
