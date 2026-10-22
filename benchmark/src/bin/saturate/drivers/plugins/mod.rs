mod auth;
mod body_budget;
mod cache;
mod db;
mod head;
mod http;
mod proxy;
mod redis;
mod security;
mod session;
mod tasks;

pub(super) use auth::password;
pub(super) use body_budget::in_flight_body;
pub(super) use cache::local_cache;
pub(super) use db::seaorm_pool;
pub(super) use head::request_heads;
pub(super) use redis::command_buffer;
pub(super) use security::request_limits;
pub(super) use session::memory_store;
pub(super) use tasks::{blocking_queue, managed_tasks};

use kxed::config::{ConfigLoader, ConfigRepository};
use kxed::serde_json::Value;

fn loader(overrides: &[(&str, Value)]) -> Result<ConfigLoader, String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader
            .with_override(path, value)
            .map_err(|error| error.to_string())?;
    }
    Ok(loader)
}

fn repository(overrides: &[(&str, Value)]) -> Result<ConfigRepository, String> {
    loader(overrides)?.load().map_err(|error| error.to_string())
}

/// 进程内完整 App 只需要 HTTP；其余监听端口改成临时端口，避免与本机其他进程冲突。
fn config(overrides: &[(&str, Value)]) -> Result<ConfigLoader, String> {
    let mut all: Vec<(&str, Value)> = [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ]
    .into_iter()
    .map(|path| (path, Value::from("127.0.0.1:0")))
    .collect();
    all.extend(overrides.iter().cloned());
    loader(&all)
}
