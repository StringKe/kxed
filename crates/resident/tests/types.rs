use kxed_resident::{
    validate_residents, Resident, ResidentCtx, ResidentDecl, ResidentFuture, ResidentId,
    ResidentIdError, ResidentRegistrationError, ResidentSettings, ResidentSettingsError,
    MAX_RESIDENT_ID_BYTES,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// 只用于满足 `ResidentDecl::erased` 字段；下面两条重复 kind 的声明从不会
/// 走到擦除派发，`validate_residents()` 在那之前就已经拒绝其中一条。
struct Dummy;

impl Resident for Dummy {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.types-dummy";
    const KIND: u16 = 40_101;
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

#[test]
fn resident_id_enforces_length_bounds() {
    assert_eq!(ResidentId::new(""), Err(ResidentIdError::Empty));
    assert!(ResidentId::new("room-1").is_ok());
    let oversized = "x".repeat(MAX_RESIDENT_ID_BYTES + 1);
    assert_eq!(
        ResidentId::new(oversized.clone()),
        Err(ResidentIdError::TooLong {
            bytes: oversized.len(),
            limit: MAX_RESIDENT_ID_BYTES,
        })
    );
}

#[test]
fn resident_settings_defaults_are_valid() {
    assert_eq!(ResidentSettings::default().validate(), Ok(()));
}

#[test]
fn resident_settings_rejects_shallow_lease_ttl() {
    let settings = ResidentSettings {
        placement_lease_tick: Duration::from_secs(1),
        placement_lease_ttl: Duration::from_millis(999),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "placement_lease_ttl"
        })
    );
}

#[test]
fn resident_settings_rejects_release_timeout_past_call_timeout() {
    let settings = ResidentSettings {
        call_timeout: Duration::from_secs(1),
        deactivate_timeout: Duration::from_millis(500),
        placement_release_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "placement_release_timeout"
        })
    );
}

// 直接经公开 inventory 类型提交声明，验证跨类型注册路径在没有 `#[resident]`
// 宏的情况下也能被 `validate_residents()` 正确拒绝。
inventory::submit! {
    ResidentDecl {
        kind: 40_000,
        namespace: "kxed.resident.tests.first-of-duplicate-kind",
        type_path: concat!(module_path!(), "::FirstOfDuplicateKind"),
        version: 1,
        max_call_bytes: 1_024,
        max_reply_bytes: 1_024,
        idle_timeout: Duration::from_secs(60),
        erased: kxed_resident::erased_resident::<Dummy>,
    }
}

inventory::submit! {
    ResidentDecl {
        kind: 40_000,
        namespace: "kxed.resident.tests.duplicate-kind",
        type_path: concat!(module_path!(), "::DuplicateKind"),
        version: 1,
        max_call_bytes: 1_024,
        max_reply_bytes: 1_024,
        idle_timeout: Duration::from_secs(60),
        erased: kxed_resident::erased_resident::<Dummy>,
    }
}

#[test]
fn validate_residents_rejects_duplicate_kind_registered_via_inventory() {
    assert!(matches!(
        validate_residents(),
        Err(ResidentRegistrationError::DuplicateKind { kind: 40_000, .. })
    ));
}
