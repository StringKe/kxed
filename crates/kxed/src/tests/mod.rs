use super::*;
// 根模块的 `tokio` 是 facade 包装模块；显式取回 extern crate，`use tokio::..` 与 `#[tokio::test]` 才不与 glob 冲突。
use ::tokio;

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
mod http_abandoned;
mod http_admission;
mod http_connections;
mod http_shutdown;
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
static TOPIC_POSTCARD_SERIALIZES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static TOPIC_WIRE_PROBE_TEST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 手写 `impl Event` 的探针没有 `#[event]` 生成的版本来源，这些探针只验证
/// 编解码与广播路径，用首个版本即可，不随业务事件抬升。
const PROBE_VERSION: u32 = 1;

struct TopicWireProbe;

impl Serialize for TopicWireProbe {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if serializer.is_human_readable() {
            TOPIC_JSON_SERIALIZES.fetch_add(1, Ordering::Relaxed);
        } else {
            TOPIC_POSTCARD_SERIALIZES.fetch_add(1, Ordering::Relaxed);
        }
        serializer.serialize_u8(1)
    }
}

impl Event for TopicWireProbe {
    const IDENTITY: &'static str = "kxed::tests::TopicWireProbe";
    const KIND: &'static str = "TopicWireProbe";
    const VERSION: u32 = PROBE_VERSION;
}

static RETAINED_POSTCARD_BODY: [u8; 60 * 1024] = [7; 60 * 1024];

struct RetainedBudgetProbe;

impl Serialize for RetainedBudgetProbe {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if serializer.is_human_readable() {
            serializer.serialize_u8(1)
        } else {
            serializer.serialize_bytes(&RETAINED_POSTCARD_BODY)
        }
    }
}

impl Event for RetainedBudgetProbe {
    const IDENTITY: &'static str = "kxed::tests::RetainedBudgetProbe";
    const KIND: &'static str = "RetainedBudgetProbe";
    const VERSION: u32 = PROBE_VERSION;
}

#[derive(Serialize)]
struct BroadcastProbe;

impl Event for BroadcastProbe {
    const IDENTITY: &'static str = "kxed::tests::BroadcastProbe";
    const KIND: &'static str = "BroadcastProbe";
    const VERSION: u32 = PROBE_VERSION;
}

#[event]
#[derive(Clone)]
struct JsonExpansionProbe {
    payload: String,
}
