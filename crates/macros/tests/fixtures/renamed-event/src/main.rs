use events::{event, on};
use std::sync::atomic::{AtomicU64, Ordering};

static SERIALIZE_CALLS: AtomicU64 = AtomicU64::new(0);

struct Counted(u8);

impl events::__serde::Serialize for Counted {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: events::__serde::Serializer,
    {
        SERIALIZE_CALLS.fetch_add(1, Ordering::Relaxed);
        serializer.serialize_u8(self.0)
    }
}

impl<'de> events::__serde::Deserialize<'de> for Counted {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: events::__serde::Deserializer<'de>,
    {
        <u8 as events::__serde::Deserialize>::deserialize(deserializer).map(Self)
    }
}

#[event]
struct DirectEvent {
    value: Counted,
}

#[on(DirectEvent)]
async fn consume(_event: DirectEvent) {}

fn main() {
    let identity = <DirectEvent as events::Event>::IDENTITY;
    assert!(events::__inventory::iter::<events::EventCodecReg>
        .into_iter()
        .any(|registration| registration.identity == identity));
    assert!(events::__inventory::iter::<events::EventOn>
        .into_iter()
        .any(|registration| registration.identity == identity));
    assert!(events::__inventory::iter::<events::__WireShape>
        .into_iter()
        .any(|shape| shape.surface == events::__WireSurface::Event
            && shape.identity == identity
            && shape.shape == DirectEvent::__KXED_EVENT_SHAPE));
    assert_eq!(
        DirectEvent { value: Counted(7) }.emit(),
        Err(events::Reject::Closed)
    );
    assert_eq!(SERIALIZE_CALLS.load(Ordering::Relaxed), 0);
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
