mod broadcast;
mod page;
mod upload;

use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::*;
use kxed::RuntimeConfig;
use page::ClusterPage;
use std::time::Duration;

/// 共享卷挂起时卡在 spawn_blocking 里的写入既不返回也不能取消：App 停机完成后 runtime 最多再等这么久，
/// 之后放弃这些线程让进程正常退出，而不是挂到编排器 SIGKILL。
const BLOCKING_SHUTDOWN: Duration = Duration::from_secs(5);

fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    let runtime = kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let served = runtime.block_on(serve());
    runtime.shutdown_timeout(BLOCKING_SHUTDOWN);
    served
}

async fn serve() -> kxed::Result<()> {
    let repository = ConfigLoader::new().load()?;
    let runtime_config = RuntimeConfig::from_repository(repository)?;

    // 必须显式提供：相对路径在多进程下各写各的 CWD，两台机器的上传会各自落盘、互相读不到，
    // 且会静默成功，不能给一个不安全的默认值。
    let shared_dir = std::env::var("KXED_EXAMPLE_SHARED_DIR")
        .map_err(|_| "set KXED_EXAMPLE_SHARED_DIR to a cluster-shared directory")?;
    let broadcast_token = std::env::var(broadcast::TOKEN_ENV)
        .ok()
        .filter(|token| !token.is_empty());

    let plugin = LivecellPlugin::new()
        .upload_handler(upload::handler(shared_dir.into()))
        .page("/", ClusterPage::default)?;
    let realtime = plugin.runtime();

    App::new()
        .runtime_config(runtime_config)
        .routes(|router| {
            if let Some(token) = &broadcast_token {
                broadcast::install(router, realtime, token);
            }
        })
        .plugin(plugin)
        .run()
        .await
}
