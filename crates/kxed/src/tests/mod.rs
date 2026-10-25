use super::*;
// 根模块的 `tokio` 是 facade 包装模块；显式取回 extern crate，`use tokio::..` 与 `#[tokio::test]` 才不与 glob 冲突。
use ::tokio;

use crate::connection::{create_connection, ConnInner, ConnectionWire};
use crate::events::{
    broadcast_with_runtime, event_frame, event_json_bytes, event_websocket_text, fanout_local,
    websocket_event_frame, UTF8_PROBE_CODEC, UTF8_PROBE_VALIDATIONS,
};
use crate::limits::*;
use crate::mailbox::DispatchError;
use crate::mailbox::{dispatch_error_from_ask, AppMailbox};
use crate::outbound::datagram::DatagramSender;
use crate::outbound::{CONNECTION_OUTBOUND_BYTE_CAPACITY, PROCESS_OUTBOUND_BYTE_CAPACITY};
use crate::plugin::{Plugin, PluginError, PluginManager};
use crate::protocol::http::serve as http_serve;
use crate::protocol::Router;
use crate::protocol::{mount_ws_routes, new_connection, new_ws_connection, track_http_requests};
use crate::runtime::RuntimeConfig;
use crate::runtime::{
    boot_runtime, boot_runtime_with, ConnectionProtocol, ConnectionReject, FabricKernel,
    FabricState, HttpTimeouts, Runtime, RuntimeOwner, RuntimeTask, TrackedChildTask,
    TransportLimits, APP_SLOT, HTTP_OPERATIONS_CAPACITY,
};
use crate::topic::{TOPICS_PER_CONNECTION_CAPACITY, TOPIC_COPY_PROBE, TOPIC_COPY_PROBE_COPIES};
use axum::http::StatusCode;
use axum::Router as AxumRouter;
use bytes::Bytes;
use kxed_core::{ConfigLoader, ConfigRepository, GuardName, Identity, RequestContext};
use kxed_event::{event_json_result, Event, EventJsonError};
use kxed_fabric::{
    AskError, Dest, Envelope, FabricHandle, FabricSettings as InternalFabricConfig, MailboxHandler,
    ProcessCapabilities, TopicId, KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT,
    KIND_CONNECTION_PUSH,
};
use kxed_fabric::{Reject, Uid};
use kxed_presence::{ClientFrame, CONNECTION_OUTBOUND_CAPACITY};
use kxed_task::{NormalTask, TaskCtx, TaskService, TaskSettings, TaskSubmitError};
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod config;
mod config_http;
mod config_http_extras;
mod config_http_protocols;
mod config_livecell;
mod config_residents;
mod config_task_storage;
mod config_telemetry;
mod config_transport;
mod connections;
mod deploy_window;
mod dispatch;
mod dispatch_drop_panic;
mod dispatch_parity;
mod dispatch_upgrade;
mod events;
mod fanout_budget;
mod http_access_log;
mod http_admission;
mod http_connections;
#[cfg(feature = "inspect")]
mod http_inspect;
mod http_request_abandon;
mod http_request_log;
mod http_shutdown;
mod http_shutdown_after_response;
mod http_shutdown_upgrade;
mod http_trace;
mod kernel;
mod limits;
mod mailbox;
mod runtime;
mod topic_limits;
mod udp_bindings;

static TOPIC_JSON_SERIALIZES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static TOPIC_BINARY_SERIALIZES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static TOPIC_WIRE_PROBE_TEST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct TopicWireProbe;

impl Serialize for TopicWireProbe {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if serializer.is_human_readable() {
            TOPIC_JSON_SERIALIZES.fetch_add(1, Ordering::Relaxed);
        } else {
            TOPIC_BINARY_SERIALIZES.fetch_add(1, Ordering::Relaxed);
        }
        serializer.serialize_u8(1)
    }
}

impl Event for TopicWireProbe {
    const NAME: &'static str = "TopicWireProbe";
}

static RETAINED_BINARY_BODY: [u8; 60 * 1024] = [7; 60 * 1024];

struct RetainedBudgetProbe;

impl Serialize for RetainedBudgetProbe {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if serializer.is_human_readable() {
            serializer.serialize_u8(1)
        } else {
            serializer.serialize_bytes(&RETAINED_BINARY_BODY)
        }
    }
}

impl Event for RetainedBudgetProbe {
    const NAME: &'static str = "RetainedBudgetProbe";
}

#[derive(Serialize)]
struct BroadcastProbe;

impl Event for BroadcastProbe {
    const NAME: &'static str = "BroadcastProbe";
}

#[event]
#[derive(Clone)]
struct JsonExpansionProbe {
    payload: String,
}
