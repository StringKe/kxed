// `tests/support/` 仍被 `tests/{claim,claim_notify,directory,drain_hosting,notify,lease,placement,actor_teardown}.rs`
// 等独立测试二进制引用，不能随这批合并移动，这里用 `#[path]` 指回原位置。
#[path = "../support/mod.rs"]
mod support;

mod audit_actor;
mod drain;
mod idle_timeout;
mod local;
mod owner_outcomes;
mod ownership;
mod panic_boundary;
mod service_drop;
mod tick_control;
mod wire;
