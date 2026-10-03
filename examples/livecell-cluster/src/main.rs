mod broadcast;
mod page;
mod upload;

use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::*;
use kxed::RuntimeConfig;
use page::ClusterPage;

/// 共享卷挂起时卡在 spawn_blocking 里的写入既不返回也不能取消，`run_blocking` 停机后只再等有限时间就放弃这些线程。
fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    app()?.run_blocking()
}

fn app() -> kxed::Result<App> {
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

    Ok(App::new()
        .runtime_config(runtime_config)
        .routes(|router| {
            if let Some(token) = &broadcast_token {
                broadcast::install(router, realtime, token);
            }
        })
        .plugin(plugin))
}
