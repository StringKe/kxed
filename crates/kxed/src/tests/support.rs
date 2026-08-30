static TOPIC_JSON_SERIALIZES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static TOPIC_POSTCARD_SERIALIZES: std::sync::atomic::AtomicUsize =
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
            TOPIC_POSTCARD_SERIALIZES.fetch_add(1, Ordering::Relaxed);
        }
        serializer.serialize_u8(1)
    }
}

impl Event for TopicWireProbe {
    const IDENTITY: &'static str = "kxed::tests::TopicWireProbe";
    const KIND: &'static str = "TopicWireProbe";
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
}

#[derive(Serialize)]
struct BroadcastProbe;

impl Event for BroadcastProbe {
    const IDENTITY: &'static str = "kxed::tests::BroadcastProbe";
    const KIND: &'static str = "BroadcastProbe";
}

#[event]
#[derive(Clone)]
struct JsonExpansionProbe {
    payload: String,
}
