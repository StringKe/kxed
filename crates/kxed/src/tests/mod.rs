use super::*;
// 根模块的 `tokio` 是 facade 包装模块；显式取回 extern crate，`use tokio::..` 与 `#[tokio::test]` 才不与 glob 冲突。
use ::tokio;

use crate::connection::{ConnInner, ConnectionWire, create_connection};
use crate::limits::*;
use crate::mailbox::DispatchError;
use crate::mailbox::{AppMailbox, dispatch_error_from_ask};
use crate::outbound::datagram::DatagramSender;
use crate::outbound::{CONNECTION_OUTBOUND_BYTE_CAPACITY, PROCESS_OUTBOUND_BYTE_CAPACITY};
use crate::plugin::{Plugin, PluginError, PluginManager};
use crate::protocol::Router;
use crate::protocol::http::serve as http_serve;
use crate::protocol::{mount_ws_routes, new_connection, new_ws_connection, track_http_requests};
use crate::server::RuntimeConfig;
use crate::server::{
    APP_SLOT, ConnectionProtocol, ConnectionReject, FabricKernel, FabricState,
    HTTP_OPERATIONS_CAPACITY, HttpTimeouts, Runtime, RuntimeOwner, RuntimeTask, TrackedChildTask,
    TransportLimits, boot_runtime, boot_runtime_with,
};
use crate::topic::{TOPIC_COPY_PROBE, TOPIC_COPY_PROBE_COPIES, TOPICS_PER_CONNECTION_CAPACITY};
use crate::topic::{
    UTF8_PROBE_CODEC, UTF8_PROBE_VALIDATIONS, broadcast_with_runtime, event_frame,
    event_json_bytes, event_websocket_text, fanout_local, websocket_event_frame,
};
use bytes::Bytes;
use kxed_core::http::Router as AxumRouter;
use kxed_core::http::StatusCode;
use kxed_core::{ConfigLoader, ConfigRepository, GuardName, Identity, RequestContext};
use kxed_runtime::event::{Event, EventJsonError, event_json_result};
use kxed_runtime::fabric::{
    AskError, Dest, Envelope, FabricHandle, FabricSettings as InternalFabricConfig, KIND_BROADCAST,
    KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, MailboxHandler,
    ProcessCapabilities, TopicId,
};
use kxed_runtime::fabric::{Reject, Uid};
use kxed_runtime::presence::{CONNECTION_OUTBOUND_CAPACITY, ClientFrame};
use kxed_runtime::task::{NormalTask, TaskCtx, TaskService, TaskSettings, TaskSubmitError};
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod config;
mod connections;
mod deploy_window;
mod dispatch;
mod durable_event;
mod events;
mod fanout_budget;
mod http;
mod kernel;
mod limits;
mod mailbox;
mod runtime;
mod shutdown_budget;
#[cfg(unix)]
mod shutdown_signal;
mod shutdown_surfaces;
mod support;
mod topic_limits;
mod udp_bindings;

use support::{
    BroadcastProbe, JsonExpansionProbe, RetainedBudgetProbe, TOPIC_BINARY_SERIALIZES,
    TOPIC_JSON_SERIALIZES, TOPIC_WIRE_PROBE_TEST, TopicWireProbe,
};
