use kxed::prelude::*;

mod game {
    pub struct Room;
}

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
pub struct RoomCall;

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
pub struct RoomReply;

#[resident(call = RoomCall, reply = RoomReply, error = String, max_call = 64, max_reply = 64)]
impl Resident for game::Room {
    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(game::Room) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: RoomCall,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<RoomReply, String>> {
        Box::pin(async { Ok(RoomReply) })
    }
}

#[test]
fn compiles_and_runs() {
    assert_eq!(<game::Room as Resident>::NAMESPACE, "Room");
}
