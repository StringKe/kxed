//! `Identity` 的序列化形状。认证会话是凭据，写进 Task 存储会让读到存储的人冒用登录；到期时刻只服务长连接复查，
//! 两者都不序列化。`Identity` 只能序列化，读回只经 [`TaskIdentity`]：请求体里的身份是客户端自报的，
//! 写成 `Json<.. Identity ..>` 编译不过，不会被误交给 `authorize_as`。

use super::{GuardName, Identity, IdentityError};
use serde::{Deserialize, Serialize};
use std::ops::Deref;

#[derive(Serialize)]
struct Outgoing<'a> {
    guard: &'a GuardName,
    subject: &'a str,
    tenant: Option<&'a str>,
    scheme: &'a str,
    metadata: Vec<(&'a str, &'a str)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Incoming {
    guard: GuardName,
    subject: String,
    tenant: Option<String>,
    scheme: String,
    metadata: Vec<(String, String)>,
}

impl Serialize for Identity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Outgoing {
            guard: &self.guard,
            subject: &self.subject,
            tenant: self.tenant.as_deref(),
            scheme: &self.scheme,
            metadata: self
                .metadata
                .iter()
                .map(|(key, value)| (key.as_ref(), value.as_ref()))
                .collect(),
        }
        .serialize(serializer)
    }
}

/// Task payload 里的发起方身份：由 [`Identity::for_task`] 产生，Task 里按 `&Identity` 交给 `ctx.authorize_as`。
/// 反序列化重走构造函数的长度与数量校验；它只用于框架自己写下的 Task 与 Resident payload，不放进请求体类型。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskIdentity(Identity);

impl Identity {
    /// 去掉认证会话与到期时刻，得到可写进 Task payload 的身份。
    pub fn for_task(&self) -> TaskIdentity {
        let mut identity = self.clone();
        identity.auth_session = None;
        identity.expires_at = None;
        TaskIdentity(identity)
    }
}

impl Deref for TaskIdentity {
    type Target = Identity;

    fn deref(&self) -> &Identity {
        &self.0
    }
}

impl Serialize for TaskIdentity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TaskIdentity {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        rebuild(Incoming::deserialize(deserializer)?)
            .map(TaskIdentity)
            .map_err(serde::de::Error::custom)
    }
}

fn rebuild(incoming: Incoming) -> Result<Identity, IdentityError> {
    let identity = Identity::new(incoming.guard, incoming.subject, incoming.scheme)?;
    let identity = match incoming.tenant {
        Some(tenant) => identity.with_tenant(tenant)?,
        None => identity,
    };
    identity.with_metadata(incoming.metadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn signed_in() -> Identity {
        Identity::new(GuardName::new("user").unwrap(), "7", "session")
            .unwrap()
            .with_tenant("acme")
            .unwrap()
            .with_metadata([("plan", "pro"), ("region", "eu")])
            .unwrap()
    }

    #[test]
    fn a_round_trip_keeps_who_and_drops_the_session_credential_and_expiry() {
        let request = signed_in()
            .with_auth_session("confidential-session-token")
            .unwrap()
            .with_expires_at(SystemTime::UNIX_EPOCH + Duration::from_secs(60));
        let payload = serde_json::to_string(&request.for_task()).unwrap();
        assert!(!payload.contains("confidential-session-token"), "{payload}");
        assert_eq!(payload, serde_json::to_string(&request).unwrap());
        let restored: TaskIdentity = serde_json::from_str(&payload).unwrap();
        assert_eq!(*restored, signed_in());
        assert_eq!(restored.metadata("region"), Some("eu"));
        assert_eq!(restored.auth_session(), None);
        assert_eq!(restored.expires_at(), None);
        assert_eq!(request.for_task(), restored);
    }

    #[test]
    fn a_payload_outside_the_identity_limits_is_rejected() {
        let empty =
            r#"{"guard":"user","subject":"","tenant":null,"scheme":"session","metadata":[]}"#;
        assert!(serde_json::from_str::<TaskIdentity>(empty).is_err());
        let long_value = "v".repeat(super::super::MAX_IDENTITY_METADATA_VALUE_BYTES + 1);
        let oversized = serde_json::json!({
            "guard": "user", "subject": "7", "tenant": null, "scheme": "session",
            "metadata": [["plan", long_value]],
        });
        assert!(serde_json::from_value::<TaskIdentity>(oversized).is_err());
        let smuggled = r#"{"guard":"user","subject":"7","tenant":null,"scheme":"session","metadata":[],"auth_session":"x"}"#;
        assert!(serde_json::from_str::<TaskIdentity>(smuggled).is_err());
    }
}
