use super::*;

fn json(_bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    Ok(Bytes::new())
}

fn call<'a>(
    _bytes: Bytes,
    _ctx: &'a AppCtx,
    _task: Option<&'a crate::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async { EventOnOutcome::Handled })
}

fn codec(name: &'static str, source: &'static str) -> EventCodecRegistration {
    EventCodecRegistration {
        name,
        explicit: false,
        source,
        codec: __event_codec(name),
        json,
    }
}

fn handler(event: &'static str, delivery: OnDelivery) -> EventOn {
    EventOn {
        event,
        handler: event,
        delivery,
        call,
    }
}

fn message(result: PluginResult) -> String {
    result.expect_err("validation must fail").to_string()
}

#[test]
fn once_is_the_default_delivery() {
    assert_eq!(OnDelivery::default(), OnDelivery::Once);
}

#[test]
fn validation_rejects_a_subscriber_of_an_undeclared_event() {
    let known = codec("Known", "app::Known");
    let unknown = EventOn {
        handler: "app::on_unknown",
        ..handler("Unknown", OnDelivery::EveryProcess)
    };
    let error = message(validate_inventory(
        [&known].into_iter(),
        [&unknown].into_iter(),
    ));
    assert!(error.contains("app::on_unknown"), "{error}");
    assert!(error.contains("no #[event] declares"), "{error}");
    let current = handler("Known", OnDelivery::Once);
    assert!(validate_inventory([&known].into_iter(), [&current].into_iter()).is_ok());
}

#[test]
fn validation_names_both_sources_of_a_duplicate_name() {
    let first = codec("Notice", "app::billing::Notice");
    let second = codec("Notice", "app::chat::Notice");
    let error = message(validate_inventory(
        [&first, &second].into_iter(),
        std::iter::empty(),
    ));
    assert_eq!(
        error,
        "event name \"Notice\" is declared twice: app::billing::Notice and app::chat::Notice; give one of them #[event(name = \"..\")]"
    );

    let renamed = codec("chat.notice", "app::chat::Notice");
    assert!(validate_inventory([&first, &renamed].into_iter(), std::iter::empty()).is_ok());
}

#[test]
fn validation_rejects_two_durable_handlers_with_the_same_name() {
    let first = codec("First", "app::First");
    let second = codec("Second", "app::Second");
    let named = |event| EventOn {
        handler: "audit",
        ..handler(event, OnDelivery::Durable)
    };
    let (left, right) = (named("First"), named("Second"));
    let error = message(validate_inventory(
        [&first, &second].into_iter(),
        [&left, &right].into_iter(),
    ));
    assert!(error.contains("audit"), "{error}");
    assert!(error.contains("declared twice"), "{error}");
    assert!(error.contains("name = "), "{error}");

    let each = EventOn {
        handler: "audit",
        ..handler("Second", OnDelivery::EveryProcess)
    };
    assert!(validate_inventory([&first, &second].into_iter(), [&left, &each].into_iter()).is_ok());
}

#[test]
fn an_alias_may_lead_to_one_durable_subscriber_only() {
    let named = |name: &'static str, event| EventOn {
        handler: name,
        ..handler(event, OnDelivery::Durable)
    };
    let (paid, shipped) = (
        named("billing.on_paid", "Paid"),
        named("billing.on_shipped", "Shipped"),
    );
    let renamed = DurableOnName {
        handler: "billing.on_paid",
        source: "app::billing::on_paid",
        default: "on_paid",
        explicit: true,
        aliases: &["orders.on_paid"],
    };
    let handlers = [&paid, &shipped];
    assert!(durable::validate_names(handlers.into_iter(), [&renamed].into_iter()).is_ok());

    let stolen = DurableOnName {
        handler: "billing.on_shipped",
        source: "app::billing::on_shipped",
        default: "on_shipped",
        explicit: true,
        aliases: &["orders.on_paid"],
    };
    let error = message(durable::validate_names(
        handlers.into_iter(),
        [&renamed, &stolen].into_iter(),
    ));
    assert!(error.contains("orders.on_paid"), "{error}");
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
        handler: "audit",
        ..handler("Paid", OnDelivery::Durable)
    };
    let name = |source| DurableOnName {
        handler: "audit",
        source,
        default: "audit",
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
    assert!(error.contains("name = "), "{error}");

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
    assert!(error.contains("same name, so change one"), "{error}");
}

#[test]
fn records_written_before_a_name_was_added_find_the_subscriber() {
    let paid = DurableOnName {
        handler: "billing.on_paid",
        source: "app::orders::on_paid",
        default: "on_paid",
        explicit: true,
        aliases: &[],
    };
    let renamed = durable::renamed([&paid].into_iter());
    assert_eq!(renamed.get("on_paid"), Some(&"billing.on_paid"));
    assert_eq!(renamed.get("app::orders::on_paid"), None);

    let audit = DurableOnName {
        handler: "billing.audit",
        source: "app::billing::audit",
        default: "audit",
        ..paid
    };
    let unclaimed = DurableOnName {
        handler: "orders.audit",
        source: "app::orders::audit",
        ..audit
    };
    let renamed = durable::renamed([&audit, &unclaimed].into_iter());
    assert_eq!(renamed.get("audit"), None);
    let claimed = DurableOnName {
        aliases: &["audit"],
        ..unclaimed
    };
    let renamed = durable::renamed([&audit, &claimed].into_iter());
    assert_eq!(renamed.get("audit"), Some(&"orders.audit"));
}

#[test]
fn validation_rejects_an_empty_or_oversized_name() {
    let empty = codec("", "app::Empty");
    let error = message(validate_inventory([&empty].into_iter(), std::iter::empty()));
    assert!(error.contains("app::Empty"), "{error}");
    let long: &'static str = "n".repeat(MAX_EVENT_NAME_BYTES + 1).leak();
    let oversized = codec(long, "app::Long");
    let error = message(validate_inventory(
        [&oversized].into_iter(),
        std::iter::empty(),
    ));
    assert!(error.contains("app::Long"), "{error}");
}
