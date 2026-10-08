use kxed::prelude::*;

mod game {
    pub struct Room;
}

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
pub struct RoomCall;

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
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

#[test]
fn compiles_and_runs() {
    assert_eq!(<game::Room as Resident>::NAMESPACE, "Room");
    assert_eq!(
        <game::Room as Resident>::KEY,
        kxed::__private::key_of("Room")
    );
    assert_eq!(<game::Room as Resident>::MAX_ENCODED_CALL_BYTES, 16 * 1024);
    assert_eq!(<game::Room as Resident>::MAX_ENCODED_REPLY_BYTES, 16 * 1024);
}
