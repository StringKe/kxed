//! 请求调试记录：tracing Layer 把最近的业务请求摘要（路由、方法、状态码、耗时、`x-request-id`、该请求内的 SQL 语句形状与耗时、WARN 以上日志）存进进程内环形缓冲，`InspectPlugin` 在运维端口提供 `GET /inspect/requests`。合同见 README。

mod config;
mod http;
mod layer;
mod mcp;
mod panels;
mod plugin;
mod shape;
mod store;
pub(crate) use crate::sync;

pub use config::{InspectConfig, MAX_ENTRIES};
pub use layer::layer;
pub use panels::{InspectedPanelPayload, InspectedPanelTrace, InspectedPanels};
pub use plugin::InspectPlugin;
pub use store::{InspectedLog, InspectedRequest, InspectedRequests, InspectedStatement};
