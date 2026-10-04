use events::{event, on};

struct Counted(u8);

impl events::__serde::Serialize for Counted {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: events::__serde::Serializer,
    {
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
    let encoded = events::EncodedEvent::encode(&DirectEvent { value: Counted(7) }).unwrap();
    assert!(encoded.websocket_json().is_ok());
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
