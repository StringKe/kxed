use crate::NotifyError;
use kxed_core::{GuardName, Identity, Uid};
use serde_json::Value;

/// 通知名的字节上限，同时是存储列宽。
pub const MAX_NAME_BYTES: usize = 128;
/// 一条通道正文序列化成 JSON 后的字节上限：在线推送帧上限是 64 KiB，留出信封与编码余量。
pub const MAX_BODY_BYTES: usize = 16 * 1024;
pub const MAX_RECIPIENT_KIND_BYTES: usize = 64;
pub const MAX_RECIPIENT_ID_BYTES: usize = 255;

const USER: &str = "user";

/// 一种通知。`NAME` 是落库与下发给客户端的稳定名字，改名后旧记录仍带旧名。
pub trait Notification: Send + Sync {
    const NAME: &'static str;

    /// 这条通知发给 `to` 时走哪些通道；返回空集合表示不发送（例如收件人关闭了这类通知）。
    fn via(&self, to: &Recipient) -> Channels;

    /// 站内信正文，`ctx.notifications(..)` 原样读回。
    fn to_database(&self) -> Value;

    /// 在线推送的正文，缺省与站内信相同。
    fn to_push(&self) -> Value {
        self.to_database()
    }
}

/// 通知的收件人：一种实体加它的 id。站内信的读取、计数与已读都以它为条件。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Recipient {
    kind: String,
    id: String,
}

impl Recipient {
    /// 登录用户。`id` 是 `Identity::uid()` 的文本 `<guard>:<subject>`，与框架给它的连接登记的 uid 相同，
    /// 不同 guard 的同名 subject 因此各有各的站内信与在线推送；收 `&ctx.require_identity().await?` 的 `Arc`。
    pub fn user(identity: impl AsRef<Identity>) -> Self {
        let identity = identity.as_ref();
        Self::user_of(identity.guard(), identity.subject())
    }

    /// 按 guard 与 subject 指定登录用户，用于手里只有账户 id 的发送方，例如给订单的买家发通知。
    pub fn user_of(guard: &GuardName, subject: &str) -> Self {
        let uid = Uid::of(guard, subject);
        Self::of(USER, String::from_utf8_lossy(&uid.0))
    }

    /// 用户之外的实体（团队、门店）。它们没有在线连接，只能收站内信。
    pub fn of(kind: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            id: id.into(),
        }
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn is_user(&self) -> bool {
        self.kind == USER
    }

    pub(crate) fn validate(&self) -> Result<(), NotifyError> {
        let kind_ok = !self.kind.is_empty()
            && self.kind.len() <= MAX_RECIPIENT_KIND_BYTES
            && self.kind.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
            });
        if !kind_ok {
            return Err(NotifyError::invalid(format!(
                "recipient kind must be 1 to {MAX_RECIPIENT_KIND_BYTES} bytes of [a-z0-9_.-]"
            )));
        }
        if self.id.is_empty() || self.id.len() > MAX_RECIPIENT_ID_BYTES {
            return Err(NotifyError::invalid(format!(
                "recipient id must be 1 to {MAX_RECIPIENT_ID_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

/// 一条通知要走的通道集合：`Channels::new().database().push()`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Channels {
    database: bool,
    push: bool,
}

impl Channels {
    pub const fn new() -> Self {
        Self {
            database: false,
            push: false,
        }
    }

    /// 站内信：与调用方的写入同一事务落库，之后经 `ctx.notifications(..)` 读取。
    #[must_use]
    pub const fn database(mut self) -> Self {
        self.database = true;
        self
    }

    /// 在线推送：提交后由 relay 推给收件人此刻在线的连接，离线不补发。只适用于 `Recipient::user`。
    #[must_use]
    pub const fn push(mut self) -> Self {
        self.push = true;
        self
    }

    pub const fn has_database(self) -> bool {
        self.database
    }

    pub const fn has_push(self) -> bool {
        self.push
    }

    pub const fn is_empty(self) -> bool {
        !self.database && !self.push
    }
}

pub(crate) fn validate_name(name: &str) -> Result<(), NotifyError> {
    let valid = !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name.bytes().all(|byte| byte.is_ascii_graphic());
    if valid {
        Ok(())
    } else {
        Err(NotifyError::invalid(format!(
            "notification name must be 1 to {MAX_NAME_BYTES} visible ASCII bytes"
        )))
    }
}

/// 正文在发送时序列化一次：超限在调用方得到 400，而不是在 relay 里变成死信。
pub(crate) fn encode_body(channel: &str, body: &Value) -> Result<String, NotifyError> {
    let text = serde_json::to_string(body)
        .map_err(|_| NotifyError::invalid(format!("{channel} body cannot be encoded as JSON")))?;
    if text.len() > MAX_BODY_BYTES {
        return Err(NotifyError::invalid(format!(
            "{channel} body exceeds {MAX_BODY_BYTES} bytes"
        )));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::{encode_body, validate_name, Channels, Recipient, MAX_BODY_BYTES};
    use kxed_core::{GuardName, Identity};
    use serde_json::json;

    #[test]
    fn channels_compose_and_start_empty() {
        assert!(Channels::new().is_empty());
        let both = Channels::new().database().push();
        assert!(both.has_database() && both.has_push() && !both.is_empty());
        assert!(!Channels::new().push().has_database());
    }

    #[test]
    fn recipients_and_names_are_bounded() {
        let guard = |name: &str| GuardName::new(name).unwrap();
        let user = Recipient::user_of(&guard("user"), "42");
        assert!(user.is_user());
        assert!(user.validate().is_ok());
        assert_eq!(user.id(), "user:42");
        let identity = Identity::new(guard("staff"), "42", "bearer").unwrap();
        assert_eq!(Recipient::user(&identity).id(), "staff:42");
        assert_ne!(Recipient::user(&identity), user);
        let team = Recipient::of("team", "7");
        assert_eq!(
            (team.kind(), team.id(), team.is_user()),
            ("team", "7", false)
        );
        assert!(Recipient::of("Team", "7").validate().is_err());
        assert!(Recipient::of("", "7").validate().is_err());
        assert!(Recipient::of("user", "").validate().is_err());
        assert!(Recipient::user_of(&guard("user"), &"x".repeat(251))
            .validate()
            .is_err());

        assert!(validate_name("invoice_paid").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("has space").is_err());
        assert!(validate_name(&"n".repeat(129)).is_err());
    }

    #[test]
    fn an_oversized_body_is_rejected_before_it_is_stored() {
        assert_eq!(
            encode_body("database", &json!({"a": 1})).unwrap(),
            r#"{"a":1}"#
        );
        let large = json!({ "text": "x".repeat(MAX_BODY_BYTES) });
        let error = encode_body("push", &large).unwrap_err().to_string();
        assert!(error.contains("push body exceeds"), "{error}");
    }
}
