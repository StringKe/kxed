use super::*;

fn json(_bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    Ok(Bytes::new())
}

fn call(_bytes: Bytes, _ctx: AppCtx) -> OnFut {
    Box::pin(async { EventOnOutcome::Handled })
}

fn codec(identity: &'static str, kind: &'static str, version: u32) -> EventCodecReg {
    EventCodecReg {
        identity,
        source: identity,
        kind,
        version,
        codec: __event_codec(identity),
        json,
    }
}

fn message(result: PluginResult) -> String {
    result.expect_err("validation must fail").to_string()
}

#[test]
fn validation_rejects_duplicate_declarations_and_unknown_handlers() {
    let codec = codec("crate::Known", "Known", 2);
    let unknown = EventOn {
        identity: "crate::Unknown",
        version: 2,
        delivery: OnDelivery::EachProcess,
        call,
    };
    let stale = EventOn {
        identity: "crate::Known",
        version: 1,
        delivery: OnDelivery::EachProcess,
        call,
    };
    assert!(validate_inventory(
        [("crate::Known", 2), ("crate::Known", 2)].into_iter(),
        [&codec].into_iter(),
        [].into_iter(),
    )
    .is_err());
    assert!(validate_inventory(
        [("crate::Known", 2)].into_iter(),
        [&codec].into_iter(),
        [&unknown].into_iter(),
    )
    .is_err());
    assert!(validate_inventory(
        [("crate::Known", 2)].into_iter(),
        [&codec].into_iter(),
        [&stale].into_iter(),
    )
    .is_err());
    assert!(validate_inventory(
        [("crate::Known", 1)].into_iter(),
        [&codec].into_iter(),
        [].into_iter(),
    )
    .is_err());
    assert!(validate_inventory(
        [("crate::Known", 2)].into_iter(),
        [&codec].into_iter(),
        [&EventOn {
            identity: "crate::Known",
            version: 2,
            delivery: OnDelivery::Once,
            call,
        }]
        .into_iter(),
    )
    .is_ok());
}

#[test]
fn validation_rejects_a_kind_shared_by_two_identities() {
    let first = codec("billing::Notice", "Notice", 1);
    let second = codec("chat::Notice", "Notice", 1);
    let error = message(validate_inventory(
        std::iter::empty(),
        [&first, &second].into_iter(),
        std::iter::empty(),
    ));
    assert!(error.contains("billing::Notice"), "{error}");
    assert!(error.contains("chat::Notice"), "{error}");
    assert!(error.contains("name = "), "{error}");

    let renamed = codec("chat::Notice", "chat.notice", 1);
    assert!(validate_inventory(
        std::iter::empty(),
        [&first, &renamed].into_iter(),
        std::iter::empty(),
    )
    .is_ok());
}

#[test]
fn validation_names_both_sources_of_a_duplicate_identity() {
    let first = EventCodecReg {
        source: "app::billing::Notice",
        ..codec("app::Notice", "Notice", 1)
    };
    let second = EventCodecReg {
        source: "app::chat::Notice",
        ..codec("app::Notice", "Notice", 1)
    };
    let error = message(validate_inventory(
        std::iter::empty(),
        [&first, &second].into_iter(),
        std::iter::empty(),
    ));
    assert_eq!(
        error,
        "event identity app::Notice is declared twice: app::billing::Notice and app::chat::Notice; give one an explicit identity"
    );
}

#[test]
fn validation_rejects_an_empty_kind() {
    let empty = codec("crate::Empty", "", 1);
    let error = message(validate_inventory(
        std::iter::empty(),
        [&empty].into_iter(),
        std::iter::empty(),
    ));
    assert!(error.contains("crate::Empty"), "{error}");
}
