use super::{config, next_sse, open_sse, say_room};
use futures_util::StreamExt;
use kxed::plugins::reliable_push::ReliablePushPlugin;
use kxed::prelude::*;
use serde_json::Value;

#[cfg(feature = "seaorm-sqlite")]
#[kxed::tokio::test(flavor = "multi_thread")]
async fn sql_backend_replays_enforces_retention_ttl_and_rejects_cursor_past_latest() {
    use kxed::plugins::seaorm::SeaOrmPlugin;

    let cfg = config()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("reliable_push.backend", "sql")
        .unwrap()
        .with_override("reliable_push.retention", 2)
        .unwrap()
        .with_override("reliable_push.ttl", "150ms")
        .unwrap();
    let running = App::new()
        .config(cfg)
        .plugin(SeaOrmPlugin::new())
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("start with sqlite reliable_push");
    let addr = running.http_addr();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 未知主题携非零游标触发重置保护（503 topic_lagged）。
    let unknown = open_sse(&http, addr, "sql-empty", false, Some("1")).await;
    assert_eq!(unknown.status().as_u16(), 503);
    assert_eq!(
        unknown.json::<Value>().await.unwrap()["error"],
        "topic_lagged"
    );

    // 写入 3 条，retention = 2，seq 1 被裁剪，保留 [2, 3]。
    for text in ["m1", "m2", "m3"] {
        say_room(&http, addr, "sql-room", text).await;
    }
    let r1 = open_sse(&http, addr, "sql-room", false, Some("1")).await;
    assert_eq!(r1.status(), 200);
    let mut s1 = (r1.bytes_stream().boxed(), String::new());
    let expect = [(2, "m2"), (3, "m3")].map(|(n, t)| (Some(n), Some(n), t.into()));
    assert_eq!([next_sse(&mut s1).await, next_sse(&mut s1).await], expect);
    drop(s1);

    // 落后于 retention 窗口（0）与大于 latest（99）均返回 503 topic_lagged。
    for cursor in ["0", "99"] {
        let resp = open_sse(&http, addr, "sql-room", false, Some(cursor)).await;
        assert_eq!(resp.status().as_u16(), 503, "cursor {cursor}");
        assert_eq!(resp.json::<Value>().await.unwrap()["error"], "topic_lagged");
    }

    // 等待超过 ttl（150ms）后，过期日志不再参与补发：落后游标返回 503 topic_lagged，已追平游标正常建流。
    tokio::time::sleep(std::time::Duration::from_millis(220)).await;
    let expired = open_sse(&http, addr, "sql-room", false, Some("2")).await;
    assert_eq!(expired.status().as_u16(), 503);
    assert_eq!(
        expired.json::<Value>().await.unwrap()["error"],
        "topic_lagged"
    );

    let caught_up = open_sse(&http, addr, "sql-room", false, Some("3")).await;
    assert_eq!(caught_up.status(), 200);
    let mut s2 = (caught_up.bytes_stream().boxed(), String::new());
    say_room(&http, addr, "sql-room", "m4").await;
    assert_eq!(next_sse(&mut s2).await, (Some(4), Some(4), "m4".into()));
    drop(s2);
    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn sql_backend_refuses_to_start_without_seaorm_plugin() {
    let cfg = config()
        .with_override("reliable_push.backend", "database")
        .unwrap();
    let error = App::new()
        .config(cfg)
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .err()
        .expect("database backend without SeaOrmPlugin must fail");
    assert!(error.to_string().contains("SeaOrmPlugin"), "{error}");
}

#[cfg(feature = "seaorm-sqlite")]
#[kxed::tokio::test(flavor = "multi_thread")]
async fn sql_backend_isolates_shared_database_by_app_slug() {
    use kxed::plugins::seaorm::SeaOrmPlugin;

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("shared-apps.sqlite");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 应用 A（app.slug = "audit_a"）写入 2 条事件。
    let cfg_a = config()
        .with_override("app.slug", "audit_a")
        .unwrap()
        .with_override("database.url", db_url.clone())
        .unwrap()
        .with_override("reliable_push.backend", "sql")
        .unwrap();
    let app_a = App::new()
        .config(cfg_a)
        .plugin(SeaOrmPlugin::new())
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("start audit_a");
    let addr_a = app_a.http_addr();
    say_room(&http, addr_a, "shared-room", "from-a-1").await;
    say_room(&http, addr_a, "shared-room", "from-a-2").await;
    app_a.shutdown().await.unwrap();

    // 应用 B（app.slug = "audit_b"）连同一 SQLite 文件：读不到 A 的记录且独立从 seq=1 计数。
    let cfg_b = config()
        .with_override("app.slug", "audit_b")
        .unwrap()
        .with_override("database.url", db_url.clone())
        .unwrap()
        .with_override("reliable_push.backend", "sql")
        .unwrap();
    let app_b = App::new()
        .config(cfg_b)
        .plugin(SeaOrmPlugin::new())
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("start audit_b");
    let addr_b = app_b.http_addr();
    let r_b = open_sse(&http, addr_b, "shared-room", false, Some("0")).await;
    assert_eq!(r_b.status(), 200);
    let mut s_b = (r_b.bytes_stream().boxed(), String::new());
    say_room(&http, addr_b, "shared-room", "from-b-1").await;
    assert_eq!(
        next_sse(&mut s_b).await,
        (Some(1), Some(1), "from-b-1".into())
    );
    drop(s_b);
    app_b.shutdown().await.unwrap();

    // 应用 A 重启连同一数据库，仍可回放自己的 [1, 2]。
    let cfg_a2 = config()
        .with_override("app.slug", "audit_a")
        .unwrap()
        .with_override("database.url", db_url)
        .unwrap()
        .with_override("reliable_push.backend", "sql")
        .unwrap();
    let app_a2 = App::new()
        .config(cfg_a2)
        .plugin(SeaOrmPlugin::new())
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("restart audit_a");
    let addr_a2 = app_a2.http_addr();
    let r_a = open_sse(&http, addr_a2, "shared-room", false, Some("0")).await;
    assert_eq!(r_a.status(), 200);
    let mut s_a = (r_a.bytes_stream().boxed(), String::new());
    assert_eq!(
        [next_sse(&mut s_a).await, next_sse(&mut s_a).await],
        [
            (Some(1), Some(1), "from-a-1".into()),
            (Some(2), Some(2), "from-a-2".into()),
        ]
    );
    drop(s_a);
    app_a2.shutdown().await.unwrap();
}
