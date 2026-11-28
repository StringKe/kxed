//! `Identity` 的序列化形状。认证会话是凭据，写进 Task 存储会让读到存储的人冒用登录；凭据标识与到期时刻只服务进程内的确认绑定与长连接复查，三者都不序列化。
//! 读回只经 [`TaskIdentity`]，且只在 Task 与 Resident 的 payload 解码里成立：请求体里的身份是客户端自报的，含它的 `Json<..>`、`Form<..>` 在解码时失败，不会被交给 `authorize_as`。

use super::{GuardName, Identity, IdentityError};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::ops::Deref;

const OUTSIDE_PAYLOAD: &str =
    "TaskIdentity only decodes inside a Task or Resident payload; a request body cannot carry one";

thread_local! {
    static PAYLOAD_DECODES: Cell<u32> = const { Cell::new(0) };
}

/// Task 与 Resident 的 payload 解码包在这里面；scope 外（请求体、配置、Event）解 `TaskIdentity` 一律失败。
#[doc(hidden)]
pub fn decode_framework_payload<R>(decode: impl FnOnce() -> R) -> R {
    struct Depth;
    impl Drop for Depth {
        fn drop(&mut self) {
            PAYLOAD_DECODES.with(|depth| depth.set(depth.get() - 1));
        }
    }
    PAYLOAD_DECODES.with(|depth| depth.set(depth.get() + 1));
    let _depth = Depth;
    decode()
}

#[derive(Serialize)]
struct Outgoing<'a> {
    guard: &'a GuardName,
    subject: &'a str,
    tenant: Option<&'a str>,
    scheme: &'a str,
    metadata: Vec<(&'a str, &'a str)>,
    abilities: Option<Vec<&'a str>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Incoming {
    guard: GuardName,
    subject: String,
    tenant: Option<String>,
    scheme: String,
    metadata: Vec<(String, String)>,
    #[serde(default)]
    abilities: Option<Vec<String>>,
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
            abilities: self
                .abilities
                .as_ref()
                .map(|abilities| abilities.iter().map(AsRef::as_ref).collect()),
        }
        .serialize(serializer)
    }
}

/// Task payload 里的发起方身份：由 [`Identity::for_task`] 产生，Task 里按 `&Identity` 交给 `ctx.authorize_as`。
/// 只在框架解 Task 与 Resident payload 时能反序列化，并重走构造函数的长度与数量校验。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskIdentity(Identity);

impl Identity {
    /// 去掉认证会话、凭据标识、到期时刻与模拟者，得到可写进 Task payload 的身份；模拟者已作为提交者记进 Task 的操作者。
    pub fn for_task(&self) -> TaskIdentity {
        let mut identity = self.clone();
        identity.auth_session = None;
        identity.credential_id = None;
        identity.expires_at = None;
        identity.impersonator = None;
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
        if PAYLOAD_DECODES.with(Cell::get) == 0 {
            return Err(serde::de::Error::custom(OUTSIDE_PAYLOAD));
        }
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
    let identity = identity.with_metadata(incoming.metadata)?;
    match incoming.abilities {
        Some(abilities) => identity.with_abilities(abilities),
        None => Ok(identity),
    }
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
            .with_credential_id("jwt-7")
            .unwrap()
            .with_expires_at(SystemTime::UNIX_EPOCH + Duration::from_secs(60));
        let payload = serde_json::to_string(&request.for_task()).unwrap();
        assert!(!payload.contains("confidential-session-token"), "{payload}");
        assert_eq!(payload, serde_json::to_string(&request).unwrap());
        let restored: TaskIdentity =
            decode_framework_payload(|| serde_json::from_str(&payload)).unwrap();
        assert_eq!(*restored, signed_in());
        assert_eq!(restored.metadata("region"), Some("eu"));
        assert_eq!(restored.auth_session(), None);
        assert_eq!(restored.credential_id(), None);
        assert_eq!(restored.expires_at(), None);
        assert_eq!(request.for_task(), restored);
    }

    #[test]
    fn a_restricted_token_keeps_its_abilities_in_the_task_payload() {
        let request = signed_in()
            .with_auth_session("token-session")
            .unwrap()
            .with_abilities(["orders:read"])
            .unwrap();
        let payload = serde_json::to_string(&request.for_task()).unwrap();
        let restored: TaskIdentity =
            decode_framework_payload(|| serde_json::from_str(&payload)).unwrap();
        assert_eq!(restored.abilities().map(<[_]>::len), Some(1));
        assert_eq!(&*restored.abilities().unwrap()[0], "orders:read");
        assert_eq!(restored.auth_session(), None);
    }

    #[test]
    fn a_payload_outside_the_identity_limits_is_rejected() {
        let decode =
            |json: &str| decode_framework_payload(|| serde_json::from_str::<TaskIdentity>(json));
        let empty =
            r#"{"guard":"user","subject":"","tenant":null,"scheme":"session","metadata":[]}"#;
        assert!(decode(empty).is_err());
        let long_value = "v".repeat(super::super::MAX_IDENTITY_METADATA_VALUE_BYTES + 1);
        let oversized = serde_json::json!({
            "guard": "user", "subject": "7", "tenant": null, "scheme": "session",
            "metadata": [["plan", long_value]],
        });
        assert!(decode(&oversized.to_string()).is_err());
        let smuggled = r#"{"guard":"user","subject":"7","tenant":null,"scheme":"session","metadata":[],"auth_session":"x"}"#;
        assert!(decode(smuggled).is_err());
    }

    #[derive(Debug, Deserialize)]
    struct PublishPost {
        who: TaskIdentity,
    }

    #[test]
    fn a_request_body_cannot_carry_a_task_identity() {
        let body = serde_json::json!({ "who": signed_in() }).to_string();
        let error = serde_json::from_str::<PublishPost>(&body).unwrap_err();
        assert!(error.to_string().contains(OUTSIDE_PAYLOAD), "{error}");
        decode_framework_payload(|| decode_framework_payload(|| ()));
        assert!(
            serde_json::from_str::<PublishPost>(&body).is_err(),
            "the scope closes after nested decodes"
        );
        let inside = decode_framework_payload(|| serde_json::from_str::<PublishPost>(&body));
        assert_eq!(*inside.unwrap().who, signed_in());
    }
}
