use super::{as_user, state};
use crate::procedure::{mutation, AppCtxProcedures, UploadRef, UploadService, UploadTicket};
use kxed_core::{AppCtx, AppErr, Identity, StatusCode};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

#[derive(serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
struct Attach {
    #[garde(skip)]
    file: UploadRef,
}

#[mutation]
async fn attach(_ctx: &AppCtx, input: Attach) -> Result<String, AppErr> {
    Ok(input.file.token().to_owned())
}

/// 令牌形如 `<subject>:<名字>`，只有签发给同一 subject 的令牌通过。
struct Tokens;

impl UploadService for Tokens {
    fn accepts(&self, token: &str, who: &Identity) -> bool {
        token
            .split_once(':')
            .is_some_and(|(subject, _)| subject == who.subject())
    }

    fn begin<'a>(
        &'a self,
        who: &'a Identity,
        name: &'a str,
        _size: u64,
    ) -> Pin<Box<dyn Future<Output = Result<UploadTicket, AppErr>> + Send + 'a>> {
        Box::pin(async move {
            Ok(UploadTicket {
                url: "https://uploads.invalid/put".to_owned(),
                token: format!("{}:{name}", who.subject()),
            })
        })
    }
}

fn attach_input(token: &str) -> Attach {
    serde_json::from_value(serde_json::json!({ "file": token })).unwrap()
}

#[tokio::test]
async fn upload_tokens_need_a_registered_service_and_the_issuing_caller() {
    let state = state();
    let ann = as_user(&state, "ann");
    let missing = ann
        .call(attach, attach_input("ann:a.png"))
        .await
        .unwrap_err();
    assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(missing.code(), Some("rpc_upload_verifier_not_registered"));

    let service: Arc<dyn UploadService> = Arc::new(Tokens);
    state.insert("test", service.clone()).unwrap();
    let ticket = service
        .begin(&ann.require_identity().await.unwrap(), "a.png", 10)
        .await
        .unwrap();
    assert_eq!(
        ann.call(attach, attach_input(&ticket.token)).await.unwrap(),
        "ann:a.png"
    );
    let stolen = as_user(&state, "bob")
        .call(attach, attach_input(&ticket.token))
        .await;
    let stolen = stolen.unwrap_err();
    assert_eq!(
        (stolen.status(), stolen.code()),
        (StatusCode::FORBIDDEN, Some("rpc_invalid_upload"))
    );
}
