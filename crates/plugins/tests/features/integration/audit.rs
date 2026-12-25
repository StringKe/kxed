//! `with_audit_log()`：覆盖的每次写入与删到行的 reset 在同一事务里写一条 `kxed_features` 业务记录；被拒的写入不留记录。

use crate::support::{audited, serving, sqlite};
use kxed_plugins::seaorm::audit;
use kxed_plugins::seaorm::sea_orm::DatabaseConnection;
use kxed_plugins::settings::AppCtxFeatures;
use serde_json::{Value, json};

pub async fn trail(connection: &DatabaseConnection) -> Vec<(String, Value)> {
    let records = audit::records(connection, "kxed_features").await.unwrap();
    records
        .into_iter()
        .rev()
        .map(|entry| (entry.action, entry.changes))
        .collect()
}

#[tokio::test]
async fn overrides_write_one_record_per_change() {
    let db = sqlite();
    let mut running = audited(&db.url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    features.enable("beta", Some("user:42")).await.unwrap();
    features.disable("dark", None).await.unwrap();
    assert!(features.reset("beta", Some("user:42")).await.unwrap());
    assert!(!features.reset("beta", Some("user:42")).await.unwrap());
    assert!(features.enable("unknown", None).await.is_err());

    let connection = running.require_state::<DatabaseConnection>().unwrap();
    assert_eq!(
        trail(&connection).await,
        [
            (
                "enable".to_owned(),
                json!({"feature": "beta", "scope": "user:42"})
            ),
            (
                "disable".to_owned(),
                json!({"feature": "dark", "scope": null})
            ),
            (
                "reset".to_owned(),
                json!({"feature": "beta", "scope": "user:42"})
            ),
        ]
    );
    drop(features);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_missing_audit_table_fails_the_start() {
    crate::support::assert_missing_audit_table().await;
}

#[tokio::test]
async fn without_the_switch_overrides_write_no_record() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    features.enable("beta", None).await.unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    assert!(trail(&connection).await.is_empty());
    drop(features);
    running.shutdown().await.unwrap();
}
