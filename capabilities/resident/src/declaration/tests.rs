use super::*;

/// 这些 `validate()` 单测只检查 kind/namespace/字节上限，从不触发擦除派
/// 发，因此 `erased` 只需要是一个合法的 fn 指针；真正被调用会立刻暴露测
/// 试写错了地方。
fn dummy_erased() -> Arc<dyn ErasedResident> {
    unreachable!("declaration validate() tests never invoke the erased vtable")
}

fn decl(kind: u16, namespace: &'static str) -> &'static mut ResidentDecl {
    Box::leak(Box::new(ResidentDecl {
        kind,
        namespace,
        type_path: "kxed_resident::declaration::tests::Decl",
        version: 1,
        max_call_bytes: 1_024,
        max_reply_bytes: 1_024,
        idle_timeout: Duration::from_secs(60),
        erased: dummy_erased,
    }))
}

#[test]
fn accepts_disjoint_kinds_and_namespaces() {
    let a = decl(1_000, "tests.a");
    let b = decl(1_001, "tests.b");
    assert_eq!(validate([&*a, &*b]), Ok(()));
}

#[test]
fn rejects_reserved_kind() {
    let reserved = decl(KIND_RESERVED, "tests.reserved");
    assert_eq!(
        validate([&*reserved]),
        Err(ResidentRegistrationError::ReservedKind {
            kind: KIND_RESERVED,
            namespace: "tests.reserved",
        })
    );
}

#[test]
fn rejects_duplicate_kind_across_namespaces() {
    let first = decl(1_000, "tests.first");
    let second = decl(1_000, "tests.second");
    assert_eq!(
        validate([&*first, &*second]),
        Err(ResidentRegistrationError::DuplicateKind {
            kind: 1_000,
            first: first.identity(),
            second: second.identity(),
        })
    );
}

#[test]
fn rejects_duplicate_namespace_across_kinds() {
    let first = decl(1_000, "tests.same");
    let second = decl(1_001, "tests.same");
    assert_eq!(
        validate([&*first, &*second]),
        Err(ResidentRegistrationError::DuplicateNamespace {
            namespace: "tests.same",
            first: first.identity(),
            second: second.identity(),
        })
    );
}

#[test]
fn rejects_invalid_namespace() {
    let empty = decl(1_000, "");
    assert!(matches!(
        validate([&*empty]),
        Err(ResidentRegistrationError::InvalidNamespace { .. })
    ));
    let whitespace = decl(1_001, "has space");
    assert!(matches!(
        validate([&*whitespace]),
        Err(ResidentRegistrationError::InvalidNamespace { .. })
    ));
}

#[test]
fn rejects_zero_version() {
    let zero = decl(1_000, "tests.zero-version");
    zero.version = 0;
    assert_eq!(
        validate([&*zero]),
        Err(ResidentRegistrationError::InvalidVersion {
            namespace: "tests.zero-version",
        })
    );
}

#[test]
fn rejects_call_and_reply_bytes_out_of_bounds() {
    let zero_call = decl(1_000, "tests.zero-call");
    zero_call.max_call_bytes = 0;
    assert!(matches!(
        validate([&*zero_call]),
        Err(ResidentRegistrationError::CallBytes { .. })
    ));
    let oversized_reply = decl(1_001, "tests.oversized-reply");
    oversized_reply.max_reply_bytes = MAX_PAYLOAD + 1;
    assert!(matches!(
        validate([&*oversized_reply]),
        Err(ResidentRegistrationError::ReplyBytes { .. })
    ));
}
