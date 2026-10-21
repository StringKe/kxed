use super::*;

/// 这些 `validate()` 单测只检查键、名字与字节上限，从不触发擦除派发，
/// 因此 `erased` 只需要是一个合法的 fn 指针；真正被调用会立刻暴露测试写错了地方。
fn dummy_erased() -> Arc<dyn ErasedResident> {
    unreachable!("declaration validate() tests never invoke the erased vtable")
}

fn registration(key: u64, name: &'static str) -> &'static mut ResidentRegistration {
    Box::leak(Box::new(ResidentRegistration {
        key,
        name,
        type_path: "kxed_resident::registration::tests::Registration",
        max_call_bytes: 1_024,
        max_reply_bytes: 1_024,
        idle_timeout: Duration::from_secs(60),
        erased: dummy_erased,
    }))
}

#[test]
fn accepts_disjoint_keys_and_names() {
    let a = registration(1_000, "tests.a");
    let b = registration(1_001, "tests.b");
    assert_eq!(validate([&*a, &*b]), Ok(()));
}

#[test]
fn rejects_duplicate_key_across_names() {
    let first = registration(1_000, "tests.first");
    let second = registration(1_000, "tests.second");
    assert_eq!(
        validate([&*first, &*second]),
        Err(ResidentRegistrationError::DuplicateKey {
            key: 1_000,
            first: first.declared(),
            second: second.declared(),
        })
    );
}

#[test]
fn a_duplicate_name_names_both_declarations_and_the_fix() {
    let first = registration(1_000, "Room");
    let second = registration(1_000, "Room");
    first.type_path = "chat::Room";
    second.type_path = "game::Room";
    let error = validate([&*first, &*second]).unwrap_err();
    assert_eq!(
        error,
        ResidentRegistrationError::DuplicateName {
            name: "Room",
            first: first.declared(),
            second: second.declared(),
        }
    );
    let message = error.to_string();
    for expected in ["chat::Room", "game::Room", "name = \""] {
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn rejects_invalid_name() {
    let empty = registration(1_000, "");
    assert!(matches!(
        validate([&*empty]),
        Err(ResidentRegistrationError::InvalidName { .. })
    ));
    let whitespace = registration(1_001, "has space");
    assert!(matches!(
        validate([&*whitespace]),
        Err(ResidentRegistrationError::InvalidName { .. })
    ));
}

#[test]
fn the_default_limit_is_the_largest_accepted_declaration() {
    let widest = registration(1_000, "tests.widest");
    widest.max_call_bytes = MAX_RESIDENT_MESSAGE_BYTES;
    widest.max_reply_bytes = MAX_RESIDENT_MESSAGE_BYTES;
    assert_eq!(validate([&*widest]), Ok(()));
    assert_eq!(MAX_RESIDENT_MESSAGE_BYTES, 65_024);
}

#[test]
fn rejects_call_and_reply_bytes_out_of_bounds() {
    let zero_call = registration(1_000, "tests.zero-call");
    zero_call.max_call_bytes = 0;
    assert!(matches!(
        validate([&*zero_call]),
        Err(ResidentRegistrationError::CallBytes { .. })
    ));
    let oversized_reply = registration(1_001, "tests.oversized-reply");
    oversized_reply.max_reply_bytes = MAX_RESIDENT_MESSAGE_BYTES + 1;
    assert!(matches!(
        validate([&*oversized_reply]),
        Err(ResidentRegistrationError::ReplyBytes { .. })
    ));
}
