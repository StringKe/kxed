use events::event::{self as ev, event, on};

struct Counted(u8);

impl ev::__serde::Serialize for Counted {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: ev::__serde::Serializer,
    {
        serializer.serialize_u8(self.0)
    }
}

impl<'de> ev::__serde::Deserialize<'de> for Counted {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: ev::__serde::Deserializer<'de>,
    {
        <u8 as ev::__serde::Deserialize>::deserialize(deserializer).map(Self)
    }
}

#[event]
struct DirectEvent {
    value: Counted,
}

#[on(DirectEvent)]
async fn consume(_event: DirectEvent) {}

fn main() {
    let identity = <DirectEvent as ev::Event>::NAME;
    assert!(
        ev::__inventory::iter::<ev::EventCodecRegistration>
            .into_iter()
            .any(|registration| registration.name == identity)
    );
    assert!(
        ev::__inventory::iter::<ev::EventOn>
            .into_iter()
            .any(|registration| registration.event == identity)
    );
    assert!(
        ev::__inventory::iter::<ev::__WireShape>
            .into_iter()
            .any(|shape| shape.surface == ev::__WireSurface::Event
                && shape.identity == identity
                && shape.shape == DirectEvent::__KXED_EVENT_SHAPE)
    );
    let encoded = ev::EncodedEvent::encode(&DirectEvent { value: Counted(7) }).unwrap();
    assert!(encoded.websocket_json().is_ok());
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
