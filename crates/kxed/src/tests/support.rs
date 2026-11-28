use super::*;

pub(super) static TOPIC_JSON_SERIALIZES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
pub(super) static TOPIC_BINARY_SERIALIZES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
pub(super) static TOPIC_WIRE_PROBE_TEST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) struct TopicWireProbe;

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

pub(super) struct RetainedBudgetProbe;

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
pub(super) struct BroadcastProbe;

impl Event for BroadcastProbe {
    const NAME: &'static str = "BroadcastProbe";
}

#[event]
#[derive(Clone)]
pub(super) struct JsonExpansionProbe {
    pub(super) payload: String,
}
