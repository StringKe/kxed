//! 页面调试条与全框架 trace 采集插件：`DebugBarPlugin` 聚合各插件通过 `kxed_core::debug_trace` 自报的面板，
//! 经 `DebugGateLayer`、独立只读端点与 Shadow DOM 前端按需呈现首屏及后续交互诊断。

mod access;
mod config;
mod gate;
mod http;
pub(crate) mod i18n;
mod layer;
mod panels;
mod plugin;
mod store;

#[cfg(test)]
mod tests;

pub use access::{DEBUG_ACTION, DEBUG_COOKIE, DEBUG_HEADER, DebugAccessCheck};
pub use config::{DebugBarActivation, DebugBarConfig, MAX_TRACES};
pub use layer::layer;
pub use plugin::DebugBarPlugin;
pub use store::{DebugPanelPayload, DebugStore, DebugTraceRecord, DebugTraceSummary};
