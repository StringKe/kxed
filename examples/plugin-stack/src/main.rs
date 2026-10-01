use tracing_appender::non_blocking::{NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::EnvFilter;

/// stdout 落在慢盘或阻塞的日志驱动上时，写入线程跟不上就丢新行，不阻塞 tokio worker；默认 128000 行的缓冲在慢盘下会长期占内存。
const BUFFERED_LINES: usize = 8192;

fn main() -> kxed::Result<()> {
    let _log_guard = install_logging();
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async { kxed_example_plugin_stack::load_app()?.run().await })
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
