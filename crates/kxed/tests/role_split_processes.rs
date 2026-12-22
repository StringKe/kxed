#![cfg(feature = "testing")]
//! 真实多 OS 进程 `web` / `worker` / `all` 协同、角色切换、跨进程 Outbox/Mesh 排空、无 Fabric Livecell 恢复与多进程防呆端到端测试。

#[cfg(all(
    feature = "domain-events-sql",
    feature = "domain-events-mesh",
    feature = "seaorm-sqlite"
))]
#[path = "role_split_processes/domain_events_mesh.rs"]
mod domain_events_mesh;
#[cfg(feature = "livecell-sdui")]
#[path = "role_split_processes/livecell_failover.rs"]
mod livecell_failover;
#[path = "role_split_processes/support.rs"]
mod support;
#[path = "role_split_processes/tasks_and_cron.rs"]
mod tasks_and_cron;
#[path = "role_split_processes/topology_fail_closed.rs"]
mod topology_fail_closed;
#[cfg(feature = "livecell-sdui")]
#[path = "role_split_processes/two_web_two_worker/mod.rs"]
mod two_web_two_worker;
