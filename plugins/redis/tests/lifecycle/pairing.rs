use crate::manager;
use crate::server::FakeRedis;
use kxed_plugin_redis::fred::prelude::{KeysInterface, ListInterface};
use kxed_plugin_redis::RedisPool;
use std::time::Duration;

const REPLY_WAIT: Duration = Duration::from_secs(2);

/// 没有订阅的 RESP2 连接上，首元素恰好是 pubsub 前缀的数组也是普通回复，必须交给队首命令；
/// 当成 pubsub 帧吞掉时，队首命令拿到下一条命令的回复，此后这条连接的回复全部错后一位。
#[tokio::test]
async fn array_replies_shaped_like_pubsub_frames_stay_paired_with_their_commands() {
    let server = FakeRedis::start().await;
    let mut manager = manager(server.url(), &[("redis.command_timeout", "30s")]);
    manager.boot().await.unwrap();
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let client = pool.clients()[0].clone();
    for shape in [
        &["message", "news", "hello"][..],
        &["pmessage", "n*", "news", "hello"],
        &["smessage", "news", "hello"],
        &["subscribe", "news", "1"],
        &["psubscribe", "n*", "1"],
        &["unsubscribe", "news", "0"],
        &["pubsub", "subscribe", "news", "1"],
    ] {
        server.serve_list(shape);
        let listed =
            tokio::time::timeout(REPLY_WAIT, client.lrange::<Vec<String>, _>("list", 0, -1));
        let marked = tokio::time::timeout(REPLY_WAIT, client.get::<String, _>("marker"));
        let (listed, marked) = tokio::join!(listed, marked);
        assert_eq!(listed.expect("LRANGE reply was swallowed").unwrap(), shape);
        assert_eq!(
            marked.expect("GET reply never arrived").unwrap(),
            "marker",
            "{shape:?}"
        );
    }
    manager.shutdown().await.unwrap();
}
