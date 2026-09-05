use super::ask_error;
use crate::plugins::livewire::mesh::MeshAskError;
use bytes::Bytes;
use kxed_fabric::AskErr;

/// 九个变体逐条钉死。漏掉一个新变体会被编译器在 `ask_error` 里挡住，但把某个
/// 变体悄悄改到另一类不会，只有这里的等值断言能拦下来。
#[test]
fn every_ask_error_maps_to_exactly_one_mesh_error() {
    let cases = [
        (AskErr::Busy, MeshAskError::Busy),
        (AskErr::Overloaded, MeshAskError::Busy),
        (
            AskErr::Handler(Bytes::from_static(b"redacted")),
            MeshAskError::Busy,
        ),
        (AskErr::Timeout, MeshAskError::Timeout),
        (AskErr::PeerDead, MeshAskError::PeerDead),
        (AskErr::Closed, MeshAskError::Closed),
        (AskErr::NoRoute, MeshAskError::NoRoute),
        (AskErr::TooLarge, MeshAskError::TooLarge),
        (AskErr::Interrupted, MeshAskError::Interrupted),
    ];
    for (fabric, expected) in cases {
        let label = format!("{fabric:?}");
        assert_eq!(ask_error(fabric), expected, "{label}");
    }
}

/// handler 文案已在 Fabric 侧脱敏，但它不该穿到接入进程的分流结果里：
/// 三种不同文案必须收敛到同一个 `Busy`，否则浏览器能从分流上反推 owner 内部错误。
#[test]
fn handler_messages_never_leak_into_the_mesh_error() {
    for message in ["boom", "database timeout at 10.0.0.7", ""] {
        assert_eq!(
            ask_error(AskErr::Handler(Bytes::copy_from_slice(message.as_bytes()))),
            MeshAskError::Busy
        );
    }
}

/// 接入进程只在 `PeerDead` 与 `NoRoute` 上换目标重投。把可能已经执行的失败
/// 混进这两类会造成重复执行，因此它们的成员必须精确。
#[test]
fn only_undelivered_failures_are_reported_as_retargetable() {
    let retargetable = [
        AskErr::PeerDead,
        AskErr::Closed,
        AskErr::NoRoute,
        AskErr::Busy,
        AskErr::Overloaded,
    ];
    for error in retargetable {
        assert!(
            error.is_never_delivered() || error.is_backpressure(),
            "{error:?}"
        );
    }
    for error in [AskErr::Timeout, AskErr::Interrupted, AskErr::TooLarge] {
        assert!(error.may_have_executed(), "{error:?}");
    }
}
