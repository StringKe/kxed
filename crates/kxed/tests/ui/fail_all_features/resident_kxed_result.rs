use kxed::prelude::*;
use kxed::Result;

pub struct Ledger;

#[resident]
impl Resident for Ledger {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self> {
        Ok(Ledger)
    }
}

fn main() {}
