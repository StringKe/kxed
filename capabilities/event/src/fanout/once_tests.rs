use super::*;

fn route_with(
    deliveries: &[OnDelivery],
) -> (
    EventFanout,
    Vec<(OnDelivery, mpsc::Receiver<EventDelivery>)>,
) {
    let mut subscribers = Vec::new();
    let mut receivers = Vec::new();
    for delivery in deliveries {
        let (subscriber, receiver) = EventSubscriber::channel(*delivery);
        subscribers.push(subscriber);
        receivers.push((*delivery, receiver));
    }
    let registrations = HashMap::from([("event::mixed", (1, subscribers))]);
    (
        EventFanout::from_subscribers(registrations, Arc::new(EventMetrics::default())),
        receivers,
    )
}

fn received(
    receivers: &mut [(OnDelivery, mpsc::Receiver<EventDelivery>)],
    delivery: OnDelivery,
) -> usize {
    receivers
        .iter_mut()
        .filter(|(kind, _)| *kind == delivery)
        .map(|(_, receiver)| std::iter::from_fn(|| receiver.try_recv().ok()).count())
        .sum()
}

#[test]
fn local_emit_reaches_once_and_each_but_a_remote_frame_reaches_only_each() {
    let (fanout, mut receivers) =
        route_with(&[OnDelivery::Once, OnDelivery::EachProcess, OnDelivery::Once]);
    let route = fanout.route("event::mixed").expect("route");
    assert!(!route.once_only());
    assert_eq!(route.local().len(), 3);
    assert_eq!(route.remote().len(), 1);

    assert!(fanout.dispatch_local("event::mixed", route.local(), Bytes::from_static(b"x")));
    assert_eq!(received(&mut receivers, OnDelivery::Once), 2);
    assert_eq!(received(&mut receivers, OnDelivery::EachProcess), 1);

    assert!(fanout.dispatch_remote("event::mixed", route.remote(), b"x", None));
    assert_eq!(received(&mut receivers, OnDelivery::Once), 0);
    assert_eq!(received(&mut receivers, OnDelivery::EachProcess), 1);
}

#[test]
fn an_identity_with_only_once_handlers_has_no_remote_receivers() {
    let (fanout, mut receivers) = route_with(&[OnDelivery::Once]);
    let route = fanout.route("event::mixed").expect("route");
    assert!(route.once_only());
    assert!(!fanout.dispatch_remote("event::mixed", route.remote(), b"x", None));
    assert_eq!(received(&mut receivers, OnDelivery::Once), 0);
}

fn handled(_payload: Bytes, _ctx: &AppCtx) -> crate::OnFut<'_> {
    Box::pin(async { crate::EventOnOutcome::Handled })
}

static DURABLE: EventOn = EventOn {
    identity: "event::durable",
    version: 1,
    handler: "event::audit",
    delivery: OnDelivery::Durable,
    call: handled,
};

#[test]
fn durable_handlers_get_neither_a_queue_nor_a_route() {
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    let (fanout, runners) =
        EventFanout::from_handlers([&DURABLE], Arc::new(EventMetrics::default()), app);
    assert!(runners.is_empty());
    assert!(fanout.route("event::durable").is_none());
}

#[test]
fn pruning_a_closed_each_subscriber_keeps_once_out_of_remote_delivery() {
    let (fanout, mut receivers) = route_with(&[
        OnDelivery::EachProcess,
        OnDelivery::Once,
        OnDelivery::EachProcess,
    ]);
    let closed = receivers
        .iter()
        .position(|(kind, _)| *kind == OnDelivery::EachProcess)
        .expect("each");
    drop(receivers.remove(closed));
    let route = fanout.route("event::mixed").expect("route");
    fanout.dispatch_local("event::mixed", route.local(), Bytes::from_static(b"x"));

    let pruned = fanout.route("event::mixed").expect("route survives");
    assert_eq!(pruned.local().len(), 2);
    assert_eq!(pruned.remote().len(), 1);
    assert!(pruned
        .remote()
        .iter()
        .all(|subscriber| subscriber.delivery == OnDelivery::EachProcess));
    assert_eq!(received(&mut receivers, OnDelivery::Once), 1);
}
