use crate::auth::{AuthPlugin, MemoryAuthStore, SharedAuthStore};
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
    acknowledged.allow_process_local(ProcessLocalSurface::RateLimit);
    boot(acknowledged, memory()).await.unwrap();
}

/// 没注册 SecurityPlugin 时两步登录的失败计数在本进程：集群里未承认 `rate_limit` 时 start 失败，承认后照常启动并用这份计数。
#[tokio::test]
async fn two_factor_counts_without_security_refuse_to_start_in_a_cluster() {
    let auth_only = ProcessTopology::cluster();
    auth_only.allow_process_local(ProcessLocalSurface::Auth);
    let error = boot(auth_only, memory())
        .await
        .expect_err("must fail closed");
    assert!(
        error.contains("rate_limit:")
            && error.contains("SecurityPlugin")
            && error.contains("fabric.allow_process_local = [\"rate_limit\"]")
            && !error.contains("guard user keeps"),
        "{error}"
    );

    let acknowledged = ProcessTopology::cluster();
    acknowledged.allow_process_local(ProcessLocalSurface::Auth);
    acknowledged.allow_process_local(ProcessLocalSurface::RateLimit);
    let app_key =
        "zl4FojyftolY+KqSTdeNWqAtVdg7SFhooSaZNeDKoffJUWbpbMB8pmvlmrsvMR9dacr4/X5VHs7x2gzJRumfqA==";
    let mut running = super::harness()
        .topology(acknowledged)
        .config_override("app.key", app_key)
        .plugin(AuthPlugin::new().with_store(memory(), super::accepting()))
        .boot()
        .await
        .unwrap();
    let login = crate::auth::AppCtxAuth::two_factor_login(running.app()).unwrap();
    let challenge = login
        .challenge(&crate::auth::AuthPrincipal::new("7"))
        .unwrap();
    assert_eq!(login.open(&challenge).unwrap().subject(), "7");
    running.shutdown().await.unwrap();
}

/// 预检与 start 同一判据：持有进程内存储的 guard 报 auth 面；缺省 guard 有存储而没注册 SecurityPlugin 时另报 rate_limit 面。
#[test]
fn each_guard_with_a_process_local_store_reports_the_auth_surface() {
    use crate::security::SecurityPlugin;
    use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
    let config = kxed_core::ConfigLoader::testing().load().unwrap();
    let secured = ProcessLocalProbe::new(config.clone(), vec![PluginId::of::<SecurityPlugin>()]);
    let uses = AuthPlugin::new()
        .with_store(memory(), super::accepting())
        .process_local_surfaces(&secured)
        .unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::Auth);
    assert!(uses[0].reason.contains("guard user"), "{}", uses[0].reason);

    let bare = ProcessLocalProbe::new(config, Vec::new());
    let surfaces = |plugin: AuthPlugin| -> Vec<_> {
        plugin
            .process_local_surfaces(&bare)
            .unwrap()
            .into_iter()
            .map(|used| used.surface)
            .collect()
    };
    assert_eq!(
        surfaces(AuthPlugin::new().with_store(memory(), super::accepting())),
        [ProcessLocalSurface::Auth, ProcessLocalSurface::RateLimit]
    );
    assert!(
        surfaces(AuthPlugin::new()).is_empty(),
        "a guard without a store issues no token through two-factor login"
    );
    assert_eq!(
        surfaces(AuthPlugin::new().with_backend(super::accepting())),
        [ProcessLocalSurface::Auth, ProcessLocalSurface::RateLimit],
        "with_backend() with default memory backend must report Auth and RateLimit surfaces"
    );
}

/// 配置驱动的默认 `auth.backend = memory` 在多进程/集群拓扑下同样 fail-closed，避免静默漏报。
#[tokio::test]
async fn configured_memory_backend_refuses_to_start_in_a_cluster() {
    let error = super::harness()
        .topology(ProcessTopology::cluster())
        .plugin(AuthPlugin::new().with_backend(super::accepting()))
        .boot()
        .await
        .err()
        .expect("default auth.backend=memory must fail closed in cluster topology")
        .to_string();
    assert!(
        error.contains("guard user") && error.contains("fabric.allow_process_local = [\"auth\"]"),
        "{error}"
    );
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
#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn an_in_memory_sqlite_store_is_process_local() {
    use crate::auth::{AuthStore, SqlAuthStore};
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
