//! 核心 `server.http.max_body_bytes` 装不下 Livecell 单文件上传上限时，满额上传只会在运行期收到 413，
//! 所以进程必须在启动期 fail-closed，并且错误只报公开键名、不回显取值。

use kxed::plugins::livecell::{LivecellLimits, LivecellPlugin};
use kxed::{App, ConfigLoader, RuntimeConfig};

const MIB: usize = 1024 * 1024;

async fn start(
    max_body_bytes: Option<usize>,
    plugin: LivecellPlugin,
) -> Result<kxed::Running, String> {
    let mut loader = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .expect("config loader");
    if let Some(bytes) = max_body_bytes {
        loader = loader
            .with_override("server.http.max_body_bytes", bytes)
            .expect("override");
    }
    let repository = loader.load().expect("config repository");
    App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .map_err(|error| error.to_string())
}

fn plugin_with_upload_limit(max_upload_bytes: usize) -> LivecellPlugin {
    LivecellPlugin::with_config(LivecellLimits {
        max_upload_bytes,
        ..LivecellLimits::default()
    })
    .expect("valid limits")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_core_body_limit_below_the_upload_limit_fails_the_process_closed() {
    let error = start(Some(MIB), LivecellPlugin::new())
        .await
        .err()
        .expect("a 1 MiB core body limit cannot carry the default 2 MiB upload");
    assert!(error.contains("server.http.max_body_bytes"), "{error}");
    assert!(error.contains("max_upload_bytes"), "{error}");
    assert!(!error.contains(&MIB.to_string()), "{error}");
    assert!(!error.contains(&(2 * MIB).to_string()), "{error}");

    let error = start(None, plugin_with_upload_limit(4 * MIB))
        .await
        .err()
        .expect("the default 2 MiB core body limit cannot carry a 4 MiB upload");
    assert!(error.contains("server.http.max_body_bytes"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_limits_and_a_raised_core_body_limit_start() {
    let running = start(None, LivecellPlugin::new())
        .await
        .expect("default core and Livecell limits are compatible");
    running.shutdown().await.unwrap();

    let running = start(Some(4 * MIB), plugin_with_upload_limit(4 * MIB))
        .await
        .expect("an equal core body limit carries the upload");
    running.shutdown().await.unwrap();
}
