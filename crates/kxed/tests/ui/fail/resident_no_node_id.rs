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

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Self::Error>> {
        Box::pin(async { Ok(Dummy) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Self::Call,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Self::Reply, Self::Error>> {
        Box::pin(async { Ok(()) })
    }
}

fn main() {
    let _ = kxed::ResidentCtx::node;
    let _ = kxed::ResidentRef::<Dummy>::owner;
    let _: kxed_resident::NodeId;
}
