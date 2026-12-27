//! `database.connections.<name>` 的具名连接池：随 `SeaOrmPlugin` 建池、启动前检查与停机关池，handler 经 `ctx.db_of(name)` 取用。

use crate::seaorm::plugin::{close_connection, close_connection_for_shutdown};
use crate::seaorm::pool::health::{ProbeError, check};
use crate::seaorm::pool::memory::{self, Keepalive};
use crate::seaorm::{DatabaseConfig, ErrorCause};
use kxed_core::AppErr;
use kxed_core::plugin::{PluginError, PluginResult};
use sea_orm::{DatabaseConnection, DbErr};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tokio::time::timeout;

/// `ctx.db_of(name)` 的名字不在 `database.connections` 里：500，名字拼错是部署或代码错误，不是客户端的。
pub const DATABASE_CONNECTION_MISSING: &str = "database_connection_missing";

/// 已建好的具名连接池，没有配置具名连接时为空；经 `ctx.db_of(name)` 或 `ctx.db_connections()` 读取。
pub struct NamedConnections {
    pools: BTreeMap<String, Arc<DatabaseConnection>>,
    process_local: BTreeSet<String>,
}

impl NamedConnections {
    pub fn get(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr> {
        self.pools.get(name).cloned().ok_or_else(|| {
            AppErr::wiring(format!(
                "database connection `{name}` is not configured under database.connections"
            ))
            .with_code(DATABASE_CONNECTION_MISSING)
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.pools.keys().map(String::as_str)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.pools.contains_key(name)
    }

    /// SQLite 内存库只在本进程内，命令进程连到的是它自己的空库。
    pub fn is_process_local(&self, name: &str) -> bool {
        self.process_local.contains(name)
    }
}

struct Pool {
    name: String,
    connection: DatabaseConnection,
    writable: bool,
    keepalive: Option<Keepalive>,
}

/// plugin 持有的具名连接池；每建好一个就登记，`start` 中途失败或被取消时回滚与 shutdown 都能关掉它。
#[derive(Default)]
pub(crate) struct Named {
    pools: Vec<Pool>,
}

impl Named {
    pub(crate) async fn open(
        &mut self,
        config: &DatabaseConfig,
        deadline: Instant,
    ) -> PluginResult {
        for name in config.connections.keys() {
            let Some(named) = config.connection(name) else {
                continue;
            };
            let left = deadline.saturating_duration_since(Instant::now());
            let connection = match timeout(left, named.connect()).await {
                Ok(Ok(connection)) => connection,
                Ok(Err(error)) => {
                    warn(name, "named database connection failed", &error);
                    return Err(failed(name, "connection failed"));
                }
                Err(_) => {
                    tracing::warn!(
                        connection = name.as_str(),
                        reason = "timeout",
                        "named database startup timed out"
                    );
                    return Err(failed(name, "startup timed out"));
                }
            };
            self.pools.push(Pool {
                name: name.clone(),
                connection,
                writable: named.require_writable,
                keepalive: None,
            });
            let pool = self.pools.last_mut().expect("the pool was just registered");
            if memory::connection_locality_async(&pool.connection)
                .await
                .is_process_local()
            {
                let left = deadline.saturating_duration_since(Instant::now());
                pool.keepalive = Some(memory::hold(&pool.connection, left).await?);
            }
        }
        Ok(())
    }

    pub(crate) fn state(&self) -> NamedConnections {
        let pools = self.pools.iter();
        let local = self.pools.iter().filter(|pool| pool.keepalive.is_some());
        NamedConnections {
            pools: pools
                .map(|pool| (pool.name.clone(), Arc::new(pool.connection.clone())))
                .collect(),
            process_local: local.map(|pool| pool.name.clone()).collect(),
        }
    }

    /// 迁移与 seeder 持有的具名连接，与 `ctx.db_of` 取到的是同一个池。
    pub(crate) fn shared(&self, name: &str) -> Result<Arc<DatabaseConnection>, PluginError> {
        let pool = self.pools.iter().find(|pool| pool.name == name);
        pool.map(|pool| Arc::new(pool.connection.clone()))
            .ok_or_else(|| failed(name, "is not open"))
    }

    /// ready 之前每个具名连接都要应答一次：配错的库在启动时暴露，不留到第一个请求。
    pub(crate) async fn ready(&self, limit: Duration) -> PluginResult {
        for pool in &self.pools {
            let result = timeout(limit, check(&pool.connection, pool.writable)).await;
            if let Err(error) = result.unwrap_or(Err(ProbeError::TimedOut)) {
                log(
                    &pool.name,
                    &error,
                    "named database health check failed before ready",
                );
                return Err(failed(&pool.name, "health check failed"));
            }
        }
        Ok(())
    }

    pub(crate) fn watch(&self) -> Watch {
        let pools = self.pools.iter();
        Watch(
            pools
                .map(|pool| {
                    (
                        pool.name.clone(),
                        pool.connection.clone(),
                        pool.writable,
                        false,
                    )
                })
                .collect(),
        )
    }

    /// 逐个关池，全部关完再报第一个失败；保活连接在池关闭之后才释放。
    pub(crate) async fn close(&mut self, left: impl Fn() -> Duration) -> PluginResult {
        self.close_with(left, false).await
    }

    pub(crate) async fn close_for_shutdown(&mut self, left: impl Fn() -> Duration) -> PluginResult {
        self.close_with(left, true).await
    }

    async fn close_with(
        &mut self,
        left: impl Fn() -> Duration,
        allow_timeout: bool,
    ) -> PluginResult {
        let mut first = Ok(());
        for pool in self.pools.drain(..) {
            let closed = if allow_timeout {
                close_connection_for_shutdown(&pool.connection, "named", left()).await
            } else {
                close_connection(&pool.connection, "named", left()).await
            };
            if first.is_ok() {
                first = closed;
            }
            drop(pool);
        }
        first
    }
}

/// 周期探测具名连接。具名连接不参与 readiness：报表库这类从属库不可用时摘掉全部实例会让主业务一起停摆，所以只写日志。
pub(crate) struct Watch(Vec<(String, DatabaseConnection, bool, bool)>);

impl Watch {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) async fn probe(&mut self, limit: Duration) {
        self.probe_with(limit, |connection, writable| {
            Box::pin(async move { check(&connection, writable).await })
        })
        .await;
    }

    pub(crate) async fn probe_with<F>(&mut self, limit: Duration, mut run: F)
    where
        F: FnMut(
            DatabaseConnection,
            bool,
        ) -> Pin<Box<dyn Future<Output = Result<(), ProbeError>> + Send>>,
    {
        if self.0.is_empty() {
            return;
        }
        let mut tasks = JoinSet::new();
        for (index, (_, connection, writable, _)) in self.0.iter().enumerate() {
            let fut = run(connection.clone(), *writable);
            tasks.spawn(async move { (index, timeout(limit, fut).await) });
        }
        while let Some(joined) = tasks.join_next().await {
            let Ok((index, result)) = joined else {
                continue;
            };
            let (name, _, _, failing) = &mut self.0[index];
            match (result.unwrap_or(Err(ProbeError::TimedOut)), *failing) {
                (Ok(()), true) => {
                    tracing::info!(
                        connection = name.as_str(),
                        "named database health check recovered"
                    );
                    *failing = false;
                }
                (Err(error), false) => {
                    log(name, &error, "named database health check failed");
                    *failing = true;
                }
                _ => {}
            }
        }
    }
}

fn failed(name: &str, what: &str) -> PluginError {
    PluginError::message(format!("named database `{name}` {what}"))
}

fn warn(name: &str, message: &'static str, error: &DbErr) {
    let cause = ErrorCause::of(error);
    let (kind, code, detail) = (cause.kind, cause.code.as_deref(), cause.detail.as_deref());
    tracing::warn!(connection = name, kind, code, detail, "{message}");
}

fn log(name: &str, error: &ProbeError, message: &'static str) {
    match error {
        ProbeError::TimedOut => tracing::warn!(connection = name, reason = "timeout", "{message}"),
        ProbeError::Failed(error) => warn(name, message, error),
        ProbeError::ReadOnly => {
            tracing::warn!(connection = name, reason = "read_only", "{message}")
        }
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
#[path = "named_tests.rs"]
mod named_tests;
