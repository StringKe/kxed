use super::support::{admission, claim, Fixture};
use kxed_core::ExposeSecret;
use kxed_task::storage::{RedisTaskStore, RedisTaskStoreConfig, TaskStore, TaskStoreError};
use kxed_task::TaskStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

/// 位于 store 与服务端之间的 TCP 代理；`drop_next_reply` 之后服务端发回的第一个完整 RESP 帧被丢弃，
/// 同一连接上排在后面的调用因此拿到前一个调用的回复，复现客户端回复错位。
struct Proxy {
    address: String,
    armed: Arc<AtomicBool>,
}

impl Proxy {
    async fn start(upstream: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let armed = Arc::new(AtomicBool::new(false));
        let flag = armed.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let server = TcpStream::connect(&upstream).await.unwrap();
                let (mut client_read, client_write) = client.into_split();
                let (server_read, mut server_write) = server.into_split();
                tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut client_read, &mut server_write).await;
                });
                tokio::spawn(replies(server_read, client_write, flag.clone()));
            }
        });
        Self { address, armed }
    }

    fn drop_next_reply(&self) {
        self.armed.store(true, Ordering::Release);
    }
}

async fn replies(mut server: OwnedReadHalf, mut client: OwnedWriteHalf, armed: Arc<AtomicBool>) {
    let (mut buffer, mut chunk) = (Vec::new(), [0_u8; 16_384]);
    while let Ok(read @ 1..) = server.read(&mut chunk).await {
        buffer.extend_from_slice(&chunk[..read]);
        while let Some((_, length)) = redis_protocol::resp2::decode::decode(&buffer).unwrap() {
            let frame: Vec<u8> = buffer.drain(..length).collect();
            if !armed.swap(false, Ordering::AcqRel) && client.write_all(&frame).await.is_err() {
                return;
            }
        }
    }
}

/// 单连接、经代理连到同一 namespace 的 store，先各调用一次让脚本 hash 缓存好，代理上不再有额外命令。
async fn proxied(fixture: &Fixture) -> (Proxy, RedisTaskStore) {
    let url = fixture.config.url.expose_secret().to_owned();
    let rest = url.split_once("://").unwrap().1;
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap().to_owned();
    let proxy = Proxy::start(authority.clone()).await;
    let config = RedisTaskStoreConfig {
        url: url.replacen(&authority, &proxy.address, 1).into(),
        max_connections: 1,
        connect_timeout: COMMAND_TIMEOUT,
        ..fixture.config.clone()
    };
    let store = RedisTaskStore::connect(config).await.unwrap();
    store.inspect(admission().id).await.unwrap();
    (proxy, store)
}

async fn settled(fixture: &Fixture) -> kxed_task::TaskId {
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let retention = Duration::from_secs(300);
    let finish = fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "done".into(), retention);
    assert!(finish.await.unwrap());
    task.id
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_read_given_another_calls_reply_fails_instead_of_reading_absent() {
    let fixture = Fixture::new().await;
    let (first, second) = (settled(&fixture).await, settled(&fixture).await);
    let (proxy, store) = proxied(&fixture).await;
    proxy.drop_next_reply();
    let started = Instant::now();
    let (first, second) = tokio::join!(
        async { (store.inspect(first).await, started.elapsed()) },
        store.inspect(second)
    );
    assert!(matches!(first.0, Err(TaskStoreError::Unavailable)));
    assert!(first.1 < COMMAND_TIMEOUT / 2, "mismatch took {:?}", first.1);
    assert!(matches!(second, Err(TaskStoreError::Unavailable)));
    let _ = store.close().await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_write_given_another_calls_reply_reports_commit_unknown() {
    let fixture = Fixture::new().await;
    let read = settled(&fixture).await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let (proxy, store) = proxied(&fixture).await;
    proxy.drop_next_reply();
    let retention = Duration::from_secs(300);
    let (finished, _) = tokio::join!(
        store.finish(lease, TaskStatus::Succeeded, "done".into(), retention),
        store.inspect(read)
    );
    assert_eq!(finished, Err(TaskStoreError::CommitUnknown(task.id)));
    let _ = store.close().await;
    fixture.close().await;
}
