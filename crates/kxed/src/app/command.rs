use super::App;
use crate::{AppCtx, ConfigLoader, Result, RuntimeConfig};
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};

const LOOPBACK_ANY_PORT: &str = "127.0.0.1:0";

/// 管理进程与服务进程读同一份部署配置时必须改写的键：关掉 Task 执行、Cron 扫描、Resident 承载与公开连接。
const DISABLED: [&str; 4] = [
    "tasks.execution.enabled",
    "tasks.scheduling.enabled",
    "residents.hosting.enabled",
    "server.public.enabled",
];

/// 不加入集群，监听只开在回环的内核分配端口；空串表示不开运维端口、不写服务进程的地址文件。
const ISOLATED: [(&str, &str); 6] = [
    ("fabric.seeds", ""),
    ("fabric.cluster.bind", LOOPBACK_ANY_PORT),
    ("fabric.gossip.bind", LOOPBACK_ANY_PORT),
    ("server.http.bind", LOOPBACK_ANY_PORT),
    ("server.management.bind", ""),
    ("server.addr_file", ""),
];

/// seeds 为空时 quorum 只能是 1，部署配置里的 `expected_nodes` 与显式 `quorum` 要一起改成单进程。
const SINGLE_NODE: [&str; 2] = ["fabric.placement.expected_nodes", "fabric.placement.quorum"];

impl App {
    /// 在服务进程的同一份配置上以管理命令运行 `command`：不领取 Task、不扫描 Cron、不承载 Resident、不开公开连接、不加入集群，`App::cron` 不排程，`command` 返回后停机。
    /// # Errors
    /// 已调用 `runtime_config`、配置加载、启动、命令或停机失败时返回错误；命令失败时先停机再返回命令的错误。`KXED_CONFIG_CHECK=1` 时不执行命令，按改写后的配置打印预检报告，通过以 0 退出，加载失败或检查不通过以 78 退出。
    /// ```no_run
    /// use kxed::prelude::*;
    ///
    /// async fn replay(ctx: AppCtx) -> kxed::Result<()> {
    ///     let _tasks = ctx.require_state::<kxed::TaskService>()?;
    ///     Ok(())
    /// }
    ///
    /// #[kxed::tokio::main]
    /// async fn main() -> kxed::Result<()> {
    ///     let app = App::new().version(env!("CARGO_PKG_VERSION"));
    ///     match std::env::args().nth(1).as_deref() {
    ///         Some("replay-dead-letters") => app.run_command(ConfigLoader::new(), replay).await,
    ///         _ => app.run().await,
    ///     }
    /// }
    /// ```
    pub async fn run_command<T, F, Fut>(mut self, loader: ConfigLoader, command: F) -> Result<T>
    where
        F: FnOnce(AppCtx) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        if self.runtime_config.is_some() {
            return Err("App::run_command loads its own configuration from the ConfigLoader; do not call App::runtime_config".into());
        }
        let loaded = command_loader(loader)
            .and_then(|loader| RuntimeConfig::from_repository(loader.load()?));
        self.runtime_config = Some(Self::exit_on_config_error(loaded)?);
        self.http_addr = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        self.ws_addr = None;
        self.management_addr = None;
        // 计划按名字对账：管理进程排程会用它的声明替换服务进程正在用的同名计划。
        self.crons.clear();
        self.exit_if_config_check();
        let _logs = self.install_logging()?;
        let running = self.start().await?;
        let outcome = command(running.app().clone()).await;
        let stopped = running.shutdown().await;
        match (outcome, stopped) {
            (Ok(value), Ok(())) => Ok(value),
            (Ok(_), Err(error)) => Err(error),
            (Err(error), stopped) => {
                if let Err(shutdown) = stopped {
                    tracing::error!(error = %shutdown, "admin command runtime shutdown failed");
                }
                Err(error)
            }
        }
    }
}

fn command_loader(mut loader: ConfigLoader) -> Result<ConfigLoader> {
    for key in DISABLED {
        loader = loader.with_override(key, false)?;
    }
    for (key, value) in ISOLATED {
        loader = loader.with_override(key, value)?;
    }
    for key in SINGLE_NODE {
        loader = loader.with_override(key, 1)?;
    }
    Ok(loader)
}
