use bytes::Bytes;
use fred::interfaces::{ClientLike, LuaInterface};
use fred::prelude::{Builder, Config, ReconnectPolicy};
use kxed_core::audit::Actor;
use kxed_task::storage::{
    RedisTaskStore, RedisTaskStoreConfig, StoredTaskType, TaskAdmission, TaskClaim,
};
use kxed_task::TaskId;
use std::time::Duration;

pub struct Fixture {
    pub store: RedisTaskStore,
    pub config: RedisTaskStoreConfig,
    pub client: fred::clients::Client,
    driver: tokio::task::JoinHandle<Result<(), fred::error::Error>>,
}

impl Fixture {
    pub async fn new() -> Self {
        let url = std::env::var("KXED_TEST_TASK_REDIS_URL")
            .expect("KXED_TEST_TASK_REDIS_URL must select a dedicated Redis or Valkey instance");
        Self::at(url).await
    }

    pub async fn at(url: String) -> Self {
        let config = RedisTaskStoreConfig {
            url: url.clone().into(),
            namespace: format!("test-{}", uuid::Uuid::new_v4()),
            ..Default::default()
        };
        let store = RedisTaskStore::connect(config.clone()).await.unwrap();
        let url = url
            .replacen("valkey://", "redis://", 1)
            .replacen("valkeys://", "rediss://", 1);
        let client = Builder::from_config(Config::from_url(&url).unwrap())
            .set_policy(ReconnectPolicy::new_exponential(0, 50, 500, 2))
            .build()
            .unwrap();
        let driver = client.connect();
        client.wait_for_connect().await.unwrap();
        Self {
            store,
            config,
            client,
            driver,
        }
    }

    pub fn base(&self) -> String {
        format!("kxed:task:{{{}}}", self.config.namespace)
    }

    pub async fn reconnect(&self) -> RedisTaskStore {
        RedisTaskStore::connect(self.config.clone()).await.unwrap()
    }

    pub async fn close(self) {
        self.store.close().await.unwrap();
        let mut cursor = "0".to_owned();
        loop {
            let (next, keys): (String, Vec<String>) = self.client.eval("local page = redis.call('SCAN', ARGV[1], 'MATCH', ARGV[2], 'COUNT', 128); for _, key in ipairs(page[2]) do redis.call('UNLINK', key) end; return page", Vec::<String>::new(), vec![cursor, format!("{}:*", self.base())]).await.unwrap();
            cursor = next;
            if cursor == "0" {
                break;
            }
            assert!(keys.len() < 4096);
        }
        self.client.quit().await.unwrap();
        self.driver.await.unwrap().unwrap();
    }
}

pub fn declaration() -> StoredTaskType {
    StoredTaskType {
        kind: 100,
        name: "redis-contract".into(),
        version: 1,
    }
}

pub fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: declaration(),
        input: Bytes::from_static(b"payload\0\xff"),
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"payload\0\xff").as_bytes(),
        actor: Actor::system(),
        priority: kxed_task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

pub fn claim(owner: u8) -> TaskClaim {
    TaskClaim {
        owner: [owner; 16],
        declarations: vec![declaration()],
        limit: 64,
        lease_for: Duration::from_secs(10),
        limits: Vec::new(),
    }
}

pub async fn until(mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

pub async fn until_async(mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(kxed_core::testing::STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
