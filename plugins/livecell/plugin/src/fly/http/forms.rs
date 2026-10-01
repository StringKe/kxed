use super::{session, Failure};
use axum::extract::{FromRequest, Request};
use axum::response::Response;
use axum::Form;
use kxed_livecell_fly::account::AccountError;
use kxed_plugin_session::Session;
use serde::Deserialize;
use subtle::ConstantTimeEq;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fields {
    pub csrf: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub current_password: Option<String>,
    pub password_confirmation: Option<String>,
    pub code: Option<String>,
    pub display_name: Option<String>,
    pub tenant: Option<String>,
}

impl Fields {
    pub fn required<'a>(
        &self,
        field: &'a Option<String>,
        limit: usize,
    ) -> Result<&'a str, Failure> {
        field
            .as_deref()
            .filter(|value| !value.is_empty() && value.len() <= limit)
            .ok_or(Failure(AccountError::InvalidCredentials))
    }

    /// 可编辑字段的校验：缺失与超长是输入问题，就近报在该字段旁，不冒充凭据错误。
    /// `form` 是提交的动作名：同一页的多张表单可能有同名输入。
    pub fn field<'a>(
        &self,
        value: &'a Option<String>,
        form: &'static str,
        name: &'static str,
        limit: usize,
    ) -> Result<&'a str, FieldIssue> {
        match value.as_deref() {
            None | Some("") => Err(FieldIssue::new(form, name, "This field is required")),
            Some(value) if value.len() > limit => {
                Err(FieldIssue::new(form, name, "This value is too long"))
            }
            Some(value) => Ok(value),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FieldIssue {
    pub form: &'static str,
    pub field: &'static str,
    pub message: &'static str,
}

impl FieldIssue {
    pub fn new(form: &'static str, field: &'static str, message: &'static str) -> Self {
        Self {
            form,
            field,
            message,
        }
    }
}

/// 账户表单提取器：请求体超限、类型不对、缺字段或带多余字段时，同样回到带恢复入口的账户失败页，
/// 结论与 CSRF 校验失败相同，状态码保留提取器给出的 413、415 或 422。
pub(super) struct PostedForm(pub Fields);

impl<S: Send + Sync> FromRequest<S> for PostedForm {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        match Form::<Fields>::from_request(request, state).await {
            Ok(Form(fields)) => Ok(Self(fields)),
            Err(rejection) => Err(super::rejected(rejection.status())),
        }
    }
}

pub(super) async fn csrf(session: &Session) -> Result<String, Failure> {
    if let Some(token) = session.get::<String>(session::CSRF_KEY).await? {
        return Ok(token);
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Failure(AccountError::Unavailable))?;
    let token = const_hex::encode(bytes);
    session.insert(session::CSRF_KEY, &token).await?;
    Ok(token)
}

pub(super) async fn verify(session: &Session, fields: &Fields) -> Result<(), Failure> {
    let token = session
        .get::<String>(session::CSRF_KEY)
        .await?
        .ok_or(Failure(AccountError::Denied))?;
    if token.len() != 64 || !bool::from(token.as_bytes().ct_eq(fields.csrf.as_bytes())) {
        return Err(Failure(AccountError::Denied));
    }
    Ok(())
}
