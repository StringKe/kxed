use kxed::prelude::*;

#[event(unexpected)]
struct Notice;

/// 载荷自描述，`version` 已删除，报错给出 `#[serde(default)]` 的改法。
#[event(version = 2)]
struct Versioned;

#[event(identity = "orders.created")]
struct RenamedIdentity;

fn main() {}
