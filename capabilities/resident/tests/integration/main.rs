// `tests/support/` 同时被 `tests/*.rs` 顶层测试二进制复用，此处通过 `#[path]` 挂载；本二进制要求进程内 `inventory` 为空，不能与提交了注册项的顶层测试合并。
#[path = "../support/mod.rs"]
mod support;

mod audit_actor;
mod deactivate_queue;
mod drain;
mod error_http;
mod idle_timeout;
mod local;
mod owner_outcomes;
mod ownership;
mod panic_boundary;
mod service_drop;
mod tick_control;
mod wire;
mod wire_golden;
