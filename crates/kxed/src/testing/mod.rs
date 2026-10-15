//! 测试支持：plugin 级的 `PluginHarness`，以及在临时端口上启动整个应用、自带 HTTP、WebSocket 与
//! 业务 TCP 客户端的 `TestApp`。

pub use kxed_core::testing::*;
pub use reqwest;

#[cfg(feature = "auth")]
mod auth;
mod client;
#[cfg(test)]
mod clock_tests;
#[cfg(unix)]
mod cluster;
mod command;
#[cfg(test)]
mod drain_tests;
mod events;
#[cfg(unix)]
mod freeze;
#[cfg(all(test, unix))]
mod freeze_tests;
mod http;
mod record;
#[cfg(test)]
mod record_tests;
mod response;
mod socket;
mod tasks;
#[cfg(test)]
mod tasks_tests;
mod ws;

pub use client::{TestClient, TestRequest};
#[cfg(unix)]
pub use cluster::{TestCluster, TestClusterBuilder};
pub use command::CommandOutcome;
pub use response::TestResponse;
pub use socket::{TestTcp, TestUdp};
pub use tasks::Submission;
pub use ws::{TestWs, TestWsError};

pub(crate) use record::{record_broadcast, record_push};

use crate::app::Running;
use crate::runtime::RuntimeConfig;
use crate::{App, Result};
use kxed_core::ConfigLoader;
use std::ops::Deref;

/// `TestApp::start` 缺省使用的测试配置：Fabric、HTTP、TCP、UDP 绑 `127.0.0.1:0`，不读配置文件与环境变量；Task 存储只把都没写时的缺省文件换成内存 SQLite。
/// 应用有 Task 声明或 durable 订阅者、`database.url` 指向文件或服务器库时，只写 `database.url` 就沿用业务库，`.within` 可用；`sqlite::memory:` 不沿用。
/// 测试要覆盖某个键时在它上面接 `with_override`，再交给 `App::config`。
pub fn config() -> ConfigLoader {
    ephemeral(ConfigLoader::testing())
}

/// 在任意 loader 上叠加 [`config()`] 的回环绑定与 Task 存储缺省值，读配置目录的测试用它保留目录里的键。
pub fn ephemeral(loader: ConfigLoader) -> ConfigLoader {
    RuntimeConfig::ephemeral_on(loader).expect("the built-in test overrides are valid")
}

/// 在 loopback 临时端口上启动完整的 [`App`]，测试通过 `get`、`post`、`ws`、`tcp` 访问，结束时显式 `shutdown`。
/// 同一进程同一时刻只运行一个 App：`App::start` 由进程级的槽串行化，并行测试排队到前一个停机或被丢弃；
/// 需要多个进程协作的场景用独立进程。
pub struct TestApp {
    // 先于 `running` 卸下：`running` 释放进程槽后，下一个 TestApp 装上的记录器与时钟不能被这里清掉。
    record: record::Record,
    clock: TestClock,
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
        let running = app.start().await?;
        Ok(Self {
            record: record::Record::install(),
            clock: TestClock::new(),
            running,
            client,
        })
    }

    /// 应用读到的时间：`app.clock().travel(..)`、`freeze()` 让签名、认证记录与身份的过期以及进程内限流按前移后的时间判断，
    /// `shutdown` 时回到系统时钟。Task 存储按自己的时钟判断到期，延迟提交不会因前移而提前执行。
    pub fn clock(&self) -> &TestClock {
        &self.clock
    }

    /// `start` 返回之后本进程经 `ctx.emit(..)` 发布成功的 `E`，按发布顺序；被拒的发布不在内。
    /// 带 `.within(..)` 的发布在事务提交、本进程执行提交后派发之后才出现；回滚的与关掉 `tasks.execution.enabled` 时都不出现。
    pub fn emitted<E: kxed_event::Event + serde::de::DeserializeOwned>(&self) -> Vec<E> {
        self.record.emitted::<E>()
    }

    /// `start` 返回之后本进程经 `ctx.broadcast(topic, ..)` 投出的 `E`，按投递顺序；没有连接加入 topic 时照常记录，被拒的不在内。
    pub fn broadcasts<E: kxed_event::Event + serde::de::DeserializeOwned>(
        &self,
        topic: &str,
    ) -> Vec<E> {
        self.record.broadcasts::<E>(topic)
    }

    /// `start` 返回之后本进程经 `ctx.push(uid, ..)` 推给这个 uid 的 `E`，按推送顺序；对方离线（`Ok(false)`）也记录，被拒的不在内。
    pub fn pushes<E: kxed_event::Event + serde::de::DeserializeOwned>(
        &self,
        uid: impl Into<kxed_fabric::Uid>,
    ) -> Vec<E> {
        self.record.pushes::<E>(uid.into())
    }

    /// 等到 `done` 返回 true，上限 `EVENT_LIMIT`，超时 panic 并写出 `what`；`.within(..)` 的记录在提交与领取之后才出现，断言前用它等。
    pub async fn wait_until(&self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let waited = tokio::time::timeout(EVENT_LIMIT, async {
            while !done(self) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        });
        waited
            .await
            .unwrap_or_else(|_| panic!("{what} did not happen within EVENT_LIMIT"));
    }

    pub async fn shutdown(self) -> Result<()> {
        drop(self.record);
        drop(self.clock);
        self.running.shutdown().await
    }
}

impl Deref for TestApp {
    type Target = Running;

    fn deref(&self) -> &Running {
        &self.running
    }
}
