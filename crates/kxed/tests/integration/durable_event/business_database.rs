//! 测试配置只写 `database.url`、不写 `tasks.storage.url` 时 Task 存储沿用业务库：同一个 `begin_write` 事务里
//! `.within(&txn)` 提交的 Task 与发布的事件在提交后执行，回滚后都不执行。

use super::{count, record, sqlite_url, use_log, wait_for};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use std::path::Path as FsPath;

#[derive(Serialize, Deserialize)]
pub struct Invoice {
    pub n: u64,
}

#[task(max_input = 64)]
impl NormalTask for Invoice {
    async fn run(self, _: &TaskCtx) -> std::result::Result<(), AppErr> {
        record("invoice", self.n);
        Ok(())
    }
}

#[event]
pub struct Billed {
    pub n: u64,
}

#[on(Billed)]
async fn billed(event: Billed) {
    record("billed", event.n);
}

/// 与教程的测试写法相同：在 `kxed::testing::config()` 上只覆盖 `database.url`。
fn config(db: &FsPath) -> ConfigLoader {
    kxed::testing::config()
        .with_override("database.url", sqlite_url(db).as_str())
        .expect("override")
}

async fn bill(app: &AppCtx, n: u64, commit: bool) -> kxed::task::TaskId {
    let transaction = app
        .db()
        .expect("database")
        .begin_write()
        .await
        .expect("begin");
    let handle = app
        .submit(Invoice { n })
        .within(&transaction)
        .await
        .expect("submit inside the transaction");
    let id = handle.id();
    app.emit(Billed { n })
        .within(&transaction)
        .await
        .expect("emit inside the transaction");
    if commit {
        transaction.commit().await.expect("commit");
    } else {
        transaction.rollback().await.expect("rollback");
    }
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn database_url_alone_lets_within_join_the_business_transaction() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let running = App::new()
        .config(config(&directory.path().join("app.sqlite")))
        .plugin(SeaOrmPlugin::new())
        .start()
        .await
        .expect("start");

    let rolled_back = bill(running.app(), 600, false).await;
    let missing = running.app().lookup_task::<Invoice>(rolled_back).await;
    assert!(
        matches!(missing, Err(kxed::task::TaskLookupError::NotFound)),
        "the rolled-back Task was admitted"
    );
    bill(running.app(), 601, true).await;

    wait_for(&log, "the committed Task and subscriber run", |log| {
        count(log, "invoice", 601) == 1 && count(log, "billed", 601) == 1
    })
    .await;
    for kind in ["invoice", "billed"] {
        assert_eq!(count(&log, kind, 600), 0, "{kind}: it ran after a rollback");
    }
    running.shutdown().await.expect("shutdown");
}
