use kxed::prelude::*;

#[event(unexpected)]
struct Notice;

/// 事件载荷采用自描述编码，拒绝 `version` 参数并在诊断中提示 `#[serde(default)]`。
#[event(version = 2)]
struct Versioned;

#[event(identity = "orders.created")]
struct RenamedIdentity;

fn main() {}
