use super::Failure;
use crate::session::{CsrfError, Session};
use kxed_core::http::extract::Form;
use kxed_core::http::extract::{FromRequest, Request};
use kxed_core::http::response::Response;
use kxed_livecell::fly::account::AccountError;
use serde::Deserialize;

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
    /// 模拟登录确认页带回的目标账户 id。
    pub user: Option<String>,
    /// 登录页的「记住我」勾选项，勾选时浏览器提交 `remember=1`，不勾选时不带这个字段。
    pub remember: Option<String>,
    /// 注册页与合规页随表单带回的站内/跨站目标地址，提交时按开放跳转规则重新校验。
    pub return_to: Option<String>,
    pub next: Option<String>,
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
            None | Some("") => Err(FieldIssue::new(form, name, "fly-account-field-required")),
            Some(value) if value.len() > limit => {
                Err(FieldIssue::new(form, name, "fly-account-field-too-long"))
            }
            Some(value) => Ok(value),
        }
    }
}

/// `message` 是 Fly 目录的文案 key，渲染时按请求语言解析。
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

/// 账户表单提取器：请求体超限、类型不对、缺字段或带多余字段时，回到带「刷新页面」入口的账户失败页，文案说明表单无法处理，状态码保留提取器给出的 413、415 或 422。
pub(super) struct PostedForm(pub Fields);

impl<S: Send + Sync> FromRequest<S> for PostedForm {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        match Form::<Fields>::from_request(request, state).await {
            Ok(Form(fields)) => Ok(Self(fields)),
            Err(rejection) => {
                let status = match rejection.status() {
                    kxed_core::http::StatusCode::PAYLOAD_TOO_LARGE
                    | kxed_core::http::StatusCode::UNSUPPORTED_MEDIA_TYPE => rejection.status(),
                    _ => kxed_core::http::StatusCode::UNPROCESSABLE_ENTITY,
                };
                Err(super::rejected(status))
            }
        }
    }
}

pub(super) async fn csrf(session: &Session) -> Result<String, Failure> {
    crate::session::csrf_token(session).await.map_err(failure)
}

pub(super) async fn verify(session: &Session, fields: &Fields) -> Result<(), Failure> {
    crate::session::verify_csrf(session, &fields.csrf)
        .await
        .map_err(failure)
}

/// 生产提取器解码表单体：拒绝时提取器状态只能是 413、415 或 422；接受时字段校验与长度上限一致。
#[cfg(feature = "fuzz")]
pub(crate) fn fuzz_decode(data: &[u8]) -> bool {
    use kxed_core::http::{StatusCode, header::CONTENT_TYPE};
    const LIMIT: usize = 8;
    let request = kxed_core::http::Request::builder()
        .method("POST")
        .uri("/")
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(kxed_core::http::body::Body::from(data.to_vec()))
        .expect("a form request builds");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a current-thread runtime builds");
    let fields = match runtime.block_on(PostedForm::from_request(request, &())) {
        Ok(PostedForm(fields)) => fields,
        Err(response) => {
            let Some(super::Failed::Rejected(status)) =
                response.extensions().get::<super::Failed>().copied()
            else {
                panic!("a rejected form keeps the extractor status");
            };
            assert!(
                [
                    StatusCode::PAYLOAD_TOO_LARGE,
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ]
                .contains(&status)
            );
            return false;
        }
    };
    for value in [
        &fields.username,
        &fields.password,
        &fields.current_password,
        &fields.password_confirmation,
        &fields.code,
        &fields.display_name,
        &fields.tenant,
    ] {
        let expected = value
            .as_deref()
            .filter(|text| !text.is_empty() && text.len() <= LIMIT);
        assert_eq!(fields.field(value, "form", "name", LIMIT).ok(), expected);
        assert_eq!(fields.required(value, LIMIT).ok(), expected);
    }
    true
}

fn failure(error: CsrfError) -> Failure {
    Failure(match error {
        CsrfError::Rejected => AccountError::CsrfRejected,
        CsrfError::Unavailable => AccountError::Unavailable,
    })
}
