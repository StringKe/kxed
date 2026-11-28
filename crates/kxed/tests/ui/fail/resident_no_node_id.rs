use kxed::prelude::*;

struct Dummy;

#[resident(name = "ui.dummy", idle = "1s")]
impl Resident for Dummy {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Dummy)
    }
}

/// Fabric 的节点身份不进入 Resident 的公开面。
fn main() {
    let _ = kxed::resident::ResidentCtx::node;
    let _ = kxed::resident::ResidentRef::<Dummy>::owner;
    let _: kxed_runtime::resident::NodeId;
}
