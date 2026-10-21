use resident_runtime::{handles, resident, Handles, Resident, ResidentCtx, ResidentRegistration};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Join;

#[derive(Clone, Serialize, Deserialize)]
enum RoomError {
    Full,
}

struct Room {
    members: u32,
}

#[resident(
    name = "chat.room",
    error = RoomError,
    max_call = 16384,
    max_reply = 16384,
    idle = "10m",
    tick = "5s"
)]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, RoomError> {
        Ok(Room { members: 0 })
    }
}

#[handles]
impl Handles<Join> for Room {
    type Reply = u32;

    async fn handle(&mut self, _: Join, _ctx: &ResidentCtx) -> Result<u32, RoomError> {
        if self.members == u32::MAX {
            return Err(RoomError::Full);
        }
        self.members += 1;
        Ok(self.members)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    assert_eq!(<Room as Resident>::NAME, "chat.room");
    assert_eq!(<Room as Resident>::MAX_ENCODED_CALL_BYTES, 16_384);
    assert_eq!(<Room as Resident>::MAX_ENCODED_REPLY_BYTES, 16_384);
    assert_eq!(
        <Room as Resident>::IDLE_TIMEOUT,
        std::time::Duration::from_secs(600)
    );
    assert_eq!(
        <Room as Resident>::TICK_INTERVAL,
        std::time::Duration::from_secs(5)
    );
    // KEY 只从 name 派生，且与 #[task] 的派生同源：同一字符串落在同一个哈希值上，
    // 与声明所在的 module path 无关。
    assert_eq!(
        <Room as Resident>::KEY,
        resident_runtime::key_of("chat.room")
    );
    assert_eq!(<Room as Resident>::KEY, kxed_task::key_of("chat.room"));

    let registered = resident_runtime::__inventory::iter::<ResidentRegistration>
        .into_iter()
        .any(|registration| {
            registration.key == <Room as Resident>::KEY && registration.name == "chat.room"
        });
    assert!(
        registered,
        "ResidentRegistration must be submitted to the inventory registry"
    );
    assert!(
        resident_runtime::__inventory::iter::<resident_runtime::__WireShape>
            .into_iter()
            .any(
                |shape| shape.surface == resident_runtime::__WireSurface::Resident
                    && shape.identity == "chat.room"
                    && shape.version == 1
                    && shape.shape == Room::__KXED_RESIDENT_SHAPE
            )
    );
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
