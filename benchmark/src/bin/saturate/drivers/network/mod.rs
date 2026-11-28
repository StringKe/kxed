//! 连接面的超限驱动：App 与客户端在同一进程，客户端只用真实 socket 与公开的 `ConnCtx`/`UdpCtx` API 顶住上限。

mod client;
mod conn_slots;
mod listener;
mod outbound;
mod support;
mod topics;
mod udp;

pub(super) use conn_slots::owned_connections;
pub(super) use listener::listener_connections;
pub(super) use outbound::{destination, process_outbound, Destination};
pub(super) use topics::{topic_memberships, TopicScope};
pub(super) use udp::udp_bindings;
