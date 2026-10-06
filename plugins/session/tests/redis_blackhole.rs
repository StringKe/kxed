#![cfg(feature = "redis")]

use kxed_core::testing::PluginHarness;
use kxed_plugin_redis::fred::prelude::KeysInterface;
use kxed_plugin_redis::{RedisPlugin, RedisPool};
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::{RedisStore, SessionBackend, SessionClass, StoredRecord};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// 转发到真实 Redis 的代理；`swallow` 打开时吞掉含 `SET` 的写入并断开该连接，相当于命令写出后连接断掉、回复丢失。
#[derive(Clone, Default)]
struct Proxy {
    swallow: Arc<AtomicBool>,
    sets: Arc<AtomicUsize>,
}

impl Proxy {
    async fn start(self, upstream: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let upstream = TcpStream::connect(&upstream).await.unwrap();
                tokio::spawn(self.clone().pump(client, upstream));
            }
        });
        address.to_string()
    }

    async fn pump(self, client: TcpStream, upstream: TcpStream) {
        let (mut client_read, mut client_write) = client.into_split();
        let (mut upstream_read, mut upstream_write) = upstream.into_split();
        let replies = tokio::spawn(async move {
            let _ = tokio::io::copy(&mut upstream_read, &mut client_write).await;
        });
        let mut buffer = vec![0_u8; 65_536];
        loop {
            let Ok(read) = client_read.read(&mut buffer).await else {
                break;
            };
            let chunk = &buffer[..read];
            if read == 0 {
                break;
            }
            if self.swallow.load(Ordering::SeqCst)
                && chunk.windows(7).any(|window| window == b"\r\nSET\r\n")
            {
                self.sets.fetch_add(1, Ordering::SeqCst);
                break;
            }
            if upstream_write.write_all(chunk).await.is_err() {
                break;
            }
        }
        replies.abort();
    }
}

fn authority(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap();
    host.rsplit_once('@')
        .map_or(host, |(_, host)| host)
        .to_owned()
}

/// create 的 `SET NX` 写出后连接断开：只发一次并返回错误，不在重连后重发，Redis 里不留下 key。
#[tokio::test]
#[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_create_whose_connection_drops_is_sent_once_and_fails() {
    let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
        .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
    let proxy = Proxy::default();
    let upstream = authority(&url);
    let proxied = url.replacen(&upstream, &proxy.clone().start(upstream.clone()).await, 1);
    let mut running = PluginHarness::new()
        .config_override("redis.url", proxied)
        .config_override("redis.pool_size", 1)
        .config_override("redis.reconnect_min_delay", "10ms")
        .config_override("redis.reconnect_max_delay", "50ms")
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.require_state::<RedisPool>().unwrap();
    let store = RedisStore::new(pool.as_ref().clone());
    let id = Id::default();
    let record = StoredRecord {
        bytes: b"{}".to_vec(),
        expiry: OffsetDateTime::now_utc() + time::Duration::minutes(5),
        class: SessionClass::Anonymous,
    };

    proxy.swallow.store(true, Ordering::SeqCst);
    let created = tokio::time::timeout(Duration::from_secs(30), store.create(&id, &record))
        .await
        .expect("a dropped connection must end the create");
    assert!(created.is_err(), "{created:?}");
    proxy.swallow.store(false, Ordering::SeqCst);
    let key = format!("kxed:session:{id}");
    let exists = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(exists) = pool.exists::<i64, _>(key.as_str()).await {
                return exists;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the pool reconnects once the proxy forwards again");
    assert_eq!(exists, 0);
    assert_eq!(proxy.sets.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();
}
