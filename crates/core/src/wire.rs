//! transport 与 Fabric 共用的 wire 基元。放在 kernel 是为了让 handler 错误映射和
//! 第三方 plugin 不必反向依赖 kxed-fabric 就能表达投递拒绝与用户标识。

use bytes::Bytes;

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Uid(pub Bytes);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Busy,
    Closed,
    PeerDead,
    NoRoute,
    TooLarge,
}
