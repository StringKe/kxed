mod broadcast;
mod page;
mod upload;

use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::*;
use kxed::RuntimeConfig;
use page::ClusterPage;
use std::time::Duration;
use tracing_appender::non_blocking::{NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::EnvFilter;

/// stdout 落在慢盘或阻塞的日志驱动上时，写入线程跟不上就丢新行，不阻塞 tokio worker；默认 128000 行的缓冲在慢盘下会长期占内存。
const BUFFERED_LINES: usize = 8192;

/// 共享卷挂起时卡在 spawn_blocking 里的写入既不返回也不能取消：App 停机完成后 runtime 最多再等这么久，
/// 之后放弃这些线程让进程正常退出，而不是挂到编排器 SIGKILL。
const BLOCKING_SHUTDOWN: Duration = Duration::from_secs(5);

fn main() -> kxed::Result<()> {
    let _log_guard = install_logging();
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

/// 框架不安装 subscriber。默认只输出 warn 以上，`RUST_LOG` 可覆盖；返回的 guard 要活到 main 结束，drop 时刷出缓冲。
fn install_logging() -> WorkerGuard {
    let (writer, guard) = NonBlockingBuilder::default()
        .lossy(true)
        .buffered_lines_limit(BUFFERED_LINES)
        .finish(std::io::stdout());
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .init();
    guard
}
