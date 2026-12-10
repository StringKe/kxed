use crate::capacity::seed;
use crate::support::{serving, sqlite, until_async, EVENT_LIMIT};
use kxed_plugins::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, SqliteTransactionMode, TransactionOptions,
    TransactionTrait,
};
use kxed_plugins::settings::{AppCtxFeatures, FeaturesError, FEATURES_TABLE, MAX_OVERRIDES};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

const DATABASE: &str = "KXED_TEST_FEATURES_CAPACITY_DATABASE";
const DIRECTORY: &str = "KXED_TEST_FEATURES_CAPACITY_DIRECTORY";
const WRITER: &str = "KXED_TEST_FEATURES_CAPACITY_WRITER";

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            self.0
                .kill()
                .expect("the capacity worker can be terminated");
        }
        self.0.wait().expect("the capacity worker is reaped");
    }
}

fn spawn(url: &str, directory: &Path, writer: &str) -> Worker {
    Worker(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "capacity_processes::capacity_writer_entry",
                "--ignored",
                "--nocapture",
            ])
            .env(DATABASE, url)
            .env(DIRECTORY, directory)
            .env(WRITER, writer)
            .spawn()
            .unwrap(),
    )
}

#[tokio::test]
#[ignore = "child process entry of separate_processes_share_the_final_capacity_slot"]
async fn capacity_writer_entry() {
    let url = std::env::var(DATABASE).expect("the parent provides the database URL");
    let directory =
        PathBuf::from(std::env::var(DIRECTORY).expect("the parent provides the directory"));
    let writer = std::env::var(WRITER).expect("the parent provides the writer name");
    let mut running = serving(&url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    std::fs::write(directory.join(format!("{writer}.ready")), "ready").unwrap();
    until_async("both processes to be released", async || {
        directory.join("start").exists()
    })
    .await;
    std::fs::write(directory.join(format!("{writer}.started")), "started").unwrap();
    let mut result = Err(FeaturesError::Unavailable);
    until_async("the cross-process capacity write to settle", async || {
        result = features
            .enable("dark", Some(&format!("process:{writer}")))
            .await;
        result != Err(FeaturesError::Unavailable)
    })
    .await;
    let report = match result {
        Ok(()) => "inserted",
        Err(FeaturesError::OverridesExhausted) => "full",
        Err(error) => panic!("unexpected capacity error: {error}"),
    };
    drop(features);
    running.shutdown().await.unwrap();
    std::fs::write(directory.join(format!("{writer}.result")), report).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn separate_processes_share_the_final_capacity_slot() {
    let db = sqlite();
    let directory = tempfile::tempdir().unwrap();
    let mut running = serving(&db.url).boot().await.unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    seed(&connection, MAX_OVERRIDES - 1).await;
    let features = running.app().features().unwrap();
    features
        .disable("launched", Some("zz:existing"))
        .await
        .unwrap();
    let mut workers = [
        spawn(&db.url, directory.path(), "one"),
        spawn(&db.url, directory.path(), "two"),
    ];
    until_async("both capacity processes to be ready", async || {
        directory.path().join("one.ready").exists() && directory.path().join("two.ready").exists()
    })
    .await;
    let transaction = connection
        .begin_with_options(TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        })
        .await
        .unwrap();
    std::fs::write(directory.path().join("start"), "start").unwrap();
    until_async(
        "both capacity processes to attempt the final slot",
        async || {
            directory.path().join("one.started").exists()
                && directory.path().join("two.started").exists()
        },
    )
    .await;
    transaction.commit().await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        for worker in &mut workers {
            until_async("a capacity process to exit", async || {
                worker.0.try_wait().unwrap().is_some()
            })
            .await;
            assert!(worker.0.wait().unwrap().success());
        }
    })
    .await
    .unwrap();
    let reports = ["one", "two"].map(|writer| {
        std::fs::read_to_string(directory.path().join(format!("{writer}.result"))).unwrap()
    });
    assert_eq!(
        reports
            .iter()
            .filter(|report| report.as_str() == "inserted")
            .count(),
        1
    );
    assert_eq!(
        reports
            .iter()
            .filter(|report| report.as_str() == "full")
            .count(),
        1
    );
    features
        .disable("launched", Some("zz:existing"))
        .await
        .unwrap();
    assert!(!features.is_active("launched", "zz:existing").await.unwrap());
    assert!(features.is_active("dark", "seed:00000").await.unwrap());
    let rows = connection
        .query_one_raw(kxed_plugins::seaorm::sea_orm::Statement::from_string(
            connection.get_database_backend(),
            format!("SELECT COUNT(*) FROM {FEATURES_TABLE}"),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index::<i64>(0)
        .unwrap();
    assert_eq!(rows, MAX_OVERRIDES as i64);
    drop((features, connection, workers));
    running.shutdown().await.unwrap();
}
