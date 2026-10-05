use kxed::prelude::*;

#[event]
struct Settled {
    order: u64,
}

#[on(Settled)]
async fn audit(_event: Settled) {}

#[on(Settled, once)]
async fn charge(_ctx: &AppCtx, _event: Settled) {}

#[on(Settled, once)]
async fn notify(_event: Settled) {}

#[test]
fn once_handlers_register_with_emitter_only_delivery() {
    let mut deliveries = kxed::__inventory::iter::<kxed::EventOn>
        .into_iter()
        .filter(|handler| handler.identity == <Settled as Event>::IDENTITY)
        .map(|handler| handler.delivery)
        .collect::<Vec<_>>();
    deliveries.sort_by_key(|delivery| *delivery == kxed::OnDelivery::Once);
    assert_eq!(
        deliveries,
        [
            kxed::OnDelivery::EachProcess,
            kxed::OnDelivery::Once,
            kxed::OnDelivery::Once
        ]
    );
    let _ = Settled { order: 1 }.order;
}
