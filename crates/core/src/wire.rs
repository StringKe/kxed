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
    /// 载荷在本机无法编码（非超限）。只在本机产生、不上 wire：这是调用方代码缺陷，
    /// 对端无从处理，也不能伪装成 `NoRoute` 让客户端以为目标不存在。
    Encode,
}
