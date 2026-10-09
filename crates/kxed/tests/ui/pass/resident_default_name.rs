use kxed::prelude::*;

mod game {
    pub struct Room;
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RoomCall;

#[derive(Debug, Serialize, Deserialize)]
pub struct RoomReply;

#[resident]
impl Resident for game::Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(game::Room)
    }
}

#[handles]
impl Handles<RoomCall> for game::Room {
    type Reply = RoomReply;

    async fn handle(&mut self, _call: RoomCall, _ctx: &ResidentCtx) -> Result<RoomReply, AppErr> {
        Ok(RoomReply)
    }
}

/// 缺省名字是类型名最后一段，载荷上限缺省取协议上限。
#[test]
fn compiles_and_runs() {
    assert_eq!(<game::Room as Resident>::NAME, "Room");
    assert_eq!(
        <game::Room as Resident>::KEY,
        kxed::__private::key_of("Room")
    );
    assert_eq!(
        <game::Room as Resident>::MAX_ENCODED_CALL_BYTES,
        kxed::__private::MAX_RESIDENT_MESSAGE_BYTES
    );
    assert_eq!(
        <game::Room as Resident>::MAX_ENCODED_REPLY_BYTES,
        kxed::__private::MAX_RESIDENT_MESSAGE_BYTES
    );
}
