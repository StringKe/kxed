use crate::{AuthPlugin, MemoryAuthStore, SharedAuthStore};
use kxed_core::{ProcessLocalSurface, ProcessTopology};

async fn boot(topology: ProcessTopology, store: SharedAuthStore) -> Result<(), String> {
    let mut running = super::harness()
        .topology(topology)
        .plugin(AuthPlugin::new().with_store(store, super::accepting()))
        .boot()
        .await
        .map_err(|error| error.to_string())?;
    running.shutdown().await.unwrap();
    Ok(())
}

fn memory() -> SharedAuthStore {
    SharedAuthStore::new(MemoryAuthStore::new(16).unwrap())
}

/// 启动时已在集群里且未承认：start 失败并给出出路；承认别的面不算数，列出 `auth` 后正常启动。
#[tokio::test]
async fn an_unacknowledged_memory_store_refuses_to_start_in_a_cluster() {
    boot(ProcessTopology::single_process(), memory())
        .await
        .unwrap();

    let error = boot(ProcessTopology::cluster(), memory())
        .await
        .expect_err("must fail closed");
    assert!(
        error.contains("guard user")
            && error.contains("SqlAuthStore")
            && error.contains("fabric.allow_process_local = [\"auth\"]"),
        "{error}"
    );

    let unrelated = ProcessTopology::cluster();
    unrelated.allow_process_local(ProcessLocalSurface::Session);
    assert!(boot(unrelated, memory()).await.is_err());

    let acknowledged = ProcessTopology::cluster();
    acknowledged.allow_process_local(ProcessLocalSurface::Auth);
    boot(acknowledged, memory()).await.unwrap();
}

/// 预检与 start 同一判据：每个持有进程内存储的 guard 报一个 auth 面，没有存储的 guard 不报。
#[test]
fn each_guard_with_a_process_local_store_reports_the_auth_surface() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let config = kxed_core::ConfigLoader::testing().load().unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let uses = AuthPlugin::new()
        .with_store(memory(), super::accepting())
        .process_local_surfaces(&probe)
        .unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::Auth);
    assert!(uses[0].reason.contains("guard user"), "{}", uses[0].reason);
    assert!(AuthPlugin::new()
        .process_local_surfaces(&probe)
        .unwrap()
        .is_empty());
}

/// 运行期被远端加入不关掉正在运行的进程。
#[tokio::test]
async fn a_member_joining_after_start_keeps_the_process_running() {
    let topology = ProcessTopology::single_process();
    let store = memory();
    let mut running = super::harness()
        .topology(topology.clone())
        .plugin(AuthPlugin::new().with_store(store, super::accepting()))
        .boot()
        .await
        .unwrap();
    topology.mark_clustered();
    assert!(topology.is_clustered());
    running.shutdown().await.unwrap();
}

/// 内存 SQLite 只在本进程里，与 `MemoryAuthStore` 同样把关；文件库的作用域由部署决定，不把关。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn an_in_memory_sqlite_store_is_process_local() {
    use crate::{AuthStore, SqlAuthStore};
    use sea_orm::{ConnectOptions, Database};

    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    let store = SharedAuthStore::new(SqlAuthStore::new(database.clone(), "memory").await.unwrap());
    assert!(store.is_process_local());
    assert!(boot(ProcessTopology::cluster(), store).await.is_err());
    database.close().await.unwrap();

    let name = format!("kxed-auth-topology-{}.sqlite", std::process::id());
    let path = std::env::temp_dir().join(name);
    let mut options = ConnectOptions::new(format!("sqlite://{}?mode=rwc", path.display()));
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    let store = SqlAuthStore::new(database.clone(), "file").await.unwrap();
    assert!(!store.is_process_local());
    database.close().await.unwrap();
    let _ = std::fs::remove_file(path);
}
