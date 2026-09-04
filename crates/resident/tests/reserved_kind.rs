use kxed_resident::{
    validate_residents, Resident, ResidentCtx, ResidentDecl, ResidentFuture,
    ResidentRegistrationError,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// 只用于满足 `ResidentDecl::erased` 字段；这条声明落在保留段，
/// `validate_residents()` 在读到擦除入口之前就已经拒绝它。
struct Dummy;

impl Resident for Dummy {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.reserved-dummy";
    const KIND: u16 = 40_100;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Dummy) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

// 单个声明落在保留段，验证 validate_residents() 经公开 inventory 路径也会
// 拒绝它；单独放在这个测试二进制里，避免与 tests/types.rs 的重复 kind 场景
// 共享同一份进程级 inventory 缓存结果。
inventory::submit! {
    ResidentDecl {
        kind: 31,
        namespace: "kxed.resident.tests.reserved",
        type_path: concat!(module_path!(), "::Dummy"),
        version: 1,
        max_call_bytes: 1_024,
        max_reply_bytes: 1_024,
        idle_timeout: Duration::from_secs(60),
        erased: kxed_resident::erased_resident::<Dummy>,
    }
}

#[test]
fn validate_residents_rejects_reserved_kind_registered_via_inventory() {
    assert_eq!(
        validate_residents(),
        Err(ResidentRegistrationError::ReservedKind {
            kind: 31,
            namespace: "kxed.resident.tests.reserved",
        })
    );
}
