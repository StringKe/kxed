use crate::support::{command_process, serving, sqlite, EVENT_LIMIT};
use kxed_plugins::features::{
    AppCtxFeatures, Features, FeaturesError, FEATURES_TABLE, MAX_OVERRIDES,
};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use std::sync::Arc;
use tokio::sync::Barrier;

pub(super) async fn seed(connection: &DatabaseConnection, rows: usize) {
    for start in (0..rows - 1).step_by(500) {
        let values = (start..(start + 500).min(rows - 1))
            .map(|index| format!("('dark', 'seed:{index:05}', 1, 0)"))
            .collect::<Vec<_>>()
            .join(", ");
        connection
            .execute_unprepared(&format!(
                "INSERT INTO {FEATURES_TABLE} (feature, scope, active, updated_at) VALUES {values}"
            ))
            .await
            .unwrap();
    }
    connection
        .execute_unprepared(&format!(
            "INSERT INTO {FEATURES_TABLE} (feature, scope, active, updated_at) VALUES ('launched', 'zz:existing', 0, 0)"
        ))
        .await
        .unwrap();
}

async fn write(features: &Features, scope: &str) -> Result<(), FeaturesError> {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let result = features.enable("dark", Some(scope)).await;
            if result != Err(FeaturesError::Unavailable) {
                break result;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the conflicting capacity transaction must settle")
}

pub async fn concurrent_capacity_contract(url: &str) {
    let mut one = serving(url).boot().await.unwrap();
    let mut two = serving(url).boot().await.unwrap();
    let connection = one.require_state::<DatabaseConnection>().unwrap();
    seed(&connection, MAX_OVERRIDES - 1).await;
    let first = one.app().features().unwrap();
    let second = two.app().features().unwrap();
    let barrier = Arc::new(Barrier::new(17));
    let mut writers = Vec::new();
    for index in 0..16 {
        let features = if index % 2 == 0 {
            first.clone()
        } else {
            second.clone()
        };
        let barrier = barrier.clone();
        writers.push(tokio::spawn(async move {
            let scope = format!("new:{index}");
            barrier.wait().await;
            let result = write(&features, &scope).await;
            (scope, result)
        }));
    }
    barrier.wait().await;
    let mut inserted = Vec::new();
    for writer in writers {
        let (scope, result) = tokio::time::timeout(EVENT_LIMIT, writer)
            .await
            .unwrap()
            .unwrap();
        match result {
            Ok(()) => inserted.push(scope),
            Err(error) => assert_eq!(error, FeaturesError::OverridesExhausted),
        }
    }
    assert_eq!(inserted.len(), 1, "only the final vacant slot can be taken");
    for features in [&first, &second] {
        features
            .disable("launched", Some("zz:existing"))
            .await
            .unwrap();
        assert!(!features.is_active("launched", "zz:existing").await.unwrap());
        assert!(features.is_active("dark", "seed:00000").await.unwrap());
        assert!(features.is_active("dark", &inserted[0]).await.unwrap());
        assert_eq!(
            features.enable("dark", Some("over:capacity")).await,
            Err(FeaturesError::OverridesExhausted)
        );
    }
    let count = connection
        .query_one_raw(Statement::from_string(
            connection.get_database_backend(),
            format!("SELECT COUNT(*) FROM {FEATURES_TABLE}"),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index::<i64>(0)
        .unwrap();
    assert_eq!(count, MAX_OVERRIDES as i64);
    assert!(first.reset("dark", Some(&inserted[0])).await.unwrap());
    write(&second, "over:capacity").await.unwrap();
    drop((first, second, connection));
    one.shutdown().await.unwrap();
    two.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_cannot_take_more_than_the_last_slot() {
    let db = sqlite();
    concurrent_capacity_contract(&db.url).await;
}

#[tokio::test]
async fn an_oversized_table_keeps_the_previous_snapshot_and_refuses_initial_load() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    seed(&connection, MAX_OVERRIDES).await;
    let features = running.app().features().unwrap();
    features
        .disable("launched", Some("zz:existing"))
        .await
        .unwrap();
    assert!(!features.is_active("launched", "zz:existing").await.unwrap());
    connection.execute_unprepared(&format!(
        "INSERT INTO {FEATURES_TABLE} (feature, scope, active, updated_at) VALUES ('dark', 'external:overflow', 1, 0)"
    )).await.unwrap();
    connection.execute_unprepared(&format!(
        "UPDATE {FEATURES_TABLE} SET active = 1 WHERE feature = 'launched' AND scope = 'zz:existing'"
    )).await.unwrap();
    features.enable("dark", Some("seed:00000")).await.unwrap();
    assert!(!features.is_active("launched", "zz:existing").await.unwrap());
    assert_eq!(
        features.enable("dark", Some("over:capacity")).await,
        Err(FeaturesError::OverridesExhausted)
    );
    drop((features, connection));
    running.shutdown().await.unwrap();
    let mut command = command_process(&db.url).await;
    assert_eq!(
        command
            .app()
            .features()
            .unwrap()
            .is_active("launched", "zz:existing")
            .await,
        Err(FeaturesError::OverridesExhausted)
    );
    command.shutdown().await.unwrap();
    let error = serving(&db.url)
        .boot()
        .await
        .err()
        .expect("an oversized snapshot cannot become ready");
    assert!(
        error
            .to_string()
            .contains("the feature override table is full"),
        "{error}"
    );
}

#[tokio::test]
async fn a_missing_write_lock_fails_closed_without_inserting_an_override() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    connection
        .execute_unprepared("DELETE FROM kxed_features_write_lock")
        .await
        .unwrap();
    let features = running.app().features().unwrap();
    assert!(matches!(
        features.enable("dark", Some("missing:lock")).await,
        Err(FeaturesError::Storage(_))
    ));
    let count = connection
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            format!("SELECT COUNT(*) FROM {FEATURES_TABLE}"),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index::<i64>(0)
        .unwrap();
    assert_eq!(count, 0);
    assert!(!features.is_active("dark", "missing:lock").await.unwrap());
    drop((features, connection));
    running.shutdown().await.unwrap();
}
