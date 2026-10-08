use fred::interfaces::{ClientLike, LuaInterface};
use fred::prelude::{Builder, Config};
use kxed::task::storage::{RedisTaskStore, RedisTaskStoreConfig};
use tokio::sync::Mutex;

pub struct Fixture {
    pub namespace: String,
    client: fred::clients::Client,
    driver: Mutex<Option<tokio::task::JoinHandle<Result<(), fred::error::Error>>>>,
}

impl Fixture {
    pub async fn new(url: &str) -> Result<Self, String> {
        let namespace = format!("kxed-bench-{}", uuid::Uuid::new_v4());
        let store = RedisTaskStore::connect(RedisTaskStoreConfig {
            url: url.to_owned().into(),
            namespace: namespace.clone(),
            ..Default::default()
        })
        .await
        .map_err(|error| error.to_string())?;
        store.close().await.map_err(|error| error.to_string())?;
        let url = url
            .replacen("valkey://", "redis://", 1)
            .replacen("valkeys://", "rediss://", 1);
        let config = Config::from_url(&url).map_err(|_| "invalid benchmark Redis URL")?;
        let client = Builder::from_config(config)
            .build()
            .map_err(|_| "invalid benchmark Redis config")?;
        let driver = client.connect();
        let fixture = Self {
            namespace,
            client,
            driver: Mutex::new(Some(driver)),
        };
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            fixture.client.wait_for_connect(),
        )
        .await
        .map_err(|_| "benchmark Redis connect timeout")?
        .map_err(|_| "benchmark Redis unavailable")?;
        Ok(fixture)
    }

    pub async fn cleanup(&self) -> Result<u64, String> {
        let result = self.delete_owned_keys().await;
        let mut close = self
            .client
            .quit()
            .await
            .map_err(|_| "benchmark Redis close failed".to_owned());
        let mut driver = self.driver.lock().await;
        if let Some(handle) = driver.as_mut() {
            match tokio::time::timeout(std::time::Duration::from_secs(5), &mut *handle).await {
                Ok(Ok(Ok(()))) => {}
                Ok(_) => close = Err("benchmark Redis driver failed".into()),
                Err(_) => {
                    handle.abort();
                    let _ = handle.await;
                    close = Err("benchmark Redis driver close timed out".into());
                }
            }
        }
        driver.take();
        match (result, close) {
            (Ok(count), Ok(())) => Ok(count),
            (Err(error), _) | (_, Err(error)) => Err(error),
        }
    }

    async fn delete_owned_keys(&self) -> Result<u64, String> {
        let pattern = format!("kxed:task:{{{}}}:*", self.namespace);
        let mut cursor = "0".to_owned();
        let mut total = 0;
        loop {
            let (next, count): (String, u64) = self.client.eval("local page = redis.call('SCAN', ARGV[1], 'MATCH', ARGV[2], 'COUNT', 128); local count = 0; for _, key in ipairs(page[2]) do count = count + redis.call('UNLINK', key) end; return {page[1], count}", Vec::<String>::new(), vec![cursor, pattern.clone()]).await.map_err(|_| "benchmark Redis namespace cleanup failed")?;
            total += count;
            cursor = next;
            if cursor == "0" {
                break;
            }
        }
        loop {
            let (next, count): (String, usize) = self.client.eval("local page = redis.call('SCAN', ARGV[1], 'MATCH', ARGV[2], 'COUNT', 128); return {page[1], #page[2]}", Vec::<String>::new(), vec![cursor, pattern.clone()]).await.map_err(|_| "benchmark Redis cleanup verification failed")?;
            if count != 0 {
                return Err("benchmark Redis namespace retained keys".into());
            }
            cursor = next;
            if cursor == "0" {
                break;
            }
        }
        Ok(total)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(driver) = self.driver.get_mut().take() {
            driver.abort();
        }
    }
}
