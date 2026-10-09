use super::*;

fn json(_bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    Ok(Bytes::new())
}

fn call(_bytes: Bytes, _ctx: &AppCtx) -> OnFut<'_> {
    Box::pin(async { EventOnOutcome::Handled })
}

fn codec(identity: &'static str, kind: &'static str, version: u32) -> EventCodecReg {
    EventCodecReg {
        identity,
        explicit: true,
        source: identity,
        kind,
        version,
        codec: __event_codec(identity),
        json,
    }
}

fn handler(identity: &'static str, version: u32, delivery: OnDelivery) -> EventOn {
    EventOn {
        identity,
        version,
        handler: identity,
        delivery,
        call,
    }
}

fn message(result: PluginResult) -> String {
    result.expect_err("validation must fail").to_string()
}

#[test]
fn validation_rejects_unknown_and_stale_handlers() {
    let codec = codec("crate::Known", "Known", 2);
    let unknown = handler("crate::Unknown", 2, OnDelivery::EachProcess);
    let stale = handler("crate::Known", 1, OnDelivery::EachProcess);
    let current = handler("crate::Known", 2, OnDelivery::Once);
    let error = message(validate_inventory(
        [&codec].into_iter(),
        [&unknown].into_iter(),
    ));
    assert!(error.contains("has no event codec registration"), "{error}");
    let error = message(validate_inventory(
        [&codec].into_iter(),
        [&stale].into_iter(),
    ));
    assert!(error.contains("expects version 1"), "{error}");
    assert!(validate_inventory([&codec].into_iter(), [&current].into_iter()).is_ok());
}

#[test]
fn validation_rejects_a_kind_shared_by_two_identities() {
    let first = codec("billing::Notice", "Notice", 1);
    let second = codec("chat::Notice", "Notice", 1);
    let error = message(validate_inventory(
        [&first, &second].into_iter(),
        std::iter::empty(),
    ));
    assert!(error.contains("billing::Notice"), "{error}");
    assert!(error.contains("chat::Notice"), "{error}");
    assert!(error.contains("name = "), "{error}");

    let renamed = codec("chat::Notice", "chat.notice", 1);
    assert!(validate_inventory([&first, &renamed].into_iter(), std::iter::empty()).is_ok());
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
        [&first, &second].into_iter(),
        std::iter::empty(),
    ));
    assert_eq!(
        error,
        "event identity app::Notice is declared twice: app::billing::Notice and app::chat::Notice; give one an explicit identity"
    );
}

#[test]
fn validation_rejects_two_durable_handlers_with_the_same_name() {
    let first = codec("crate::First", "First", 1);
    let second = codec("crate::Second", "Second", 1);
    let named = |identity| EventOn {
        handler: "crate::audit",
        ..handler(identity, 1, OnDelivery::Durable)
    };
    let (left, right) = (named("crate::First"), named("crate::Second"));
    let error = message(validate_inventory(
        [&first, &second].into_iter(),
        [&left, &right].into_iter(),
    ));
    assert!(error.contains("crate::audit"), "{error}");
    assert!(error.contains("declared twice"), "{error}");

    let each = EventOn {
        handler: "crate::audit",
        ..handler("crate::Second", 1, OnDelivery::EachProcess)
    };
    assert!(validate_inventory([&first, &second].into_iter(), [&left, &each].into_iter()).is_ok());
}

#[test]
fn an_alias_may_lead_to_one_durable_subscriber_only() {
    let named = |name: &'static str, identity| EventOn {
        handler: name,
        ..handler(identity, 1, OnDelivery::Durable)
    };
    let (paid, shipped) = (
        named("billing.on_paid", "app::Paid"),
        named("billing.on_shipped", "app::Shipped"),
    );
    let renamed = DurableOnName {
        handler: "billing.on_paid",
        source: "app::billing::on_paid",
        default: "app::on_paid",
        explicit: true,
        aliases: &["app::orders::on_paid"],
    };
    let handlers = [&paid, &shipped];
    assert!(durable::validate_names(handlers.into_iter(), [&renamed].into_iter()).is_ok());

    let stolen = DurableOnName {
        handler: "billing.on_shipped",
        source: "app::billing::on_shipped",
        default: "app::on_shipped",
        explicit: true,
        aliases: &["app::orders::on_paid"],
    };
    let error = message(durable::validate_names(
        handlers.into_iter(),
        [&renamed, &stolen].into_iter(),
    ));
    assert!(error.contains("app::orders::on_paid"), "{error}");
    assert!(error.contains("billing.on_paid"), "{error}");

    let shadowing = DurableOnName {
        aliases: &["billing.on_shipped"],
        ..renamed
    };
    let error = message(durable::validate_names(
        handlers.into_iter(),
        [&shadowing].into_iter(),
    ));
    assert!(error.contains("billing.on_shipped"), "{error}");
}

#[test]
fn two_durable_subscribers_with_one_default_name_report_both_paths() {
    let audit = EventOn {
        handler: "app::audit",
        ..handler("app::Paid", 1, OnDelivery::Durable)
    };
    let name = |source| DurableOnName {
        handler: "app::audit",
        source,
        default: "app::audit",
        explicit: false,
        aliases: &[],
    };
    let (billing, orders) = (name("app::billing::audit"), name("app::orders::audit"));
    let error = message(durable::validate_names(
        [&audit].into_iter(),
        [&billing, &orders].into_iter(),
    ));
    assert!(
        error.contains("app::billing::audit and app::orders::audit"),
        "{error}"
    );
    assert!(error.contains("identity = "), "{error}");

    let explicit = |source| DurableOnName {
        explicit: true,
        ..name(source)
    };
    let (billing, orders) = (
        explicit("app::billing::audit"),
        explicit("app::orders::audit"),
    );
    let error = message(durable::validate_names(
        [&audit].into_iter(),
        [&billing, &orders].into_iter(),
    ));
    assert!(error.contains("same identity, so change one"), "{error}");
}

#[test]
fn records_written_before_an_identity_was_added_find_the_subscriber() {
    let paid = DurableOnName {
        handler: "billing.on_paid",
        source: "app::orders::on_paid",
        default: "app::on_paid",
        explicit: true,
        aliases: &[],
    };
    let renamed = durable::renamed([&paid].into_iter());
    assert_eq!(renamed.get("app::on_paid"), Some(&"billing.on_paid"));
    assert_eq!(
        renamed.get("app::orders::on_paid"),
        Some(&"billing.on_paid")
    );

    let audit = DurableOnName {
        handler: "billing.audit",
        source: "app::billing::audit",
        default: "app::audit",
        ..paid
    };
    let unclaimed = DurableOnName {
        handler: "orders.audit",
        source: "app::orders::audit",
        ..audit
    };
    let renamed = durable::renamed([&audit, &unclaimed].into_iter());
    assert_eq!(renamed.get("app::audit"), None);
    let claimed = DurableOnName {
        aliases: &["app::audit"],
        ..unclaimed
    };
    let renamed = durable::renamed([&audit, &claimed].into_iter());
    assert_eq!(renamed.get("app::audit"), Some(&"orders.audit"));
}

#[test]
fn validation_rejects_an_empty_kind() {
    let empty = codec("crate::Empty", "", 1);
    let error = message(validate_inventory([&empty].into_iter(), std::iter::empty()));
    assert!(error.contains("crate::Empty"), "{error}");
}
