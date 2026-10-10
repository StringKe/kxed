use kxed::prelude::*;

pub struct Ledger;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LedgerError;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OrderError;

#[resident]
impl Resident for Ledger {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, LedgerError> {
        Ok(Ledger)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Charge;

#[derive(Debug, Serialize, Deserialize)]
pub struct Charged;

#[handles]
impl Handles<Charge> for Ledger {
    type Reply = Charged;

    async fn handle(&mut self, _call: Charge, _ctx: &ResidentCtx) -> Result<Charged, OrderError> {
        Ok(Charged)
    }
}

fn main() {}
