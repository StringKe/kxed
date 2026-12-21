//! 四表核心领域模型与公开只读视图（63 位雪花 ID 字符串序列化、公开 DTO 零机密字段）。

mod credential;
mod extra;
mod identity;
mod session;
mod user;

pub use credential::{
    ApiKeyMeta, CredentialStatus, CredentialType, PasskeyMeta, TotpMeta, UserCredential,
    UserCredentialView,
};
pub use extra::{
    AuthEventRecord, MembershipRecord, MembershipStatus, TenantInvitationRecord,
    TenantInvitationStatus, TenantRecord, TenantStatus, UserMergeRecord, UserPrivacySnapshot,
};
pub use identity::{IdentityStatus, IdentityType, UserIdentity, UserIdentityView};
pub use session::{
    ChallengeTokenPayload, RequiredAction, SessionKind, SessionTicket, SessionWithUser,
    UserSession, UserSessionView,
};
pub use user::{User, UserKind, UserStatus, UserView};

/// 63 位雪花 ID 的 JSON 字符串序列化工具，防止 JavaScript `Number` 超过 `2^53 - 1` 丢精度。
pub mod snowflake_str {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &i64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse::<i64>().map_err(serde::de::Error::custom)
    }
}

/// 可选 63 位雪花 ID 的 JSON 字符串序列化工具。
pub mod opt_snowflake_str {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<i64>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(id) => serializer.serialize_some(&id.to_string()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<i64>, D::Error> {
        let opt = Option::<String>::deserialize(deserializer)?;
        opt.map(|text| text.parse::<i64>().map_err(serde::de::Error::custom))
            .transpose()
    }
}
