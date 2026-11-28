use super::Row;
use fred::interfaces::{ClientLike, LuaInterface};
use fred::prelude::{Builder, Config};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

const APPEND: &str = "return redis.call('RPUSH', KEYS[1], ARGV[1])";
const READ: &str = "return redis.call('LRANGE', KEYS[1], 0, -1)";
const DELETE: &str = "return redis.call('DEL', KEYS[1])";

/// 账本是 namespace 之外的一个列表键，Task namespace 的清理不会碰它。
pub struct Store {
    key: String,
    client: fred::clients::Client,
    driver: Mutex<Option<JoinHandle<Result<(), fred::error::Error>>>>,
}

impl Store {
    pub async fn open(url: &str, namespace: &str) -> Result<Self, String> {
        let url = url
            .replacen("valkey://", "redis://", 1)
            .replacen("valkeys://", "rediss://", 1);
        let config = Config::from_url(&url).map_err(|_| "invalid ledger Redis URL")?;
        let client = Builder::from_config(config)
            .build()
            .map_err(|_| "invalid ledger Redis config")?;
        let driver = client.connect();
        let store = Self {
            key: format!("kxed-bench-ledger:{{{namespace}}}"),
            client,
            driver: Mutex::new(Some(driver)),
        };
        tokio::time::timeout(Duration::from_secs(10), store.client.wait_for_connect())
            .await
            .map_err(|_| "ledger Redis connect timeout")?
            .map_err(|_| "ledger Redis unavailable")?;
        Ok(store)
    }

    pub async fn append(&self, row: &Row) -> Result<(), String> {
        let entry = kxed::serde_json::to_string(row).map_err(|error| error.to_string())?;
        let _: i64 = self
            .client
            .eval(APPEND, vec![self.key.clone()], vec![entry])
            .await
            .map_err(|error| format!("ledger append: {error}"))?;
        Ok(())
    }

    pub async fn rows(&self) -> Result<Vec<Row>, String> {
        let entries: Vec<String> = self
            .client
            .eval(READ, vec![self.key.clone()], Vec::<String>::new())
            .await
            .map_err(|error| format!("ledger read: {error}"))?;
        entries
            .iter()
            .map(|entry| {
                kxed::serde_json::from_str(entry).map_err(|error| format!("ledger entry: {error}"))
            })
            .collect()
    }

    pub async fn cleanup(&self) -> Result<u64, String> {
        let deleted: Result<i64, String> = self
            .client
            .eval(DELETE, vec![self.key.clone()], Vec::<String>::new())
            .await
            .map_err(|error| format!("ledger cleanup: {error}"));
        let quit = self
            .client
            .quit()
            .await
            .map_err(|_| "ledger Redis close failed".to_string());
        if let Some(mut handle) = self.driver.lock().await.take() {
            if tokio::time::timeout(Duration::from_secs(5), &mut handle)
                .await
                .is_err()
            {
                handle.abort();
            }
        }
        quit?;
        Ok(deleted? as u64)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(driver) = self.driver.get_mut().take() {
            driver.abort();
        }
    }
}
