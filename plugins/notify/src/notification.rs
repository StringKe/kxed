use crate::NotifyError;
use kxed_core::{Identity, Uid, MAX_GUARD_NAME_BYTES};
use serde_json::Value;

/// 通知名的字节上限，同时是存储列宽。
pub const MAX_NAME_BYTES: usize = 128;
/// 一条通道正文序列化成 JSON 后的字节上限：在线推送帧上限是 64 KiB，留出信封与编码余量。
pub const MAX_BODY_BYTES: usize = 16 * 1024;
pub const MAX_RECIPIENT_KIND_BYTES: usize = 64;
/// 收件人 id 的字节上限，同时是存储列宽：容纳最长的 guard 名、`:` 与 `Identity` 允许的 256 字节 subject。
pub const MAX_RECIPIENT_ID_BYTES: usize = MAX_GUARD_NAME_BYTES + 1 + 256;

/// 登录用户的收件人种类，id 是 `<guard>:<subject>`。
const IDENTITY: &str = "identity";
/// 连接 uid 带 guard 之前写下的用户收件人，id 是裸 subject；`notify recipient update` 把它们改写成 `identity`。
pub(crate) const LEGACY_USER: &str = "user";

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

/// 通知的收件人：一种实体加它的 id。站内信的读取、计数与已读都以它为条件。登录用户由它的 `Uid` 转来
/// （`identity.uid()` 或 `Uid::of(&guard, subject)`），与 Livecell 会话通知收同一个值；`entity` 收到用户种类、
/// 或转来的是裸连接 uid 时，在使用处返回 `InvalidRequest`。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Recipient {
    kind: String,
    id: String,
    defect: Option<Defect>,
}

/// 构造时就能判定、但要到发送或读站内信时才报错的写法，`From` 与 `entity` 因此不必返回 `Result`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Defect {
    ReservedKind,
    BareUid,
}

impl Recipient {
    /// 登录用户，等于 `Recipient::from(identity.uid())`；收 `&ctx.require_identity().await?` 的 `Arc`。
    pub fn user(identity: impl AsRef<Identity>) -> Self {
        Self::from(identity.as_ref().uid())
    }

    /// 按 guard 与 subject 指定登录用户，等于 `Recipient::from(Uid::of(guard, subject))`，参数与 `Uid::of` 相同；
    /// 不合 guard 规则的名字与裸 uid 一样在使用处返回 `InvalidRequest`。
    pub fn user_of(guard: impl AsRef<str>, subject: &str) -> Self {
        Self::from(Uid::of(guard, subject))
    }

    /// 用户之外的实体（团队、门店）。它们没有在线连接，只能收站内信；种类不能是用户的 `identity` 或 `user`。
    /// 不叫 `of`：`Uid::of(guard, subject)` 指登录用户，同形的名字会让人以为这里也能指定用户。
    pub fn entity(kind: impl Into<String>, id: impl Into<String>) -> Self {
        let kind = kind.into();
        let reserved = kind == IDENTITY || kind == LEGACY_USER;
        Self {
            kind,
            id: id.into(),
            defect: reserved.then_some(Defect::ReservedKind),
        }
    }

    /// 从表里读回的收件人，原样保留种类，包括升级前种类为 `user` 的行。
    pub(crate) fn stored(kind: String, id: String) -> Self {
        Self {
            kind,
            id,
            defect: None,
        }
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn is_user(&self) -> bool {
        self.kind == IDENTITY && self.defect.is_none()
    }

    /// 升级前写下、还没改写的用户行：没有 guard，推送通道把它记成死信，改写后再重放。
    pub(crate) fn is_legacy_user(&self) -> bool {
        self.kind == LEGACY_USER && self.defect.is_none()
    }

    pub(crate) fn validate(&self) -> Result<(), NotifyError> {
        match self.defect {
            Some(Defect::ReservedKind) => {
                return Err(NotifyError::invalid(format!(
                    "recipient kind {:?} is reserved for users; pass identity.uid() or Uid::of(&guard, subject)",
                    self.kind
                )));
            }
            Some(Defect::BareUid) => {
                return Err(NotifyError::invalid(
                    "recipient uid has no guard; pass identity.uid() or Uid::of(&guard, subject)",
                ));
            }
            None => {}
        }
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

/// 登录用户的收件人，id 是 uid 的文本 `<guard>:<subject>`，与框架给它的连接登记的 uid 相同，
/// 不同 guard 的同名 subject 因此各有各的站内信与在线推送。
impl From<&Uid> for Recipient {
    fn from(uid: &Uid) -> Self {
        Self {
            kind: IDENTITY.to_owned(),
            id: String::from_utf8_lossy(&uid.0).into_owned(),
            defect: uid.guard_and_subject().is_none().then_some(Defect::BareUid),
        }
    }
}

impl From<Uid> for Recipient {
    fn from(uid: Uid) -> Self {
        Self::from(&uid)
    }
}

impl From<&Identity> for Recipient {
    fn from(identity: &Identity) -> Self {
        Self::from(identity.uid())
    }
}

impl From<&Recipient> for Recipient {
    fn from(recipient: &Recipient) -> Self {
        recipient.clone()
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
    use super::{
        encode_body, validate_name, Channels, Recipient, MAX_BODY_BYTES, MAX_RECIPIENT_ID_BYTES,
    };
    use kxed_core::{GuardName, Identity, Uid, MAX_GUARD_NAME_BYTES};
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
        let user = Recipient::user_of(guard("user"), "42");
        assert!(user.is_user());
        assert!(user.validate().is_ok());
        assert_eq!((user.kind(), user.id()), ("identity", "user:42"));
        let identity = Identity::new(guard("staff"), "42", "bearer").unwrap();
        assert_eq!(Recipient::user(&identity).id(), "staff:42");
        assert_ne!(Recipient::user(&identity), user);
        let team = Recipient::entity("team", "7");
        assert_eq!(
            (team.kind(), team.id(), team.is_user()),
            ("team", "7", false)
        );
        assert!(Recipient::entity("Team", "7").validate().is_err());
        assert!(Recipient::entity("", "7").validate().is_err());
        assert!(Recipient::entity("team", "").validate().is_err());

        assert!(validate_name("invoice_paid").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("has space").is_err());
        assert!(validate_name(&"n".repeat(129)).is_err());
    }

    /// 用户种类只能由带 guard 的 uid 转来：`entity` 手写 `user` 或 `identity` 会绕过 guard，使用处拒绝。
    #[test]
    fn an_entity_cannot_be_a_user_recipient() {
        for kind in ["user", "identity"] {
            let forged = Recipient::entity(kind, "user:42");
            assert!(!forged.is_user(), "{kind}");
            let error = forged.validate().unwrap_err().to_string();
            assert!(error.contains("Uid::of(&guard, subject)"), "{error}");
        }
    }

    /// 同一个 uid 值直接交给站内信：带 guard 的与 `user_of` 是同一个收件人，裸连接 uid 在使用处拒绝。
    #[test]
    fn a_uid_converts_into_the_same_user_recipient() {
        let guard = GuardName::new("user").unwrap();
        let uid = Uid::of(&guard, "42");
        assert_eq!(Recipient::from(&uid), Recipient::user_of(&guard, "42"));
        assert_eq!(
            Recipient::user_of("user", "42"),
            Recipient::user_of(&guard, "42")
        );
        let misspelled = Recipient::user_of("User", "42").validate().unwrap_err();
        assert!(
            misspelled.to_string().contains("has no guard"),
            "{misspelled}"
        );
        let identity = Identity::new(guard.clone(), "42", "bearer").unwrap();
        assert_eq!(Recipient::from(&identity), Recipient::from(uid));
        for bare in ["42", "user:", "User:42"] {
            let recipient = Recipient::from(Uid::from(bare));
            assert!(!recipient.is_user(), "{bare}");
            let error = recipient.validate().unwrap_err().to_string();
            assert!(error.contains("has no guard"), "{error}");
        }
    }

    /// 最长的 guard 名加 `Identity` 允许的最长 subject 正好装下；再多一个字节就超限。
    #[test]
    fn the_longest_identity_fits_the_recipient_id() {
        let guard = GuardName::new("g".repeat(MAX_GUARD_NAME_BYTES)).unwrap();
        let identity = Identity::new(guard.clone(), "s".repeat(256), "bearer").unwrap();
        let longest = Recipient::user(&identity);
        assert_eq!(longest.id().len(), MAX_RECIPIENT_ID_BYTES);
        assert!(longest.validate().is_ok());
        assert!(Identity::new(guard.clone(), "s".repeat(257), "bearer").is_err());
        let over = Recipient::user_of(&guard, &"s".repeat(257));
        assert!(over.validate().is_err());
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
