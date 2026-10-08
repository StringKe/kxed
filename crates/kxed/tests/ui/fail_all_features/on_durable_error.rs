use kxed::prelude::*;

#[event]
struct Paid {
    order: u64,
}

#[on(Paid, durable)]
async fn ship(_event: Paid) -> std::result::Result<(), String> {
    Ok(())
}

fn main() {}
