use bytes::Bytes;
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ConfigRepository, ProcessTopology, Uid};
use kxed_runtime::fabric::{CountingHandler, FabricHandle, Reject};
use kxed_runtime::presence::{PresenceConfig, PresencePlugin, PresenceService};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;

struct ConfigRoot(PathBuf);

impl ConfigRoot {
    fn new(file: &str, dotenv: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "kxed-presence-{}-{nanos}-{next}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(root.join("config/presence.toml"), file).unwrap();
        std::fs::write(root.join(".env"), dotenv).unwrap();
        Self(root)
    }
}

impl Drop for ConfigRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn owner_routes(repository: ConfigRepository) -> u64 {
    repository
        .config::<PresenceConfig>()
        .unwrap()
        .max_owner_routes
}

#[test]
fn the_owner_route_limit_layers_default_file_and_env() {
    assert_eq!(owner_routes(ConfigLoader::testing().load().unwrap()), 8192);
    let root = ConfigRoot::new(
        "max_owner_routes = 1000\n",
        "KXED__PRESENCE__MAX_OWNER_ROUTES=2000\n",
    );
    let loader = || ConfigLoader::testing().root(&root.0).read_files(true);

    assert_eq!(owner_routes(loader().load().unwrap()), 1000);
    assert_eq!(
        owner_routes(loader().read_dotenv(true).load().unwrap()),
        2000
    );
}

async fn boot(max_owner_routes: u64) -> (PluginManager, FabricHandle, Result<(), String>) {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let loader = ConfigLoader::testing()
        .with_override("presence.max_owner_routes", max_owner_routes)
        .unwrap();
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(loader.load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.provide(fabric.clone()).unwrap();
    manager.register(PresencePlugin::new()).unwrap();
    let booted = manager.boot().await.map_err(|error| error.to_string());
    (manager, fabric, booted)
}

#[tokio::test]
async fn an_owner_route_limit_outside_its_range_fails_the_boot_without_echoing_the_value() {
    for value in [0, 262_145] {
        let (mut manager, fabric, booted) = boot(value).await;
        let error = booted.expect_err("an out-of-range limit must fail the boot");
        let _ = manager.shutdown().await;
        fabric.shutdown().await;
        assert!(error.contains("max_owner_routes"), "{error}");
        assert!(!error.contains("262145"), "{error}");
    }
}

#[tokio::test]
async fn bind_admits_new_uids_up_to_the_configured_limit() {
    let (mut manager, fabric, booted) = boot(2).await;
    booted.unwrap();
    let runtime = manager
        .app_state()
        .get::<PresenceService>()
        .unwrap()
        .runtime()
        .clone();
    let mut receivers = Vec::new();
    let mut bind = |name: &'static str| {
        let (sender, receiver) = mpsc::channel(1);
        receivers.push(receiver);
        runtime.bind_user(
            Uid(Bytes::from_static(name.as_bytes())),
            runtime.conns.alloc(),
            sender,
        )
    };

    assert_eq!(bind("first"), Ok(()));
    assert_eq!(bind("second"), Ok(()));
    assert_eq!(bind("third"), Err(Reject::Busy));
    let _ = manager.shutdown().await;
    fabric.shutdown().await;
}
