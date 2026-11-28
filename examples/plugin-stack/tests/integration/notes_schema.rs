use kxed_example_plugin_stack::notes::migrate;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Database};

/// 多副本首次启动同时迁移：PostgreSQL 的 `IF NOT EXISTS` 不是原子的，没有锁时后到者报唯一冲突。
#[test]
#[ignore = "needs a dedicated PostgreSQL database in KXED_TEST_PLUGIN_STACK_DATABASE_URL"]
fn concurrent_first_start_creates_the_notes_table_once() {
    let url = std::env::var("KXED_TEST_PLUGIN_STACK_DATABASE_URL")
        .expect("KXED_TEST_PLUGIN_STACK_DATABASE_URL");
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            for _ in 0..20 {
                let reset = Database::connect(&url).await.unwrap();
                for table in ["notes", "seaql_migrations"] {
                    reset
                        .execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                        .await
                        .unwrap();
                }
                let mut replicas = Vec::new();
                for _ in 0..8 {
                    let url = url.clone();
                    replicas.push(kxed::tokio::spawn(async move {
                        let db = Database::connect(&url).await.unwrap();
                        migrate(&db).await
                    }));
                }
                for replica in replicas {
                    replica.await.unwrap().unwrap();
                }
                reset
                    .execute_unprepared("SELECT count(*) FROM notes")
                    .await
                    .unwrap();
            }
        });
}
