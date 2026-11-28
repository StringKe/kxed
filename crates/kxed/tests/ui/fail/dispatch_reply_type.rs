use kxed::dispatch::DispatchError;
use kxed::prelude::*;

struct ChargeError;

impl From<DispatchError> for ChargeError {
    fn from(_: DispatchError) -> Self {
        ChargeError
    }
}

#[dispatch]
async fn charge(_ctx: &AppCtx, order: u64, amount: u32) -> std::result::Result<u32, ChargeError> {
    let _ = order;
    Ok(amount)
}

#[dispatch]
async fn ping(_ctx: &AppCtx) {}

fn main() {}
