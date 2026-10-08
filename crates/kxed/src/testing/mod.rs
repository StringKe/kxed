//! 测试支持：plugin 级的 `PluginHarness`，以及在临时端口上启动整个应用、自带 HTTP、WebSocket 与
//! 业务 TCP 客户端的 `TestApp`。

pub use kxed_core::testing::*;
pub use reqwest;

#[cfg(unix)]
mod cluster;
#[cfg(unix)]
mod freeze;
mod http;
mod socket;
mod ws;

#[cfg(unix)]
pub use cluster::{TestCluster, TestClusterBuilder};
pub use socket::{TestTcp, TestUdp};
pub use ws::{TestWs, TestWsError};

use crate::{App, Result, Running, RuntimeConfig};
use std::ops::Deref;

/// 在 loopback 临时端口上启动完整的 [`App`]，测试通过 `get`、`post`、`ws`、`tcp` 访问，结束时显式 `shutdown`。
/// 同一进程同一时刻只运行一个 App：`App::start` 由进程级的槽串行化，并行测试排队到前一个停机或被丢弃；
/// 需要多个进程协作的场景用独立进程。
pub struct TestApp {
    running: Running,
    client: reqwest::Client,
}

impl TestApp {
    /// 没有调用 `App::runtime_config` 时使用 [`RuntimeConfig::ephemeral`]：Fabric、HTTP、TCP、UDP
    /// 都绑定 `127.0.0.1:0`，Task 存储为内存 SQLite。
    pub async fn start(app: App) -> Result<Self> {
        let app = if app.runtime_config.is_some() {
            app
        } else {
            app.runtime_config(RuntimeConfig::ephemeral()?)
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
