use kxed::prelude::*;

pub struct Ledger;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LedgerError;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OrderError;

pub type OrderResult<T> = Result<T, OrderError>;

#[resident]
impl Resident for Ledger {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, LedgerError> {
        Ok(Ledger)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Charge;

#[derive(Debug, Serialize, Deserialize)]
pub struct Refund;

#[derive(Debug, Serialize, Deserialize)]
pub struct Done;

#[handles]
impl Handles<Charge> for Ledger {
    type Reply = Done;

    async fn handle(&mut self, _call: Charge, _ctx: &ResidentCtx) -> kxed::Result<Done> {
        Ok(Done)
    }
}

#[handles]
impl Handles<Refund> for Ledger {
    type Reply = Done;

    async fn handle(&mut self, _call: Refund, _ctx: &ResidentCtx) -> OrderResult<Done> {
        Ok(Done)
    }
}

fn main() {}
