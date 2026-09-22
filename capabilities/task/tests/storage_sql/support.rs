use bytes::Bytes;
use kxed_task::storage::{SqlTaskStore, StoredTaskType, TaskAdmission, TaskClaim};
use kxed_task::TaskId;
use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use std::time::Duration;

static MIGRATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub struct DatabaseFixture {
    pub database: DatabaseConnection,
    pub store: SqlTaskStore,
    pub namespace: String,
    pub url: String,
    _directory: tempfile::TempDir,
}

impl DatabaseFixture {
    pub async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let url = std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap_or_else(|_| {
            format!(
                "sqlite://{}?mode=rwc",
                directory.path().join("tasks.sqlite").display()
            )
        });
        let database = connect(&url).await;
        {
            let _migration = MIGRATION.lock().await;
            SqlTaskStore::migrate(&database).await.unwrap();
        }
        let namespace = uuid::Uuid::new_v4().to_string();
        let store = SqlTaskStore::new(database.clone(), &namespace).unwrap();
        Self {
            database,
            store,
            namespace,
            url,
            _directory: directory,
        }
    }

    pub async fn reconnect(&self) -> SqlTaskStore {
        SqlTaskStore::new(connect(&self.url).await, &self.namespace).unwrap()
    }
}

async fn connect(url: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url);
    options.max_connections(4).sqlx_logging(false);
    Database::connect(options).await.unwrap()
}

pub fn declaration() -> StoredTaskType {
    StoredTaskType {
        kind: 100,
        identity: "storage_test".into(),
        version: 1,
    }
}

pub fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: declaration(),
        input: Bytes::from_static(b"payload"),
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"payload").as_bytes(),
    }
}

pub fn claim(owner: u8) -> TaskClaim {
    TaskClaim {
        owner: [owner; 16],
        declarations: vec![declaration()],
        limit: 64,
        lease_for: Duration::from_secs(5),
    }
}
