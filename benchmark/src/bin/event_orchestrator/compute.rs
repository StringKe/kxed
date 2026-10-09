use super::observation;
use kxed::prelude::*;

pub const EVENTS: u32 = 256;

#[event]
pub struct Compute {
    pub run: u64,
    pub sequence: u32,
    pub sent_micros: u64,
}

#[on(Compute, every_process)]
async fn first(event: Compute) {
    complete(0, event).await;
}

#[on(Compute, every_process)]
async fn second(event: Compute) {
    complete(1, event).await;
}

async fn complete(index: usize, event: Compute) {
    let received = observation::now_micros();
    let value = kxed_bench::cpu::run(u64::from(event.sequence)).await;
    observation::record_computed(index, event, received, value);
}
