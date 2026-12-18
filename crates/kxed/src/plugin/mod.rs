/// plugin 贡献给 `routes`（经 [`Plugin::routes`]）与 `stat --remote` 的数据；命令本身写 `#[derive(Command)]` 加 `#[command(owners = [P])]`。
pub use kxed_core::command::{RouteInfo, RouteKind, StatSections};
pub use kxed_core::plugin::*;
pub use kxed_core::{
    ExtraHttpListeners, HttpListenerBindPolicy, HttpListenerService, ManagementRoutes,
    RegisteredHttpListener,
};
