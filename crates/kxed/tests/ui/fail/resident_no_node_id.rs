use kxed::prelude::*;

struct Dummy;

impl Resident for Dummy {
    type Call = ();
    type Reply = ();
    type Error = String;

    const NAMESPACE: &'static str = "ui.dummy";
    const KIND: u16 = 40_000;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

    async fn activate(_ctx: ResidentCtx) -> Result<Self, Self::Error> {
        Ok(Dummy)
    }

    async fn handle(&mut self, _call: Self::Call, _ctx: &ResidentCtx) -> Result<Self::Reply, Self::Error> {
        Ok(())
    }
}

fn main() {
    let _ = kxed::ResidentCtx::node;
    let _ = kxed::ResidentRef::<Dummy>::owner;
    let _: kxed_resident::NodeId;
}
