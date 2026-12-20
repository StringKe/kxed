use super::*;
// 根模块的 `tokio` 是 facade 包装模块；显式取回 extern crate，`use tokio::..` 与 `#[tokio::test]` 才不与 glob 冲突。
use ::tokio;

use crate::connection::{create_connection, ConnInner, ConnectionWire};
use crate::limits::*;
use crate::mailbox::DispatchError;
use crate::mailbox::{dispatch_error_from_ask, AppMailbox};
use crate::outbound::datagram::DatagramSender;
use crate::outbound::{CONNECTION_OUTBOUND_BYTE_CAPACITY, PROCESS_OUTBOUND_BYTE_CAPACITY};
use crate::plugin::{Plugin, PluginError, PluginManager};
use crate::protocol::http::serve as http_serve;
use crate::protocol::Router;
use crate::protocol::{mount_ws_routes, new_connection, new_ws_connection, track_http_requests};
use crate::server::RuntimeConfig;
use crate::server::{
    boot_runtime, boot_runtime_with, ConnectionProtocol, ConnectionReject, FabricKernel,
    FabricState, HttpTimeouts, Runtime, RuntimeOwner, RuntimeTask, TrackedChildTask,
    TransportLimits, APP_SLOT, HTTP_OPERATIONS_CAPACITY,
};
use crate::topic::{
    broadcast_with_runtime, event_frame, event_json_bytes, event_websocket_text, fanout_local,
    websocket_event_frame, UTF8_PROBE_CODEC, UTF8_PROBE_VALIDATIONS,
};
use crate::topic::{TOPICS_PER_CONNECTION_CAPACITY, TOPIC_COPY_PROBE, TOPIC_COPY_PROBE_COPIES};
use axum::http::StatusCode;
use axum::Router as AxumRouter;
use bytes::Bytes;
use kxed_core::{ConfigLoader, ConfigRepository, GuardName, Identity, RequestContext};
use kxed_runtime::event::{event_json_result, Event, EventJsonError};
use kxed_runtime::fabric::{
    AskError, Dest, Envelope, FabricHandle, FabricSettings as InternalFabricConfig, MailboxHandler,
    ProcessCapabilities, TopicId, KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT,
    KIND_CONNECTION_PUSH,
};
use kxed_runtime::fabric::{Reject, Uid};
use kxed_runtime::presence::{ClientFrame, CONNECTION_OUTBOUND_CAPACITY};
use kxed_runtime::task::{NormalTask, TaskCtx, TaskService, TaskSettings, TaskSubmitError};
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
    BroadcastProbe, JsonExpansionProbe, RetainedBudgetProbe, TopicWireProbe,
    TOPIC_BINARY_SERIALIZES, TOPIC_JSON_SERIALIZES, TOPIC_WIRE_PROBE_TEST,
};
