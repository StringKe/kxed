use kxed::__private::{__inventory, EventOn, OnDelivery};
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
    let mut deliveries = __inventory::iter::<EventOn>
        .into_iter()
        .filter(|handler| handler.identity == <Settled as Event>::IDENTITY)
        .map(|handler| handler.delivery)
        .collect::<Vec<_>>();
    deliveries.sort_by_key(|delivery| *delivery == OnDelivery::Once);
    assert_eq!(
        deliveries,
        [OnDelivery::EachProcess, OnDelivery::Once, OnDelivery::Once]
    );
    let _ = Settled { order: 1 }.order;
}
