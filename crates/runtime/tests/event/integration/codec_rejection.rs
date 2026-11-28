use kxed_core::plugin::PluginManager;
use kxed_runtime::event::{
    event, AppCtxEventFanout, EncodedEvent, EventJsonError, EventPlugin, Reject,
};
use kxed_runtime::fabric::{CountingHandler, FabricHandle};

fn reject_encoding<S: serde::Serializer>(_: &u8, _: S) -> Result<S::Ok, S::Error> {
    Err(serde::ser::Error::custom(
        "the business value cannot be encoded",
    ))
}

#[event]
struct InvalidEvent {
    #[serde(serialize_with = "reject_encoding")]
    value: u8,
}

#[test]
fn encoded_event_distinguishes_codec_rejection_from_capacity() {
    let result = EncodedEvent::encode(&InvalidEvent { value: 1 });
    assert!(matches!(result, Err(Reject::Encode)), "observed {result:?}");
    assert_eq!(
        kxed_runtime::event::payload_bytes(&vec![0_u8; kxed_runtime::fabric::MAX_PAYLOAD + 1]),
        Err(Reject::TooLarge)
    );
    let json = kxed_runtime::event::event_json_result("invalid", &InvalidEvent { value: 1 });
    assert_eq!(json, Err(EventJsonError::Encode));
    assert_eq!(EventJsonError::Encode.reject(), Reject::Encode);
}

#[tokio::test]
async fn server_event_reports_an_invalid_business_value_as_a_codec_rejection() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let result = kxed_core::AppCtx::new(manager.app_state()).emit_fanout(InvalidEvent { value: 2 });
    let cleanup = manager.shutdown().await;
    fabric.shutdown().await;
    cleanup.unwrap();
    assert_eq!(result, Err(Reject::Encode));
}
