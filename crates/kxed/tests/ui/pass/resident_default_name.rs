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

pub struct Vault;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VaultError;

#[resident]
impl Resident for Vault {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, VaultError> {
        Ok(Vault)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VaultCall;

#[handles]
impl Handles<VaultCall> for Vault {
    type Reply = RoomReply;

    async fn handle(
        &mut self,
        _call: VaultCall,
        _ctx: &ResidentCtx,
    ) -> Result<RoomReply, VaultError> {
        Ok(RoomReply)
    }
}

/// 没写 `error = ..` 时错误类型取自 `activate` 的签名。
fn vault_error(error: <Vault as Resident>::Error) -> VaultError {
    error
}

pub struct Journal;

#[resident]
impl Resident for Journal {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, <Self as Resident>::Error> {
        Ok(Journal)
    }
}

pub struct Account;

#[resident]
impl Resident for Account {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, kxed::AppErr> {
        Ok(Account)
    }
}

fn app_err(error: <Journal as Resident>::Error) -> <Account as Resident>::Error {
    error
}

mod vault {
    pub(super) type Result<T> = std::result::Result<T, super::VaultError>;
}

pub struct Till;

#[resident]
impl Resident for Till {
    async fn activate(_ctx: &ResidentCtx) -> vault::Result<Self> {
        Ok(Till)
    }
}

#[handles]
impl Handles<VaultCall> for Till {
    type Reply = RoomReply;

    async fn handle(&mut self, _call: VaultCall, _ctx: &ResidentCtx) -> vault::Result<RoomReply> {
        Ok(RoomReply)
    }
}

/// 单参数别名与 `#[task]` 一样取别名里的错误类型。
fn till_error(error: <Till as Resident>::Error) -> VaultError {
    error
}

/// 缺省名字是类型名最后一段，载荷上限缺省取协议上限。
#[test]
fn compiles_and_runs() {
    let _ = app_err(AppErr::bad_request("ledger"));
    assert_eq!(
        Journal::__KXED_RESIDENT_SHAPE,
        game::Room::__KXED_RESIDENT_SHAPE
    );
    assert_eq!(
        Account::__KXED_RESIDENT_SHAPE,
        game::Room::__KXED_RESIDENT_SHAPE
    );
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
    let _ = vault_error(VaultError);
    let _ = till_error(VaultError);
}
