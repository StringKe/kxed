use resident_runtime::{resident, Resident, ResidentCtx, ResidentDecl, ResidentFuture};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
enum RoomCall {
    Join,
}

#[derive(Serialize, Deserialize)]
enum RoomReply {
    Members(u32),
}

#[derive(Clone, Serialize, Deserialize)]
enum RoomError {
    Full,
}

struct Room {
    members: u32,
}

#[resident(
    namespace = "chat.room",
    call = RoomCall,
    reply = RoomReply,
    error = RoomError,
    max_call = 16384,
    max_reply = 16384,
    idle = "10m"
)]
impl Resident for Room {
    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, RoomError>> {
        Box::pin(async { Ok(Room { members: 0 }) })
    }

    fn handle<'a>(
        &'a mut self,
        call: RoomCall,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<RoomReply, RoomError>> {
        Box::pin(async move {
            match call {
                RoomCall::Join => {
                    self.members += 1;
                    Ok(RoomReply::Members(self.members))
                }
            }
        })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let identity = concat!(module_path!(), "::", "Room");
    assert_eq!(<Room as Resident>::NAMESPACE, "chat.room");
    assert_eq!(<Room as Resident>::VERSION, 1);
    assert_eq!(<Room as Resident>::MAX_ENCODED_CALL_BYTES, 16_384);
    assert_eq!(<Room as Resident>::MAX_ENCODED_REPLY_BYTES, 16_384);
    assert_eq!(
        <Room as Resident>::IDLE_TIMEOUT,
        std::time::Duration::from_secs(600)
    );
    assert!(<Room as Resident>::KIND > 31);
    // 与 #[task] 的 KIND 派生同源：同一 identity 字符串必须落在同一个哈希值上。
    assert_eq!(<Room as Resident>::KIND, kxed_task::__task_kind_of(identity));

    let registered = resident_runtime::__inventory::iter::<ResidentDecl>
        .into_iter()
        .any(|decl| decl.kind == <Room as Resident>::KIND && decl.namespace == "chat.room");
    assert!(registered, "ResidentDecl must be submitted to the inventory registry");
}
