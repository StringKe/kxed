use crate::runtime::opaque_token;

/// page 与 session token 的归址策略。engine 不认识 node、cluster、generation 或 fabric，
/// 只把 token 的生成委托给宿主；owner 判定完全发生在宿主侧、在调用 engine 之前。
pub trait PageAddressing: Send + Sync + 'static {
    /// 铸造一个指向当前进程的可路由 token；失败时 mount 与 session 创建整体中止，
    /// 宁可不创建 page，也不创建无法被集群归址的 page。
    fn mint(&self) -> Result<String, AddressError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AddressError {
    /// 系统熵源不可用。
    Entropy,
    /// 宿主当前无法生成可路由的 token（放置视图尚未验证）。
    Unavailable,
}

/// 未注入宿主归址时的默认实现：产出与既有 opaque_token() 逐字节相同的 32 hex
/// 随机 token，保证未注入 addressing 时 token 形状与今天完全一致。
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalAddressing;

impl PageAddressing for LocalAddressing {
    fn mint(&self) -> Result<String, AddressError> {
        opaque_token().map_err(|_| AddressError::Entropy)
    }
}
