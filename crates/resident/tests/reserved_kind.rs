use kxed_resident::{validate_residents, ResidentDecl, ResidentRegistrationError};
use std::time::Duration;

// 单个声明落在保留段，验证 validate_residents() 经公开 inventory 路径也会
// 拒绝它；单独放在这个测试二进制里，避免与 tests/types.rs 的重复 kind 场景
// 共享同一份进程级 inventory 缓存结果。
inventory::submit! {
    ResidentDecl {
        kind: 31,
        namespace: "kxed.resident.tests.reserved",
        version: 1,
        max_call_bytes: 1_024,
        max_reply_bytes: 1_024,
        idle_timeout: Duration::from_secs(60),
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
