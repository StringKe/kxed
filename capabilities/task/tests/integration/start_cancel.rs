//! TaskPlugin 的 start 挂在存储连接上时被取消：回滚关闭已建的连接与后台任务，存储恢复后同一份配置再次启动成功。

use kxed_core::plugin::PluginManager;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_DEADLINE};
use kxed_task::{TaskPlugin, TaskSettings};
use std::future::Future;
use std::time::Duration;

fn manager(plugin: TaskPlugin) -> PluginManager {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(kxed_core::ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register(plugin).unwrap();
    manager
}

fn alive_tasks() -> usize {
    tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks()
}

async fn eventually(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} never happened"));
}

/// boot 挂起到 `hung` 完成为止，之后丢弃 boot 并走 shutdown，等同进程在启动中途被取消。
async fn cancel_boot_once(manager: &mut PluginManager, hung: impl Future<Output = ()>) {
    {
        let mut boot = Box::pin(manager.boot());
        tokio::select! {
            result = &mut boot => panic!("start must still wait for the storage: {:?}", result.err()),
            () = hung => {}
        }
    }
    manager.shutdown().await.unwrap();
}

/// 服务端接受连接后一言不发：连接池的每条连接都停在握手里，取消后每条都被关闭、驱动任务全部退出。
#[cfg(feature = "storage-redis")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_cancelled_while_redis_is_silent_releases_every_connection_and_task() {
    use kxed_task::storage::RedisTaskStoreConfig;
    use std::sync::{Arc, Mutex};
    use tokio::io::AsyncReadExt;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let accepted = Arc::new(Mutex::new(Vec::new()));
    let acceptor = tokio::spawn({
        let accepted = accepted.clone();
        async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                accepted.lock().unwrap().push(stream);
            }
        }
    });
    let baseline = alive_tasks();
    let config = RedisTaskStoreConfig {
        url: format!("redis://{address}/0").into(),
        max_connections: 2,
        startup_timeout: UNTESTED_DEADLINE,
        ..Default::default()
    };
    let mut manager = manager(TaskPlugin::new(TaskSettings::default()).with_redis_storage(config));
    let connected = eventually("every pooled client to connect", || {
        accepted.lock().unwrap().len() >= 2
    });
    cancel_boot_once(&mut manager, connected).await;

    let streams: Vec<_> = std::mem::take(&mut *accepted.lock().unwrap());
    for mut stream in streams {
        let closed = tokio::time::timeout(EVENT_LIMIT, async {
            let mut buffer = [0; 256];
            while matches!(stream.read(&mut buffer).await, Ok(read) if read > 0) {}
        });
        closed
            .await
            .expect("the cancelled start closes its connection");
    }
    eventually("the client drivers to exit", || alive_tasks() == baseline).await;
    assert!(
        accepted.lock().unwrap().is_empty(),
        "nothing reconnects after the rollback"
    );
    acceptor.abort();
}

/// 另一个连接占着 SQLite 写锁时建表等锁；取消后放开锁，同一份配置再启动、执行 Task 并正常停机。
#[cfg(feature = "storage-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_cancelled_while_sqlite_is_locked_restarts_with_the_same_configuration() {
    use crate::support::EchoTask;
    use kxed_task::storage::SqlTaskStoreConfig;
    use kxed_task::{TaskOutcome, TaskService};
    use sea_orm::Database;

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("tasks.sqlite");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let holder = Database::connect(url.as_str()).await.unwrap();
    let lock = holder
        .get_sqlite_connection_pool()
        .begin_with("BEGIN EXCLUSIVE")
        .await
        .unwrap();
    let holders = open_descriptors(&file);
    let config = SqlTaskStoreConfig {
        url: url.clone().into(),
        startup_timeout: UNTESTED_DEADLINE,
        ..Default::default()
    };
    let plugin = || TaskPlugin::new(TaskSettings::default()).with_sql_storage(config.clone());
    let baseline = alive_tasks();
    let mut cancelled = manager(plugin());
    // 见证：start 打开了库文件，此后它的任何语句都要等持锁连接放开 EXCLUSIVE 锁。
    let waiting = eventually("the start to open the locked database", || {
        open_descriptors(&file) > holders
    });
    cancel_boot_once(&mut cancelled, waiting).await;
    eventually("the cancelled start to stop its tasks", || {
        alive_tasks() == baseline
    })
    .await;
    lock.rollback().await.unwrap();
    holder.close().await.unwrap();

    let mut restarted = manager(plugin());
    restarted.boot().await.unwrap();
    let service = restarted.app_state().require::<TaskService>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(EchoTask(vec![7]))
        .max_result(128)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)),
        "{outcome:?}"
    );
    restarted.shutdown().await.unwrap();
}

/// 本进程打开着 `file` 的描述符个数：`/dev/fd/<n>` 按打开的文件 stat，macOS 上设备号换成 fdesc 自己的，只比对 inode。
#[cfg(feature = "storage-sqlite")]
fn open_descriptors(file: &std::path::Path) -> usize {
    use std::os::unix::fs::MetadataExt;
    let target = std::fs::metadata(file).unwrap().ino();
    std::fs::read_dir("/dev/fd")
        .unwrap()
        .filter_map(|entry| std::fs::metadata(entry.ok()?.path()).ok())
        .filter(|open| open.is_file() && open.ino() == target)
        .count()
}
