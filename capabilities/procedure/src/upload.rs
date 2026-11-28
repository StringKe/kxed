use kxed_core::{AppErr, Identity, StatusCode};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;

pub const UPLOAD_VERIFIER_NOT_REGISTERED: &str = "rpc_upload_verifier_not_registered";
pub const UPLOAD_INVALID: &str = "rpc_invalid_upload";

/// input 里的上传令牌字段。它是客户端写回的不可信字符串，校验那一步按调用方身份经 [`UploadService`] 验证。
#[derive(Clone, Debug, PartialEq, Eq, Hash, utoipa::ToSchema)]
#[schema(value_type = String)]
pub struct UploadRef(String);

impl UploadRef {
    pub fn token(&self) -> &str {
        &self.0
    }
}

impl Serialize for UploadRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        COLLECTED.with(|collected| {
            if let Some(tokens) = collected.borrow_mut().as_mut() {
                tokens.push(self.0.clone());
            }
        });
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for UploadRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

impl garde::Validate for UploadRef {
    type Context = ();

    fn validate_into(
        &self,
        _: &Self::Context,
        _: &mut dyn FnMut() -> garde::Path,
        _: &mut garde::Report,
    ) {
    }
}

/// `upload.begin` 签发的上传地址与令牌。
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UploadTicket {
    pub url: String,
    pub token: String,
}

/// `begin` 的返回 future：实现方用 `Box::pin` 包一层就能返回它。
pub type Begin<'a> = Pin<Box<dyn Future<Output = Result<UploadTicket, AppErr>> + Send + 'a>>;

/// 上传令牌的签发与验证，作为 `Arc<dyn UploadService>` 发布在 `AppState`；Livecell 的对象存储上传实现它。
pub trait UploadService: Send + Sync + 'static {
    fn accepts(&self, token: &str, who: &Identity) -> bool;

    fn begin<'a>(&'a self, who: &'a Identity, name: &'a str, size: u64) -> Begin<'a>;
}

thread_local! {
    static COLLECTED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// 序列化一遍 input，取出其中全部 `UploadRef` 的令牌；序列化是同步的，线程局部收集不会跨调用串数据。
pub(super) fn tokens_in(input: &impl Serialize) -> Result<Vec<String>, AppErr> {
    COLLECTED.with(|collected| *collected.borrow_mut() = Some(Vec::new()));
    let written = serde_json::to_writer(std::io::sink(), input);
    let tokens = COLLECTED.with(|collected| collected.borrow_mut().take().unwrap_or_default());
    written.map_err(AppErr::internal)?;
    Ok(tokens)
}

pub(super) fn not_registered() -> AppErr {
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "no upload service is registered",
    )
    .with_code(UPLOAD_VERIFIER_NOT_REGISTERED)
}

pub(super) fn invalid() -> AppErr {
    AppErr::new(
        StatusCode::FORBIDDEN,
        "the upload token is not valid for this caller",
    )
    .with_code(UPLOAD_INVALID)
}
