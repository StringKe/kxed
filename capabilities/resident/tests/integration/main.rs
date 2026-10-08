// `tests/support/` 也被 `tests/*.rs` 顶层测试二进制引用，这里用 `#[path]` 指回原位置。那些文件各自
// `inventory::submit!` 声明，而本二进制的模块要求进程内 inventory 为空，所以不能并进来。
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
