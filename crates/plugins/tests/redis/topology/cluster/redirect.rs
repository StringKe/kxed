use super::URL;
use crate::{boot, command, env, node, password, unique, until};
use kxed_plugins::redis::fred::prelude::{
    Client, ClientLike, ClusterInterface, KeysInterface, Server,
};
use kxed_plugins::redis::fred::util::redis_keyslot;

fn cached_owner(client: &Client, slot: u16) -> Server {
    let routing = client
        .cached_cluster_state()
        .expect("a cluster client caches the slot map");
    routing
        .get_server(slot)
        .expect("every slot has an owner")
        .clone()
}

async fn setslot(client: &Client, slot: u16, args: &[&str]) {
    let mut all = vec!["SETSLOT".to_owned(), slot.to_string()];
    all.extend(args.iter().map(|arg| (*arg).to_owned()));
    let _: String = command(client, "CLUSTER", all).await.unwrap();
}

/// 手工迁移一个 slot，pool client 的 slot 缓存停在旧 owner 上：迁移中的 key 只能经 ASK 读写，迁移完成后只能经 MOVED 找到。
#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn ask_and_moved_redirects_follow_a_slot_migration() {
    let url = env(URL);
    let secret = password(&url);
    let (mut manager, pool) = boot(url).await;
    let client = pool.next().clone();
    let tag = unique("migrate");
    let (moved_key, new_key) = (format!("{{{tag}}}:moved"), format!("{{{tag}}}:new"));
    let slot = redis_keyslot(moved_key.as_bytes());
    let source = cached_owner(&client, slot);
    let primaries = client
        .cached_cluster_state()
        .unwrap()
        .unique_primary_nodes();
    let target = primaries
        .iter()
        .find(|server| **server != source)
        .unwrap()
        .clone();
    client
        .set::<(), _, _>(moved_key.as_str(), "moved", None, None, false)
        .await
        .unwrap();

    let source_node = node(source.port, secret.clone()).await;
    let target_node = node(target.port, secret.clone()).await;
    let source_id: String = command(&source_node, "CLUSTER", vec!["MYID".into()])
        .await
        .unwrap();
    let target_id: String = command(&target_node, "CLUSTER", vec!["MYID".into()])
        .await
        .unwrap();
    setslot(&target_node, slot, &["IMPORTING", &source_id]).await;
    setslot(&source_node, slot, &["MIGRATING", &target_id]).await;

    // 迁移中的 slot 里不存在的 key 由源节点回 ASK，写入落到目标节点。
    client
        .set::<(), _, _>(new_key.as_str(), "new", None, None, false)
        .await
        .unwrap();
    let on_source = source_node
        .exists::<i64, _>(new_key.as_str())
        .await
        .unwrap_err();
    assert!(on_source.to_string().contains("ASK"), "{on_source}");
    let read: Option<String> = client.get(new_key.as_str()).await.unwrap();
    assert_eq!(read.as_deref(), Some("new"));

    let mut migrate = vec![
        "127.0.0.1".to_owned(),
        target.port.to_string(),
        String::new(),
        "0".into(),
        "5000".into(),
    ];
    if let Some(secret) = &secret {
        migrate.extend(["AUTH".to_owned(), secret.clone()]);
    }
    migrate.extend(["KEYS".to_owned(), moved_key.clone()]);
    let _: String = command(&source_node, "MIGRATE", migrate).await.unwrap();
    let read: Option<String> = client.get(moved_key.as_str()).await.unwrap();
    assert_eq!(
        read.as_deref(),
        Some("moved"),
        "the source answers ASK for a key it migrated away"
    );
    assert_eq!(
        cached_owner(&client, slot),
        source,
        "ASK must not rewrite the cached slot owner"
    );

    setslot(&target_node, slot, &["NODE", &target_id]).await;
    setslot(&source_node, slot, &["NODE", &target_id]).await;
    for primary in primaries
        .iter()
        .filter(|server| **server != source && **server != target)
    {
        let other = node(primary.port, secret.clone()).await;
        setslot(&other, slot, &["NODE", &target_id]).await;
        other.quit().await.unwrap();
    }
    // 源节点此后对该 slot 回 MOVED，client 跟随重定向并刷新 slot 缓存。
    let read: Option<String> = client.get(moved_key.as_str()).await.unwrap();
    assert_eq!(read.as_deref(), Some("moved"));
    until("the client caching the new slot owner", || async {
        let cached = cached_owner(&client, slot);
        if cached == target {
            Ok(())
        } else {
            Err(format!("{cached:?}"))
        }
    })
    .await;

    let deleted: i64 = client
        .del(vec![moved_key.as_str(), new_key.as_str()])
        .await
        .unwrap();
    assert_eq!(deleted, 2);
    source_node.quit().await.unwrap();
    target_node.quit().await.unwrap();
    manager.shutdown().await.unwrap();
}
