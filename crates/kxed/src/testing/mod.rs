//! 测试支持：plugin 级的 `PluginHarness`，以及在临时端口上启动整个应用、自带 HTTP、WebSocket 与
//! 业务 TCP 客户端的 `TestApp`。

pub use kxed_core::testing::*;
pub use reqwest;

#[cfg(unix)]
mod cluster;
mod command;
#[cfg(unix)]
mod freeze;
#[cfg(all(test, unix))]
mod freeze_tests;
mod http;
mod socket;
mod ws;

#[cfg(unix)]
pub use cluster::{TestCluster, TestClusterBuilder};
pub use command::CommandOutcome;
pub use socket::{TestTcp, TestUdp};
pub use ws::{TestWs, TestWsError};

use crate::app::Running;
use crate::runtime::RuntimeConfig;
use crate::{App, Result};
use kxed_core::ConfigLoader;
use std::ops::Deref;

/// `TestApp::start` 缺省使用的测试配置：Fabric、HTTP、TCP、UDP 绑 `127.0.0.1:0`，Task 存储为内存 SQLite，
/// 不读配置文件与环境变量。测试要覆盖某个键时在它上面接 `with_override`，再交给 `App::config`。
pub fn config() -> ConfigLoader {
    ephemeral(ConfigLoader::testing())
}

/// 在任意 loader 上叠加 [`config()`] 的回环绑定与内存 Task 存储，读配置目录的测试用它保留目录里的其余键。
pub fn ephemeral(loader: ConfigLoader) -> ConfigLoader {
    RuntimeConfig::ephemeral_on(loader).expect("the built-in test overrides are valid")
}

/// 在 loopback 临时端口上启动完整的 [`App`]，测试通过 `get`、`post`、`ws`、`tcp` 访问，结束时显式 `shutdown`。
/// 同一进程同一时刻只运行一个 App：`App::start` 由进程级的槽串行化，并行测试排队到前一个停机或被丢弃；
/// 需要多个进程协作的场景用独立进程。
pub struct TestApp {
    running: Running,
    client: reqwest::Client,
}

impl TestApp {
    /// 没有调用 `App::config` 时使用 [`config()`]；调用过时按传入的 loader 原样启动。
    pub async fn start(app: App) -> Result<Self> {
        let app = if app.config_loader.is_some() {
            app
        } else {
            app.config(config())
        };
        let client = http::client()?;
        Ok(Self {
            running: app.start().await?,
            client,
        })
    }

    pub async fn shutdown(self) -> Result<()> {
        self.running.shutdown().await
    }
}

impl Deref for TestApp {
    type Target = Running;

    fn deref(&self) -> &Running {
        &self.running
    }
}
