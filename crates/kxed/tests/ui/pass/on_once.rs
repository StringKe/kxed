use kxed::__private::{__inventory, EventOn, OnDelivery};
use kxed::event::Event;
use kxed::prelude::*;

#[event]
struct Settled {
    order: u64,
}

#[on(Settled)]
async fn charge(_ctx: &AppCtx, _event: Settled) {}

#[on(Settled)]
async fn notify(_event: Settled) {}

#[on(Settled, every_process)]
async fn audit(_event: Settled) {}

/// 不写投递方式就只在 emit 所在进程执行一次，每个进程各执行一次要显式写 `every_process`。
#[test]
fn handlers_run_once_unless_every_process_is_written() {
    let mut deliveries = __inventory::iter::<EventOn>
        .into_iter()
        .filter(|handler| handler.event == <Settled as Event>::NAME)
        .map(|handler| handler.delivery)
        .collect::<Vec<_>>();
    deliveries.sort_by_key(|delivery| *delivery == OnDelivery::Once);
    assert_eq!(
        deliveries,
        [OnDelivery::EveryProcess, OnDelivery::Once, OnDelivery::Once]
    );
    let _ = Settled { order: 1 }.order;
}
