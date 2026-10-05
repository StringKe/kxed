use kxed::prelude::*;

struct Dummy;

#[resident(namespace = "ui.dummy", max_call = 64, max_reply = 64, idle = "1s")]
impl Resident for Dummy {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Dummy)
    }
}

fn main() {
    let _ = kxed::ResidentCtx::node;
    let _ = kxed::ResidentRef::<Dummy>::owner;
    let _: kxed_resident::NodeId;
}
