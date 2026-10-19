//! transport 与 Fabric 共用的 wire 基元。放在 kernel 是为了让 handler 错误映射和
//! 第三方 plugin 不必反向依赖 kxed-fabric 就能表达投递拒绝与用户标识。

use bytes::Bytes;

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Uid(pub Bytes);

impl Uid {
    /// 认证用户的 uid `<guard>:<subject>`：框架自动登记、撤销断连与 notify 推送都用它，
    /// 不同 guard 的同名 subject 因此是两个 uid。`guard` 与 `ctx.auth_sessions_of` 一样收 `"admin"` 或 `&GuardName`；
    /// 不合 guard 规则的名字（如 `"Admin"`）得到 [`Uid::has_invalid_guard`] 的 uid：`push` 与 `disconnect_user` 返回 `PushError::InvalidGuard`，`is_online` 按离线返回并写 warn，notify 与 Livecell 会话通知返回 400。
    pub fn of(guard: impl AsRef<str>, subject: &str) -> Self {
        Self::from(format!("{}:{subject}", guard.as_ref()))
    }

    /// 带 `:` 而 `:` 之前不合 guard 规则（大写、保留名或空），多半来自写错 guard 名的 [`Uid::of`]，所以 `push` 报错而不是按离线返回。
    /// 应用自己 `bind` 的 uid 不带 `:`，或 `:` 之前是合规则的小写名（如 `tcp:alice`）；`bind` 不做这项检查。
    pub fn has_invalid_guard(&self) -> bool {
        let Ok(text) = std::str::from_utf8(&self.0) else {
            return false;
        };
        text.split_once(':')
            .is_some_and(|(guard, _)| crate::request::validate_guard_name(guard).is_err())
    }

    /// [`Uid::of`] 写出的 guard 与 subject；裸连接 uid（没有 `:`、guard 不是合法 guard 名或 subject 为空）返回 `None`。
    /// 只按登录身份寻址的投递（如 Livecell 会话通知）据此判断 uid 能否对应一个人。
    pub fn guard_and_subject(&self) -> Option<(&str, &str)> {
        let (guard, subject) = std::str::from_utf8(&self.0).ok()?.split_once(':')?;
        let valid = crate::request::validate_guard_name(guard).is_ok() && !subject.is_empty();
        valid.then_some((guard, subject))
    }
}

impl From<&crate::Identity> for Uid {
    fn from(identity: &crate::Identity) -> Self {
        identity.uid()
    }
}

impl From<&str> for Uid {
    fn from(value: &str) -> Self {
        Self(Bytes::copy_from_slice(value.as_bytes()))
    }
}

impl From<&Uid> for Uid {
    fn from(value: &Uid) -> Self {
        value.clone()
    }
}

impl From<String> for Uid {
    fn from(value: String) -> Self {
        Self(Bytes::from(value))
    }
}

/// 一次投递没有被接纳的原因。每个变体都表示该路径的有界发送 queue 没有接纳这一帧，
/// 目标 handler 未执行；broadcast 把它包在 `BroadcastError::Rejected` 里，部分投递返回 `Ok`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Reject {
    /// 发送 queue、in-flight 预算或对端容量已满。
    #[error("delivery capacity is exhausted")]
    Busy,
    /// 本机或目标连接正在关闭。
    #[error("delivery path is closed")]
    Closed,
    /// 目标进程已被判定不可用。
    #[error("target process is unavailable")]
    PeerDead,
    /// 目标 uid、连接或 kind 没有可用路由。
    #[error("no delivery route to the target")]
    NoRoute,
    /// 编码后超过该路径的帧上限。
    #[error("payload exceeds the delivery size limit")]
    TooLarge,
    /// 载荷在本机无法编码（非超限）。只在本机产生、不上 wire：这是调用方代码缺陷，
    /// 对端无从处理，也不能伪装成 `NoRoute` 让客户端以为目标不存在。
    #[error("payload could not be encoded")]
    Encode,
}

impl Reject {
    /// 写进 HTTP 错误响应 `error` 字段的稳定机器码。
    pub const fn code(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::Closed => "closed",
            Self::PeerDead => "peer_dead",
            Self::NoRoute => "no_route",
            Self::TooLarge => "too_large",
            Self::Encode => "encode_failed",
        }
    }

    const fn failure_class(self) -> crate::FailureClass {
        match self {
            Self::Busy | Self::Closed | Self::PeerDead => crate::FailureClass::NotExecuted,
            Self::NoRoute | Self::TooLarge | Self::Encode => crate::FailureClass::Settled,
        }
    }
}

/// 每个变体都表示目标 handler 未执行；重发可能成功的映射为 503。
impl crate::CallFailure for Reject {
    fn code(&self) -> &'static str {
        Reject::code(*self)
    }

    fn class(&self) -> crate::FailureClass {
        self.failure_class()
    }
}

#[cfg(test)]
mod tests {
    use super::Uid;
    use crate::{GuardName, Identity};

    #[test]
    fn only_guarded_uids_name_a_guard_and_subject() {
        let guard = GuardName::new("user").unwrap();
        assert_eq!(
            Uid::of(&guard, "a:b").guard_and_subject(),
            Some(("user", "a:b"))
        );
        let identity = Identity::new(guard.clone(), "7", "test").unwrap();
        assert_eq!(Uid::from(&identity), Uid::of(&guard, "7"));
        assert_eq!(Uid::of("user", "7"), Uid::of(&guard, "7"));
        for invalid in ["Admin", "system", ""] {
            assert_eq!(Uid::of(invalid, "7").guard_and_subject(), None, "{invalid}");
        }
        for bare in ["7", ":7", "user:", "User:7", "user"] {
            assert_eq!(Uid::from(bare).guard_and_subject(), None, "{bare}");
        }
        for invalid in ["Admin", "system", ""] {
            assert!(Uid::of(invalid, "7").has_invalid_guard(), "{invalid}");
        }
        for pushable in ["7", "user:7", "tcp:alice", "user:"] {
            assert!(!Uid::from(pushable).has_invalid_guard(), "{pushable}");
        }
    }
}
