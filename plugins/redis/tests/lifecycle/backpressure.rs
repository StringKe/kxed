use crate::server::FakeRedis;
use crate::{eventually, manager};
use kxed_plugin_redis::fred::prelude::{ErrorKind, KeysInterface, MetricsInterface};
use kxed_plugin_redis::RedisPool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const LARGE_VALUE_BYTES: usize = 1024 * 1024;

/// 被 Backpressure 拒绝的命令不能留在 command buffer 计数里：计数不归零时，
/// 之后的单条命令只进写缓冲不 flush，直到 command timeout。
#[tokio::test]
async fn backpressure_rejections_leave_the_connection_flushing_later_commands() {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.max_command_buffer_len", 1),
            ("redis.command_timeout_ms", 30_000),
        ],
    );
    manager.boot().await.unwrap();
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let client = pool.clients()[0].clone();

    server.hold_reads(true);
    let rejected = Arc::new(AtomicUsize::new(0));
    let value = vec![b'v'; LARGE_VALUE_BYTES];
    let calls = (0..64)
        .map(|index| {
            let (client, value, rejected) = (client.clone(), value.clone(), rejected.clone());
            tokio::spawn(async move {
                let result = client
                    .set::<(), _, _>(format!("key-{index}"), value, None, None, false)
                    .await;
                match result {
                    Err(error) if *error.kind() == ErrorKind::Backpressure => {
                        rejected.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    }
                    other => other,
                }
            })
        })
        .collect::<Vec<_>>();
    eventually(
        "the held connection to reject commands with Backpressure",
        || rejected.load(Ordering::SeqCst) > 0,
    )
    .await;
    server.hold_reads(false);
    for call in calls {
        call.await.unwrap().unwrap();
    }

    assert_eq!(client.command_queue_len(), 0);
    let recovered = tokio::time::timeout(
        Duration::from_secs(2),
        client.set::<(), _, _>("after", "small", None, None, false),
    )
    .await;
    assert!(matches!(recovered, Ok(Ok(()))), "{recovered:?}");
    manager.shutdown().await.unwrap();
}
